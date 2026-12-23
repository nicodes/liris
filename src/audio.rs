mod aiff;
mod bwf;
pub use aiff::AIFF_IMPORT_MAX_BYTES;
use std::{borrow::Cow, collections::HashSet};

use serde::{Deserialize, Serialize};

use super::{Document, valid_layer_id};

/// Decode a local sample for audition without creating a project.
pub fn audition_sample(bytes: &[u8]) -> Result<(serde_json::Value, Vec<u8>), String> {
    let placement = WavPlacement::new(bytes, "audition", 0)?;
    let format = placement.wave.format;
    Ok((
        serde_json::json!({
            "channels":format.channels,"sample_rate":format.sample_rate,"frames":format.frames,
            "seconds":f64::from(format.frames)/f64::from(format.sample_rate),"depth":format.depth,
        }),
        placement.wave.bytes.into_vec(),
    ))
}

use bwf::Bwf;
pub mod analysis;
pub(crate) mod clip_gain;
pub mod consolidate;
pub(crate) mod episode_bed;
pub(crate) mod fade;
mod fft;
pub(crate) mod mastering;
use mastering::Master;
mod fir;
mod flac;
pub mod punch;
pub use flac::FLAC_IMPORT_MAX_BYTES;
mod lanes;
pub(crate) mod mixer;
pub(crate) use lanes::AudioLane;
pub use mixer::{
    MAX_MIX_BUSES, MAX_MIX_SENDS, MIXER_MAX_ECHO_MS, MIXER_MAX_KEYS, MIXER_MAX_LOW_PASS_HZ,
    MIXER_MAX_RENDER_WORK, MIXER_MIN_LOW_PASS_HZ, mixer_effect_catalog,
};
mod linked;
pub(crate) mod meter;
mod pitch;
pub(crate) use linked::ImportedAudio;
pub(crate) use linked::{LinkedAudioEdit, ThroughAudio};
pub mod plugin_bounce;
mod pool;
mod sequence;
mod stems;
pub mod stereo_review;
pub mod strip_silence;
pub mod transients;
use sequence::Sequence;
pub(crate) use sequence::SequenceEdit;
pub use sequence::{
    BEAT_SAMPLE_MAX_BYTES, BeatSample, BeatSampleOptions, INSTRUMENT_MAX_LAYERS, SEQUENCE_MAX_BARS,
    SEQUENCE_MAX_EVENT_FRAMES, SEQUENCE_MAX_EXPANDED_EVENTS, SEQUENCE_MAX_INSTRUMENTS,
    SEQUENCE_MAX_NAME_BYTES, SEQUENCE_MAX_NOTES, SEQUENCE_MAX_PATTERNS, SEQUENCE_MAX_PLACEMENTS,
    SEQUENCE_TICKS_PER_BAR, SEQUENCE_TICKS_PER_QUARTER, SamplePlayback, TEMPO_MAX_POINTS,
    VOICE_MAX_NAME_BYTES,
};
pub use sequence::{
    MIDI_CAPTURE_MAX_BYTES, MIDI_CAPTURE_MAX_EVENTS, MIDI_IMPORT_MAX_BYTES, MIDI_MAX_BYTES,
    MidiCapture, MidiDrums, MidiImport, MidiImportGroup, MidiImportSummary, MidiOptions,
    MidiRecording, MidiSplit, MidiSplitMode, MidiTiming,
};
use stems::StemSource;
pub use stems::{STEMS_MAX_BYTES, STEMS_MAX_WAV_BYTES, StemsGroup, StemsOptions};
mod range_audition;
mod recording;
pub use range_audition::{MIX_AUDITION_MAX_SECONDS, MixAuditionRange};
pub(crate) mod heal;
pub(crate) mod repeat;
pub mod roundtrip;
pub mod take_timing;
mod wav;
pub mod waveform_sync;
pub use recording::{
    MonitorFilterPlan, MonitorMeter, MonitorOptions, PCM_CAPTURE_FORMATS, PCM_CAPTURE_MAX_BYTES,
    PCM_CAPTURE_MAX_RATE, PCM_CAPTURE_MIN_RATE, PcmCapture, RECORDING_MAX_SECONDS,
};

use fade::Fade;
pub(crate) use fade::{FadeShape, FadeSide};
pub(crate) use pool::{WavePool, WaveRecord, WaveRecords};
use pool::{digest, valid_digest};
pub use wav::WavDepth;
pub(crate) use wav::speech_wav_frames;
use wav::{Format, Wave, header};

/// Maximum input or normalized size of an imported WAV.
pub const WAV_IMPORT_MAX_BYTES: usize = 1024 * 1024 * 1024;

pub(crate) fn recording_pcm16_wav(
    sample_rate: u32,
    channels: u16,
    frames: u32,
    pcm: &[u8],
) -> Result<Vec<u8>, String> {
    let expected = u64::from(frames) * u64::from(channels) * 2;
    if pcm.len() as u64 != expected || expected + 44 > WAV_IMPORT_MAX_BYTES as u64 {
        return Err("invalid decoded recording size".into());
    }
    let mut wav = header(Format {
        sample_rate,
        frames,
        channels,
        depth: WavDepth::Pcm16,
    });
    wav.extend_from_slice(pcm);
    Ok(wav)
}
/// Last exclusive sample index of a session: 30 minutes at 48 kHz.
pub const AUDIO_MAX_END: u32 = 30 * 60 * 48_000;
/// Largest exported sound file. It holds a complete session at each depth.
pub const AUDIO_EXPORT_MAX_BYTES: u64 = 1024 * 1024 * 1024;
/// Maximum number of clips in one document.
pub const AUDIO_MAX_CLIPS: usize = 128;
/// Minimum supported clip gain in decibels.
pub const AUDIO_MIN_GAIN_DB: f64 = -144.0;
/// Maximum supported clip gain in decibels.
pub const AUDIO_MAX_GAIN_DB: f64 = 36.0;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Audio {
    pub(super) sample_rate: u32,
    clips: Vec<Clip>,
    #[serde(default, skip_serializing_if = "mixer::Mixer::is_default")]
    mixer: mixer::Mixer,
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    sequence: Option<Sequence>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Clip {
    id: String,
    #[serde(
        default,
        deserialize_with = "crate::presentation::deserialize_name",
        skip_serializing_if = "Option::is_none"
    )]
    name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    editorial_label: Option<crate::timeline::clip_labels::ClipLabel>,
    asset: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    retime_source: Option<String>,
    channels: u16,
    #[serde(default, skip_serializing_if = "WavDepth::is_pcm16")]
    bit_depth: WavDepth,
    source_frames: u32,
    start: u32,
    offset: u32,
    length: u32,
    gain_db: f64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    gain_bypassed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    gain_original_source: Option<String>,
    muted: bool,
    locked: bool,
    #[serde(skip)]
    track_locked: bool,
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    bwf: Option<Bwf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    external_bounce: Option<plugin_bounce::ExternalBounceOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recorded_take: Option<take_timing::RecordedTake>,
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    linked_layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    window_link: Option<linked::window::WindowLink>,
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    fade_in: Option<Fade>,
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    fade_out: Option<Fade>,
}

impl Audio {
    pub(crate) fn clip_label_target(
        &self,
        id: &str,
    ) -> Result<(usize, Option<crate::timeline::clip_labels::ClipLabel>), String> {
        let index = self.clip_index(id)?;
        let clip = &self.clips[index];
        clip.require_unlocked()?;
        Ok((index, clip.editorial_label))
    }

    pub(crate) fn set_clip_editorial_label(
        &mut self,
        index: usize,
        label: Option<crate::timeline::clip_labels::ClipLabel>,
    ) {
        self.clips[index].editorial_label = label;
    }
}

impl Clip {
    fn validate(&self) -> Result<(), String> {
        if let Some(take) = &self.recorded_take {
            take.validate()?;
        }
        if let Some(origin) = &self.external_bounce {
            origin.validate()?;
        }
        validate_id(&self.id)?;
        if let Some(name) = &self.name {
            crate::presentation::validate_name(name)?;
        }
        if !valid_digest(&self.asset) || !matches!(self.channels, 1 | 2) {
            return Err(format!("invalid WAV asset metadata on clip {:?}", self.id));
        }
        if self
            .retime_source
            .as_deref()
            .is_some_and(|asset| !valid_digest(asset))
        {
            return Err("invalid original soundtrack digest".into());
        }
        if let Some(anchor) = self.window_link {
            anchor.validate_clip(self)?;
        }
        if self.length == 0
            || self
                .start
                .checked_add(self.length)
                .is_none_or(|end| end > AUDIO_MAX_END)
            || self
                .offset
                .checked_add(self.length)
                .is_none_or(|end| end > self.source_frames)
        {
            return Err(format!("clip {:?} exceeds valid sample bounds", self.id));
        }
        if self
            .gain_original_source
            .as_deref()
            .is_some_and(|asset| !valid_digest(asset))
        {
            return Err("Invalid original clip gain WAV digest".into());
        }
        if !(AUDIO_MIN_GAIN_DB..=AUDIO_MAX_GAIN_DB).contains(&self.gain_db) {
            return Err(format!(
                "clip gain must be finite and between {AUDIO_MIN_GAIN_DB} and {AUDIO_MAX_GAIN_DB} dB"
            ));
        }
        if let Some(metadata) = &self.bwf {
            metadata
                .validate()
                .map_err(|error| format!("clip {:?}: {error}", self.id))?;
        }
        if self.linked_layer.is_some() {
            self.require_whole_fades("Link to picture")?;
        }
        for fade in [self.fade_in, self.fade_out].into_iter().flatten() {
            let invalid_phase = fade.phase.is_some_and(|phase| {
                phase >= fade.length
                    || fade.length > self.source_frames
                    || phase
                        .checked_add(self.length)
                        .is_none_or(|span| span > self.source_frames)
                    || (phase == 0 && fade.length <= self.length)
            });
            if fade.length == 0
                || (fade.phase.is_none() && fade.length > self.length)
                || invalid_phase
            {
                return Err(format!("invalid fade length on audio clip {:?}", self.id));
            }
        }
        Ok(())
    }

