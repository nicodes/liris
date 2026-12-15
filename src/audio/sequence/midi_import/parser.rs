use std::collections::{BTreeMap, VecDeque};

use super::{MIDI_IMPORT_MAX_BYTES, SEQUENCE_MAX_NOTES, Voice};

const MAX_TRACKS: u16 = 128;
const MAX_EVENTS: usize = 262_144;
const DEFAULT_TEMPO: u32 = 500_000;

pub(super) struct Parsed {
    pub(super) format: u16,
    pub(super) ppq: u16,
    pub(super) bpm: f64,
    pub(super) names: Vec<String>,
    pub(super) notes: Vec<RawNote>,
    pub(super) warnings: Vec<&'static str>,
}

pub(in crate::audio::sequence) struct RawNote {
    pub(in crate::audio::sequence) track: usize,
    pub(in crate::audio::sequence) channel: u8,
    pub(in crate::audio::sequence) voice: Voice,
    pub(in crate::audio::sequence) key: u8,
    pub(in crate::audio::sequence) velocity: u8,
    pub(in crate::audio::sequence) start: u32,
    pub(in crate::audio::sequence) end: u32,
    on_order: usize,
}

enum Message {
    On { key: u8, velocity: u8 },
    Off { key: u8 },
    Program(u8),
    Sustain(bool),
    AllOff { immediate: bool },
}

struct Event {
    tick: u32,
    track: usize,
    channel: u8,
    message: Message,
}

#[derive(Default)]
struct Score {
    names: Vec<String>,
    messages: Vec<Event>,
    tempo: BTreeMap<u32, u32>,
    end: u32,
    records: usize,
    note_ons: usize,
    ignored_playback: bool,
}

pub(super) fn parse(bytes: &[u8]) -> Result<Parsed, String> {
    if bytes.len() > MIDI_IMPORT_MAX_BYTES {
        return Err("MIDI input exceeds the 8 MiB limit".into());
    }
    let mut file = Cursor(bytes);
    let mut header = Cursor(file.chunk(b"MThd")?);
    let format = header.u16()?;
    let tracks = header.u16()?;
    let ppq = header.u16()?;
    if !matches!(format, 0 | 1)
        || tracks == 0
        || (format == 0 && tracks != 1)
        || tracks > MAX_TRACKS
    {
        return Err(format!(
            "MIDI requires type 0 or 1 with at most {MAX_TRACKS} tracks"
        ));
    }
    if ppq == 0 || ppq & 0x8000 != 0 {
        return Err("MIDI requires positive PPQ timing; SMPTE timing is unsupported".into());
    }
    let mut score = Score::default();
    for index in 0..usize::from(tracks) {
        score
            .track(file.chunk(b"MTrk")?, index)
            .map_err(|error| format!("MIDI track {}: {error}", index + 1))?;
    }
    if !file.0.is_empty() {
        return Err("unexpected trailing data after MIDI tracks".into());
    }
    let tempo = score.tempo.get(&0).copied().unwrap_or(DEFAULT_TEMPO);
    if score.tempo.values().any(|&value| value != tempo) {
        return Err("MIDI tempo changes are unsupported".into());
    }
    let bpm = 60_000_000.0 / f64::from(tempo);
    if !(10.0..=522.005).contains(&bpm) {
        return Err("MIDI tempo must be between 10 and 522 BPM".into());
    }
    let mut warnings = Vec::new();
    if score.ignored_playback {
        warnings.push("Some MIDI controllers, pitch bends, or system-exclusive data were ignored.");
    }
    let notes = score.decode_notes(&mut warnings);
    if notes.is_empty() {
        return Err("MIDI contains no note-on events".into());
    }
    Ok(Parsed {
        format,
        ppq,
        bpm: bpm.min(522.0),
        names: score.names,
        notes,
        warnings,
    })
}

pub(in crate::audio::sequence) fn capture_notes<'a>(
    messages: impl Iterator<Item = (u32, &'a [u8])>,
    stop: u32,
) -> Result<(Vec<RawNote>, Vec<&'static str>), String> {
    let mut score = Score {
        names: vec!["MIDI take".into()],
        end: stop,
        ..Score::default()
    };
    for (tick, data) in messages {
        match *data {
            [status @ 0xc0..=0xdf, a @ 0..=127] => score.channel_message(tick, 0, status, a, 0)?,
            [
                status @ (0x80..=0xbf | 0xe0..=0xef),
                a @ 0..=127,
                b @ 0..=127,
            ] => {
                score.channel_message(tick, 0, status, a, b)?;
            }
            _ => return Err("MIDI capture requires complete MIDI 1.0 channel messages".into()),
        }
    }
    let mut warnings = Vec::new();
    if score.ignored_playback {
        warnings.push("Unsupported channel messages were ignored.");
    }
    let notes = score.decode_notes(&mut warnings);
    if notes.is_empty() {
        return Err("MIDI take contains no playable notes".into());
    }
    Ok((notes, warnings))
}

