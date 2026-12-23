//! Standard MIDI import as native note patterns and placements.

use std::collections::{BTreeMap, HashSet};

use serde::Serialize;

use super::{
    Audio, Clock, Document, Note, Pattern, Placement, SEQUENCE_MAX_BARS, SEQUENCE_MAX_NOTES,
    SEQUENCE_MAX_PATTERNS, SEQUENCE_TICKS_PER_BAR, SEQUENCE_TICKS_PER_QUARTER, TRACKS, TempoPoint,
    Voice, valid_layer_id,
};

pub(super) mod parser;

/// Maximum accepted Standard MIDI input size.
pub const MIDI_IMPORT_MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_PATTERN_TICKS: u32 = SEQUENCE_MAX_BARS * SEQUENCE_TICKS_PER_BAR;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum MidiSplitMode {
    #[default]
    Track,
    Channel,
    Single,
}

#[derive(Clone, Debug, Serialize)]
pub struct MidiImportSummary {
    pub format: u16,
    pub ppq: u16,
    pub bpm: f64,
    pub tempo_points: usize,
    pub notes: usize,
    pub groups: usize,
    pub patterns: usize,
    pub duration_ticks: u32,
    pub group_summaries: Vec<MidiImportGroup>,
    pub warnings: Vec<&'static str>,
}

#[derive(Clone, Debug, Serialize)]
pub struct MidiImportGroup {
    pub name: String,
    pub track: u32,
    pub notes: usize,
    pub patterns: usize,
}

struct ImportedPattern {
    name: String,
    bars: u32,
    notes: Vec<Note>,
    track: u32,
    start: u32,
}

/// Prepared SMF input, including preview metadata and normalized editable notes.
pub struct MidiImport {
    summary: MidiImportSummary,
    tempo_points: Vec<TempoPoint>,
    patterns: Vec<ImportedPattern>,
}

