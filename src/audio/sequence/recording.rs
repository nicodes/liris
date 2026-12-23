//! Timestamped live MIDI messages as one native, editable take.
use std::io::{BufRead, BufReader, Read};

use serde::{Deserialize, Serialize};

use super::{
    Audio, Clock, Document, Note, Pattern, Placement, SEQUENCE_MAX_BARS, SEQUENCE_TICKS_PER_BAR,
    Sequence, TRACKS, TempoPoint, midi_import::parser::capture_notes, valid_layer_id,
};
use crate::audio::{AUDIO_MAX_END, RECORDING_MAX_SECONDS};

pub const MIDI_CAPTURE_MAX_EVENTS: usize = 8192;
const MAX_LINE_BYTES: usize = 192;
pub const MIDI_CAPTURE_MAX_BYTES: usize = (MIDI_CAPTURE_MAX_EVENTS + 1) * MAX_LINE_BYTES;

#[derive(Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
enum Record {
    Message { frame: u32, data: Vec<u8> },
    Stop { frame: u32 },
    Cancel,
}

/// Validated note input in arrival order, ending with an explicit stop.
#[derive(Clone)]
pub struct MidiCapture {
    messages: Vec<(u32, Vec<u8>)>,
    stop: u32,
}

impl MidiCapture {
    /// Writes a stopped take as replayable newline-delimited channel messages.
    pub fn write(&self, mut writer: impl std::io::Write) -> Result<(), String> {
        for (frame, data) in &self.messages {
            serde_json::to_writer(
                &mut writer,
                &Record::Message {
                    frame: *frame,
                    data: data.clone(),
                },
            )
            .map_err(|error| error.to_string())?;
            writer.write_all(b"\n").map_err(|error| error.to_string())?;
        }
        serde_json::to_writer(&mut writer, &Record::Stop { frame: self.stop })
            .map_err(|error| error.to_string())?;
        writer.write_all(b"\n").map_err(|error| error.to_string())
    }

    /// Reads bounded newline-delimited JSON. A cancel record returns no take.
    pub fn read(reader: impl Read) -> Result<Option<Self>, String> {
        let mut input = BufReader::new(reader);
        let mut messages = Vec::new();
        let mut line = Vec::new();
        let mut previous = 0;
        loop {
            line.clear();
            let bytes = input
                .by_ref()
                .take(MAX_LINE_BYTES as u64 + 1)
                .read_until(b'\n', &mut line)
                .map_err(|error| format!("Cannot read the MIDI capture stream: {error}"))?;
            if bytes == 0 {
                return Err("MIDI capture ended without a stop or cancel record".into());
            }
            if bytes > MAX_LINE_BYTES {
                return Err(format!(
                    "MIDI capture records cannot exceed {MAX_LINE_BYTES} bytes"
                ));
            }
            let record: Record = serde_json::from_slice(&line)
                .map_err(|error| format!("Invalid MIDI capture record: {error}"))?;
            let frame = match &record {
                Record::Cancel => return Ok(None),
                Record::Message { frame, .. } | Record::Stop { frame } => *frame,
            };
            if frame < previous || frame > RECORDING_MAX_SECONDS * 48_000 {
                return Err(
                    "MIDI capture frames must be nondecreasing and within the take duration limit"
                        .into(),
                );
            }
            previous = frame;
            match record {
                Record::Message { frame, data } => {
                    if !(2..=3).contains(&data.len()) || messages.len() >= MIDI_CAPTURE_MAX_EVENTS {
                        return Err(format!(
                            "MIDI capture requires 2- or 3-byte channel messages and at most {MIDI_CAPTURE_MAX_EVENTS} events"
                        ));
                    }
                    messages.push((frame, data));
                }
                Record::Stop { frame } if frame > 0 => {
                    return Ok(Some(Self {
                        messages,
                        stop: frame,
                    }));
                }
                Record::Stop { .. } => {
                    return Err("MIDI capture requires a positive stop frame".into());
                }
                Record::Cancel => unreachable!("handled before frame validation"),
            }
        }
    }
}

/// Prepared native phrase and placement from a capture-time project clock.
pub struct MidiRecording {
    pattern: Pattern,
    placement: Placement,
    warnings: Vec<&'static str>,
    clock: (u32, f64, Vec<TempoPoint>),
}

impl MidiRecording {
    pub fn warnings(&self) -> &[&'static str] {
        &self.warnings
    }
}

impl Document {
    /// Existing project sample rate and sequencer tempo, or Audio defaults.
    pub fn recording_clock(&self) -> (u32, f64) {
        self.audio.as_ref().map_or((48_000, 120.0), |audio| {
            let bpm = audio
                .sequence
                .as_ref()
                .map_or(120.0, |sequence| sequence.bpm);
            (audio.sample_rate, bpm)
        })
    }

    fn recording_tempo_points(&self) -> &[TempoPoint] {
        self.audio
            .as_ref()
            .and_then(|audio| audio.sequence.as_ref())
            .map_or(&[], |sequence| sequence.tempo_points.as_slice())
    }

