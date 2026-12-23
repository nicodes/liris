use std::collections::{BTreeMap, BTreeSet};

use super::{
    Address, Channel, Key, MIXER_MAX_RENDER_WORK, Mixer,
    inserts::{self, Rack},
    sidechain::{self, Detector},
};
use crate::{
    Document,
    audio::{
        Audio, Clip, Wave, add_faded_samples, add_samples,
        fir::{FILTER_TAPS, Filter},
        sequence::PatternMixer,
        stems::StemSource,
    },
};

const MAX_EFFECT_STATE_FRAMES: usize = 32_000_000;

type Stereo = [f64; 2];
type ClipSource<'a> = (&'a Clip, &'a Wave, f64);

pub(in crate::audio) struct Render<'a> {
    pub(in crate::audio) start: u32,
    groups: Vec<Group<'a>>,
    buses: Vec<BusStage<'a>>,
    bus_buffers: Vec<Vec<Stereo>>,
    schedule: Vec<Scheduled>,
    key_buffers: Vec<Vec<f64>>,
    master: Processor<'a>,
    scratch: Vec<Stereo>,
    mono_scratch: Vec<Stereo>,
    channels: Vec<RenderedChannel>,
}

/// One audible mixer channel, in the order of the taps of `Render::block_tapped`.
#[derive(Clone, Debug)]
pub(in crate::audio) struct RenderedChannel {
    pub(in crate::audio) id: String,
    /// The channel feeds the master or a bus directly, not only through sends.
    pub(in crate::audio) connected: bool,
}

struct Scheduled {
    stage: usize,
    key: Option<usize>,
    tap: Option<usize>,
}

impl Scheduled {
    fn key(&self, buffers: &[Vec<f64>], offset: usize) -> f64 {
        self.key.map_or(0.0, |index| buffers[index][offset])
    }

    fn tap(&self, buffers: &mut [Vec<f64>], offset: usize, signal: Stereo) {
        if let Some(index) = self.tap {
            buffers[index][offset] = signal[0].abs().max(signal[1].abs());
        }
    }
}

struct Group<'a> {
    source: Sources<'a>,
    processor: Processor<'a>,
    routes: Routes,
}

struct BusStage<'a> {
    processor: Processor<'a>,
    routes: Routes,
    muted: bool,
}

type Processed = (Stereo, Stereo);

enum Output {
    Master,
    Disconnected,
    Bus(usize),
}

struct Routes {
    output: Output,
    sends: Vec<(usize, f64, bool)>,
}

impl Routes {
    fn new(channel: &Channel, ids: &BTreeMap<&str, usize>) -> Self {
        let output = match channel.output.as_deref() {
            None => Output::Master,
            Some("none") => Output::Disconnected,
            Some(_) => Output::Bus(ids[channel.output_bus().expect("validated bus output")]),
        };
        let sends = channel
            .sends
            .iter()
            .filter(|send| !send.mute && send.gain_db > -144.0)
            .map(|send| {
                (
                    ids[send.bus.as_str()],
                    10_f64.powf(send.gain_db / 20.0),
                    send.pre_fader,
                )
            })
            .collect();
        Self { output, sends }
    }

    fn deliver(
        &self,
        (pre, post): Processed,
        offset: usize,
        mix: &mut [Stereo],
        buses: &mut [Vec<Stereo>],
    ) {
        let destination = match self.output {
            Output::Master => Some(&mut mix[offset]),
            Output::Disconnected => None,
            Output::Bus(index) => Some(&mut buses[index][offset]),
        };
        if let Some(dest) = destination {
            add(dest, post);
        }
        for &(index, gain, pre_fader) in &self.sends {
            let input = if pre_fader { pre } else { post };
            add(&mut buses[index][offset], input.map(|sample| sample * gain));
        }
    }
}

fn add(target: &mut Stereo, signal: Stereo) {
    for (output, input) in target.iter_mut().zip(signal) {
        *output += input;
    }
}

enum Sources<'a> {
    Clips {
        stereo: Vec<ClipSource<'a>>,
        mono: Vec<ClipSource<'a>>,
    },
    Notes(PatternMixer),
}