    fn has_fade_fragments(&self) -> bool {
        [self.fade_in, self.fade_out]
            .into_iter()
            .flatten()
            .any(|fade| fade.phase.is_some())
    }

    fn require_whole_fades(&self, action: &str) -> Result<(), String> {
        if self.has_fade_fragments() {
            return Err(format!(
                "{action} cannot change the bounds of clip {:?} with a retained fade fragment. Replace or clear its retained fades first.",
                self.id
            ));
        }
        Ok(())
    }

    fn clamp_fades(&mut self) {
        debug_assert!(!self.has_fade_fragments());
        for fade in [&mut self.fade_in, &mut self.fade_out]
            .into_iter()
            .flatten()
        {
            fade.length = fade.length.min(self.length);
        }
    }

    fn envelope(&self, frame: u32) -> f64 {
        let local = frame - self.start;
        self.fade_in.map_or(1.0, |fade| fade.gain(local))
            * self
                .fade_out
                .map_or(1.0, |fade| fade.gain(self.length - local))
    }

    fn end(&self) -> u32 {
        self.start + self.length
    }

    fn require_unlinked(&self) -> Result<(), String> {
        if let Some(layer) = &self.linked_layer {
            return Err(format!(
                "audio clip {:?} is linked to layer {layer:?}; unlink it first",
                self.id
            ));
        }
        Ok(())
    }

    fn require_unlocked(&self) -> Result<(), String> {
        if self.track_locked {
            Err(format!("audio clip {:?} is on a locked track", self.id))
        } else if self.locked {
            Err(format!("audio clip {:?} is locked", self.id))
        } else {
            Ok(())
        }
    }
}

fn validate_id(id: &str) -> Result<(), String> {
    if valid_layer_id(id) {
        Ok(())
    } else {
        Err(format!("invalid audio clip ID {id:?}"))
    }
}

impl Audio {
    pub(crate) fn set_track_locks(&mut self, locked: &HashSet<&str>) {
        for clip in &mut self.clips {
            clip.track_locked = locked.contains(clip.id.as_str());
        }
    }

    pub(crate) fn inspect_track_locks(&self, state: &mut serde_json::Value) {
        for (index, clip) in self
            .clips
            .iter()
            .enumerate()
            .filter(|(_, clip)| clip.track_locked)
        {
            state["clips"][index]["track_locked"] = serde_json::Value::Bool(clip.track_locked);
        }
    }

    pub(crate) fn inspect_beat_clock(&self) -> Option<serde_json::Value> {
        self.sequence.as_ref()?.inspect_clock(self.sample_rate)
    }

    fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate,
            clips: Vec::new(),
            mixer: mixer::Mixer::default(),
            sequence: None,
        }
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        if !matches!(self.sample_rate, 44_100 | 48_000) {
            return Err("audio sample rate must be 44.1 or 48 kHz".into());
        }
        if self.clips.len() > AUDIO_MAX_CLIPS {
            return Err(format!("document exceeds the {AUDIO_MAX_CLIPS} clip limit"));
        }
        let mut ids = HashSet::new();
        for clip in &self.clips {
            clip.validate()?;
            if !ids.insert(&clip.id) {
                return Err(format!("duplicate audio clip ID {:?}", clip.id));
            }
        }
        if let Some(sequence) = &self.sequence {
            sequence.end(self.sample_rate)?;
        }
        self.mixer.validate()?;
        Ok(())
    }

    fn bounce_range(&self, start: Option<u32>, end: Option<u32>) -> Result<(u32, u32), String> {
        let start = start.unwrap_or(0);
        let end = if let Some(end) = end {
            end
        } else {
            let sequence = self
                .sequence
                .as_ref()
                .map(|sequence| sequence.end(self.sample_rate))
                .transpose()?
                .unwrap_or(0);
            self.clips
                .iter()
                .map(Clip::end)
                .max()
                .unwrap_or(0)
                .max(sequence)
        };
        if start >= end || end > AUDIO_MAX_END {
            return Err(format!(
                "bounce requires start before end, within {AUDIO_MAX_END} sample frames"
            ));
        }
        Ok((start, end))
    }

    fn clip_index(&self, id: &str) -> Result<usize, String> {
        validate_id(id)?;
        self.clips
            .iter()
            .position(|clip| clip.id == id)
            .ok_or_else(|| format!("unknown audio clip {id:?}"))
    }

    pub(crate) fn track_intervals(&self) -> impl Iterator<Item = (&str, u32, u32)> {
        self.clips
            .iter()
            .map(|clip| (clip.id.as_str(), clip.start, clip.end()))
    }
}

#[derive(Clone, Copy)]
enum AudioContainer {
    Wav,
    Aiff,
    Flac,
}

impl AudioContainer {
    fn detect(bytes: &[u8]) -> Result<Self, String> {
        match (bytes.get(..4), bytes.get(8..12)) {
            (Some(b"RIFF"), Some(b"WAVE")) => Ok(Self::Wav),
            (Some(b"FORM"), Some(b"AIFF" | b"AIFC")) => Ok(Self::Aiff),
            (Some(b"fLaC"), _) => Ok(Self::Flac),
            _ => Err("expected a WAV, AIFF, AIFC or FLAC file".into()),
        }
    }
}

/// Reads a sound file for measurement. The size limits of project assets do not apply to WAV.
fn decode_sound(bytes: &[u8]) -> Result<(Format, Cow<'_, [u8]>), String> {
    let wave = match AudioContainer::detect(bytes)? {
        AudioContainer::Wav => {
            let (format, samples) = wav::parse_sound(bytes)?;
            return Ok((format, Cow::Borrowed(samples)));
        }
        AudioContainer::Aiff => aiff::normalize(bytes)?,
        AudioContainer::Flac => flac::normalize(bytes)?,
    };
    let samples = wave.samples(0, wave.format.frames).to_vec();
    Ok((wave.format, Cow::Owned(samples)))
}
/// File type of a mastered bounce.
#[derive(Clone, Copy, Debug)]
pub enum MasteredFile<'a> {
    Wav,
    Aiff,
    Flac,
    /// Broadcast Wave with the metadata of a clip.
    Bwf(Option<&'a str>),
}

enum BounceContainer<'a> {
    Wav,
    Aiff,
    Flac,
    Bwf(Option<&'a str>),
}

/// Prepared audio placement normalized to a WAV clip.
pub(crate) fn decode(data: &str) -> Result<Vec<u8>, String> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| "audio_data needs base64 of a WAV, AIFF or FLAC file. In liris audio apply, give path instead".into())
}

pub struct WavPlacement {
    clip: Clip,
    wave: Wave,
    track: Option<String>,
}

/// What a new clip can have from the start. Times are sample frames.
#[derive(Clone, Debug, Default)]
pub struct ClipSettings {
    /// The track that gets the clip. A track that does not exist is created.
    pub track: Option<String>,
    pub gain_db: Option<f64>,
    pub muted: Option<bool>,
    /// The part of the file that the clip plays.
    pub from: Option<u32>,
    pub to: Option<u32>,
    pub fade_in: Option<u32>,
    pub fade_out: Option<u32>,
}

impl WavPlacement {
    pub(super) fn new(bytes: &[u8], id: &str, start: u32) -> Result<Self, String> {
        Self::prepare(bytes, id, start, AudioContainer::Wav)
    }

    pub(super) fn aiff(bytes: &[u8], id: &str, start: u32) -> Result<Self, String> {
        Self::prepare(bytes, id, start, AudioContainer::Aiff)
    }

    pub(super) fn flac(bytes: &[u8], id: &str, start: u32) -> Result<Self, String> {
        Self::prepare(bytes, id, start, AudioContainer::Flac)
    }

    pub(super) fn detect(bytes: &[u8], id: &str, start: u32) -> Result<Self, String> {
        Self::prepare(bytes, id, start, AudioContainer::detect(bytes)?)
    }

    fn prepare(
        bytes: &[u8],
        id: &str,
        start: u32,
        container: AudioContainer,
    ) -> Result<Self, String> {
        validate_id(id)?;
        if start >= AUDIO_MAX_END {
            return Err(format!("clip start must be below {AUDIO_MAX_END}"));
        }
        let (wave, bwf) = match container {
            AudioContainer::Wav => Wave::normalize_with_bwf(bytes)?,
            AudioContainer::Aiff => (aiff::normalize(bytes)?, None),
            AudioContainer::Flac => (flac::normalize(bytes)?, None),
        };
        Self::from_wave(wave, bwf, id, start)
    }