impl MidiImport {
    pub fn new(bytes: &[u8], split: MidiSplitMode) -> Result<Self, String> {
        let parsed = parser::parse(bytes)?;
        let mut warnings = parsed.warnings;
        let notes = parsed.notes.len();
        let mut groups = BTreeMap::<usize, Vec<parser::RawNote>>::new();
        for note in parsed.notes {
            let group = match split {
                MidiSplitMode::Track => note.track,
                MidiSplitMode::Channel => usize::from(note.channel),
                MidiSplitMode::Single => 0,
            };
            groups.entry(group).or_default().push(note);
        }
        if groups.len() > TRACKS as usize {
            return Err(format!(
                "MIDI split exceeds the {TRACKS}-track limit; use a different split"
            ));
        }
        let mut summaries = Vec::with_capacity(groups.len());
        let mut patterns = Vec::new();
        let mut duration_ticks = 0;
        let mut unaligned = false;
        for (track, (index, notes)) in groups.into_iter().enumerate() {
            let name = match split {
                MidiSplitMode::Track => parsed.names[index].clone(),
                MidiSplitMode::Channel => format!("Channel {}", index + 1),
                MidiSplitMode::Single => "MIDI".to_owned(),
            };
            let track = track as u32;
            let note_count = notes.len();
            let mut windows = BTreeMap::<u32, Vec<Note>>::new();
            for (index, note) in notes.into_iter().enumerate() {
                let start = to_native_tick(note.start, parsed.ppq)?;
                let end = to_native_tick(note.end, parsed.ppq)?.max(
                    start
                        .checked_add(1)
                        .ok_or("MIDI note endpoint exceeds native tick range")?,
                );
                let length = end - start;
                if length > MAX_PATTERN_TICKS {
                    return Err(format!(
                        "a MIDI note exceeds the {SEQUENCE_MAX_BARS}-bar continuous gate limit"
                    ));
                }
                duration_ticks = duration_ticks.max(end);
                let chunk = start / MAX_PATTERN_TICKS * MAX_PATTERN_TICKS;
                // When a note crosses a normal 16-bar boundary, give it
                // an overlapping pattern window and keep a single exact gate.
                let needed = end.saturating_sub(MAX_PATTERN_TICKS).max(chunk);
                let bar = needed.div_ceil(SEQUENCE_TICKS_PER_BAR) * SEQUENCE_TICKS_PER_BAR;
                let window = if bar <= start {
                    bar
                } else {
                    unaligned = true;
                    needed
                };
                windows.entry(window).or_default().push(Note {
                    id: format!("note-{}", index + 1),
                    voice: note.voice,
                    start: start - window,
                    length,
                    key: note.key,
                    velocity: f64::from(note.velocity) / 127.0,
                    pan: 0.0,
                    cents: 0.0,
                    brightness: 0.0,
                });
            }
            let windows_count = windows.len();
            if patterns.len() + windows_count > SEQUENCE_MAX_PATTERNS {
                return Err(format!(
                    "MIDI split exceeds the {SEQUENCE_MAX_PATTERNS} pattern limit"
                ));
            }
            for (part, (start, notes)) in windows.into_iter().enumerate() {
                let name = if windows_count == 1 {
                    name.clone()
                } else {
                    part_name(&name, part + 1)
                };
                let bars = notes
                    .iter()
                    .map(|note| note.start + note.length)
                    .max()
                    .expect("nonempty window")
                    .div_ceil(SEQUENCE_TICKS_PER_BAR);
                patterns.push(ImportedPattern {
                    name,
                    bars,
                    notes,
                    track,
                    start,
                });
            }
            summaries.push(MidiImportGroup {
                name,
                track,
                notes: note_count,
                patterns: windows_count,
            });
        }
        if unaligned {
            warnings.push("A long note required an off-bar overlapping pattern to preserve its uninterrupted gate.");
        }
        let mut tempos = BTreeMap::new();
        let mut collapsed = false;
        for (tick, period) in parsed.tempos {
            let tick = to_native_tick(tick, parsed.ppq)?;
            let tempo = (60_000_000.0 / f64::from(period)).min(522.0);
            collapsed |= tempos.insert(tick, tempo).is_some();
        }
        if collapsed {
            warnings
                .push("Multiple tempo changes rounded to the same native tick; the last survived.");
        }
        let bpm = tempos
            .remove(&0)
            .expect("MIDI parser supplies the initial tempo");
        let mut previous = bpm;
        let tempo_points = tempos
            .into_iter()
            .filter_map(|(tick, bpm)| {
                let changed = previous != bpm;
                previous = bpm;
                changed.then_some(TempoPoint { tick, bpm })
            })
            .collect::<Vec<_>>();
        Clock::new(bpm, &tempo_points)?;
        Ok(Self {
            summary: MidiImportSummary {
                format: parsed.format,
                ppq: parsed.ppq,
                bpm,
                tempo_points: tempo_points.len(),
                notes,
                groups: summaries.len(),
                patterns: patterns.len(),
                duration_ticks,
                group_summaries: summaries,
                warnings,
            },
            tempo_points,
            patterns,
        })
    }

    pub fn summary(&self) -> &MidiImportSummary {
        &self.summary
    }
}

fn part_name(name: &str, part: usize) -> String {
    let suffix = format!(" ({part})");
    let mut end = name.len().min(256 - suffix.len());
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{suffix}", &name[..end])
}

fn to_native_tick(tick: u32, ppq: u16) -> Result<u32, String> {
    let ppq = u64::from(ppq);
    let round = |numerator: u64, denominator: u64| (numerator + denominator / 2) / denominator;
    let intermediate = round(u64::from(tick) * 960, ppq);
    let source = round(intermediate * ppq, 960);
    u32::try_from(round(source * u64::from(SEQUENCE_TICKS_PER_QUARTER), ppq))
        .map_err(|_| "MIDI exceeds the native tick range".into())
}

