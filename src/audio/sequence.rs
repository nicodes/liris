//! Native editable note patterns on a 96 PPQ musical clock.

use std::{
    collections::{BTreeMap, HashSet},
    sync::OnceLock,
};

use serde::{Deserialize, Serialize};

use super::{
    AUDIO_MAX_END, Audio, Document, WavePool,
    analysis::{Hit, NoteTest},
};
use crate::{present, valid_layer_id};

mod arrangements;
use arrangements::{ArrangementEdit, Arrangements};
mod instrument;
mod midi;
pub use instrument::{BEAT_SAMPLE_MAX_BYTES, BeatSample, BeatSampleOptions, SamplePlayback};
use instrument::{Instrument, Synth};
mod layers;
pub use layers::INSTRUMENT_MAX_LAYERS;
use layers::LayeredInstrument;
mod midi_import;
mod note_tools;
pub(crate) use note_tools::NoteTool;
mod recording;
pub use midi::{MIDI_MAX_BYTES, MidiDrums, MidiOptions, MidiSplit, MidiTiming};
pub use midi_import::{
    MIDI_IMPORT_MAX_BYTES, MidiImport, MidiImportGroup, MidiImportSummary, MidiSplitMode,
};
pub use recording::{MIDI_CAPTURE_MAX_BYTES, MIDI_CAPTURE_MAX_EVENTS, MidiCapture, MidiRecording};
mod split_phrase;
mod synth;
use split_phrase::Continuity;
mod unique;
mod voice;
use unique::MakePatternUnique;
pub use voice::VOICE_MAX_NAME_BYTES;
pub(crate) use voice::Voice;
mod tempo;
use synth::Event;
pub(super) use synth::PatternMixer;
pub(super) use tempo::Clock;
pub use tempo::TEMPO_MAX_POINTS;
use tempo::TempoPoint;

pub const SEQUENCE_TICKS_PER_QUARTER: u32 = 96;
pub const SEQUENCE_TICKS_PER_BAR: u32 = 384;
pub const SEQUENCE_MAX_PATTERNS: usize = 128;
pub const SEQUENCE_MAX_NOTES: usize = 4096;
pub const SEQUENCE_MAX_PLACEMENTS: usize = 1024;
pub const SEQUENCE_MAX_EXPANDED_EVENTS: usize = 65_536;
pub const SEQUENCE_MAX_EVENT_FRAMES: u64 = 4_000_000_000;
pub const SEQUENCE_MAX_BARS: u32 = 16;
pub const SEQUENCE_MAX_INSTRUMENTS: usize = 64;
pub const SEQUENCE_MAX_NAME_BYTES: usize = 256;
const TRACKS: u32 = 16;

type StemGroups = (
    std::collections::BTreeSet<Voice>,
    std::collections::BTreeSet<u32>,
);

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Note {
    id: String,
    voice: Voice,
    start: u32,
    length: u32,
    key: u8,
    velocity: f64,
    pan: f64,
    #[serde(default, skip_serializing_if = "instrument::is_default")]
    cents: f64,
    #[serde(default, skip_serializing_if = "instrument::is_default")]
    brightness: f64,
}