impl<'a> Render<'a> {
    /// Nothing if a plain sum of the clips gives the same samples.
    pub(in crate::audio) fn new(
        document: &'a Document,
        audio: &'a Audio,
        start: u32,
        end: u32,
        solo_source: Option<StemSource<'_>>,
    ) -> Result<Option<Self>, String> {
        let isolated_audio = matches!(solo_source, Some(StemSource::AudioTrack(_)));
        if audio.mixer.is_default() && !isolated_audio {
            return Ok(None);
        }
        Self::with_channels(document, audio, start, end, solo_source).map(Some)
    }

    /// Builds the channel graph even if every mixer setting has its default.
    pub(in crate::audio) fn with_channels(
        document: &'a Document,
        audio: &'a Audio,
        start: u32,
        end: u32,
        solo_source: Option<StemSource<'_>>,
    ) -> Result<Self, String> {
        let mixer = &audio.mixer;
        let order = mixer.bus_order()?;
        let ids: BTreeMap<_, _> = order.iter().enumerate().map(|(i, &id)| (id, i)).collect();
        let nonlinear = mixer.has_nonlinear_inserts();
        let ducking = mixer.has_sidechain();
        if solo_source.is_some() && ducking {
            return Err("remove sidechain ducking before exporting additive stems".into());
        }
        if solo_source.is_some() && nonlinear {
            return Err(
                "bypass compressor and rectifier inserts before exporting additive stems".into(),
            );
        }

        let rate = audio.sample_rate;
        let lead = mixer.tail_frames(rate, &order);
        // Detectors, rectifiers and reverbs retain preceding history. Starting at
        // zero makes a range equal to the corresponding full-mix samples.
        let from = if nonlinear || ducking || mixer.has_recursive_inserts() {
            0
        } else {
            start.saturating_sub(lead as u32)
        };
        let solo = mixer.any_solo();
        let mut groups = Vec::new();
        let mut source_work = 0;
        if !matches!(
            solo_source,
            Some(StemSource::Track(_) | StemSource::Voice(_))
        ) {
            for route in document.audio_mix_routes()? {
                if matches!(solo_source, Some(StemSource::AudioTrack(id)) if id != route.id) {
                    continue;
                }
                let channel = mixer.channel(Address::Audio(&route.id));
                if !channel.audible(solo) {
                    continue;
                }
                let (stereo, mono, clip_work) = clip_sources(
                    document,
                    audio,
                    channel,
                    &route.members,
                    from,
                    end,
                    match solo_source {
                        Some(StemSource::Clip(id)) => Some(id),
                        _ => None,
                    },
                )?;
                source_work += clip_work;
                if !stereo.is_empty() || !mono.is_empty() {
                    groups.push((
                        Address::Audio(&route.id).id(),
                        Sources::Clips { stereo, mono },
                        channel,
                    ));
                }
            }
        }
        if !matches!(
            solo_source,
            Some(StemSource::Clip(_) | StemSource::AudioTrack(_))
        ) && let Some(sequence) = &audio.sequence
        {
            let (_, tracks) = sequence.stem_groups()?;
            for track in tracks
                .into_iter()
                .filter(|&track| !matches!(solo_source, Some(StemSource::Track(id)) if track != id))
            {
                let channel = mixer.channel(Address::Beats(track));
                if !channel.audible(solo) {
                    continue;
                }
                let notes = sequence.mixer(&document.audio_assets, rate, from, end, |voice, lane| {
                    lane == track && !matches!(solo_source, Some(StemSource::Voice(selected)) if voice != selected)
                })?;
                if !notes.is_empty() {
                    groups.push((Address::Beats(track).id(), Sources::Notes(notes), channel));
                }
            }
        }
        let controls = groups
            .iter()
            .map(|(_, source, channel)| {
                (
                    *channel,
                    matches!(source, Sources::Clips { mono, .. } if !mono.is_empty()),
                )
            })
            .chain(order.iter().map(|id| (&mixer.buses[*id].mix, false)))
            .chain([(&mixer.master, false)]);
        let (work, state) = controls
            .map(|(channel, mono)| channel_work(channel, rate, mono))
            .fold((0, 0), |(work, state), (cost, frames)| {
                (work + cost, state + frames)
            });
        if work * u64::from(end - from) + source_work > MIXER_MAX_RENDER_WORK {
            return Err(format!(
                "this mix is too large for one render. Its {} channels and their effects allow about {} s from {}. Choose a shorter range, or bypass filters and reverbs",
                groups.len() + order.len(),
                MIXER_MAX_RENDER_WORK / (work + 1) / u64::from(rate),
                if from < start {
                    "the start of the project"
                } else {
                    "the start of the range"
                },
            ));
        }
        if state > MAX_EFFECT_STATE_FRAMES {
            return Err("audio mixer exceeds the combined effect history limit".into());
        }
        let nodes = groups
            .iter()
            .map(|(id, _, channel)| (id.clone(), *channel))
            .chain(
                order
                    .iter()
                    .map(|id| (Address::Bus(id).id(), &mixer.buses[*id].mix)),
            )
            .collect::<Vec<_>>();
        let sources: BTreeSet<_> = nodes
            .iter()
            .filter_map(|(_, channel)| channel.sidechain.as_ref().map(|sc| sc.key.as_str()))
            .collect();
        let taps: BTreeMap<_, _> = nodes
            .iter()
            .map(|(id, _)| id.as_str())
            .filter(|id| sources.contains(id))
            .enumerate()
            .map(|(index, id)| (id, index))
            .collect();
        let schedule = sidechain::order(&nodes)?
            .into_iter()
            .map(|stage| {
                let (id, channel) = &nodes[stage];
                Scheduled {
                    stage,
                    key: channel
                        .sidechain
                        .as_ref()
                        .and_then(|sc| taps.get(sc.key.as_str()))
                        .copied(),
                    tap: taps.get(id.as_str()).copied(),
                }
            })
            .collect();
        let key_buffers = vec![vec![0.0; crate::audio::flac::BLOCK as usize]; taps.len()];
        let channels = nodes
            .iter()
            .map(|(id, channel)| RenderedChannel {
                id: id.clone(),
                connected: channel.output.as_deref() != Some("none"),
            })
            .collect();
        Ok(Self {
            channels,
            start: from,
            groups: groups
                .into_iter()
                .map(|(_, source, channel)| {
                    let mono = matches!(&source, Sources::Clips { mono, .. } if !mono.is_empty());
                    Group {
                        source,
                        processor: Processor::new(channel, rate, from, mono),
                        routes: Routes::new(channel, &ids),
                    }
                })
                .collect(),
            buses: order
                .iter()
                .map(|id| {
                    let channel = &mixer.buses[*id].mix;
                    BusStage {
                        processor: Processor::new(channel, rate, from, false),
                        routes: Routes::new(channel, &ids),
                        muted: channel.mute,
                    }
                })
                .collect(),
            bus_buffers: vec![vec![[0.0; 2]; crate::audio::flac::BLOCK as usize]; order.len()],
            schedule,
            key_buffers,
            master: Processor::new(&mixer.master, rate, from, false),
            scratch: vec![[0.0; 2]; crate::audio::flac::BLOCK as usize],
            mono_scratch: vec![[0.0; 2]; crate::audio::flac::BLOCK as usize],
        })
    }

