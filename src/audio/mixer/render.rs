use std::f64::consts::PI;

use super::{Address, Channel, Key, MIXER_MAX_RENDER_WORK, Mixer};
use crate::{
    Document,
    audio::{
        Audio, Clip, Wave, add_faded_samples, add_samples, sequence::PatternMixer,
        stems::StemSource,
    },
};

const FILTER_TAPS: usize = 33;
const MAX_EFFECT_STATE_FRAMES: usize = 2_000_000;

type Stereo = [f64; 2];
type ClipSource<'a> = (&'a Clip, &'a Wave, f64);

pub(in crate::audio) struct Render<'a> {
    pub(in crate::audio) start: u32,
    groups: Vec<Group<'a>>,
    master: Processor<'a>,
    scratch: Vec<Stereo>,
    mono_scratch: Vec<Stereo>,
}

struct Group<'a> {
    source: Sources<'a>,
    processor: Processor<'a>,
}

enum Sources<'a> {
    Clips {
        stereo: Vec<ClipSource<'a>>,
        mono: Vec<ClipSource<'a>>,
    },
    Notes(PatternMixer),
}

impl<'a> Render<'a> {
    pub(in crate::audio) fn new(
        document: &'a Document,
        audio: &'a Audio,
        start: u32,
        end: u32,
        solo_source: Option<StemSource<'_>>,
    ) -> Result<Option<Self>, String> {
        let mixer = &audio.mixer;
        let isolated_audio = matches!(solo_source, Some(StemSource::AudioTrack(_)));
        if mixer.is_default() && !isolated_audio {
            return Ok(None);
        }

        let rate = audio.sample_rate;
        let lead = mixer.tail_frames(rate);
        let from = start.saturating_sub(lead as u32);
        let solo = mixer.any_solo();
        let allowed = |channel: &Channel| !channel.mute && (!solo || channel.solo);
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
                if !allowed(channel) {
                    continue;
                }
                let split_mono = channel.pan != 0.0 || !channel.pan_keys.is_empty();
                let mut stereo = Vec::new();
                let mut mono = Vec::new();
                for clip in audio.clips.iter().filter(|clip| {
                    !clip.muted
                        && clip.start < end
                        && clip.end() > from
                        && route.members.contains(&clip.id.as_str())
                        && !matches!(solo_source, Some(StemSource::Clip(id)) if id != clip.id)
                }) {
                    let wave = document
                        .audio_assets
                        .0
                        .get(&clip.asset)
                        .ok_or("missing WAV source")?;
                    let db = clip.gain_db - if clip.channels == 1 { 3.0 } else { 0.0 };
                    source_work += u64::from(clip.end().min(end) - clip.start.max(from));
                    let sources = if split_mono && clip.channels == 1 {
                        &mut mono
                    } else {
                        &mut stereo
                    };
                    sources.push((clip, wave, 10_f64.powf(db / 20.0)));
                }
                if !stereo.is_empty() || !mono.is_empty() {
                    groups.push((Sources::Clips { stereo, mono }, channel));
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
                if !allowed(channel) {
                    continue;
                }
                let notes = sequence.mixer(&document.audio_assets, rate, from, end, |voice, lane| {
                    lane == track && !matches!(solo_source, Some(StemSource::Voice(selected)) if voice != selected)
                })?;
                if !notes.is_empty() {
                    groups.push((Sources::Notes(notes), channel));
                }
            }
        }
        let controls = groups
            .iter()
            .map(|(_, channel)| *channel)
            .chain([&mixer.master]);
        let (work, state) = controls
            .map(|channel| {
                let cost = 1 + if channel.low_pass_hz > 0 {
                    FILTER_TAPS as u64
                } else {
                    0
                };
                (cost, channel.tail_frames(rate))
            })
            .fold((0, 0), |(work, state), (cost, frames)| {
                (work + cost, state + frames)
            });
        if work * u64::from(end - from) + source_work > MIXER_MAX_RENDER_WORK {
            return Err(format!(
                "audio mixer exceeds {MIXER_MAX_RENDER_WORK} work units for this range"
            ));
        }
        if state > MAX_EFFECT_STATE_FRAMES {
            return Err("audio mixer exceeds the combined effect history limit".into());
        }
        Ok(Some(Self {
            start: from,
            groups: groups
                .into_iter()
                .map(|(source, channel)| Group {
                    source,
                    processor: Processor::new(channel, rate, from),
                })
                .collect(),
            master: Processor::new(&mixer.master, rate, from),
            scratch: vec![[0.0; 2]; crate::audio::flac::BLOCK as usize],
            mono_scratch: vec![[0.0; 2]; crate::audio::flac::BLOCK as usize],
        }))
    }

    pub(in crate::audio) fn block(&mut self, at: u32, mix: &mut [Stereo]) {
        mix.fill([0.0; 2]);
        for group in &mut self.groups {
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
            for (offset, (source, dest)) in scratch.iter().zip(mix.iter_mut()).enumerate() {
                let mono = mono.map(|samples| samples[offset][0]);
                let frame = group.processor.frame(at + offset as u32, *source, mono);
                dest[0] += frame[0];
                dest[1] += frame[1];
            }
        }
        for (offset, frame) in mix.iter_mut().enumerate() {
            *frame = self.master.frame(at + offset as u32, *frame, None);
        }
    }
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
                add_faded_samples(dest, samples, clip, gain, at, first);
            }
        }
    }
}