impl Score {
    fn track(&mut self, bytes: &[u8], track: usize) -> Result<(), String> {
        let mut cursor = Cursor(bytes);
        let mut tick = 0u32;
        let mut running = None;
        let mut name = None;
        loop {
            self.records += 1;
            if self.records > MAX_EVENTS {
                return Err("MIDI exceeds the event count limit".into());
            }
            tick = tick
                .checked_add(cursor.varlen()?)
                .ok_or("MIDI absolute tick overflow")?;
            let next = cursor.0.first().copied().ok_or("truncated MIDI event")?;
            let status = if next & 0x80 == 0 {
                running.ok_or("MIDI data byte without running status")?
            } else {
                cursor.byte()?
            };
            match status {
                0x80..=0xef => {
                    running = Some(status);
                    let a = cursor.data()?;
                    let command = status >> 4;
                    let b = if matches!(command, 0xc | 0xd) {
                        0
                    } else {
                        cursor.data()?
                    };
                    self.channel_message(tick, track, status, a, b)?;
                }
                0xff => {
                    running = None;
                    let kind = cursor.data()?;
                    let length = cursor.varlen()? as usize;
                    let data = cursor.take(length)?;
                    match kind {
                        0x2f => {
                            if !data.is_empty() || !cursor.0.is_empty() {
                                return Err("invalid or nonfinal MIDI end-of-track event".into());
                            }
                            self.end = self.end.max(tick);
                            self.names
                                .push(name.unwrap_or_else(|| format!("Track {}", track + 1)));
                            return Ok(());
                        }
                        0x03 if name.is_none() => name = track_name(data),
                        0x51 => {
                            if data.len() != 3 {
                                return Err("invalid MIDI tempo event".into());
                            }
                            let value = u32::from_be_bytes([0, data[0], data[1], data[2]]);
                            if value == 0
                                || self
                                    .tempo
                                    .insert(tick, value)
                                    .is_some_and(|earlier| earlier != value)
                            {
                                return Err("invalid or conflicting MIDI tempo event".into());
                            }
                        }
                        0x58 if data.len() != 4 || data[..2] != [4, 2] => {
                            return Err("MIDI requires constant 4/4 time".into());
                        }
                        _ => {}
                    }
                }
                0xf0 | 0xf7 => {
                    running = None;
                    let length = cursor.varlen()? as usize;
                    cursor.take(length)?;
                    self.ignored_playback = true;
                }
                _ => return Err("unsupported MIDI status byte".into()),
            }
        }
    }

    fn channel_message(
        &mut self,
        tick: u32,
        track: usize,
        status: u8,
        a: u8,
        b: u8,
    ) -> Result<(), String> {
        let message = match status >> 4 {
            0x9 if b > 0 => {
                self.note_ons += 1;
                if self.note_ons > SEQUENCE_MAX_NOTES {
                    return Err(format!("MIDI exceeds the {SEQUENCE_MAX_NOTES} note limit"));
                }
                Message::On {
                    key: a,
                    velocity: b,
                }
            }
            0x8 | 0x9 => Message::Off { key: a },
            0xc => Message::Program(a),
            0xb if a == 64 => Message::Sustain(b >= 64),
            0xb if matches!(a, 120 | 123) => Message::AllOff {
                immediate: a == 120,
            },
            _ => {
                self.ignored_playback = true;
                return Ok(());
            }
        };
        self.messages.push(Event {
            tick,
            track,
            channel: status & 0xf,
            message,
        });
        Ok(())
    }