    pub(in crate::audio) fn channels(&self) -> &[RenderedChannel] {
        &self.channels
    }

    pub(in crate::audio) fn block(&mut self, at: u32, mix: &mut [Stereo]) {
        self.block_tapped(at, mix, |_, _, _| {});
    }

    /// Mixes one block and reports each channel's post-fader sample with its
    /// channel index and its offset in the block.
    pub(in crate::audio) fn block_tapped(
        &mut self,
        at: u32,
        mix: &mut [Stereo],
        mut tap: impl FnMut(usize, usize, Stereo),
    ) {
        mix.fill([0.0; 2]);
        for bus in &mut self.bus_buffers {
            bus[..mix.len()].fill([0.0; 2]);
        }
        for key in &mut self.key_buffers {
            key[..mix.len()].fill(0.0);
        }
        for step in &self.schedule {
            if let Some(group) = self.groups.get_mut(step.stage) {
                let scratch = &mut self.scratch[..mix.len()];
                scratch.fill([0.0; 2]);
                let mono = match &mut group.source {
                    Sources::Clips { stereo, mono } => {
                        mix_clips(stereo, at, scratch);
                        (!mono.is_empty()).then(|| {
                            let buffer = &mut self.mono_scratch[..mix.len()];
                            buffer.fill([0.0; 2]);
                            mix_clips(mono, at, buffer);
                            &*buffer
                        })
                    }
                    Sources::Notes(notes) => {
                        notes.mix(at, scratch);
                        None
                    }
                };
                for (offset, source) in scratch.iter().enumerate() {
                    let mono = mono.map(|samples| samples[offset][0]);
                    let key = step.key(&self.key_buffers, offset);
                    let frame = group
                        .processor
                        .frame(at + offset as u32, *source, mono, key);
                    step.tap(&mut self.key_buffers, offset, frame.1);
                    tap(step.stage, offset, frame.1);
                    group
                        .routes
                        .deliver(frame, offset, mix, &mut self.bus_buffers);
                }
            } else {
                let index = step.stage - self.groups.len();
                let bus = &mut self.buses[index];
                if bus.muted {
                    continue;
                }
                for offset in 0..mix.len() {
                    let key = step.key(&self.key_buffers, offset);
                    let frame = bus.processor.frame(
                        at + offset as u32,
                        self.bus_buffers[index][offset],
                        None,
                        key,
                    );
                    step.tap(&mut self.key_buffers, offset, frame.1);
                    tap(step.stage, offset, frame.1);
                    bus.routes
                        .deliver(frame, offset, mix, &mut self.bus_buffers);
                }
            }
        }
        for (offset, frame) in mix.iter_mut().enumerate() {
            *frame = self.master.frame(at + offset as u32, *frame, None, 0.0).1;
        }
    }
}

