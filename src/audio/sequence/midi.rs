//! Standard MIDI files from authored or played pattern timing.

use std::collections::BTreeMap;

use super::{Document, SEQUENCE_TICKS_PER_QUARTER, Voice};

/// Maximum encoded MIDI file size.
pub const MIDI_MAX_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum MidiTiming {
    #[default]
    Played,
    Written,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum MidiSplit {
    #[default]
    Voice,
    Single,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum MidiDrums {
    #[default]
    Gm,
    Authored,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MidiOptions<'a> {
    pub pattern: Option<&'a str>,
    pub timing: MidiTiming,
    pub split: MidiSplit,
    pub drums: MidiDrums,
}

#[derive(Clone, Copy)]
struct Instrument {
    channel: u8,
    key: Option<u8>,
    program: Option<u8>,
}

impl Voice {
    fn midi(self, drums: MidiDrums) -> Instrument {
        let (channel, key, program) = match (self, drums) {
            (Self::Kick, MidiDrums::Gm) => (9, Some(36), None),
            (Self::Snare, MidiDrums::Gm) => (9, Some(38), None),
            (Self::Hat, MidiDrums::Gm) => (9, Some(42), None),
            (Self::Bass, MidiDrums::Gm) => (1, None, Some(33)),
            (Self::Keys, MidiDrums::Gm) => (0, None, Some(0)),
            (Self::Kick, MidiDrums::Authored) => (0, None, None),
            (Self::Snare, MidiDrums::Authored) => (1, None, None),
            (Self::Hat, MidiDrums::Authored) => (2, None, None),
            (Self::Bass, MidiDrums::Authored) => (3, None, Some(33)),
            (Self::Keys, MidiDrums::Authored) => (4, None, Some(0)),
        };
        Instrument {
            channel,
            key,
            program,
        }
    }
}

#[derive(Clone, Copy)]
struct Message {
    tick: u32,
    on: bool,
    channel: u8,
    key: u8,
    velocity: u8,
}

impl Document {
    /// Exports editable note events as a Standard MIDI File.
    ///
    /// Overlapping notes with the same channel and key keep every authored
    /// event. Receivers may pair such Note Off messages differently.
    pub fn export_midi(&self, options: MidiOptions<'_>) -> Result<Vec<u8>, String> {
        self.export_midi_cancellable(options, || false)
    }

    /// Exports MIDI while checking for cancellation during event generation.
    pub fn export_midi_cancellable(
        &self,
        options: MidiOptions<'_>,
        mut is_cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        check(&mut is_cancelled)?;
        let audio = self.audio.as_ref().ok_or("document has no audio session")?;
        let sequence = audio
            .sequence
            .as_ref()
            .ok_or("document has no audio patterns")?;
        sequence.end(audio.sample_rate)?;
        let pattern = options
            .pattern
            .map(|id| {
                let index = sequence.pattern_index(id)?;
                Ok::<_, String>(&sequence.patterns[index])
            })
            .transpose()?;
        let mut last_tick = 0;
        if let Some(pattern) = pattern {
            last_tick = pattern.ticks();
        } else {
            sequence.visit_patterns(|pattern, start, _, _| {
                last_tick = last_tick.max(start + pattern.ticks());
                Ok(())
            })?;
        }
        let mut voices = BTreeMap::<Voice, Vec<Message>>::new();
        let mut count = 0usize;
        sequence.selected_notes(pattern, options.timing == MidiTiming::Played, |event| {
            if count.is_multiple_of(256) {
                check(&mut is_cancelled)?;
            }
            count += 1;
            let note = event.note;
            let instrument = note.voice.midi(options.drums);
            let key = instrument.key.unwrap_or(note.key);
            let velocity = (note.velocity * 127.0).round().clamp(1.0, 127.0) as u8;
            let messages = voices.entry(note.voice).or_default();
            messages.push(Message {
                tick: event.start,
                on: true,
                channel: instrument.channel,
                key,
                velocity,
            });
            let end = event.start + event.length;
            last_tick = last_tick.max(end);
            messages.push(Message {
                tick: end,
                on: false,
                channel: instrument.channel,
                key,
                velocity: 0,
            });
            Ok(())
        })?;
        if voices.is_empty() {
            return Err("MIDI export has no audible pattern notes".into());
        }
        let format: u16 = u16::from(options.split == MidiSplit::Voice);
        let tracks: u16 = if format == 1 {
            1 + voices.len() as u16
        } else {
            1
        };
        let mut out = b"MThd\x00\x00\x00\x06".to_vec();
        out.extend_from_slice(&format.to_be_bytes());
        out.extend_from_slice(&tracks.to_be_bytes());
        out.extend_from_slice(&(SEQUENCE_TICKS_PER_QUARTER as u16).to_be_bytes());
        let metadata = |track: &mut Vec<u8>| {
            let tempo = (60_000_000.0 / sequence.bpm).round() as u32;
            track.extend_from_slice(b"\x00\xff\x51\x03");
            track.extend_from_slice(&tempo.to_be_bytes()[1..]);
            track.extend_from_slice(b"\x00\xff\x58\x04\x04\x02\x18\x08");
        };
        if options.split == MidiSplit::Voice {
            let mut conductor = Vec::new();
            track_name(&mut conductor, "Tempo");
            metadata(&mut conductor);
            finish_track(&mut conductor, last_tick);
            append_track(&mut out, &conductor)?;
            for (voice, messages) in voices {
                let mut track = Vec::new();
                track_name(&mut track, voice.name());
                program_change(&mut track, voice.midi(options.drums));
                write_messages(&mut track, messages, last_tick, &mut is_cancelled)?;
                append_track(&mut out, &track)?;
            }
        } else {
            let mut track = Vec::new();
            track_name(&mut track, "Liris");
            metadata(&mut track);
            for voice in voices.keys() {
                program_change(&mut track, voice.midi(options.drums));
            }
            let messages = voices.into_values().flatten().collect();
            write_messages(&mut track, messages, last_tick, &mut is_cancelled)?;
            append_track(&mut out, &track)?;
        }
        check(&mut is_cancelled)?;
        Ok(out)
    }
}

fn check(cancelled: &mut impl FnMut() -> bool) -> Result<(), String> {
    if cancelled() {
        Err("MIDI export cancelled".into())
    } else {
        Ok(())
    }
}

fn write_messages(
    track: &mut Vec<u8>,
    mut messages: Vec<Message>,
    end: u32,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<(), String> {
    messages.sort_by_key(|message| (message.tick, message.on, message.channel, message.key));
    let mut tick = 0;
    for (index, message) in messages.into_iter().enumerate() {
        if index.is_multiple_of(512) {
            check(cancelled)?;
        }
        variable_length(track, message.tick - tick);
        tick = message.tick;
        let status = if message.on { 0x90 } else { 0x80 };
        track.extend_from_slice(&[status | message.channel, message.key, message.velocity]);
    }
    finish_track(track, end - tick);
    Ok(())
}

fn variable_length(output: &mut Vec<u8>, mut value: u32) {
    let mut bytes = [0; 4];
    let mut index = bytes.len() - 1;
    bytes[index] = (value & 0x7f) as u8;
    value >>= 7;
    while value != 0 {
        index -= 1;
        bytes[index] = (value & 0x7f) as u8 | 0x80;
        value >>= 7;
    }
    output.extend_from_slice(&bytes[index..]);
}

fn track_name(track: &mut Vec<u8>, name: &str) {
    track.extend_from_slice(b"\x00\xff\x03");
    variable_length(track, name.len() as u32);
    track.extend_from_slice(name.as_bytes());
}

fn program_change(track: &mut Vec<u8>, instrument: Instrument) {
    if let Some(program) = instrument.program {
        track.extend_from_slice(&[0, 0xc0 | instrument.channel, program]);
    }
}

fn finish_track(track: &mut Vec<u8>, delta: u32) {
    variable_length(track, delta);
    track.extend_from_slice(b"\xff\x2f\x00");
}

fn append_track(output: &mut Vec<u8>, track: &[u8]) -> Result<(), String> {
    if output.len() + 8 + track.len() > MIDI_MAX_BYTES {
        return Err("MIDI output exceeds the 8 MiB limit".into());
    }
    output.extend_from_slice(b"MTrk");
    output.extend_from_slice(&(track.len() as u32).to_be_bytes());
    output.extend_from_slice(track);
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    type Event = (u32, u8, Vec<u8>);

    fn tracks(encoded: &[u8]) -> (u16, Vec<Vec<Event>>) {
        assert_eq!(&encoded[..8], b"MThd\x00\x00\x00\x06");
        assert_eq!(&encoded[12..14], &[0, 96]);
        let kind = u16::from_be_bytes(encoded[8..10].try_into().unwrap());
        let tracks = u16::from_be_bytes(encoded[10..12].try_into().unwrap());
        let mut offset = 14;
        let size = |input: &[u8], index: &mut usize| {
            let mut value = 0;
            loop {
                let byte = input[*index];
                *index += 1;
                value = (value << 7) | u32::from(byte & 127);
                if byte < 128 {
                    return value;
                }
            }
        };
        let mut result = Vec::new();
        for _ in 0..tracks {
            assert_eq!(&encoded[offset..offset + 4], b"MTrk");
            let length =
                u32::from_be_bytes(encoded[offset + 4..offset + 8].try_into().unwrap()) as usize;
            let end = offset + 8 + length;
            offset += 8;
            let mut tick = 0;
            let mut events = Vec::new();
            while offset < end {
                tick += size(encoded, &mut offset);
                let status = encoded[offset];
                offset += 1;
                let length = if status == 0xff {
                    let code = encoded[offset];
                    offset += 1;
                    let length = size(encoded, &mut offset) as usize;
                    let mut meta = vec![code];
                    meta.extend_from_slice(&encoded[offset..offset + length]);
                    events.push((tick, status, meta));
                    offset += length;
                    continue;
                } else if status & 0xf0 == 0xc0 {
                    1
                } else {
                    2
                };
                events.push((tick, status, encoded[offset..offset + length].to_vec()));
                offset += length;
            }
            assert_eq!(offset, end);
            result.push(events);
        }
        assert_eq!(offset, encoded.len());
        (kind, result)
    }

    fn project() -> Document {
        let mut doc = Document::new(16, 16).unwrap();
        doc.edit(&[
            json!({"op":"set_tempo","bpm":120,"swing":1}),
            json!({"op":"add_pattern","id":"section"}),
            json!({"op":"add_note","pattern":"section","id":"hit-a","voice":"kick","key":60,"start":24,"length":24,"velocity":0.5}),
            json!({"op":"add_note","pattern":"section","id":"hit-b","voice":"kick","key":61,"start":32,"length":48,"velocity":0.25}),
            json!({"op":"add_note","pattern":"section","id":"hit-c","voice":"kick","key":62,"start":56,"length":24,"velocity":1}),
            json!({"op":"add_note","pattern":"section","id":"tail","voice":"hat","start":360,"length":24}),
            json!({"op":"add_note","pattern":"section","id":"bass","voice":"bass","key":47,"start":128,"length":36}),
            json!({"op":"add_note","pattern":"section","id":"keys","voice":"keys","key":64,"start":128,"length":36}),
            json!({"op":"place_pattern","id":"play","pattern":"section","start":1}),
            json!({"op":"place_pattern","id":"muted","pattern":"section","start":385,"muted":true}),
        ]).unwrap();
        doc
    }

    #[test]
    fn midi_played_keeps_all_overlapping_events_and_crosses_bar_at_ninety_six_ppq() {
        let doc = project();
        let before = serde_json::to_value(&doc).unwrap();
        let encoded = doc.export_midi(MidiOptions::default()).unwrap();
        let (kind, tracks) = tracks(&encoded);
        assert_eq!(kind, 1);
        assert_eq!(tracks.len(), 5);
        assert!(tracks[0].contains(&(0, 0xff, vec![0x51, 0x07, 0xa1, 0x20])));
        assert!(tracks[0].contains(&(0, 0xff, vec![0x58, 4, 2, 24, 8])));
        let drum_notes: Vec<_> = tracks[1]
            .iter()
            .filter(|event| event.1 != 0xff)
            .cloned()
            .collect();
        assert_eq!(
            drum_notes,
            [
                (33, 0x99, vec![36, 64]),
                (33, 0x99, vec![36, 32]),
                (57, 0x89, vec![36, 0]),
                (57, 0x99, vec![36, 127]),
                (81, 0x89, vec![36, 0]),
                (81, 0x89, vec![36, 0]),
            ]
        );
        assert!(tracks[2].contains(&(369, 0x99, vec![42, 99])));
        assert!(tracks[2].contains(&(393, 0x89, vec![42, 0])));
        assert!(tracks[3].contains(&(0, 0xc1, vec![33])));
        assert!(tracks[4].contains(&(0, 0xc0, vec![0])));
        assert_eq!(doc.export_midi(MidiOptions::default()).unwrap(), encoded);
        assert_eq!(serde_json::to_value(&doc).unwrap(), before);
    }

    #[test]
    fn midi_written_single_pattern_rebases_uses_raw_notes_and_cancels() {
        let doc = project();
        let options = MidiOptions {
            pattern: Some("section"),
            timing: MidiTiming::Written,
            split: MidiSplit::Single,
            drums: MidiDrums::Authored,
        };
        let (kind, tracks) = tracks(&doc.export_midi(options).unwrap());
        assert_eq!(kind, 0);
        assert_eq!(tracks.len(), 1);
        assert!(tracks[0].contains(&(24, 0x90, vec![60, 64])));
        assert!(tracks[0].contains(&(48, 0x80, vec![60, 0])));
        assert!(tracks[0].contains(&(360, 0x92, vec![60, 99])));
        assert!(tracks[0].contains(&(384, 0x82, vec![60, 0])));
        assert!(
            doc.export_midi(MidiOptions {
                pattern: Some("missing"),
                ..options
            })
            .unwrap_err()
            .contains("unknown pattern")
        );
        let mut calls = 0;
        assert!(
            doc.export_midi_cancellable(options, || {
                calls += 1;
                calls == 3
            })
            .unwrap_err()
            .contains("cancelled")
        );
    }
}