    fn from_wave(wave: Wave, bwf: Option<Bwf>, id: &str, start: u32) -> Result<Self, String> {
        let clip = Clip {
            id: id.into(),
            name: None,
            asset: digest(&wave.bytes),
            retime_source: None,
            channels: wave.format.channels,
            bit_depth: wave.format.depth,
            source_frames: wave.format.frames,
            start,
            offset: 0,
            length: wave.format.frames,
            gain_db: 0.0,
            gain_bypassed: false,
            gain_original_source: None,
            muted: false,
            locked: false,
            track_locked: false,
            editorial_label: None,
            linked_layer: None,
            window_link: None,
            bwf,
            external_bounce: None,
            recorded_take: None,
            fade_in: None,
            fade_out: None,
        };
        clip.validate()?;
        Ok(Self {
            clip,
            wave,
            track: None,
        })
    }

    pub(crate) fn with_settings(mut self, settings: ClipSettings) -> Result<Self, String> {
        let clip = &mut self.clip;
        let frames = clip.source_frames;
        let (from, to) = (settings.from.unwrap_or(0), settings.to.unwrap_or(frames));
        if to > frames {
            return Err(format!(
                "to: {to} is past the end of the file, which has {frames} sample frames"
            ));
        }
        if from >= to {
            return Err(format!(
                "from: {from} is not before the end of the part, {to} (sample frames of the file)"
            ));
        }
        (clip.offset, clip.length) = (from, to - from);
        if let Some(gain) = settings.gain_db {
            clip.gain_db = gain;
        }
        clip.muted = settings.muted.unwrap_or(false);
        let fade = |name: &str, length: Option<u32>| match length {
            Some(length) if length > to - from => Err(format!(
                "{name}: {length} sample frames is longer than the clip, which has {}",
                to - from
            )),
            length => Ok(length.filter(|length| *length > 0).map(|length| Fade {
                length,
                shape: FadeShape::default(),
                phase: None,
            })),
        };
        clip.fade_in = fade("fade_in", settings.fade_in)?;
        clip.fade_out = fade("fade_out", settings.fade_out)?;
        clip.validate()?;
        self.track = settings.track;
        Ok(self)
    }
}

impl WavPlacement {
    /// Moves the clip to a time in seconds, on the clock of its own sound.
    pub(crate) fn starting_at(mut self, seconds: f64) -> Result<Self, String> {
        let start = (seconds * f64::from(self.wave.format.sample_rate)).round();
        if !(0.0..f64::from(AUDIO_MAX_END)).contains(&start) {
            return Err(format!("start {seconds} is outside the audio timeline"));
        }
        self.clip.start = start as u32;
        self.clip.validate()?;
        Ok(self)
    }

    /// Whether the document has this clip with the same sound at the same time.
    pub(crate) fn is_in(&self, document: &Document) -> bool {
        document.audio.as_ref().is_some_and(|audio| {
            audio.clips.iter().any(|clip| {
                clip.id == self.clip.id
                    && clip.asset == self.clip.asset
                    && clip.start == self.clip.start
            })
        })
    }
}

impl Document {
    pub(crate) fn audio_clip_ids(&self) -> Vec<String> {
        let clips = self.audio.iter().flat_map(|audio| &audio.clips);
        clips.map(|clip| clip.id.clone()).collect()
    }

    pub(crate) fn audio_clip_gain(&self, id: &str) -> Option<f64> {
        let mut clips = self.audio.iter().flat_map(|audio| &audio.clips);
        clips.find(|clip| clip.id == id).map(|clip| clip.gain_db)
    }

    /// Creates an audio-only project with one clip at sample zero.
    pub fn from_wav(bytes: &[u8], id: &str) -> Result<Self, String> {
        Self::from_audio_placement(WavPlacement::new(bytes, id, 0)?)
    }

    /// Creates an audio project from a detected WAV, AIFF, AIFC or FLAC source.
    pub fn from_audio(bytes: &[u8], id: &str) -> Result<Self, String> {
        Self::from_audio_placement(WavPlacement::detect(bytes, id, 0)?)
    }

    /// Creates an audio project from an AIFF or AIFC source.
    pub fn from_aiff(bytes: &[u8], id: &str) -> Result<Self, String> {
        Self::from_audio_placement(WavPlacement::aiff(bytes, id, 0)?)
    }

    /// Creates an audio project from a native FLAC source.
    pub fn from_flac(bytes: &[u8], id: &str) -> Result<Self, String> {
        Self::from_audio_placement(WavPlacement::flac(bytes, id, 0)?)
    }

    fn from_audio_placement(placement: WavPlacement) -> Result<Self, String> {
        let mut document = Self::new(1920, 1080)?;
        document.apply_wav(placement)?;
        Ok(document)
    }