fn channel_work(channel: &Channel, rate: u32, mono: bool) -> (u64, usize) {
    let cost = 1
        + channel.sends.len() as u64
        + 8 * u64::from(channel.sidechain.is_some())
        + inserts::work(&channel.inserts) * (1 + u64::from(mono))
        + if channel.low_pass_hz > 0 {
            FILTER_TAPS as u64
        } else {
            0
        };
    (
        cost,
        channel.tail_frames(rate) + inserts::tail(&channel.inserts, rate) * usize::from(mono),
    )
}

fn clip_sources<'a>(
    document: &'a Document,
    audio: &'a Audio,
    channel: &Channel,
    members: &[&str],
    start: u32,
    end: u32,
    solo_clip: Option<&str>,
) -> Result<(Vec<ClipSource<'a>>, Vec<ClipSource<'a>>, u64), String> {
    let split_mono = channel.splits_mono();
    let mut stereo = Vec::new();
    let mut mono = Vec::new();
    let mut work = 0;
    for clip in audio.clips.iter().filter(|clip| {
        !clip.muted
            && clip.start < end
            && clip.end() > start
            && members.contains(&clip.id.as_str())
            && solo_clip.is_none_or(|id| id == clip.id)
    }) {
        let wave = document
            .audio_assets
            .0
            .get(&clip.asset)
            .ok_or("missing WAV source")?;
        let db = clip.effective_gain_db() - if clip.channels == 1 { 3.0 } else { 0.0 };
        work += u64::from(clip.end().min(end) - clip.start.max(start));
        let sources = if split_mono && clip.channels == 1 {
            &mut mono
        } else {
            &mut stereo
        };
        wave.check()?;
        sources.push((clip, wave, 10_f64.powf(db / 20.0)));
    }
    Ok((stereo, mono, work))
}

/// Produces one channel's post-fader stereo samples using the ordinary mixer DSP.
pub(super) fn print_track(
    document: &Document,
    audio: &Audio,
    channel: &Channel,
    members: &[&str],
    range: std::ops::Range<u32>,
    mut output: impl FnMut(Stereo) -> Result<(), String>,
) -> Result<(), String> {
    let (stereo, mono, _) = clip_sources(
        document,
        audio,
        channel,
        members,
        range.start,
        range.end,
        None,
    )?;
    let mut processor = Processor::new(channel, audio.sample_rate, range.start, !mono.is_empty());
    const BLOCK: usize = crate::audio::flac::BLOCK as usize;
    let mut stereo_buffer = vec![[0.0; 2]; BLOCK];
    let mut mono_buffer = vec![[0.0; 2]; BLOCK];
    for at in range.clone().step_by(BLOCK) {
        let count = (range.end - at).min(BLOCK as u32) as usize;
        let stereo_buffer = &mut stereo_buffer[..count];
        stereo_buffer.fill([0.0; 2]);
        mix_clips(&stereo, at, stereo_buffer);
        let mono_buffer = (!mono.is_empty()).then(|| {
            let buffer = &mut mono_buffer[..count];
            buffer.fill([0.0; 2]);
            mix_clips(&mono, at, buffer);
            &*buffer
        });
        for (offset, sample) in stereo_buffer.iter().enumerate() {
            let mono = mono_buffer.map(|buffer| buffer[offset][0]);
            output(processor.frame(at + offset as u32, *sample, mono, 0.0).1)?;
        }
    }
    Ok(())
}