    pub(crate) fn prepare_midi_take(
        &self,
        id: &str,
        capture: MidiCapture,
        start: u32,
        track: u32,
    ) -> Result<MidiRecording, String> {
        if !valid_layer_id(id) || track >= TRACKS || start >= AUDIO_MAX_END {
            return Err(
                "MIDI take requires a valid ID, supported start sample, and track from 0 to 15"
                    .into(),
            );
        }
        let (rate, bpm) = self.recording_clock();
        let points = self.recording_tempo_points();
        let clock = Clock::new(bpm, points)?;
        let start_tick = clock.tick(start, rate);
        let tick = |frame: u32| {
            if points.is_empty() {
                clock.tick(frame, rate)
            } else {
                clock
                    .tick(start.saturating_add(frame), rate)
                    .saturating_sub(start_tick)
            }
        };
        let stop = tick(capture.stop).max(1);
        if capture.stop > rate * RECORDING_MAX_SECONDS
            || stop > SEQUENCE_MAX_BARS * SEQUENCE_TICKS_PER_BAR
        {
            return Err(format!(
                "MIDI take exceeds {RECORDING_MAX_SECONDS} seconds or {SEQUENCE_MAX_BARS} bars"
            ));
        }
        let messages = capture
            .messages
            .iter()
            .map(|(frame, data)| (tick(*frame), data.as_slice()));
        let (notes, warnings) = capture_notes(messages, stop)?;
        let notes = notes
            .into_iter()
            .enumerate()
            .map(|(i, note)| {
                let start = note.start.min(stop - 1);
                Note {
                    id: format!("note-{}", i + 1),
                    voice: note.voice,
                    start,
                    length: note.end.min(stop).saturating_sub(start).max(1),
                    key: note.key,
                    velocity: f64::from(note.velocity) / 127.0,
                    pan: 0.0,
                    cents: 0.0,
                    brightness: 0.0,
                }
            })
            .collect();
        Ok(MidiRecording {
            pattern: Pattern {
                id: id.into(),
                name: id.into(),
                bars: stop.div_ceil(SEQUENCE_TICKS_PER_BAR),
                notes,
                take_ticks: Some(stop),
            },
            placement: Placement {
                id: id.into(),
                pattern: id.into(),
                start: start_tick,
                track,
                muted: false,
                offset: 0,
                length: None,
                continuity: None,
            },
            warnings,
            clock: (rate, bpm, points.to_vec()),
        })
    }

    pub(crate) fn apply_midi_take(&mut self, take: MidiRecording) -> Result<(), String> {
        let clock = self.recording_clock();
        if clock != (take.clock.0, take.clock.1) || self.recording_tempo_points() != take.clock.2 {
            return Err(
                "MIDI recording requires the same project sample rate and tempo map as capture"
                    .into(),
            );
        }
        let (rate, _) = clock;
        let audio = self.audio.get_or_insert_with(|| Audio::new(rate));
        let sequence = audio.sequence.get_or_insert_with(Sequence::default);
        sequence.end.take();
        if sequence.uses_implicit_pattern()
            && let Some(first) = sequence.patterns.first()
        {
            let id = (1..)
                .map(|index| format!("take-previous-{index}"))
                .find(|id| *id != take.placement.id)
                .expect("unlimited placement IDs");
            sequence.placements.push(Placement {
                id,
                pattern: first.id.clone(),
                start: 0,
                track: 0,
                muted: false,
                offset: 0,
                length: None,
                continuity: None,
            });
        }
        sequence.patterns.push(take.pattern);
        sequence.placements.push(take.placement);
        sequence.end(rate)?;
        Ok(())
    }

    /// Auditions the take alone with the same clock and note renderer as a saved recording.
    pub fn preview_midi_take(&self, capture: MidiCapture) -> Result<Vec<u8>, String> {
        let (rate, bpm) = self.recording_clock();
        let mut audition = Document::new(1920, 1080)?;
        audition.audio_assets = self.audio_assets.clone();
        audition.audio = Some(Audio::new(rate));
        let instruments = self
            .audio
            .as_ref()
            .and_then(|audio| audio.sequence.as_ref())
            .map(|sequence| sequence.instruments.clone())
            .unwrap_or_default();
        audition.audio.as_mut().expect("audio session").sequence = Some(Sequence {
            bpm,
            tempo_points: self.recording_tempo_points().to_vec(),
            instruments,
            ..Default::default()
        });
        let take = audition.prepare_midi_take("preview-take", capture, 0, 0)?;
        audition.apply_midi_take(take)?;
        audition.bounce_wav(None, None)
    }
}