    pub(super) fn import_mov_soundtrack<'a>(
        &mut self,
        sample_rate: u32,
        frames: u32,
        chunks: impl Iterator<Item = &'a [u8]>,
    ) -> Result<(), String> {
        let pcm_bytes = frames as usize * 4;
        if pcm_bytes + 44 > WAV_IMPORT_MAX_BYTES {
            return Err("MOV soundtrack exceeds the 16 MiB WAV asset limit".into());
        }
        let mut wav = header(Format {
            sample_rate,
            frames,
            channels: 2,
            depth: WavDepth::Pcm16,
        });
        let expected = wav.len() + pcm_bytes;
        wav.try_reserve_exact(pcm_bytes)
            .map_err(|error| format!("cannot allocate MOV soundtrack: {error}"))?;
        for chunk in chunks {
            if chunk.len() > expected - wav.len() {
                return Err("MOV soundtrack chunks exceed the declared sample count".into());
            }
            wav.extend_from_slice(chunk);
        }
        if wav.len() != expected {
            return Err("MOV soundtrack chunks do not match the declared sample count".into());
        }
        self.apply_wav(WavPlacement::new(&wav, "soundtrack", 0)?)
    }

    /// Returns normalized WAV bytes for an asset referenced by a current clip.
    pub fn asset_wav(&self, asset: &str) -> Option<&[u8]> {
        self.audio_assets.0.get(asset).map(|wave| &*wave.bytes)
    }

    pub(crate) fn has_aaf_mixer_edits(&self) -> bool {
        self.audio
            .as_ref()
            .is_some_and(|audio| !audio.mixer.is_default())
    }

    pub(crate) fn aaf_pcm_asset(&self, asset: &str) -> Result<(u32, u16, u16, u32, &[u8]), String> {
        let wave = self
            .audio_assets
            .0
            .get(asset)
            .ok_or("missing AAF sound asset")?;
        let Format {
            sample_rate,
            channels,
            frames,
            depth,
        } = wave.format;
        let bits = match depth {
            WavDepth::Pcm16 => 16,
            WavDepth::Pcm24 => 24,
            _ => return Err("AAF requires 16-bit or 24-bit integer PCM sound".into()),
        };
        if !matches!(sample_rate, 44_100 | 48_000) || !matches!(channels, 1 | 2) {
            return Err("AAF sound requires mono or stereo at 44.1 or 48 kHz".into());
        }
        Ok((sample_rate, channels, bits, frames, wave.samples(0, frames)))
    }

    pub(crate) fn from_aaf_pcm(
        bytes: &[u8],
        sample_rate: u32,
        channels: u16,
        bits: u16,
        frames: u32,
    ) -> Result<Self, String> {
        let depth = match bits {
            16 => WavDepth::Pcm16,
            24 => WavDepth::Pcm24,
            _ => return Err("AAF PCM requires 16 or 24 bits per sample".into()),
        };
        let format = Format {
            sample_rate,
            channels,
            frames,
            depth,
        };
        if u64::from(frames) * format.stride() as u64 != bytes.len() as u64 {
            return Err("embedded AAF PCM length disagrees with its descriptor".into());
        }
        let wave = Wave::from_samples(format, bytes, true)?;
        Self::from_audio_placement(WavPlacement::from_wave(wave, None, "source", 0)?)
    }

    pub(crate) fn aaf_audio_format(&self) -> Result<(u32, u16, WavDepth, u32), String> {
        let audio = self.audio.as_ref().ok_or("AAF media has no audio source")?;
        let clip = audio.clips.first().ok_or("AAF media has no audio clip")?;
        Ok((
            audio.sample_rate,
            clip.channels,
            clip.bit_depth,
            clip.source_frames,
        ))
    }

    pub(crate) fn require_multicam_audio(
        &self,
        id: &str,
        start: u32,
        end: u32,
    ) -> Result<(), String> {
        let clip = self
            .audio
            .as_ref()
            .and_then(|audio| audio.clips.iter().find(|clip| clip.id == id))
            .ok_or_else(|| format!("unknown multicam audio clip {id:?}"))?;
        if clip.linked_layer.is_some() || clip.start > start || clip.start + clip.length < end {
            return Err(format!(
                "multicam audio {id:?} must be unlinked and cover the entire program"
            ));
        }
        Ok(())
    }

    pub(crate) fn current_audio_rate(&self) -> Option<u32> {
        self.audio.as_ref().map(|audio| audio.sample_rate)
    }

    pub(crate) fn start_empty_otio_audio(&mut self, sample_rate: u32) {
        self.audio = Some(Audio::new(sample_rate));
    }

    /// Adds a clip, and gives it the named track or a new one. So the track does not depend
    /// on whether an earlier edit saved the layout.
    pub(crate) fn place_audio_clip(&mut self, mut placement: WavPlacement) -> Result<(), String> {
        let track = placement.track.take();
        let id = placement.clip.id.clone();
        if track.is_some() {
            self.keep_audio_tracks()?;
        }
        self.apply_wav(placement)?;
        self.add_to_audio_track(&id, track.as_deref())
    }

    /// Where a clip is: its track, start and length in sample frames.
    pub fn audio_clip_place(&self, id: &str) -> Result<serde_json::Value, String> {
        let audio = self.audio.as_ref().ok_or("document has no audio session")?;
        let clip = &audio.clips[audio.clip_index(id)?];
        let routes = self.audio_mix_routes()?;
        let track = routes.iter().find(|route| route.members.contains(&id));
        Ok(
            serde_json::json!({"clip":id,"track":track.map(|track| &track.id),
            "start":clip.start,"length":clip.length}),
        )
    }

    pub(super) fn apply_wav(&mut self, placement: WavPlacement) -> Result<(), String> {
        let WavPlacement { clip, wave, .. } = placement;
        let audio = self
            .audio
            .get_or_insert_with(|| Audio::new(wave.format.sample_rate));
        if audio.sample_rate != wave.format.sample_rate {
            return Err(format!(
                "WAV sample rate {} does not match project rate {}",
                wave.format.sample_rate, audio.sample_rate
            ));
        }
        if audio.clips.len() >= AUDIO_MAX_CLIPS {
            return Err(format!("document exceeds the {AUDIO_MAX_CLIPS} clip limit"));
        }
        if audio.clips.iter().any(|previous| previous.id == clip.id) {
            return Err(format!("duplicate audio clip ID {:?}", clip.id));
        }
        self.audio_assets
            .0
            .entry(clip.asset.clone())
            .or_insert(wave);
        audio.clips.push(clip);
        Ok(())
    }

    fn audio_mut(&mut self) -> Result<&mut Audio, String> {
        self.audio
            .as_mut()
            .ok_or_else(|| "document has no audio session".into())
    }

    pub(crate) fn require_track_audio_unlocked(&self, id: &str) -> Result<(), String> {
        let audio = self.audio.as_ref().ok_or("document has no audio session")?;
        audio.clips[audio.clip_index(id)?].require_unlocked()
    }

    fn clip_mut(&mut self, id: &str) -> Result<&mut Clip, String> {
        let audio = self.audio_mut()?;
        let index = audio.clip_index(id)?;
        Ok(&mut audio.clips[index])
    }

    pub(super) fn move_clip(&mut self, id: &str, start: u32) -> Result<(), String> {
        let clip = self.clip_mut(id)?;
        clip.require_unlocked()?;
        clip.require_unlinked()?;
        clip.start = start;
        clip.validate()
    }

    pub(super) fn trim_clip(&mut self, id: &str, start: u32, end: u32) -> Result<(), String> {
        let clip = self.clip_mut(id)?;
        clip.require_unlocked()?;
        clip.require_unlinked()?;
        clip.require_whole_fades("Trim")?;
        let length = end
            .checked_sub(start)
            .filter(|length| *length != 0)
            .ok_or("trim requires start before end")?;
        let offset =
            u32::try_from(i64::from(clip.offset) + i64::from(start) - i64::from(clip.start))
                .map_err(|_| "trim starts before the original WAV source")?;
        clip.start = start;
        clip.offset = offset;
        clip.length = length;
        clip.clamp_fades();
        clip.validate()
    }

    pub(super) fn fade_clip(
        &mut self,
        id: &str,
        side: FadeSide,
        length: u32,
        shape: FadeShape,
    ) -> Result<(), String> {
        let clip = self.clip_mut(id)?;
        clip.require_unlocked()?;
        let fade = (length > 0).then_some(Fade {
            length: length.min(clip.length),
            shape,
            phase: None,
        });
        match side {
            FadeSide::In => clip.fade_in = fade,
            FadeSide::Out => clip.fade_out = fade,
        }
        Ok(())
    }

    pub(super) fn split_clip(&mut self, id: &str, new_id: String, at: u32) -> Result<(), String> {
        let audio = self.audio_mut()?;
        let index = audio.clip_index(id)?;
        let left = &audio.clips[index];
        left.require_unlocked()?;
        left.require_unlinked()?;
        left.require_whole_fades("Split")?;
        validate_id(&new_id)?;
        if audio.clips.iter().any(|clip| clip.id == new_id) {
            return Err(format!("duplicate audio clip ID {new_id:?}"));
        }
        if audio.clips.len() >= AUDIO_MAX_CLIPS {
            return Err(format!("document exceeds the {AUDIO_MAX_CLIPS} clip limit"));
        }
        if at <= left.start || at >= left.end() {
            return Err("split frame must be strictly inside the audio clip".into());
        }
        let mut right = left.clone();
        let left = &mut audio.clips[index];
        let left_length = at - left.start;
        right.id = new_id.clone();
        right.start = at;
        right.offset += left_length;
        right.length -= left_length;
        right.fade_in = None;
        right.clamp_fades();
        left.length = left_length;
        left.fade_out = None;
        left.clamp_fades();
        audio.clips.insert(index + 1, right);
        self.inherit_saved_track(crate::timeline::saved_tracks::TrackKind::Audio, id, &new_id);
        Ok(())
    }

    pub(super) fn set_audio_clip(
        &mut self,
        id: &str,
        gain_db: Option<f64>,
        muted: Option<bool>,
        locked: Option<bool>,
    ) -> Result<(), String> {
        let clip = self.clip_mut(id)?;
        if gain_db.is_some() || muted.is_some() || (locked == Some(true) && clip.locked) {
            clip.require_unlocked()?;
        }
        if gain_db.is_none() && muted.is_none() && locked.is_none() {
            return Err("set_clip requires gain_db, muted, or locked".into());
        }
        if let Some(gain_db) = gain_db {
            clip.gain_db = gain_db;
        }
        if let Some(muted) = muted {
            clip.muted = muted;
        }
        if let Some(locked) = locked {
            clip.locked = locked;
        }
        clip.validate()
    }

    pub(super) fn remove_clip(&mut self, id: &str) -> Result<(), String> {
        let audio = self.audio_mut()?;
        let index = audio.clip_index(id)?;
        audio.clips[index].require_unlocked()?;
        audio.clips[index].require_unlinked()?;
        audio.clips.remove(index);
        Ok(())
    }

    pub(crate) fn full_audio_source_pcm(
        &self,
        asset: &str,
        check: impl FnMut() -> Result<(), String>,
    ) -> Result<Vec<u8>, String> {
        let wave = self
            .audio_assets
            .0
            .get(asset)
            .ok_or("missing paired audio source")?;
        let format = wave.format;
        let mut source = Self::new(1, 1)?;
        source.apply_wav(WavPlacement {
            clip: Clip {
                id: "source".to_owned(),
                name: None,
                asset: asset.to_owned(),
                retime_source: None,
                channels: format.channels,
                bit_depth: format.depth,
                source_frames: format.frames,
                start: 0,
                offset: 0,
                length: format.frames,
                gain_db: 0.0,
                gain_bypassed: false,
                gain_original_source: None,
                muted: false,
                locked: false,
                track_locked: false,
                editorial_label: None,
                linked_layer: None,
                window_link: None,
                bwf: None,
                external_bounce: None,
                recorded_take: None,
                fade_in: None,
                fade_out: None,
            },
            track: None,
            wave: wave.clone(),
        })?;
        source.bounce_wav_checked(Some(0), Some(format.frames), WavDepth::Pcm16, check)
    }

    pub(crate) fn audio_frame_levels(
        &self,
        frames: std::ops::Range<u32>,
        fps_numerator: u32,
        fps_denominator: u32,
    ) -> Result<Vec<[f64; 2]>, String> {
        let rate = self
            .current_audio_rate()
            .ok_or("Place audio in the project before generating audio keys")?;
        let samples_per_second = u128::from(rate) * u128::from(fps_denominator);
        let divisor = u128::from(fps_numerator);
        // Fixed sample windows start at each frame's floor sample. At a
        // fractional rate adjacent windows can share or skip one sample.
        let window = ((samples_per_second + divisor / 2) / divisor) as u64;
        let boundary = |frame: u32| (u128::from(frame) * samples_per_second / divisor) as u64;
        let start = boundary(frames.start);
        let end = (boundary(frames.end - 1) + window).min(u64::from(AUDIO_MAX_END));
        let depth = WavDepth::Float32;
        let wave = if start < end {
            Some(self.bounce_wav_with_depth(Some(start as u32), Some(end as u32), depth)?)
        } else {
            None
        };
        let samples = wave
            .as_deref()
            .map_or(&[][..], |wav| &wav[depth.header_bytes()..]);
        let levels = frames
            .map(|frame| {
                let first = boundary(frame);
                let next = first + window;
                let mut sum = [0.0, 0.0];
                if first < end {
                    let section = &samples
                        [(first - start) as usize * 8..(next.min(end) - start) as usize * 8];
                    for stereo in section.chunks_exact(8) {
                        for (sum, sample) in sum.iter_mut().zip(stereo.chunks_exact(4)) {
                            *sum += f64::from(f32::from_le_bytes(sample.try_into().unwrap()))
                                .abs()
                                .min(1.0);
                        }
                    }
                }
                sum.map(|value| value / window as f64)
            })
            .collect();
        Ok(levels)
    }

    /// Mixes into a stereo PCM16 WAV at the project sample rate.
    /// The start is inclusive and the end exclusive, in sample frames.
    pub fn bounce_wav(&self, start: Option<u32>, end: Option<u32>) -> Result<Vec<u8>, String> {
        self.bounce_wav_with_depth(start, end, WavDepth::Pcm16)
    }

    /// Mixes into a stereo WAV at the chosen depth. The range is half-open.
    pub fn bounce_wav_with_depth(
        &self,
        start: Option<u32>,
        end: Option<u32>,
        depth: WavDepth,
    ) -> Result<Vec<u8>, String> {
        self.bounce_wav_checked(start, end, depth, || Ok(()))
    }

    /// Mixes a half-open range into stereo PCM AIFF or 32-bit float AIFC.
    pub fn bounce_aiff_with_depth(
        &self,
        start: Option<u32>,
        end: Option<u32>,
        depth: WavDepth,
    ) -> Result<Vec<u8>, String> {
        self.bounce_audio_checked(start, end, depth, BounceContainer::Aiff, None, None, || {
            Ok(())
        })
    }

    /// Mixes a half-open range into stereo PCM16 or PCM24 FLAC.
    pub fn bounce_flac_with_depth(
        &self,
        start: Option<u32>,
        end: Option<u32>,
        depth: WavDepth,
    ) -> Result<Vec<u8>, String> {
        if depth == WavDepth::Float32 {
            return Err("FLAC output accepts only PCM16 or PCM24".into());
        }
        self.bounce_audio_checked(start, end, depth, BounceContainer::Flac, None, None, || {
            Ok(())
        })
    }

    /// Mixes a half-open range into Broadcast Wave with opt-in clip metadata.
    pub fn bounce_bwf_with_depth(
        &self,
        start: Option<u32>,
        end: Option<u32>,
        depth: WavDepth,
        bwf_from: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        self.bounce_audio_checked(
            start,
            end,
            depth,
            BounceContainer::Bwf(bwf_from),
            None,
            None,
            || Ok(()),
        )
    }

    /// Mixes a range and multiplies it with the gain that `master_audio` found
    /// for the same range.
    pub fn bounce_mastered(
        &self,
        start: Option<u32>,
        end: Option<u32>,
        depth: WavDepth,
        file: MasteredFile<'_>,
        master: &Master,
    ) -> Result<Vec<u8>, String> {
        if matches!(file, MasteredFile::Flac) && depth == WavDepth::Float32 {
            return Err("FLAC output accepts only PCM16 or PCM24".into());
        }
        let container = match file {
            MasteredFile::Wav => BounceContainer::Wav,
            MasteredFile::Aiff => BounceContainer::Aiff,
            MasteredFile::Flac => BounceContainer::Flac,
            MasteredFile::Bwf(source) => BounceContainer::Bwf(source),
        };
        self.bounce_audio_checked(start, end, depth, container, None, Some(master), || Ok(()))
    }

    pub(super) fn bounce_wav_checked(
        &self,
        start: Option<u32>,
        end: Option<u32>,
        depth: WavDepth,
        check_cancelled: impl FnMut() -> Result<(), String>,
    ) -> Result<Vec<u8>, String> {
        self.bounce_audio_checked(
            start,
            end,
            depth,
            BounceContainer::Wav,
            None,
            None,
            check_cancelled,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn bounce_audio_checked(
        &self,
        start: Option<u32>,
        end: Option<u32>,
        depth: WavDepth,
        container: BounceContainer<'_>,
        source: Option<StemSource<'_>>,
        master: Option<&Master>,
        mut check_cancelled: impl FnMut() -> Result<(), String>,
    ) -> Result<Vec<u8>, String> {
        let audio = self.audio.as_ref().ok_or("document has no audio session")?;
        let (start, end) = audio.bounce_range(start, end)?;

        let frames = end - start;
        let (max_frames, label) = match container {
            BounceContainer::Wav => (depth.max_frames(), "WAV"),
            BounceContainer::Aiff => (depth.max_aiff_frames(), "AIFF"),
            BounceContainer::Flac => (depth.max_flac_frames(), "FLAC"),
            BounceContainer::Bwf(_) => (depth.max_bwf_frames(), "BWF"),
        };
        if frames > max_frames {
            return Err(format!(
                "{}-bit {label} bounce exceeds the {max_frames} frame output limit",
                depth.as_str()
            ));
        }
        let metadata = if let BounceContainer::Bwf(source) = container {
            Some(Bwf::from_audio(audio, start, source)?)
        } else {
            None
        };
        if master.is_some_and(|master| master.gains.len() != frames as usize) {
            return Err("the mastering gain belongs to a different range".into());
        }
        let mut mixer = mixer::Render::new(self, audio, start, end, source)?;
        let render_start = mixer.as_ref().map_or(start, |render| render.start);
        let mut patterns = if mixer.is_some() || matches!(source, Some(StemSource::Clip(_))) {
            None
        } else {
            audio
                .sequence
                .as_ref()
                .map(|sequence| {
                    sequence.mixer(
                        &self.audio_assets,
                        audio.sample_rate,
                        start,
                        end,
                        |voice, track| match source {
                            Some(StemSource::Voice(selected)) => voice == selected,
                            Some(StemSource::Track(selected)) => track == selected,
                            _ => true,
                        },
                    )
                })
                .transpose()?
        };
        let mut clips = Vec::new();
        for clip in audio.clips.iter().filter(|clip| {
            mixer.is_none()
                && !clip.muted
                && clip.start < end
                && clip.end() > start
                && match source {
                    None => true,
                    Some(StemSource::Clip(id)) => clip.id == id,
                    _ => false,
                }
        }) {
            let wave = self
                .audio_assets
                .0
                .get(&clip.asset)
                .ok_or("missing WAV source")?;
            let db = if clip.channels == 1 {
                clip.effective_gain_db() - 3.0
            } else {
                clip.effective_gain_db()
            };
            wave.check()?;
            clips.push((clip, wave, 10_f64.powf(db / 20.0)));
        }

        let format = Format {
            sample_rate: audio.sample_rate,
            channels: 2,
            frames,
            depth,
        };
        let mut flac = None;
        let mut output = match container {
            BounceContainer::Wav => header(format),
            BounceContainer::Aiff => aiff::header(format),
            BounceContainer::Bwf(_) => {
                bwf::header(format, metadata.as_ref().expect("resolved BWF metadata"))
            }
            BounceContainer::Flac => {
                flac = Some(flac::Bounce::new(format)?);
                Vec::new()
            }
        };
        if flac.is_none() {
            output
                .try_reserve_exact(frames as usize * 2 * depth.sample_bytes())
                .map_err(|error| format!("cannot allocate {label} bounce: {error}"))?;
        }
        const BLOCK: u32 = flac::BLOCK;
        let mut mix = vec![[0.0_f64; 2]; BLOCK as usize];
        for block in (render_start..end).step_by(BLOCK as usize) {
            check_cancelled()?;
            let until = (block + BLOCK).min(end);
            let mix = &mut mix[..(until - block) as usize];
            if let Some(mixer) = &mut mixer {
                mixer.block(block, mix);
            } else {
                mix.fill([0.0; 2]);
                for &(clip, wave, gain) in &clips {
                    let first = block.max(clip.start);
                    let last = until.min(clip.end());
                    if first < last {
                        let samples =
                            wave.samples(clip.offset + (first - clip.start), last - first);
                        let destination =
                            &mut mix[(first - block) as usize..(last - block) as usize];
                        if clip.fade_in.is_none() && clip.fade_out.is_none() {
                            add_samples(destination, samples, clip, gain);
                        } else {
                            add_faded_samples(destination, samples, clip, gain, first);
                        }
                    }
                }
                if let Some(patterns) = &mut patterns {
                    patterns.mix(block, mix);
                }
            }
            if until <= start {
                continue;
            }
            let first = block.max(start);
            let mix = &mut mix[(first - block) as usize..];
            if let Some(master) = master {
                let gains = &master.gains[(first - start) as usize..];
                for (frame, gain) in mix.iter_mut().zip(gains) {
                    *frame = frame.map(|sample| sample * f64::from(*gain));
                }
            }
            if let Some(flac) = &mut flac {
                flac.push(mix)?;
                continue;
            }
            let start = output.len();
            for sample in mix.iter().flatten() {
                depth.encode(*sample, &mut output, label)?;
            }
            if matches!(container, BounceContainer::Aiff) {
                for bytes in output[start..].chunks_exact_mut(depth.sample_bytes()) {
                    bytes.reverse();
                }
            }
        }
        flac.map_or(Ok(output), flac::Bounce::finish)
    }
}

fn add_faded_samples(
    destination: &mut [[f64; 2]],
    samples: &[u8],
    clip: &Clip,
    gain: f64,
    first: u32,
) {
    let end = first + destination.len() as u32;
    let sample_bytes = clip.bit_depth.sample_bytes();
    let stride = usize::from(clip.channels) * sample_bytes;
    let decode = clip.bit_depth.decoder();
    let steady_start = (clip.start + clip.fade_in.map_or(0, Fade::active_span)).clamp(first, end);
    let steady_end = clip
        .end()
        .saturating_sub(clip.fade_out.map_or(0, Fade::active_span))
        .clamp(steady_start, end);
    // The clip-local envelope must be independent of bounce and block boundaries.
    for (range, steady) in [
        (first..steady_start, false),
        (steady_start..steady_end, true),
        (steady_end..end, false),
    ] {
        let start = (range.start - first) as usize;
        let stop = (range.end - first) as usize;
        let out = &mut destination[start..stop];
        let raw = &samples[start * stride..stop * stride];
        if steady {
            add_samples(out, raw, clip, gain);
        } else {
            for (index, (frame, bytes)) in out.iter_mut().zip(raw.chunks_exact(stride)).enumerate()
            {
                let scaled = gain * clip.envelope(range.start + index as u32);
                add_frame(frame, bytes, clip.channels, sample_bytes, decode, scaled);
            }
        }
    }
}

fn add_frame(
    out: &mut [f64; 2],
    raw: &[u8],
    channels: u16,
    sample_bytes: usize,
    decode: fn(&[u8]) -> f64,
    gain: f64,
) {
    let left = decode(raw) * gain;
    out[0] += left;
    out[1] += if channels == 1 {
        left
    } else {
        decode(&raw[sample_bytes..]) * gain
    };
}

fn add_samples(destination: &mut [[f64; 2]], source: &[u8], clip: &Clip, gain: f64) {
    let sample_bytes = clip.bit_depth.sample_bytes();
    let decode = clip.bit_depth.decoder();
    let stride = usize::from(clip.channels) * sample_bytes;
    for (out, raw) in destination.iter_mut().zip(source.chunks_exact(stride)) {
        add_frame(out, raw, clip.channels, sample_bytes, decode, gain);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::{Value, json};

    use super::*;

    pub(crate) fn tone(channels: u16, sample_rate: u32, frames: u32) -> Vec<u8> {
        let mut bytes = header(Format {
            sample_rate,
            channels,
            frames,
            depth: WavDepth::Pcm16,
        });
        for frame in 0..frames {
            let cos = (std::f64::consts::TAU * f64::from(frame) / 96.0).cos();
            bytes.extend_from_slice(&((8192.0 * cos).round() as i16).to_le_bytes());
            if channels == 2 {
                bytes.extend_from_slice(&((-4096.0 * cos).round() as i16).to_le_bytes());
            }
        }
        bytes
    }

    fn pair(bytes: &[u8], frame: usize) -> [i16; 2] {
        let index = 44 + frame * 4;
        [
            i16::from_le_bytes(bytes[index..index + 2].try_into().unwrap()),
            i16::from_le_bytes(bytes[index + 2..index + 4].try_into().unwrap()),
        ]
    }

    fn state(doc: &Document) -> Value {
        doc.inspect()["audio"].clone()
    }

    #[test]
    fn stereo_and_mono_samples_match_the_reference_bounce() {
        let stereo = tone(2, 48_000, 12_000);
        let mono = tone(1, 48_000, 12_000);
        let mut doc = Document::new(1920, 1080).unwrap();
        doc.apply_wav(WavPlacement::new(&stereo, "stereo", 2400).unwrap())
            .unwrap();
        let bounce = doc.bounce_wav(None, None).unwrap();
        assert_eq!((bounce.len() - 44) / 4, 14_400);
        assert_eq!(pair(&bounce, 2399), [0, 0]);
        assert_eq!(pair(&bounce, 2400), [8192, -4096]);
        assert_eq!(&bounce[44 + 2400 * 4..], &stereo[44..]);

        doc.edit(&[json!({"op":"set_clip","id":"stereo","gain_db":-6})])
            .unwrap();
        let gain = doc.bounce_wav(None, None).unwrap();
        assert_eq!(pair(&gain, 2400), [4106, -2053]);
        for index in 0..12_000 {
            let source = pair(&stereo, index);
            let expected =
                source.map(|sample| (f64::from(sample) * 10_f64.powf(-6.0 / 20.0)).round() as i16);
            assert_eq!(pair(&gain, index + 2400), expected, "source frame {index}");
        }

        doc.edit(&[json!({"op":"set_clip","id":"stereo","gain_db":0})])
            .unwrap();
        doc.apply_wav(WavPlacement::new(&mono, "center", 4800).unwrap())
            .unwrap();
        let mix = doc.bounce_wav(None, None).unwrap();
        assert_eq!(pair(&mix, 4800), [13991, 1703]);
        assert_eq!(pair(&mix, 14400), [5799, 5799]);
        assert_eq!((mix.len() - 44) / 4, 16_800);
        let embedded = state(&doc)["clips"][0]["asset"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(doc.asset_wav(&embedded), Some(stereo.as_slice()));
        assert!(doc.inspect().get("audio_assets").is_none());
    }

    #[test]
    fn trims_shared_assets_independently_and_preserves_source_alignment_on_move() {
        let stereo = tone(2, 48_000, 12_000);
        let mut doc = Document::new(16, 12).unwrap();
        doc.apply_wav(WavPlacement::new(&stereo, "first", 2400).unwrap())
            .unwrap();
        doc.apply_wav(WavPlacement::new(&stereo, "second", 20000).unwrap())
            .unwrap();
        doc.edit(&[
            json!({"op":"trim_clip","id":"first","start":3600,"end":12000}),
            json!({"op":"move_clip","id":"first","start":7200}),
        ])
        .unwrap();
        let audio = state(&doc);
        let first = &audio["clips"][0];
        let second = &audio["clips"][1];
        assert_eq!(first["asset"], second["asset"]);
        assert_eq!(
            (
                first["start"].as_u64(),
                first["offset"].as_u64(),
                first["length"].as_u64()
            ),
            (Some(7200), Some(1200), Some(8400))
        );
        assert_eq!(
            (second["offset"].as_u64(), second["length"].as_u64()),
            (Some(0), Some(12000))
        );
        let bounce = doc.bounce_wav(Some(7200), Some(10000)).unwrap();
        assert_eq!((bounce.len() - 44) / 4, 2800);
        assert_eq!(&bounce[44..], &stereo[44 + 1200 * 4..44 + 4000 * 4]);

        doc.edit(&[json!({"op":"trim_clip","id":"first","start":6900,"end":16000})])
            .unwrap();
        assert_eq!(state(&doc)["clips"][0]["offset"], 900);
        assert_eq!(state(&doc)["clips"][0]["length"], 9100);
        assert_eq!(doc.audio_assets.0.len(), 1);
    }

    #[test]
    fn mix_saturates_after_summing_and_keeps_muted_or_explicit_tails_silent() {
        let source = tone(2, 44_100, 96);
        let mut doc = Document::from_wav(&source, "loud").unwrap();
        doc.apply_wav(WavPlacement::new(&source, "inverse", 48).unwrap())
            .unwrap();
        doc.apply_wav(WavPlacement::new(&source, "tail", 220).unwrap())
            .unwrap();
        doc.edit(&[
            json!({"op":"set_clip","id":"loud","gain_db":36}),
            json!({"op":"set_clip","id":"inverse","gain_db":36}),
            json!({"op":"set_clip","id":"tail","muted":true}),
        ])
        .unwrap();
        let bounce = doc.bounce_wav(None, None).unwrap();
        assert_eq!((bounce.len() - 44) / 4, 316);
        assert_eq!(pair(&bounce, 0), [32767, -32768]);
        assert_eq!(pair(&bounce, 48), [0, 0]);
        assert_eq!(pair(&bounce, 220), [0, 0]);
        let tail = doc.bounce_wav(Some(400), Some(420)).unwrap();
        assert!(tail[44..].iter().all(|&byte| byte == 0));
        doc.edit(&[
            json!({"op":"remove_clip","id":"loud"}),
            json!({"op":"remove_clip","id":"inverse"}),
            json!({"op":"remove_clip","id":"tail"}),
        ])
        .unwrap();
        assert_eq!(state(&doc), json!({"sample_rate":44100,"clips":[]}));
        assert!(doc.bounce_wav(None, None).is_err());
        assert!(
            doc.bounce_wav(None, Some(12)).unwrap()[44..]
                .iter()
                .all(|&byte| byte == 0)
        );
    }

    #[test]
    fn locked_invalid_or_mismatched_edits_do_not_change_audio() {
        let tone_48 = tone(1, 48_000, 96);
        let tone_44 = tone(1, 44_100, 96);
        let mut doc = Document::from_wav(&tone_48, "voice").unwrap();
        assert!(
            doc.apply_wav(WavPlacement::new(&tone_44, "other", 0).unwrap())
                .is_err()
        );
        assert!(
            doc.apply_wav(WavPlacement::new(&tone_48, "voice", 0).unwrap())
                .is_err()
        );
        doc.edit(&[
            json!({"op":"move_clip","id":"voice","start":10}),
            json!({"op":"set_clip","id":"voice","locked":true}),
        ])
        .unwrap();
        let locked = doc.inspect();
        for edit in [
            json!({"op":"move_clip","id":"voice","start":0}),
            json!({"op":"trim_clip","id":"voice","start":12,"end":30}),
            json!({"op":"set_clip","id":"voice","locked":false,"muted":true}),
            json!({"op":"remove_clip","id":"voice"}),
        ] {
            assert!(doc.edit(&[edit]).unwrap_err().contains("locked"));
            assert_eq!(doc.inspect(), locked);
        }
        doc.edit(&[json!({"op":"set_clip","id":"voice","locked":false})])
            .unwrap();
        let before = doc.inspect();
        for invalid in [
            json!({"op":"trim_clip","id":"voice","start":9,"end":10}),
            json!({"op":"trim_clip","id":"voice","start":11,"end":11}),
            json!({"op":"trim_clip","id":"voice","start":11,"end":107}),
            json!({"op":"move_clip","id":"voice","start":AUDIO_MAX_END - 1}),
            json!({"op":"move_clip","id":"@selection","start":12}),
            json!({"op":"set_clip","id":"voice","gain_db":36.1}),
            json!({"op":"set_clip","id":"voice","gain_db":-144.1}),
            json!({"op":"set_clip","id":"voice","muted":null}),
            json!({"op":"set_clip","id":"voice","offset":2}),
        ] {
            assert!(
                doc.edit(&[
                    json!({"op":"move_clip","id":"voice","start":10}),
                    invalid.clone()
                ])
                .is_err(),
                "{invalid}"
            );
            assert_eq!(doc.inspect(), before);
        }
        assert!(doc.bounce_wav(Some(20), Some(20)).is_err());
        assert!(doc.bounce_wav(None, Some(AUDIO_MAX_END + 1)).is_err());
        assert!(WavPlacement::new(&tone_48, "over", AUDIO_MAX_END - 90).is_err());
        assert_eq!(AUDIO_MAX_END, 86_400_000);
    }

    #[test]
    fn bounds_clip_count_and_keeps_asset_identity_across_mix_positions() {
        let source = tone(1, 48_000, 1);
        let mut doc = Document::new(8, 8).unwrap();
        for index in 0..AUDIO_MAX_CLIPS {
            doc.apply_wav(
                WavPlacement::new(&source, &format!("clip{index}"), index as u32).unwrap(),
            )
            .unwrap();
        }
        let before = doc.inspect();
        let extra = WavPlacement::new(&source, "extra", 0).unwrap();
        assert!(doc.apply_wav(extra).unwrap_err().contains("clip limit"));
        assert_eq!(doc.inspect(), before);
        assert_eq!(doc.audio_assets.0.len(), 1);

        let final_frame = WavPlacement::new(&source, "last", AUDIO_MAX_END - 1).unwrap();
        let mut last = Document::new(8, 8).unwrap();
        last.apply_wav(final_frame).unwrap();
        let tail = last.bounce_wav(Some(AUDIO_MAX_END - 1), None).unwrap();
        assert_eq!(pair(&tail, 0), [5799, 5799]);
    }

    #[test]
    fn wave_normalization_strips_extra_chunks_and_validates_the_riff_envelope() {
        let canonical = tone(2, 48_000, 96);
        let mut extended = canonical.clone();
        extended.splice(12..12, *b"JUNK\x03\x00\x00\x00abc\0");
        let riff_size = (extended.len() - 8) as u32;
        extended[4..8].copy_from_slice(&riff_size.to_le_bytes());
        let doc = Document::from_wav(&extended, "tone").unwrap();
        let id = state(&doc)["clips"][0]["asset"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(doc.asset_wav(&id), Some(canonical.as_slice()));

        for (offset, invalid) in [
            (0, b'X'),
            (4, 0),
            (20, 3),
            (22, 3),
            (24, 0),
            (29, 0),
            (32, 0),
            (34, 24),
            (40, 3),
        ] {
            let mut corrupt = canonical.clone();
            corrupt[offset] = invalid;
            assert!(
                Document::from_wav(&corrupt, "bad").is_err(),
                "byte {offset}"
            );
        }
        assert!(Document::from_wav(&canonical[..canonical.len() - 1], "cut").is_err());
        let mut trailing = canonical;
        trailing.push(0);
        assert!(Document::from_wav(&trailing, "trailing").is_err());
    }

    #[test]
    fn rejects_bad_saved_audio_metadata_and_payloads() {
        let doc = Document::from_wav(&tone(1, 48_000, 96), "voice").unwrap();
        let saved = serde_json::to_value(doc).unwrap();
        for (field, corrupt) in [
            ("id", json!("@selection")),
            ("asset", json!("0".repeat(64))),
            ("channels", json!(2)),
            ("source_frames", json!(95)),
            ("length", json!(97)),
            ("offset", json!(1)),
            ("gain_db", json!(37)),
        ] {
            let mut state = saved.clone();
            state["audio"]["clips"][0][field] = corrupt;
            assert!(
                serde_json::from_value::<Document>(state).is_err(),
                "{field}"
            );
        }
        let mut invalid = saved.clone();
        invalid["audio_assets"][0]["wav"] = json!("YWJj");
        assert!(
            serde_json::from_value::<Document>(invalid)
                .unwrap_err()
                .to_string()
                .contains("digest")
        );
        let mut invalid = saved.clone();
        invalid["audio"]["sample_rate"] = json!(44100);
        assert!(serde_json::from_value::<Document>(invalid).is_err());
        let mut invalid = saved;
        let records = invalid["audio_assets"].as_array_mut().unwrap();
        records.push(records[0].clone());
        assert!(
            serde_json::from_value::<Document>(invalid)
                .unwrap_err()
                .to_string()
                .contains("duplicate")
        );
    }
}

#[cfg(test)]
mod fade_tests {
    use serde_json::{Value, json};

    use super::*;

    fn fixture() -> Document {
        let frames = 12000;
        let mut wav = header(Format {
            sample_rate: 48000,
            channels: 2,
            frames,
            depth: WavDepth::Pcm16,
        });
        for _ in 0..frames {
            wav.extend_from_slice(&24000_i16.to_le_bytes());
            wav.extend_from_slice(&(-16000_i16).to_le_bytes());
        }
        let mut doc = Document::from_wav(&wav, "source").unwrap();
        doc.move_clip("source", 2400).unwrap();
        doc
    }

    fn fades(doc: &mut Document, shape: &str) {
        doc.edit(&[
            json!({"op":"fade_clip","id":"source","side":"in","length":2400,"shape":shape}),
            json!({"op":"fade_clip","id":"source","side":"out","length":4800,"shape":shape}),
        ])
        .unwrap();
    }

    fn clips(doc: &Document) -> Value {
        doc.inspect()["audio"]["clips"].clone()
    }

    fn sample(bytes: &[u8], frame: usize) -> i16 {
        let i = 44 + frame * 4;
        i16::from_le_bytes([bytes[i], bytes[i + 1]])
    }

    #[test]
    fn split_retains_outside_fades_alignment_gain_and_asset() {
        let mut doc = fixture();
        fades(&mut doc, "linear");
        doc.set_audio_clip("source", Some(-6.0), None, None)
            .unwrap();
        let before = doc.bounce_wav(None, None).unwrap();
        doc.edit(&[json!({"op":"split_clip","id":"source","new_id":"tail","at":8200})])
            .unwrap();
        assert_eq!(before, doc.bounce_wav(None, None).unwrap());
        let parts = clips(&doc);
        assert_eq!(parts[0]["length"], 5800);
        assert_eq!(parts[1]["offset"], 5800);
        assert_eq!(parts[1]["length"], 6200);
        assert_eq!(parts[0]["fade_in"]["length"], 2400);
        assert_eq!(parts[1]["fade_out"]["length"], 4800);
        assert!(parts[0].get("fade_out").is_none());
        assert!(parts[1].get("fade_in").is_none());
        assert_eq!(parts[0]["gain_db"], -6.0);
        assert_eq!(parts[1]["gain_db"], -6.0);
        assert_eq!(parts[0]["asset"], parts[1]["asset"]);
        assert_eq!(doc.audio_assets.0.len(), 1);
        let reopened: Document =
            serde_json::from_value(serde_json::to_value(doc).unwrap()).unwrap();
        assert_eq!(clips(&reopened), parts);
        assert_eq!(reopened.bounce_wav(None, None).unwrap(), before);
    }

    #[test]
    fn trims_clamp_each_side_and_splits_through_either_fade() {
        let mut doc = fixture();
        fades(&mut doc, "s-curve");
        let mut trim = doc.clone();
        trim.edit(&[json!({"op":"trim_clip","id":"source","start":5600,"end":6600})])
            .unwrap();
        assert_eq!(clips(&trim)[0]["fade_in"]["length"], 1000);
        assert_eq!(clips(&trim)[0]["fade_out"]["length"], 1000);
        assert_eq!(clips(&trim)[0]["fade_in"]["shape"], "s-curve");
        let mut early = doc.clone();
        early
            .edit(&[json!({"op":"split_clip","id":"source","new_id":"tail","at":3600})])
            .unwrap();
        assert_eq!(clips(&early)[0]["fade_in"]["length"], 1200);
        doc.edit(&[json!({"op":"split_clip","id":"source","new_id":"tail","at":13200})])
            .unwrap();
        assert_eq!(clips(&doc)[1]["fade_out"]["length"], 1200);
        doc.edit(&[
            json!({"op":"fade_clip","id":"tail","side":"in","length":u32::MAX}),
            json!({"op":"fade_clip","id":"tail","side":"out","length":0}),
        ])
        .unwrap();
        assert_eq!(
            clips(&doc)[1]["fade_in"],
            json!({"length":1200,"shape":"linear"})
        );
        assert!(clips(&doc)[1].get("fade_out").is_none());
    }

    #[test]
    fn off_grid_and_single_sample_bounces_use_clip_local_fade_coordinates() {
        let mut doc = fixture();
        fades(&mut doc, "exponential");
        let start = 2773_u32;
        let from = |frame: u32| (f64::from(frame - 2400) / 2400.0).powi(3);
        let wave = doc.bounce_wav(Some(start), Some(start + 33)).unwrap();
        assert_eq!(
            sample(&wave, 16),
            (24000.0 * from(start + 16)).round() as i16
        );
        let full = doc.bounce_wav(None, None).unwrap();
        let offset = 44 + start as usize * 4;
        assert_eq!(&wave[44..], &full[offset..offset + 33 * 4]);
        assert_eq!(
            sample(&wave, 32),
            (24000.0 * from(start + 32)).round() as i16
        );
        let wave = doc.bounce_wav(Some(14399), Some(14400)).unwrap();
        assert_eq!(sample(&wave, 0), 0);
        let wave = doc.bounce_wav(Some(2399), Some(2402)).unwrap();
        assert_eq!(sample(&wave, 0), 0);
        assert_eq!(sample(&wave, 1), 0);
    }

    #[test]
    fn short_fades_are_identical_across_bounce_origins_with_or_without_live_mixer() {
        let mut doc = fixture();
        doc.edit(&[
            json!({"op":"fade_clip","id":"source","side":"in","length":2,"shape":"linear"}),
            json!({"op":"fade_clip","id":"source","side":"out","length":2,"shape":"exponential"}),
        ])
        .unwrap();

        let verify = |doc: &Document| {
            let full = doc.bounce_wav(None, None).unwrap();
            assert_eq!(sample(&full, 2400), 0);
            assert_eq!(sample(&full, 2402), sample(&full, 2403));
            assert!(sample(&full, 2401) > 0 && sample(&full, 2401) < sample(&full, 2402));
            assert_eq!(sample(&full, 14397), sample(&full, 14398));
            assert!(sample(&full, 14399) > 0 && sample(&full, 14399) < sample(&full, 14398));
            for (start, end) in [
                (2369, 2405),
                (2399, 2404),
                (2401, 2403),
                (14347, 14400),
                (14397, 14400),
                (14399, 14400),
            ] {
                let part = doc.bounce_wav(Some(start), Some(end)).unwrap();
                assert_eq!(
                    &part[44..],
                    &full[44 + start as usize * 4..44 + end as usize * 4]
                );
            }
        };

        verify(&doc);
        doc.edit(&[json!({"op":"set_mix_track","track":"audio:audio-1","mix":{"pan":-0.25,"gain_db":-6.0}})]).unwrap();
        verify(&doc);
    }

    #[test]
    fn malformed_fades_and_invalid_splits_roll_back() {
        let mut doc = fixture();
        fades(&mut doc, "linear");
        let before = doc.inspect();
        for invalid in [
            json!({"op":"split_clip","id":"source","new_id":"source","at":8200}),
            json!({"op":"split_clip","id":"source","new_id":"@selection","at":8200}),
            json!({"op":"split_clip","id":"source","new_id":"tail","at":2400}),
            json!({"op":"split_clip","id":"source","new_id":"tail","at":14400}),
            json!({"op":"fade_clip","id":"source","side":"both","length":100}),
            json!({"op":"fade_clip","id":"source","side":"out","length":-1}),
            json!({"op":"fade_clip","id":"source","side":"in","length":0,"shape":null}),
            json!({"op":"fade_clip","id":"source","side":"out","length":10,"gain_db":0}),
        ] {
            assert!(
                doc.edit(&[
                    json!({"op":"move_clip","id":"source","start":2400}),
                    invalid
                ])
                .is_err()
            );
            assert_eq!(doc.inspect(), before);
        }
        doc.set_audio_clip("source", None, None, Some(true))
            .unwrap();
        assert!(
            doc.edit(&[json!({"op":"split_clip","id":"source","new_id":"tail","at":8200})])
                .is_err()
        );
        assert!(
            doc.edit(&[json!({"op":"fade_clip","id":"source","side":"in","length":0})])
                .is_err()
        );

        let stored = serde_json::to_value(&doc).unwrap();
        for bad in [
            Value::Null,
            json!({"length":0,"shape":"linear"}),
            json!({"length":12001,"shape":"linear"}),
            json!({"length":100,"shape":"ease"}),
            json!({"length":100,"shape":"linear","extra":0}),
            json!({"length":100}),
        ] {
            let mut corrupt = stored.clone();
            corrupt["audio"]["clips"][0]["fade_in"] = bad;
            assert!(serde_json::from_value::<Document>(corrupt).is_err());
        }
    }
    #[test]
    fn mixed_depth_bounces_preserve_source_precision_and_saturate_only_integer_output() {
        fn stereo(depth: WavDepth, samples: &[f64]) -> Vec<u8> {
            let mut wave = header(Format {
                sample_rate: 48000,
                channels: 2,
                frames: (samples.len() / 2) as u32,
                depth,
            });
            for sample in samples {
                depth.encode(*sample, &mut wave, "WAV").unwrap();
            }
            wave
        }
        let lsb24 = 1.0 / 8388608.0;
        let tiny = f64::from(f32::from_bits(1));
        let pcm = stereo(WavDepth::Pcm24, &[lsb24, -lsb24, 0.5, -0.5, 0.0, 0.0]);
        let floating = stereo(WavDepth::Float32, &[0.0, 0.0, 1.5, -1.5, tiny, -tiny]);
        let mut doc = Document::from_wav(&pcm, "pcm").unwrap();
        doc.apply_wav(WavPlacement::new(&floating, "floating", 0).unwrap())
            .unwrap();
        let inspect = doc.inspect();
        assert_eq!(inspect["audio"]["clips"][0]["bit_depth"], "24");
        assert_eq!(inspect["audio"]["clips"][1]["bit_depth"], "32f");
        assert_eq!(
            doc.bounce_wav_with_depth(None, None, WavDepth::Float32)
                .unwrap(),
            stereo(WavDepth::Float32, &[lsb24, -lsb24, 2.0, -2.0, tiny, -tiny]),
        );
        assert_eq!(
            doc.bounce_wav_with_depth(None, None, WavDepth::Pcm24)
                .unwrap(),
            stereo(
                WavDepth::Pcm24,
                &[lsb24, -lsb24, 1.0 - lsb24, -1.0, 0.0, 0.0]
            ),
        );
        assert_eq!(
            doc.bounce_wav(None, None).unwrap(),
            stereo(
                WavDepth::Pcm16,
                &[0.0, 0.0, 1.0 - 1.0 / 32768.0, -1.0, 0.0, 0.0]
            ),
        );
        let mono = stereo(WavDepth::Float32, &[f64::from(f32::MAX), 0.0]);
        doc.apply_wav(WavPlacement::new(&mono, "loud", 0).unwrap())
            .unwrap();
        doc.edit(&[json!({"op":"set_clip","id":"loud","gain_db":36})])
            .unwrap();
        assert!(
            doc.bounce_wav_with_depth(None, None, WavDepth::Float32)
                .unwrap_err()
                .contains("finite")
        );
        assert!(doc.bounce_wav(None, None).is_ok());
        for depth in [WavDepth::Pcm24, WavDepth::Float32] {
            assert!(depth.max_frames() > AUDIO_MAX_END);
            assert!(
                doc.bounce_wav_with_depth(Some(AUDIO_MAX_END - 1), Some(AUDIO_MAX_END), depth)
                    .is_ok()
            );
        }

        let saved = serde_json::to_value(&doc).unwrap();
        let loaded: Document = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(loaded.inspect(), doc.inspect());
        let mut inconsistent = saved;
        inconsistent["audio"]["clips"][0]["bit_depth"] = json!("16");
        assert!(serde_json::from_value::<Document>(inconsistent).is_err());
    }
}

pub(crate) fn slide_wave(bytes: Vec<u8>, normalized: bool) -> Result<Vec<u8>, String> {
    let wave = if normalized {
        wav::Wave::from_normalized(bytes)?
    } else {
        wav::Wave::normalize_with_bwf(&bytes)?.0
    };
    if wave.format.frames == 0
        || wave.format.frames > 120 * wave.format.sample_rate
        || !wave.format.depth.is_pcm16()
    {
        return Err("slide audio requires up to 120 seconds of 16-bit PCM WAV".into());
    }
    Ok(wave.bytes.into_vec())
}