impl Mixer {
    fn tail_frames(&self, rate: u32) -> usize {
        self.master.tail_frames(rate)
            + self
                .audio
                .values()
                .chain(self.beats.values())
                .map(|channel| channel.tail_frames(rate))
                .max()
                .unwrap_or_default()
    }
}

impl Channel {
    fn echo_frames(&self, rate: u32) -> usize {
        self.echo.map_or(0, |echo| {
            ((u64::from(echo.delay_ms) * u64::from(rate) + 500) / 1000) as usize
        })
    }

    fn tail_frames(&self, rate: u32) -> usize {
        self.echo_frames(rate)
            + if self.low_pass_hz == 0 {
                0
            } else {
                FILTER_TAPS - 1
            }
    }
}

struct Automation<'a> {
    base: f64,
    keys: &'a [Key],
    next: usize,
}

impl<'a> Automation<'a> {
    fn new(base: f64, keys: &'a [Key], start: u32) -> Self {
        Self {
            base,
            keys,
            next: keys.partition_point(|key| key.frame <= start),
        }
    }

    fn at(&mut self, frame: u32) -> f64 {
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
            let position =
                f64::from(frame - previous.frame) / f64::from(next.frame - previous.frame);
            (next.value - previous.value).mul_add(position, previous.value)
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
    fn new(channel: &'a Channel, rate: u32, start: u32) -> Self {
        Self {
            gain: Automation::new(channel.gain_db, &channel.gain_keys, start),
            pan: Automation::new(channel.pan, &channel.pan_keys, start),
            fixed_gain: 10_f64.powf(channel.gain_db / 20.0),
            fixed_balance: balance(channel.pan),
            fixed_mono_pan: mono_pan(channel.pan),
            low_pass: (channel.low_pass_hz > 0).then(|| Filter::new(channel.low_pass_hz, rate)),
            echo: channel.echo.map(|echo| Delay {
                ring: vec![[0.0; 2]; channel.echo_frames(rate)],
                head: 0,
                wet: echo.mix,
            }),
        }
    }

    fn frame(&mut self, frame: u32, input: Stereo, mono: Option<f64>) -> Stereo {
        let gain = if self.gain.keys.is_empty() {
            self.fixed_gain
        } else {
            10_f64.powf(self.gain.at(frame) / 20.0)
        };
        let automated_pan = (!self.pan.keys.is_empty()).then(|| self.pan.at(frame));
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
        result
    }
}

struct Filter {
    kernel: [f64; FILTER_TAPS],
    ring: [Stereo; FILTER_TAPS],
    head: usize,
}

impl Filter {
    fn new(cutoff: u32, rate: u32) -> Self {
        // Symmetric, causal FIR with finite history. A range render can
        // reconstruct exactly the same preceding samples as a full render.
        let cutoff = 2.0 * f64::from(cutoff) / f64::from(rate);
        let half = FILTER_TAPS / 2;
        let mut kernel = std::array::from_fn(|index| {
            let at = index as f64 - half as f64;
            let phase = PI * at * cutoff;
            let sinc = if phase == 0.0 {
                1.0
            } else {
                phase.sin() / phase
            };
            let window = PI * at / half as f64;
            sinc * (0.42 + 0.5 * window.cos() + 0.08 * (2.0 * window).cos())
        });
        let sum = kernel.iter().sum::<f64>();
        for value in &mut kernel {
            *value /= sum;
        }
        Self {
            kernel,
            ring: [[0.0; 2]; FILTER_TAPS],
            head: 0,
        }
    }

    fn frame(&mut self, input: Stereo) -> Stereo {
        self.ring[self.head] = input;
        let mut out = [0.0; 2];
        let samples = self.ring[..=self.head]
            .iter()
            .rev()
            .chain(self.ring[self.head + 1..].iter().rev());
        for (weight, sample) in self.kernel.iter().zip(samples) {
            out[0] += sample[0] * weight;
            out[1] += sample[1] * weight;
        }
        self.head = (self.head + 1) % FILTER_TAPS;
        out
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