    fn decode_notes(&mut self, warnings: &mut Vec<&'static str>) -> Vec<RawNote> {
        // Sorting stably by absolute tick then source track preserves physical
        // key order, including same-tick reattack and controller events.
        self.messages.sort_by_key(|event| (event.tick, event.track));
        let mut keys: Vec<Key> = (0..2048).map(|_| Key::default()).collect();
        let mut program = [0; 16];
        let mut pedal = [false; 16];
        let mut notes = Vec::new();
        let mut orphan_off = false;
        let mut other_percussion = false;
        let mut push = |held: Held, end: u32| {
            notes.push(RawNote {
                track: held.track,
                channel: held.channel,
                voice: held.voice,
                key: held.key,
                velocity: held.velocity,
                start: held.start,
                end,
                on_order: held.order,
            });
        };
        for (order, event) in self.messages.iter().enumerate() {
            let channel = usize::from(event.channel);
            let channel_keys = &mut keys[channel * 128..(channel + 1) * 128];
            match event.message {
                Message::On { key, velocity } => {
                    let slot = &mut channel_keys[usize::from(key)];
                    for held in slot.sustained.drain(..) {
                        push(held, event.tick);
                    }
                    let voice = match (
                        event.channel,
                        key,
                        self.names[event.track].to_ascii_lowercase().as_str(),
                    ) {
                        (9, 35 | 36, _) => Voice::Kick,
                        (9, 37..=40, _) => Voice::Snare,
                        (9, 42 | 44 | 46, _) => Voice::Hat,
                        (9, _, _) => {
                            other_percussion = true;
                            Voice::Hat
                        }
                        (_, _, "kick") => Voice::Kick,
                        (_, _, "snare") => Voice::Snare,
                        (_, _, "hat") => Voice::Hat,
                        _ if (32..=39).contains(&program[channel]) => Voice::Bass,
                        _ => Voice::Keys,
                    };
                    slot.pressed.push_back(Held {
                        track: event.track,
                        channel: event.channel,
                        voice,
                        key,
                        velocity,
                        start: event.tick,
                        order,
                    });
                }
                Message::Off { key } => {
                    let slot = &mut channel_keys[usize::from(key)];
                    if let Some(held) = slot.pressed.pop_front() {
                        if pedal[channel] {
                            slot.sustained.push(held);
                        } else {
                            push(held, event.tick);
                        }
                    } else {
                        orphan_off = true;
                    }
                }
                Message::Program(value) => program[channel] = value,
                Message::Sustain(held) => {
                    pedal[channel] = held;
                    if !held {
                        for key in channel_keys {
                            for note in key.sustained.drain(..) {
                                push(note, event.tick);
                            }
                        }
                    }
                }
                Message::AllOff { immediate } => {
                    for key in channel_keys {
                        if immediate || !pedal[channel] {
                            for note in key.pressed.drain(..).chain(key.sustained.drain(..)) {
                                push(note, event.tick);
                            }
                        } else {
                            key.sustained.extend(key.pressed.drain(..));
                        }
                    }
                }
            }
        }
        let mut unresolved = false;
        for key in keys {
            for held in key.pressed.into_iter().chain(key.sustained) {
                unresolved = true;
                push(held, self.end);
            }
        }
        if orphan_off {
            warnings.push("Unmatched MIDI note-offs were ignored.");
        }
        if unresolved {
            warnings.push("Notes left active at the end of the MIDI file were closed there.");
        }
        if other_percussion {
            warnings.push(
                "Unrecognized General MIDI percussion uses the hat voice with its original key.",
            );
        }
        notes.sort_by_key(|note| (note.start, note.on_order));
        notes
    }
}

#[derive(Default)]
struct Key {
    pressed: VecDeque<Held>,
    sustained: Vec<Held>,
}

struct Held {
    track: usize,
    channel: u8,
    voice: Voice,
    key: u8,
    velocity: u8,
    start: u32,
    order: usize,
}

fn track_name(data: &[u8]) -> Option<String> {
    // Limit the amount of metadata decoded and cut only on a UTF-8 boundary.
    let text = String::from_utf8_lossy(&data[..data.len().min(1024)]);
    let mut output = String::new();
    for ch in text.chars().filter(|ch| !ch.is_control()) {
        if output.len() + ch.len_utf8() > 256 {
            break;
        }
        output.push(ch);
    }
    let trimmed = output.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let (bytes, rest) = self.0.split_at_checked(n).ok_or("truncated MIDI data")?;
        self.0 = rest;
        Ok(bytes)
    }

    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_be_bytes(
            self.take(2)?.try_into().expect("two bytes"),
        ))
    }

    fn data(&mut self) -> Result<u8, String> {
        let byte = self.byte()?;
        if byte & 0x80 != 0 {
            return Err("invalid MIDI data byte".into());
        }
        Ok(byte)
    }

    fn varlen(&mut self) -> Result<u32, String> {
        let mut value = 0;
        for _ in 0..4 {
            let byte = self.byte()?;
            value = (value << 7) | u32::from(byte & 127);
            if byte < 128 {
                return Ok(value);
            }
        }
        Err("MIDI variable-length quantity exceeds four bytes".into())
    }

    fn chunk(&mut self, id: &[u8; 4]) -> Result<&'a [u8], String> {
        if self.take(4)? != id {
            return Err(format!(
                "expected MIDI {} chunk",
                String::from_utf8_lossy(id)
            ));
        }
        let length = u32::from_be_bytes(self.take(4)?.try_into().expect("four bytes")) as usize;
        self.take(length)
    }
}