pub(super) fn check_track_print_work(
    channel: &Channel,
    rate: u32,
    mono: bool,
    frames: u32,
    source_work: u64,
) -> Result<(), String> {
    let (cost, state) = channel_work(channel, rate, mono);
    if cost * u64::from(frames) + source_work > MIXER_MAX_RENDER_WORK
        || state > MAX_EFFECT_STATE_FRAMES
    {
        return Err("track print exceeds the mixer work or effect history limit".into());
    }
    Ok(())
}

fn mix_clips(clips: &[ClipSource<'_>], at: u32, buffer: &mut [Stereo]) {
    for &(clip, wave, gain) in clips {
        let first = at.max(clip.start);
        let last = (at + buffer.len() as u32).min(clip.end());
        if first < last {
            let samples = wave.samples(clip.offset + (first - clip.start), last - first);
            let dest = &mut buffer[(first - at) as usize..(last - at) as usize];
            if clip.fade_in.is_none() && clip.fade_out.is_none() {
                add_samples(dest, samples, clip, gain);
            } else {
                add_faded_samples(dest, samples, clip, gain, first);
            }
        }
    }
}

impl Mixer {
    fn tail_frames(&self, rate: u32, order: &[&str]) -> usize {
        fn downstream(channel: &Channel, tails: &BTreeMap<&str, usize>) -> usize {
            channel
                .bus_edges()
                .filter_map(|id| tails.get(id).copied())
                .max()
                .unwrap_or(0)
        }
        let mut tails = BTreeMap::new();
        for &id in order.iter().rev() {
            let channel = &self.buses[id].mix;
            tails.insert(id, channel.tail_frames(rate) + downstream(channel, &tails));
        }
        self.master.tail_frames(rate)
            + self
                .audio
                .values()
                .chain(self.beats.values())
                .map(|channel| channel.tail_frames(rate) + downstream(channel, &tails))
                .max()
                .unwrap_or(0)
    }

    fn channels(&self) -> impl Iterator<Item = &Channel> {
        self.audio
            .values()
            .chain(self.beats.values())
            .chain(self.buses.values().map(|bus| &bus.mix))
            .chain([&self.master])
    }

    fn has_nonlinear_inserts(&self) -> bool {
        self.channels()
            .any(|channel| inserts::nonlinear(&channel.inserts))
    }

    fn has_recursive_inserts(&self) -> bool {
        self.channels()
            .any(|channel| inserts::recursive(&channel.inserts))
    }
}

impl Channel {
    fn echo_frames(&self, rate: u32) -> usize {
        self.echo.map_or(0, |echo| {
            ((u64::from(echo.delay_ms) * u64::from(rate) + 500) / 1000) as usize
        })
    }

    pub(super) fn tail_frames(&self, rate: u32) -> usize {
        inserts::tail(&self.inserts, rate)
            + self.echo_frames(rate)
            + if self.low_pass_hz == 0 {
                0
            } else {
                FILTER_TAPS - 1
            }
    }
}

pub(super) struct Automation<'a> {
    base: f64,
    keys: &'a [Key],
    holds: &'a [super::Hold],
    next_hold: usize,
    next: usize,
}

impl<'a> Automation<'a> {
    pub(super) fn new(base: f64, keys: &'a [Key], holds: &'a [super::Hold], start: u32) -> Self {
        Self {
            base,
            keys,
            holds,
            next_hold: holds.partition_point(|hold| hold.end <= start),
            next: keys.partition_point(|key| key.frame <= start),
        }
    }

    fn is_empty(&self) -> bool {
        self.keys.is_empty() && self.holds.is_empty()
    }

    pub(super) fn at(&mut self, frame: u32) -> f64 {
        while self
            .holds
            .get(self.next_hold)
            .is_some_and(|hold| hold.end <= frame)
        {
            self.next_hold += 1;
        }
        if let Some(hold) = self.holds.get(self.next_hold)
            && hold.start <= frame
        {
            return hold.at(frame);
        }
        while self
            .keys
            .get(self.next)
            .is_some_and(|key| key.frame <= frame)
        {
            self.next += 1;
        }
        let previous = self.next.checked_sub(1).map_or(
            Key {
                frame: 0,
                value: self.base,
            },
            |i| self.keys[i],
        );
        self.keys.get(self.next).map_or(previous.value, |next| {
            super::write::interpolate(
                previous.value,
                next.value,
                frame - previous.frame,
                next.frame - previous.frame,
            )
        })
    }
}