impl Sequence {
    pub(super) fn split_take(&mut self, id: &str, new_id: String, at: u32) -> Result<(), String> {
        let index = self.placement_index(id)?;
        let placement = &self.placements[index];
        if placement.offset > 0 || placement.length.is_some() {
            return Err("reset the MIDI take trim before splitting it".into());
        }
        let pattern_index = self.pattern_index(&placement.pattern)?;
        let pattern = &self.patterns[pattern_index];
        let total = pattern
            .take_ticks
            .ok_or("only recorded MIDI takes support splitting")?;
        let offset = at
            .checked_sub(placement.start)
            .filter(|&tick| tick > 0 && tick < total)
            .ok_or("split tick must be strictly inside the MIDI take")?;
        if !valid_layer_id(&new_id)
            || self.patterns.iter().any(|p| p.id == new_id)
            || self.placements.iter().any(|p| p.id == new_id)
        {
            return Err("split requires a valid unused MIDI take ID".into());
        }
        let shared = self
            .placements
            .iter()
            .filter(|item| item.pattern == pattern.id)
            .count()
            > 1
            || self.inactive_pattern_use(&pattern.id).is_some();
        let left_id = if shared {
            (1..)
                .map(|n| format!("split-take-{n}"))
                .find(|id| *id != new_id && self.patterns.iter().all(|p| p.id != *id))
                .expect("unlimited pattern IDs")
        } else {
            pattern.id.clone()
        };
        let left = take_region(pattern, left_id, 0, offset);
        let right = take_region(pattern, new_id.clone(), offset, total);
        let mut right_placement = placement.clone();
        right_placement.id = new_id.clone();
        right_placement.pattern = new_id;
        right_placement.start = at;
        self.placements[index].pattern = left.id.clone();
        self.placements.insert(index + 1, right_placement);
        if shared {
            self.patterns.push(left);
        } else {
            self.patterns[pattern_index] = left;
        }
        self.patterns.push(right);
        Ok(())
    }
}

fn take_region(pattern: &Pattern, id: String, from: u32, to: u32) -> Pattern {
    let notes = pattern
        .notes
        .iter()
        .filter_map(|note| {
            let start = note.start.max(from);
            let end = (note.start + note.length).min(to);
            (start < end).then(|| Note {
                start: start - from,
                length: end - start,
                ..note.clone()
            })
        })
        .collect();
    let duration = to - from;
    Pattern {
        id,
        name: pattern.name.clone(),
        bars: duration.div_ceil(SEQUENCE_TICKS_PER_BAR),
        notes,
        take_ticks: Some(duration),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn take() -> &'static [u8] {
        br#"{"type":"message","frame":0,"data":[144,60,100]}
{"type":"message","frame":6000,"data":[176,64,127]}
{"type":"message","frame":12000,"data":[128,60,0]}
{"type":"message","frame":18000,"data":[144,64,80]}
{"type":"stop","frame":30000}
"#
    }

    #[test]
    fn recorded_midi_captures_sustain_stops_held_notes_and_preserves_swingless_ticks() {
        let mut doc = Document::new(8, 8).unwrap();
        doc.edit(&[json!({"op":"set_tempo","bpm":120,"swing":1})])
            .unwrap();
        let capture = MidiCapture::read(take()).unwrap().unwrap();
        let mut recovery = Vec::new();
        capture.write(&mut recovery).unwrap();
        let capture = MidiCapture::read(&recovery[..]).unwrap().unwrap();
        let recording = doc.prepare_midi_take("take", capture, 12_000, 2).unwrap();
        assert!(!recording.warnings().is_empty());
        doc.apply_midi_take(recording).unwrap();
        let state = doc.inspect();
        let sequence = &state["audio"]["sequence"];
        assert_eq!(sequence["placements"][0]["start"], 48);
        assert_eq!(sequence["placements"][0]["track"], 2);
        assert_eq!(sequence["patterns"][0]["take_ticks"], 120);
        assert_eq!(sequence["patterns"][0]["notes"][0]["length"], 120);
        assert_eq!(sequence["patterns"][0]["notes"][1]["length"], 48);
        let mut starts = Vec::new();
        doc.audio
            .as_ref()
            .unwrap()
            .sequence
            .as_ref()
            .unwrap()
            .visit_notes(|event| {
                starts.push(event.start);
                Ok(())
            })
            .unwrap();
        assert_eq!(starts, [48, 120]);
    }

    #[test]
    fn capture_requires_ordered_events_and_explicit_stop_or_cancel() {
        for malformed in [
            br#"{"type":"message","frame":50,"data":[144,60,100]}"#.as_slice(),
            br#"{"type":"message","frame":50,"data":[144,60,100]}
{"type":"stop","frame":49}"#,
            br#"{"type":"stop","frame":0}"#,
        ] {
            assert!(MidiCapture::read(malformed).is_err());
        }
        assert!(
            MidiCapture::read(br#"{"type":"cancel"}"#.as_slice())
                .unwrap()
                .is_none()
        );
        let capture = MidiCapture::read(
            br#"{"type":"message","frame":1,"data":[248,60,127]}
{"type":"stop","frame":200}
"#
            .as_slice(),
        )
        .unwrap()
        .unwrap();
        assert!(
            Document::new(8, 8)
                .unwrap()
                .prepare_midi_take("take", capture, 0, 0)
                .is_err()
        );
    }
}