impl Document {
    /// Opens a Standard MIDI file as an editable Beats project.
    pub fn from_midi(bytes: &[u8], split: MidiSplitMode) -> Result<Self, String> {
        Self::from_midi_import(MidiImport::new(bytes, split)?)
    }

    /// Opens a previously parsed Standard MIDI file as a new project.
    pub fn from_midi_import(import: MidiImport) -> Result<Self, String> {
        let mut document = Self::new(1920, 1080)?;
        document.apply_midi(import, "midi", 0)?;
        Ok(document)
    }

    pub(crate) fn apply_midi(
        &mut self,
        import: MidiImport,
        id: &str,
        start: u32,
    ) -> Result<(), String> {
        if id.len() > 128 || !valid_layer_id(id) {
            return Err("MIDI placement prefix must be a valid ID of at most 128 bytes".into());
        }
        let sample_rate = self
            .audio
            .as_ref()
            .map_or(48_000, |audio| audio.sample_rate);
        let existing = self
            .audio
            .as_ref()
            .and_then(|audio| audio.sequence.as_ref());
        let mut sequence = existing.cloned().unwrap_or_default();
        sequence.end.take();
        if existing.is_none() {
            sequence.bpm = import.summary.bpm;
            sequence.tempo_points = import
                .tempo_points
                .into_iter()
                .map(|point| {
                    let tick = point
                        .tick
                        .checked_add(start)
                        .ok_or("MIDI tempo point exceeds the song tick range")?;
                    Ok(TempoPoint { tick, ..point })
                })
                .collect::<Result<Vec<_>, String>>()?;
            sequence.clock.take();
        }
        let imported_ids = (0..import.patterns.len())
            .map(|index| {
                if index == 0 {
                    id.to_owned()
                } else {
                    format!("{id}-{}", index + 1)
                }
            })
            .collect::<HashSet<_>>();
        if sequence.uses_implicit_pattern()
            && let Some(current) = sequence.patterns.first()
        {
            let placement_id = (1..)
                .map(|index| format!("midi-previous-{index}"))
                .find(|candidate| !imported_ids.contains(candidate))
                .expect("finite set of imported IDs");
            sequence.placements.push(Placement {
                id: placement_id,
                pattern: current.id.clone(),
                track: 0,
                start: 0,
                muted: false,
                offset: 0,
                length: None,
                continuity: None,
            });
        }
        for (index, pattern) in import.patterns.into_iter().enumerate() {
            let id = if index == 0 {
                id.to_owned()
            } else {
                format!("{id}-{}", index + 1)
            };
            let position = start
                .checked_add(pattern.start)
                .ok_or("MIDI placement tick range overflows")?;
            sequence.patterns.push(Pattern {
                id: id.clone(),
                name: pattern.name,
                bars: pattern.bars,
                notes: pattern.notes,
                take_ticks: None,
            });
            sequence.placements.push(Placement {
                id: id.clone(),
                pattern: id,
                track: pattern.track,
                start: position,
                muted: false,
                offset: 0,
                length: None,
                continuity: None,
            });
        }
        sequence.end(sample_rate)?;
        self.audio
            .get_or_insert_with(|| Audio::new(sample_rate))
            .sequence = Some(sequence);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn smf(format: u16, ppq: u16, tracks: &[&[u8]]) -> Vec<u8> {
        let mut out = b"MThd\x00\x00\x00\x06".to_vec();
        out.extend_from_slice(&format.to_be_bytes());
        out.extend_from_slice(&(tracks.len() as u16).to_be_bytes());
        out.extend_from_slice(&ppq.to_be_bytes());
        for track in tracks {
            out.extend_from_slice(b"MTrk");
            out.extend_from_slice(&(track.len() as u32).to_be_bytes());
            out.extend_from_slice(track);
        }
        out
    }

    #[test]
    fn midi_scale_preserves_reference_endpoint_rounding_and_minimum_length() {
        assert_eq!(to_native_tick(9, 1920).unwrap(), 1);
        assert_eq!(to_native_tick(11, 2000).unwrap(), 0);
        assert_eq!(to_native_tick(12, 2000).unwrap(), 1);
        let file = smf(0, 1920, &[b"\x09\x90\x3c\x40\x00\x3c\x00\x7f\xff\x2f\x00"]);
        let preview = MidiImport::new(&file, MidiSplitMode::Track).unwrap();
        assert_eq!(preview.summary().duration_ticks, 2);
        let doc = Document::from_midi_import(preview).unwrap();
        let state = doc.inspect();
        let note = &state["audio"]["sequence"]["patterns"][0]["notes"][0];
        assert_eq!(note["start"], 1);
        assert_eq!(note["length"], 1);
        assert_eq!(note["velocity"], 64.0 / 127.0);
    }

    #[test]
    fn midi_notes_use_fifo_running_status_and_retrigger_pedal_held_keys() {
        let overlap = smf(
            0,
            96,
            &[b"\x00\x90\x3c\x40\x0c\x3c\x60\x0c\x3c\x00\x0c\x3c\x00\x7f\xff\x2f\x00"],
        );
        let imported = MidiImport::new(&overlap, MidiSplitMode::Single).unwrap();
        assert_eq!(imported.summary().duration_ticks, 36);
        assert_eq!(
            imported.patterns[0]
                .notes
                .iter()
                .map(|note| (note.start, note.length))
                .collect::<Vec<_>>(),
            [(0, 24), (12, 24)]
        );
        let pedal=smf(0,96,&[b"\x00\x90\x3c\x40\x0a\xb0\x40\x7f\x0e\x80\x3c\x00\x18\x90\x3c\x50\x0a\x3c\x00\x72\xb0\x40\x00\x00\xff\x2f\x00"]);
        let imported = MidiImport::new(&pedal, MidiSplitMode::Track).unwrap();
        assert_eq!(
            imported.patterns[0]
                .notes
                .iter()
                .map(|note| (note.start, note.length))
                .collect::<Vec<_>>(),
            [(0, 48), (48, 124)]
        );
        assert_eq!(imported.summary().duration_ticks, 172);
    }

    #[test]
    fn midi_groups_preserve_note_roles_programs_raw_keys_and_names() {
        let tempo = b"\x00\xff\x51\x03\x06\x1a\x80\x00\xff\x58\x04\x04\x02\x18\x08\x00\xff\x2f\x00";
        let drums = b"\x00\xff\x03\x05Drums\x0c\x99\x24\x7f\x0c\x89\x24\x00\x00\xff\x2f\x00";
        let bass =
            b"\x00\xff\x03\x06Tone\t!\x00\xc2\x22\x10\x92\x20\x40\x10\x82\x20\x00\x00\xff\x2f\x00";
        let authored = b"\x00\xff\x03\x05Snare\x00\x90\x50\x44\x08\x80\x50\x00\x00\xff\x2f\x00";
        let file = smf(1, 96, &[tempo, drums, bass, authored]);
        let source = MidiImport::new(&file, MidiSplitMode::Track).unwrap();
        assert_eq!(source.summary().bpm, 150.0);
        assert_eq!(source.summary().notes, 3);
        assert_eq!(source.summary().groups, 3);
        assert_eq!(source.summary().group_summaries[1].name, "Tone!");
        let doc = Document::from_midi_import(source).unwrap();
        let info = doc.inspect();
        let patterns = &info["audio"]["sequence"]["patterns"];
        assert_eq!(patterns[0]["notes"][0]["voice"], "kick");
        assert_eq!(patterns[0]["notes"][0]["key"], 36);
        assert_eq!(patterns[1]["notes"][0]["voice"], "bass");
        assert_eq!(patterns[2]["notes"][0]["voice"], "snare");
        assert_eq!(patterns[2]["notes"][0]["key"], 80);
        let channel = MidiImport::new(&file, MidiSplitMode::Channel).unwrap();
        assert_eq!(channel.summary().group_summaries[0].name, "Channel 1");
        assert_eq!(channel.summary().group_summaries[2].name, "Channel 10");
        let single = MidiImport::new(&file, MidiSplitMode::Single).unwrap();
        assert_eq!(single.summary().groups, 1);
        assert_eq!(single.patterns[0].notes.len(), 3);
    }

    #[test]
    fn midi_placement_keeps_existing_audition_and_handles_long_crossing_notes() {
        // 6130 ticks to the first attack, then a 28-tick gate crossing bar 16.
        let file=smf(0,96,&[b"\xaf\x72\x90\x3c\x40\x1c\x80\x3c\x00\x18\x90\x3e\x40\x18\x80\x3e\x00\x00\xff\x2f\x00"]);
        let source = MidiImport::new(&file, MidiSplitMode::Track).unwrap();
        assert_eq!(source.summary().duration_ticks, 6206);
        assert_eq!(source.patterns[0].start, 384);
        assert_eq!(source.patterns[0].notes[0].start, 5746);
        assert_eq!(source.patterns[0].notes[0].length, 28);
        assert_eq!(source.patterns[1].start, 6144);
        let mut doc = Document::new(20, 20).unwrap();
        doc.edit(&[
            json!({"op":"set_tempo","bpm":123,"swing":0.2}),
            json!({"op":"add_pattern","id":"original"}),
            json!({"op":"add_note","pattern":"original","id":"a","voice":"kick","start":0}),
        ])
        .unwrap();
        let before = doc.bounce_wav(None, Some(4000)).unwrap();
        doc.apply_midi(source, "imported", 96).unwrap();
        let state = doc.inspect();
        let sequence = &state["audio"]["sequence"];
        assert_eq!(sequence["bpm"], 123.0);
        assert_eq!(sequence["swing"], 0.2);
        assert_eq!(sequence["placements"][0]["pattern"], "original");
        assert_eq!(sequence["placements"][1]["id"], "imported");
        assert_eq!(sequence["placements"][1]["start"], 480);
        assert_eq!(sequence["placements"][2]["id"], "imported-2");
        assert_eq!(doc.bounce_wav(None, Some(4000)).unwrap(), before);
        assert!(
            doc.apply_midi(
                MidiImport::new(&file, MidiSplitMode::Track).unwrap(),
                "imported",
                0
            )
            .is_err()
        );
        assert_eq!(doc.inspect(), state);
    }

    #[test]
    fn malformed_smf_tempo_and_timing_fail_and_dangling_notes_are_closed() {
        let events = b"\x00\x90\x3c\x40\x10\x80\x3c\x00\x00\xff\x2f\x00";
        let valid = smf(0, 96, &[events]);
        for length in 0..valid.len() {
            assert!(MidiImport::new(&valid[..length], MidiSplitMode::Track).is_err());
        }
        for file in [
            smf(2,96,&[events]),
            smf(0,0x8000,&[events]),
            smf(0,96,&[b"\x81\x80\x80\x80\x00\x90\x3c\x40"]),
            smf(0,96,&[b"\x00\x90\x3c\x80\x00\xff\x2f\x00"]),
            smf(0,96,&[b"\x00\x90\x3c\x40\x00\xff\x58\x04\x03\x02\x18\x08\x00\xff\x2f\x00"]),
            smf(0,96,&[b"\x00\xff\x51\x03\x07\xa1\x20\x00\x90\x3c\x40\x00\xff\x51\x03\x06\x1a\x80\x00\xff\x2f\x00"]),
        ] {
            assert!(MidiImport::new(&file,MidiSplitMode::Track).is_err());
        }
        let dangling = smf(0, 96, &[b"\x00\x90\x3c\x40\x10\xff\x2f\x00"]);
        let imported = MidiImport::new(&dangling, MidiSplitMode::Track).unwrap();
        assert_eq!(imported.summary().duration_ticks, 16);
        assert!(!imported.summary().warnings.is_empty());
    }
}