struct Processor<'a> {
    gain: Automation<'a>,
    pan: Automation<'a>,
    fixed_gain: f64,
    fixed_balance: Stereo,
    fixed_mono_pan: Stereo,
    low_pass: Option<Filter>,
    echo: Option<Delay>,
    rack: Rack,
    mono_rack: Option<Rack>,
    detector: Option<Detector>,
}

fn balance(pan: f64) -> Stereo {
    [(1.0 - pan).min(1.0).sqrt(), (1.0 + pan).min(1.0).sqrt()]
}

fn mono_pan(pan: f64) -> Stereo {
    // Mono clips are already scaled by the legacy -3 dB center gain.
    const CENTER: f64 = 0.707_945_784_384_137_9;
    if pan == 0.0 {
        return [1.0; 2];
    }
    // The exponent gives exact -3 dB at center with a quarter-wave taper.
    let exponent = CENTER.ln() / std::f64::consts::FRAC_1_SQRT_2.ln();
    let angle = (1.0 + pan) * std::f64::consts::FRAC_PI_4;
    let left = if pan == 1.0 {
        0.0
    } else {
        angle.cos().powf(exponent) / CENTER
    };
    let right = angle.sin().powf(exponent) / CENTER;
    [left, right]
}

impl<'a> Processor<'a> {
    fn new(channel: &'a Channel, rate: u32, start: u32, mono: bool) -> Self {
        Self {
            gain: Automation::new(
                channel.gain_db,
                &channel.gain_keys,
                &channel.gain_holds,
                start,
            ),
            pan: Automation::new(channel.pan, &channel.pan_keys, &channel.pan_holds, start),
            fixed_gain: 10_f64.powf(channel.gain_db / 20.0),
            fixed_balance: balance(channel.pan),
            fixed_mono_pan: mono_pan(channel.pan),
            low_pass: (channel.low_pass_hz > 0).then(|| Filter::new(channel.low_pass_hz, rate)),
            echo: channel.echo.map(|echo| Delay {
                ring: vec![[0.0; 2]; channel.echo_frames(rate)],
                head: 0,
                wet: echo.mix,
            }),
            rack: Rack::new(&channel.inserts, rate),
            mono_rack: mono.then(|| Rack::new(&channel.inserts, rate)),
            detector: channel
                .sidechain
                .as_ref()
                .map(|settings| Detector::new(settings, rate)),
        }
    }

    fn frame(&mut self, frame: u32, input: Stereo, mono: Option<f64>, key: f64) -> Processed {
        let input = self.rack.frame(input);
        let mono = mono.map(|mono| {
            self.mono_rack
                .as_mut()
                .expect("mono processor")
                .frame([mono; 2])[0]
        });
        let pre = input.map(|sample| sample + mono.unwrap_or(0.0));
        let gain = if self.gain.is_empty() {
            self.fixed_gain
        } else {
            10_f64.powf(self.gain.at(frame) / 20.0)
        };
        let automated_pan = (!self.pan.is_empty()).then(|| self.pan.at(frame));
        let stereo = automated_pan.map_or(self.fixed_balance, balance);
        let mut result = [input[0] * stereo[0], input[1] * stereo[1]];
        if let Some(mono) = mono {
            let weights = automated_pan.map_or(self.fixed_mono_pan, mono_pan);
            for (sample, weight) in result.iter_mut().zip(weights) {
                *sample += mono * weight;
            }
        }
        for sample in &mut result {
            *sample *= gain;
        }
        if let Some(filter) = &mut self.low_pass {
            result = filter.frame(result);
        }
        if let Some(delay) = &mut self.echo {
            result = delay.frame(result);
        }
        if let Some(detector) = &mut self.detector {
            let gain = detector.gain(key);
            return (
                pre.map(|sample| sample * gain),
                result.map(|sample| sample * gain),
            );
        }
        (pre, result)
    }
}

struct Delay {
    ring: Vec<Stereo>,
    head: usize,
    wet: f64,
}

impl Delay {
    fn frame(&mut self, input: Stereo) -> Stereo {
        let echo = std::mem::replace(&mut self.ring[self.head], input);
        self.head = (self.head + 1) % self.ring.len();
        std::array::from_fn(|channel| input[channel] * (1.0 - self.wet) + echo[channel] * self.wet)
    }
}