impl Note {
    /// The key with its fine tuning.
    fn pitch(&self) -> f64 {
        f64::from(self.key) + self.cents / 100.0
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Pattern {
    id: String,
    name: String,
    bars: u32,
    notes: Vec<Note>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    take_ticks: Option<u32>,
}

fn validate_pattern_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty()
        || name.len() > SEQUENCE_MAX_NAME_BYTES
        || name.chars().any(char::is_control)
    {
        return Err(format!(
            "pattern name must be nonblank, without controls, and at most {SEQUENCE_MAX_NAME_BYTES} UTF-8 bytes"
        ));
    }
    Ok(())
}

impl Pattern {
    fn ticks(&self) -> u32 {
        self.take_ticks
            .unwrap_or(self.bars * SEQUENCE_TICKS_PER_BAR)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Placement {
    id: String,
    pattern: String,
    track: u32,
    start: u32,
    muted: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    offset: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    length: Option<u32>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    continuity: Option<Continuity>,
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

#[derive(Clone, Copy)]
struct PlayedSpan {
    start: u32,
    offset: u32,
    length: u32,
    trim: bool,
    track: u32,
    muted: bool,
}

impl PlayedSpan {
    fn whole(pattern: &Pattern) -> Self {
        Self {
            start: 0,
            offset: 0,
            length: pattern.ticks(),
            trim: false,
            track: 0,
            muted: false,
        }
    }

    fn end(self) -> u32 {
        self.start + self.length
    }
}

impl Placement {
    fn span(&self, pattern: &Pattern) -> Result<PlayedSpan, String> {
        let remaining = pattern
            .ticks()
            .checked_sub(self.offset)
            .ok_or("pattern placement offset is outside its source")?;
        let length = self.length.unwrap_or(remaining);
        if length == 0 || length > remaining || self.start.checked_add(length).is_none() {
            return Err(
                "pattern placement requires a positive length inside its source and song".into(),
            );
        }
        Ok(PlayedSpan {
            start: self.start,
            offset: self.offset,
            length,
            trim: self.offset > 0 || self.length.is_some(),
            track: self.track,
            muted: self.muted,
        })
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Sequence {
    bpm: f64,
    swing: f64,
    patterns: Vec<Pattern>,
    placements: Vec<Placement>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    arrangements: Option<Arrangements>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tempo_points: Vec<TempoPoint>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    instruments: BTreeMap<Voice, Instrument>,
    #[serde(skip)]
    clock: OnceLock<Clock>,
    #[serde(skip)]
    end: OnceLock<Result<u32, String>>,
}

impl Default for Sequence {
    fn default() -> Self {
        Self {
            bpm: 120.0,
            swing: 0.0,
            patterns: Vec::new(),
            placements: Vec::new(),
            arrangements: None,
            tempo_points: Vec::new(),
            instruments: BTreeMap::new(),
            clock: OnceLock::new(),
            end: OnceLock::new(),
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum SequenceEdit {
    EditArrangements {
        edit: ArrangementEdit,
    },
    SetTempo {
        #[serde(default, deserialize_with = "present")]
        bpm: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        swing: Option<f64>,
    },
    SetTempoMap {
        points: Vec<TempoPoint>,
    },
    SetBeatSynth {
        voice: Voice,
        synth: Synth,
    },
    SetInstrument {
        voice: Voice,
        instrument: LayeredInstrument,
    },
    SetBeatSampleControls {
        voice: Voice,
        options: BeatSampleOptions,
    },
    ResetBeatInstrument {
        voice: Voice,
    },
    AddPattern {
        id: String,
        #[serde(default, deserialize_with = "present")]
        name: Option<String>,
        #[serde(default, deserialize_with = "present")]
        bars: Option<u32>,
    },
    SetPattern {
        id: String,
        #[serde(default, deserialize_with = "present")]
        name: Option<String>,
        #[serde(default, deserialize_with = "present")]
        bars: Option<u32>,
    },
    RemovePattern {
        id: String,
    },
    AddNote {
        pattern: String,
        id: String,
        voice: Voice,
        start: u32,
        #[serde(default, deserialize_with = "present")]
        length: Option<u32>,
        #[serde(default, deserialize_with = "present")]
        key: Option<u8>,
        #[serde(default, deserialize_with = "present")]
        velocity: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        pan: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        cents: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        brightness: Option<f64>,
    },
    SetNote {
        pattern: String,
        id: String,
        #[serde(default, deserialize_with = "present")]
        voice: Option<Voice>,
        #[serde(default, deserialize_with = "present")]
        start: Option<u32>,
        #[serde(default, deserialize_with = "present")]
        length: Option<u32>,
        #[serde(default, deserialize_with = "present")]
        key: Option<u8>,
        #[serde(default, deserialize_with = "present")]
        velocity: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        pan: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        cents: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        brightness: Option<f64>,
    },
    RemoveNote {
        pattern: String,
        id: String,
    },
    NoteTool {
        pattern: String,
        notes: Vec<String>,
        tool: NoteTool,
    },
    PlacePattern {
        id: String,
        pattern: String,
        start: u32,
        #[serde(default, deserialize_with = "present")]
        track: Option<u32>,
        #[serde(default, deserialize_with = "present")]
        muted: Option<bool>,
        #[serde(default, deserialize_with = "present")]
        offset: Option<u32>,
        #[serde(default, deserialize_with = "present")]
        length: Option<u32>,
    },
    SetPlacement {
        id: String,
        #[serde(default, deserialize_with = "present")]
        pattern: Option<String>,
        #[serde(default, deserialize_with = "present")]
        start: Option<u32>,
        #[serde(default, deserialize_with = "present")]
        track: Option<u32>,
        #[serde(default, deserialize_with = "present")]
        muted: Option<bool>,
        #[serde(default, deserialize_with = "present")]
        offset: Option<u32>,
        #[serde(default, deserialize_with = "present")]
        length: Option<u32>,
        #[serde(default)]
        full_length: bool,
    },
    RemovePlacement {
        id: String,
    },
    MakePatternUnique(MakePatternUnique),
    SplitPlacement {
        id: String,
        new_id: String,
        at: u32,
    },
}

struct ScheduledNote<'a> {
    note: &'a Note,
    start: u32,
    length: u32,
    track: u32,
    clip_end: u32,
}

impl Document {
    /// Read the effective tempo map and optionally resolve an absolute tick.
    pub fn read_beat_clock(&self, tick: Option<u32>) -> Result<serde_json::Value, String> {
        let rate = self
            .audio
            .as_ref()
            .map_or(48_000, |audio| audio.sample_rate);
        let default = Sequence::default();
        let sequence = self
            .audio
            .as_ref()
            .and_then(|audio| audio.sequence.as_ref())
            .unwrap_or(&default);
        sequence.end(rate)?;
        let mut value = serde_json::json!({
            "bpm": sequence.bpm, "swing": sequence.swing, "sample_rate": rate,
            "ticks_per_quarter": SEQUENCE_TICKS_PER_QUARTER, "tempo_points": sequence.tempo_points,
        });
        if let Some(tick) = tick {
            let sample = sequence.sample(tick, rate);
            if sample > AUDIO_MAX_END {
                return Err("tick resolves beyond the Audio frame limit".into());
            }
            value["tick"] = serde_json::json!(tick);
            value["sample"] = serde_json::json!(sample);
        }
        Ok(value)
    }

    /// Inspect the five built-in voices and each voice that the project names.
    pub fn read_beat_instruments(&self) -> serde_json::Value {
        let sequence = self
            .audio
            .as_ref()
            .and_then(|audio| audio.sequence.as_ref());
        let named = sequence.into_iter().flat_map(|sequence| {
            sequence
                .instruments
                .keys()
                .copied()
                .filter(|voice| matches!(voice, Voice::Named(_)))
        });
        let slots = Voice::BUILT_IN
            .into_iter()
            .chain(named)
            .map(|voice| {
                let instrument = sequence.and_then(|sequence| sequence.instruments.get(&voice));
                serde_json::json!({"voice":voice, "instrument":instrument.map_or_else(
                    || serde_json::json!({"kind":"builtin"}),
                    |instrument| serde_json::json!(instrument),
                )})
            })
            .collect::<Vec<_>>();
        serde_json::json!({"slots":slots})
    }

    pub(crate) fn edit_sequence(&mut self, edit: SequenceEdit) -> Result<(), String> {
        if matches!(&edit, SequenceEdit::EditArrangements { .. }) {
            self.require_arrangement_workspace()?;
        }
        let rate = self
            .audio
            .as_ref()
            .map_or(48_000, |audio| audio.sample_rate);
        let mut sequence = self
            .audio
            .as_ref()
            .and_then(|audio| audio.sequence.clone())
            .unwrap_or_default();
        sequence.end.take();
        sequence.edit(edit)?;
        sequence.end(rate)?;
        self.audio.get_or_insert_with(|| Audio::new(rate)).sequence = Some(sequence);
        Ok(())
    }

    pub(crate) fn has_sequence_patterns(&self) -> bool {
        self.audio
            .as_ref()
            .and_then(|audio| audio.sequence.as_ref())
            .is_some_and(|sequence| !sequence.patterns.is_empty())
    }
}

impl Sequence {
    pub(super) fn placement_ids(&self, track: u32) -> Vec<&str> {
        self.placements
            .iter()
            .filter(|placement| placement.track == track)
            .map(|placement| placement.id.as_str())
            .collect()
    }

    fn pattern_index(&self, id: &str) -> Result<usize, String> {
        self.patterns
            .iter()
            .position(|pattern| pattern.id == id)
            .ok_or_else(|| format!("unknown pattern {id:?}"))
    }

    fn placement_index(&self, id: &str) -> Result<usize, String> {
        self.placements
            .iter()
            .position(|placement| placement.id == id)
            .ok_or_else(|| format!("unknown placement {id:?}"))
    }

    fn edit(&mut self, edit: SequenceEdit) -> Result<(), String> {
        match edit {
            SequenceEdit::EditArrangements { edit } => self.edit_arrangements(edit)?,
            SequenceEdit::SetTempo { bpm, swing } => {
                if bpm.is_none() && swing.is_none() {
                    return Err("set_tempo requires bpm or swing".into());
                }
                self.bpm = bpm.unwrap_or(self.bpm);
                self.clock.take();
                self.swing = swing.unwrap_or(self.swing);
            }
            SequenceEdit::SetTempoMap { points } => {
                self.tempo_points = points;
                self.clock.take();
            }
            SequenceEdit::SetBeatSynth { voice, synth } => {
                self.instruments.insert(voice, Instrument::Synth { synth });
            }
            SequenceEdit::SetInstrument { voice, instrument } => {
                self.instruments
                    .insert(voice, Instrument::Layers { layers: instrument });
            }
            SequenceEdit::SetBeatSampleControls { voice, options } => {
                let Some(Instrument::Sample { source, .. }) = self.instruments.get_mut(&voice)
                else {
                    return Err(
                        "voice has no embedded sample; attach a local audio file first".into(),
                    );
                };
                source.set_controls(options)?;
            }
            SequenceEdit::ResetBeatInstrument { voice } => {
                self.instruments.remove(&voice);
            }
            SequenceEdit::AddPattern { id, name, bars } => {
                self.patterns.push(Pattern {
                    name: name.unwrap_or_else(|| id.clone()),
                    id,
                    bars: bars.unwrap_or(1),
                    notes: Vec::new(),
                    take_ticks: None,
                });
            }
            SequenceEdit::SetPattern { id, name, bars } => {
                if name.is_none() && bars.is_none() {
                    return Err("set_pattern requires name or bars".into());
                }
                let index = self.pattern_index(&id)?;
                let pattern = &mut self.patterns[index];
                if let Some(name) = name {
                    pattern.name = name;
                }
                if let Some(bars) = bars {
                    if pattern.take_ticks.is_some() && bars != pattern.bars {
                        pattern.take_ticks = bars.checked_mul(SEQUENCE_TICKS_PER_BAR);
                    }
                    pattern.bars = bars;
                }
            }
            SequenceEdit::RemovePattern { id } => {
                let index = self.pattern_index(&id)?;
                if self
                    .placements
                    .iter()
                    .any(|placement| placement.pattern == id)
                {
                    return Err(format!("pattern {id:?} is in use by a placement"));
                }
                if let Some(arrangement) = self.inactive_pattern_use(&id) {
                    return Err(format!(
                        "pattern {id:?} is in use by arrangement {arrangement:?}"
                    ));
                }
                self.patterns.remove(index);
            }
            SequenceEdit::AddNote {
                pattern,
                id,
                voice,
                start,
                length,
                key,
                velocity,
                pan,
                cents,
                brightness,
            } => {
                let index = self.pattern_index(&pattern)?;
                self.patterns[index].notes.push(Note {
                    id,
                    voice,
                    start,
                    length: length.unwrap_or(24),
                    key: key.unwrap_or(60),
                    velocity: velocity.unwrap_or(0.78),
                    pan: pan.unwrap_or(0.0),
                    cents: cents.unwrap_or(0.0),
                    brightness: brightness.unwrap_or(0.0),
                });
            }
            SequenceEdit::SetNote {
                pattern,
                id,
                voice,
                start,
                length,
                key,
                velocity,
                pan,
                cents,
                brightness,
            } => {
                if voice.is_none()
                    && start.is_none()
                    && length.is_none()
                    && key.is_none()
                    && velocity.is_none()
                    && pan.is_none()
                    && cents.is_none()
                    && brightness.is_none()
                {
                    return Err("set_note requires at least one note property".into());
                }
                let index = self.pattern_index(&pattern)?;
                let note = self.patterns[index]
                    .notes
                    .iter_mut()
                    .find(|note| note.id == id)
                    .ok_or_else(|| format!("unknown note {id:?}"))?;
                if let Some(value) = voice {
                    note.voice = value;
                }
                if let Some(value) = start {
                    note.start = value;
                }
                if let Some(value) = length {
                    note.length = value;
                }
                if let Some(value) = key {
                    note.key = value;
                }
                if let Some(value) = velocity {
                    note.velocity = value;
                }
                if let Some(value) = pan {
                    note.pan = value;
                }
                if let Some(value) = cents {
                    note.cents = value;
                }
                if let Some(value) = brightness {
                    note.brightness = value;
                }
            }
            SequenceEdit::NoteTool {
                pattern,
                notes,
                tool,
            } => {
                let report = self.apply_note_tool(&pattern, &notes, tool)?;
                if tool.is_cut() && !report.has_changes() {
                    return Err("The selected note tool would make no changes".into());
                }
                if tool.groups_by_onset() && !report.has_chords() {
                    return Err(
                        "Selection contains no simultaneous chord groups to arpeggiate".into(),
                    );
                }
            }
            SequenceEdit::RemoveNote { pattern, id } => {
                let index = self.pattern_index(&pattern)?;
                let notes = &mut self.patterns[index].notes;
                let index = notes
                    .iter()
                    .position(|note| note.id == id)
                    .ok_or_else(|| format!("unknown note {id:?}"))?;
                notes.remove(index);
            }
            SequenceEdit::PlacePattern {
                id,
                pattern,
                start,
                track,
                muted,
                offset,
                length,
            } => {
                self.placements.push(Placement {
                    id,
                    pattern,
                    track: track.unwrap_or(0),
                    start,
                    muted: muted.unwrap_or(false),
                    offset: offset.unwrap_or(0),
                    length,
                    continuity: None,
                });
            }
            SequenceEdit::SetPlacement {
                id,
                pattern,
                start,
                track,
                muted,
                offset,
                length,
                full_length,
            } => {
                if full_length && length.is_some() {
                    return Err("choose either a placement length or full source length".into());
                }
                if pattern.is_none()
                    && start.is_none()
                    && track.is_none()
                    && muted.is_none()
                    && offset.is_none()
                    && length.is_none()
                    && !full_length
                {
                    return Err("set_placement requires at least one placement property".into());
                }
                let index = self.placement_index(&id)?;
                let placement = &mut self.placements[index];
                if pattern
                    .as_ref()
                    .is_some_and(|value| value != &placement.pattern)
                    || start.is_some_and(|value| value != placement.start)
                    || track.is_some_and(|value| value != placement.track)
                    || offset.is_some_and(|value| value != placement.offset)
                    || length.is_some_and(|value| Some(value) != placement.length)
                    || (full_length && placement.length.is_some())
                {
                    placement.continuity = None;
                }
                if let Some(value) = pattern {
                    placement.pattern = value;
                }
                if let Some(value) = start {
                    placement.start = value;
                }
                if let Some(value) = track {
                    placement.track = value;
                }
                if let Some(value) = muted {
                    placement.muted = value;
                }
                if let Some(value) = offset {
                    placement.offset = value;
                }
                if full_length {
                    placement.length = None;
                } else if length.is_some() {
                    placement.length = length;
                }
            }
            SequenceEdit::RemovePlacement { id } => {
                let index = self.placement_index(&id)?;
                self.placements.remove(index);
            }
            SequenceEdit::MakePatternUnique(edit) => self.make_pattern_unique(&edit)?,
            SequenceEdit::SplitPlacement { id, new_id, at } => {
                self.split_placement(&id, new_id, at)?;
            }
        }
        Ok(())
    }

    pub(super) fn inspect_clock(&self, rate: u32) -> Option<serde_json::Value> {
        if self.tempo_points.is_empty() {
            return None;
        }
        let end = self.end(rate).expect("validated sequencer");
        let clock = self.clock.get().expect("validated sequencer clock");
        Some(serde_json::json!({"end":end,"sections":clock.sections(rate)}))
    }

    pub(super) fn clock(&self, rate: u32) -> Result<&Clock, String> {
        self.end(rate)?;
        Ok(self.clock.get().expect("validated sequencer clock"))
    }

    /// Sample positions of the notes on the chosen tracks. A note has a key if
    /// its instrument plays a pitch. A sample with one key counts as a drum.
    pub(super) fn written_hits(
        &self,
        rate: u32,
        includes: impl Fn(u32) -> bool,
    ) -> Result<Vec<Hit>, String> {
        let sequence_end = self.end(rate)?;
        let mut keys = BTreeMap::<Voice, HashSet<u8>>::new();
        self.visit_notes(|event| {
            keys.entry(event.note.voice)
                .or_default()
                .insert(event.note.key);
            Ok(())
        })?;
        let mut hits = Vec::new();
        self.visit_notes(|event| {
            let voice = event.note.voice;
            let pitched = match self.instruments.get(&voice) {
                None => matches!(voice, Voice::Bass | Voice::Keys),
                Some(Instrument::Synth { .. }) => true,
                Some(Instrument::Sample { .. }) => keys[&voice].len() > 1,
                Some(Instrument::Layers { layers }) => layers.plays_keys(),
            };
            let (start, end, gate) = self.event_span(&event, sequence_end, rate);
            if includes(event.track) && start < end {
                hits.push(Hit {
                    frame: start,
                    length: end - start,
                    held: gate.min(end) - start,
                    key: pitched.then_some(event.note.key),
                });
            }
            Ok(())
        })?;
        Ok(hits)
    }

    /// Plays one key of a voice alone.
    pub(super) fn one_note(
        &self,
        pool: &WavePool,
        rate: u32,
        voice: &str,
        test: NoteTest,
    ) -> Result<PatternMixer, String> {
        let voice = Voice::parse(voice)?;
        let instrument = self.instruments.get(&voice);
        if instrument.is_none() && matches!(voice, Voice::Named(_)) {
            return Err(format!("project has no instrument {:?}", voice.name()));
        }
        if test.key > 127
            || !(0.0..=1.0).contains(&test.velocity)
            || !(0.001..=30.0).contains(&test.seconds)
        {
            return Err("a test note needs key 0 to 127, velocity 0 to 1 and 0.001 to 30 s".into());
        }
        let note = Note {
            id: "note".into(),
            voice,
            start: 0,
            length: 1,
            key: test.key,
            velocity: test.velocity,
            pan: 0.0,
            cents: test.cents,
            brightness: test.brightness,
        };
        let gate = ((test.seconds * f64::from(rate)).round() as u32).max(1);
        let stop = instrument.map_or(gate, |instrument| {
            instrument.end(0, gate, u32::MAX, &note, rate)
        });
        Ok(PatternMixer::new(vec![Event::new(
            0, stop, gate, &note, rate, instrument, pool,
        )?]))
    }

    fn sample(&self, tick: u32, rate: u32) -> u32 {
        self.clock
            .get()
            .expect("validated sequencer clock")
            .sample(tick, rate)
    }

    fn visit_patterns(
        &self,
        visit: impl FnMut(&Pattern, PlayedSpan) -> Result<(), String>,
    ) -> Result<(), String> {
        self.visit_layout(&self.placements, self.uses_implicit_pattern(), visit)
    }

    fn visit_layout(
        &self,
        placements: &[Placement],
        implicit: bool,
        mut visit: impl FnMut(&Pattern, PlayedSpan) -> Result<(), String>,
    ) -> Result<(), String> {
        if implicit {
            if let Some(pattern) = self.patterns.first() {
                visit(pattern, PlayedSpan::whole(pattern))?;
            }
        } else {
            self.visit_placement_spans(placements, &mut visit)?;
        }
        Ok(())
    }

    fn pattern_notes(
        &self,
        pattern: &Pattern,
        span: PlayedSpan,
        swung: bool,
        visit: &mut impl FnMut(ScheduledNote<'_>) -> Result<(), String>,
    ) -> Result<(), String> {
        for note in pattern.notes.iter().filter(|note| note.velocity > 0.0) {
            let delay = if swung && pattern.take_ticks.is_none() && note.start % 48 == 24 {
                (self.swing * 8.0).round() as u32
            } else {
                0
            };
            let local = note.start + delay;
            if span.trim && (note.start < span.offset || local >= span.offset + span.length) {
                continue;
            }
            let start = span.start + local - span.offset;
            let length = if span.trim {
                note.length.min(span.end() - start)
            } else {
                note.length
            };
            visit(ScheduledNote {
                note,
                start,
                length,
                track: span.track,
                clip_end: span.end(),
            })?;
        }
        Ok(())
    }

    fn selected_notes(
        &self,
        pattern: Option<&Pattern>,
        swung: bool,
        mut visit: impl FnMut(ScheduledNote<'_>) -> Result<(), String>,
    ) -> Result<(), String> {
        if let Some(pattern) = pattern {
            return self.pattern_notes(pattern, PlayedSpan::whole(pattern), swung, &mut visit);
        }
        self.visit_patterns(|pattern, span| {
            if !span.muted {
                self.pattern_notes(pattern, span, swung, &mut visit)?;
            }
            Ok(())
        })
    }

    fn visit_notes(
        &self,
        visit: impl FnMut(ScheduledNote<'_>) -> Result<(), String>,
    ) -> Result<(), String> {
        self.selected_notes(None, true, visit)
    }

    pub(super) fn stem_groups(&self) -> Result<StemGroups, String> {
        let mut voices = std::collections::BTreeSet::new();
        let mut tracks = std::collections::BTreeSet::new();
        self.visit_patterns(|pattern, span| {
            tracks.insert(span.track);
            voices.extend(pattern.notes.iter().map(|note| note.voice));
            Ok(())
        })?;
        Ok((voices, tracks))
    }

    pub(super) fn end(&self, rate: u32) -> Result<u32, String> {
        self.end
            .get_or_init(|| self.validate(rate))
            .as_ref()
            .copied()
            .map_err(Clone::clone)
    }

    fn validate(&self, rate: u32) -> Result<u32, String> {
        if !(10.0..=522.0).contains(&self.bpm) || !(0.0..=1.0).contains(&self.swing) {
            return Err("tempo must be 10 to 522 BPM and swing must be 0 to 1".into());
        }
        if self.clock.get().is_none() {
            let clock = Clock::new(self.bpm, &self.tempo_points)?;
            let _ = self.clock.set(clock);
        }
        if self.instruments.len() > SEQUENCE_MAX_INSTRUMENTS {
            return Err(format!(
                "audio sequence supports at most {SEQUENCE_MAX_INSTRUMENTS} instruments"
            ));
        }
        for (voice, instrument) in &self.instruments {
            instrument
                .validate()
                .map_err(|error| format!("instrument {:?}: {error}", voice.name()))?;
        }
        if self.patterns.len() > SEQUENCE_MAX_PATTERNS
            || self.placements.len() > SEQUENCE_MAX_PLACEMENTS
        {
            return Err(format!(
                "audio sequence supports at most {SEQUENCE_MAX_PATTERNS} patterns and {SEQUENCE_MAX_PLACEMENTS} placements"
            ));
        }
        let mut pattern_ids = HashSet::new();
        let mut note_count = 0;
        for pattern in &self.patterns {
            if !valid_layer_id(&pattern.id) || !pattern_ids.insert(&pattern.id) {
                return Err(format!("invalid or duplicate pattern ID {:?}", pattern.id));
            }
            validate_pattern_name(&pattern.name)?;
            if !(1..=SEQUENCE_MAX_BARS).contains(&pattern.bars) {
                return Err(format!("pattern bars must be 1 to {SEQUENCE_MAX_BARS}"));
            }
            if pattern.take_ticks.is_some_and(|ticks| {
                ticks == 0 || ticks.div_ceil(SEQUENCE_TICKS_PER_BAR) != pattern.bars
            }) {
                return Err("MIDI take duration must fit its displayed bars".into());
            }
            note_count += pattern.notes.len();
            if note_count > SEQUENCE_MAX_NOTES {
                return Err(format!(
                    "audio sequence exceeds the {SEQUENCE_MAX_NOTES} note limit"
                ));
            }
            let mut note_ids = HashSet::new();
            for note in &pattern.notes {
                if !valid_layer_id(&note.id) || !note_ids.insert(&note.id) {
                    return Err(format!("invalid or duplicate note ID {:?}", note.id));
                }
                if matches!(note.voice, Voice::Named(_))
                    && !self.instruments.contains_key(&note.voice)
                {
                    let names = Voice::BUILT_IN
                        .iter()
                        .chain(self.instruments.keys())
                        .map(Voice::name)
                        .collect::<std::collections::BTreeSet<_>>();
                    return Err(format!(
                        "note {:?} uses voice {:?}, which has no instrument. Define it with set_instrument, or use {}",
                        note.id,
                        note.voice.name(),
                        names.into_iter().collect::<Vec<_>>().join(", ")
                    ));
                }
                if note.length == 0
                    || note
                        .start
                        .checked_add(note.length)
                        .is_none_or(|end| end > pattern.ticks())
                    || note.key > 127
                    || !(0.0..=1.0).contains(&note.velocity)
                    || !(-1.0..=1.0).contains(&note.pan)
                    || !(-1_200.0..=1_200.0).contains(&note.cents)
                    || !(-1.0..=1.0).contains(&note.brightness)
                {
                    return Err(format!(
                        "note {:?} has invalid timing, key, velocity, pan, cents or brightness",
                        note.id
                    ));
                }
            }
        }
        self.validate_arrangements(rate)?;
        self.validate_layout(&self.placements, rate, self.uses_implicit_pattern())
    }

    fn validate_layout(
        &self,
        layout: &[Placement],
        rate: u32,
        implicit: bool,
    ) -> Result<u32, String> {
        if layout.len() > SEQUENCE_MAX_PLACEMENTS {
            return Err(format!(
                "Pattern arrangement exceeds {SEQUENCE_MAX_PLACEMENTS} placements"
            ));
        }
        let mut placements = HashSet::new();
        for placement in layout {
            if !valid_layer_id(&placement.id) || !placements.insert(&placement.id) {
                return Err(format!(
                    "invalid or duplicate placement ID {:?}",
                    placement.id
                ));
            }
            if placement.track >= TRACKS {
                return Err(format!("pattern track must be below {TRACKS}"));
            }
        }
        self.validate_continuities(layout)?;
        let mut end = 0;
        self.visit_layout(layout, implicit, |_, span| {
            let last = self.sample(span.end(), rate);
            if last > AUDIO_MAX_END {
                return Err(format!(
                    "pattern sequence exceeds {AUDIO_MAX_END} sample frames"
                ));
            }
            end = end.max(last);
            Ok(())
        })?;
        let mut events = 0;
        let mut work = 0;
        let mut voices = BTreeMap::<Voice, u64>::new();
        self.visit_layout(layout, implicit, |pattern, span| {
            if span.muted {
                return Ok(());
            }
            self.pattern_notes(pattern, span, true, &mut |event| {
                let (start, stop, _) = self.event_span(&event, end, rate);
                events += 1;
                let frames = u64::from(stop.saturating_sub(start));
                work += frames;
                *voices.entry(event.note.voice).or_default() += frames;
                if events > SEQUENCE_MAX_EXPANDED_EVENTS {
                    return Err(format!(
                        "the placed patterns play more than {SEQUENCE_MAX_EXPANDED_EVENTS} notes"
                    ));
                }
                if work > SEQUENCE_MAX_EVENT_FRAMES {
                    let (voice, frames) = voices
                        .iter()
                        .max_by_key(|(_, frames)| **frames)
                        .expect("a voice has work");
                    return Err(format!(
                        "all notes together sound for more than {} s. Voice {:?} alone has {} s. Use shorter notes, samples or t60 values",
                        SEQUENCE_MAX_EVENT_FRAMES / u64::from(rate),
                        voice.name(),
                        frames / u64::from(rate),
                    ));
                }
                Ok(())
            })
        })?;
        Ok(end)
    }

    fn event_span(
        &self,
        event: &ScheduledNote<'_>,
        sequence_end: u32,
        rate: u32,
    ) -> (u32, u32, u32) {
        let start = self.sample(event.start, rate);
        let gate = self.sample(event.start + event.length, rate);
        let clip = self.sample(event.clip_end, rate);
        let stop = self
            .instruments
            .get(&event.note.voice)
            .map_or(gate, |instrument| {
                instrument.end(start, gate, clip, event.note, rate)
            })
            .min(sequence_end);
        (start, stop, gate)
    }

    pub(super) fn mixer(
        &self,
        pool: &WavePool,
        rate: u32,
        from: u32,
        to: u32,
        mut includes: impl FnMut(Voice, u32) -> bool,
    ) -> Result<PatternMixer, String> {
        let sequence_end = self.end(rate)?;
        let mut events = Vec::new();
        self.visit_notes(|event| {
            if !includes(event.note.voice, event.track) {
                return Ok(());
            }
            let (start, end, gate) = self.event_span(&event, sequence_end, rate);
            if start < end && start < to && end > from {
                let sound = self.instruments.get(&event.note.voice);
                events.push(Event::new(start, end, gate, event.note, rate, sound, pool)?);
            }
            Ok(())
        })?;
        Ok(PatternMixer::new(events))
    }
}

/// Plays one key of an instrument that is written as JSON.
pub(super) fn one_note_of(
    instrument: &str,
    rate: u32,
    test: NoteTest,
) -> Result<PatternMixer, String> {
    let layers: LayeredInstrument =
        serde_json::from_str(instrument).map_err(|error| format!("instrument: {error}"))?;
    layers.validate()?;
    Sequence {
        instruments: BTreeMap::from([(Voice::Keys, Instrument::Layers { layers })]),
        ..Sequence::default()
    }
    .one_note(&WavePool::default(), rate, "keys", test)
}

#[cfg(test)]
mod tests_beats;

#[cfg(test)]
mod tests_layers;
#[cfg(test)]
mod tests_sampler;

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::WavDepth;

    fn pattern() -> Document {
        let mut doc = Document::new(32, 24).unwrap();
        doc.edit(&[
            json!({"op":"add_pattern","id":"drums","name":"Drums"}),
            json!({"op":"add_note","pattern":"drums","id":"hit","voice":"snare","start":24}),
        ])
        .unwrap();
        doc
    }

    fn float_mix(doc: &Document, start: Option<u32>, end: Option<u32>) -> Vec<u8> {
        doc.bounce_wav_with_depth(start, end, WavDepth::Float32)
            .unwrap()[56..]
            .to_vec()
    }

    #[test]
    fn sequence_auditions_first_pattern_and_preserves_native_inspection() {
        let mut doc = pattern();
        let state = doc.inspect();
        let audio = &state["audio"];
        assert_eq!(audio["sample_rate"], 48000);
        assert_eq!(audio["sequence"]["bpm"], 120.0);
        assert_eq!(audio["sequence"]["swing"], 0.0);
        assert_eq!(audio["sequence"]["patterns"][0]["bars"], 1);
        assert_eq!(
            audio["sequence"]["patterns"][0]["notes"][0],
            json!({"id":"hit","voice":"snare","start":24,"length":24,"key":60,"velocity":0.78,"pan":0.0})
        );
        doc.edit(&[
            json!({"op":"add_pattern","id":"other","bars":2}),
            json!({"op":"add_note","pattern":"other","id":"hit","voice":"keys","start":0,"pan":1}),
        ])
        .unwrap();
        let rendered = float_mix(&doc, None, None);
        assert_eq!(rendered.len(), 96_000 * 8);
        assert!(rendered[..6000 * 8].iter().all(|byte| *byte == 0));
        assert!(rendered[6000 * 8..12000 * 8].iter().any(|byte| *byte != 0));
        assert!(rendered[12000 * 8..].iter().all(|byte| *byte == 0));
        let reopened: Document =
            serde_json::from_value(serde_json::to_value(&doc).unwrap()).unwrap();
        assert_eq!(reopened.inspect(), doc.inspect());
        assert_eq!(
            float_mix(&reopened, Some(5989), Some(12255)),
            rendered[5989 * 8..12255 * 8]
        );
    }

    #[test]
    fn swing_is_pattern_local_and_note_gate_extends_past_a_placement() {
        let mut doc = pattern();
        doc.edit(&[
            json!({"op":"set_tempo","swing":1}),
            json!({"op":"set_note","pattern":"drums","id":"hit","voice":"bass","start":360,"length":24,"pan":-1}),
            json!({"op":"place_pattern","id":"first","pattern":"drums","start":1}),
            json!({"op":"place_pattern","id":"tail","pattern":"drums","start":385,"muted":true}),
        ]).unwrap();
        let audio = doc.audio.as_ref().unwrap();
        let sequence = audio.sequence.as_ref().unwrap();
        let mut schedule = Vec::new();
        sequence
            .visit_notes(|note| {
                schedule.push((note.start, note.length));
                Ok(())
            })
            .unwrap();
        assert_eq!(schedule, [(369, 24)]);
        let byte_shape = float_mix(&doc, Some(91_999), Some(98_251));
        assert!(byte_shape[..251 * 8].iter().all(|byte| *byte == 0));
        let enters_next_pattern = (96_250 - 91_999) * 8;
        assert!(
            byte_shape[enters_next_pattern..]
                .iter()
                .any(|byte| *byte != 0)
        );
        assert!(
            byte_shape
                .chunks_exact(8)
                .all(|samples| samples[4..] == [0; 4])
        );
        assert_eq!(sequence.end(audio.sample_rate).unwrap(), 192_250);

        doc.edit(&[json!({"op":"remove_placement","id":"tail"})])
            .unwrap();
        assert_eq!(float_mix(&doc, None, None).len(), 96_250 * 8);
        assert!(
            float_mix(&doc, Some(96_250), Some(98_251))
                .iter()
                .all(|byte| *byte == 0)
        );
    }

    #[test]
    fn patterns_mix_additively_and_share_wav_aiff_and_video_audio() {
        let mut doc = pattern();
        doc.edit(&[
            json!({"op":"set_timeline","fps":24,"frames":48}),
            json!({"op":"add_note","pattern":"drums","id":"hat","voice":"hat","start":24,"pan":-0.5}),
            json!({"op":"add_note","pattern":"drums","id":"kick","voice":"kick","start":24}),
            json!({"op":"place_pattern","id":"first","pattern":"drums","start":0}),
        ]).unwrap();
        let single = float_mix(&doc, Some(6000), Some(12000));
        doc.edit(&[
            json!({"op":"place_pattern","id":"double","pattern":"drums","start":0,"track":2}),
        ])
        .unwrap();
        let double = float_mix(&doc, Some(6000), Some(12000));
        for (a, b) in single.chunks_exact(4).zip(double.chunks_exact(4)) {
            assert!(
                (2.0 * f32::from_le_bytes(a.try_into().unwrap())
                    - f32::from_le_bytes(b.try_into().unwrap()))
                .abs()
                    < 1e-6
            );
        }
        let aiff = doc
            .bounce_aiff_with_depth(Some(6000), Some(12000), WavDepth::Float32)
            .unwrap();
        for (a, b) in aiff[84..].chunks_exact(4).zip(double.chunks_exact(4)) {
            assert_eq!(a.iter().rev().copied().collect::<Vec<_>>(), b);
        }
        let range = doc.video_audio_range(Some(3), Some(5)).unwrap();
        assert_eq!((range.start, range.end), (6000, 12000));
        assert_eq!(float_mix(&doc, Some(range.start), Some(range.end)), double);
        assert!(doc.export_otio().unwrap_err().contains("audio patterns"));
        assert!(doc.export_fcpxml().unwrap_err().contains("audio patterns"));
    }

    #[test]
    fn sequence_validation_rolls_back_invalid_bounds_and_preserves_legacy_audio_rate() {
        let source = crate::audio::tests::tone(2, 44_100, 960);
        let mut doc = Document::from_wav(&source, "clip").unwrap();
        assert!(doc.inspect()["audio"].get("sequence").is_none());
        doc.edit(&[
            json!({"op":"add_pattern","id":"song"}),
            json!({"op":"add_note","pattern":"song","id":"key","voice":"keys","start":0,"length":384}),
            json!({"op":"place_pattern","id":"place","pattern":"song","start":1}),
        ]).unwrap();
        assert_eq!(doc.inspect()["audio"]["sample_rate"], 44100);
        assert_eq!(float_mix(&doc, None, None).len(), 88_430 * 8);
        let state = doc.inspect();
        for edit in [
            json!({"op":"remove_pattern","id":"song"}),
            json!({"op":"set_tempo","bpm":523}),
            json!({"op":"set_tempo","swing":null}),
            json!({"op":"set_pattern","id":"song","bars":0}),
            json!({"op":"set_note","pattern":"song","id":"key","start":1}),
            json!({"op":"set_note","pattern":"song","id":"key","velocity":1.1}),
            json!({"op":"set_note","pattern":"song","id":"key","voice":"unknown"}),
            json!({"op":"set_note","pattern":"song","id":"key","key":128}),
            json!({"op":"set_placement","id":"place","start":4294967295_u32}),
            json!({"op":"set_placement","id":"place","track":16}),
            json!({"op":"set_placement","id":"place","pattern":"absent"}),
        ] {
            assert!(
                doc.edit(&[json!({"op":"set_tempo","bpm":122}), edit.clone()])
                    .is_err(),
                "{edit}"
            );
            assert_eq!(doc.inspect(), state);
        }
        let mut bad = serde_json::to_value(&doc).unwrap();
        bad["audio"]["sequence"]["patterns"][0]["notes"][0]["length"] = json!(1000);
        assert!(serde_json::from_value::<Document>(bad).is_err());
    }

    #[test]
    fn repeating_a_pattern_preserves_drum_noise_at_absolute_grid_offsets() {
        let mut doc = pattern();
        doc.edit(&[
            json!({"op":"add_note","pattern":"drums","id":"hat","voice":"hat","start":144}),
            json!({"op":"place_pattern","id":"first","pattern":"drums","start":0}),
            json!({"op":"place_pattern","id":"next","pattern":"drums","start":384}),
        ])
        .unwrap();
        let output = float_mix(&doc, None, None);
        assert_eq!(output.len(), 192_000 * 8);
        let (first, next) = output.split_at(96_000 * 8);
        assert!(first.iter().any(|byte| *byte != 0));
        assert_eq!(first, next);
    }

    #[test]
    fn expanded_pattern_sample_budget_is_validated_before_playback() {
        let mut sequence = Sequence::default();
        let notes = (0..2_700)
            .map(|index| Note {
                id: format!("note-{index}"),
                voice: Voice::Bass,
                start: 0,
                length: 6_144,
                key: 60,
                velocity: 1.0,
                pan: 0.0,
                cents: 0.0,
                brightness: 0.0,
            })
            .collect();
        sequence.patterns.push(Pattern {
            id: "song".into(),
            name: "Song".into(),
            bars: 16,
            notes,
            take_ticks: None,
        });
        assert!(
            sequence
                .end(48_000)
                .unwrap_err()
                .contains("Voice \"bass\" alone has")
        );
    }
}
