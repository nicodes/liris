use std::{
    borrow::Cow,
    collections::BTreeMap,
    fs::File,
    io::{self, Read},
    sync::mpsc,
    thread,
    time::Duration,
};

use liris::{
    MIDI_CAPTURE_MAX_BYTES, MIDI_CAPTURE_MAX_EVENTS, MidiCapture, PCM_CAPTURE_FORMATS,
    PCM_CAPTURE_MAX_BYTES, PCM_CAPTURE_MAX_RATE, PCM_CAPTURE_MIN_RATE, PcmCapture, ProjectEdit,
    ProjectError, ProjectFile, RECORDING_MAX_SECONDS, Snapshot,
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const PCM_MIME: &str = "application/octet-stream";
pub(crate) const MIDI_MIME: &str = "application/x-ndjson";
const DEFAULT_TIMEOUT: u32 = 40;
const MAX_TIMEOUT: u32 = 120;

#[derive(Clone, Copy)]
pub(crate) enum Input {
    Pcm(PcmCapture),
    Midi { track: u32 },
}

pub(crate) struct TakeOptions {
    pub(crate) id: String,
    pub(crate) start: u32,
    pub(crate) input: Input,
}

impl TakeOptions {
    pub(crate) fn parse(
        verb: &str,
        id: String,
        mut fields: BTreeMap<String, String>,
    ) -> Result<Self> {
        let start = required_number(&mut fields, "start")?;
        let input = if verb == "record-pcm" {
            let rate = required_number(&mut fields, "sample-rate")?;
            let channels = u16::try_from(required_number(&mut fields, "channels")?)
                .map_err(|_| "--channels requires one or two channels")?;
            let format = fields.remove("format").ok_or("Missing --format")?;
            Input::Pcm(PcmCapture::new(rate, channels, &format)?)
        } else {
            let track = fields
                .remove("track")
                .map(|value| integer(&value, "track"))
                .transpose()?
                .unwrap_or(0);
            if track > 15 {
                return Err("--track must be between 0 and 15".into());
            }
            Input::Midi { track }
        };
        if let Some(key) = fields.keys().next() {
            return Err(format!("Unknown {verb} field {key}"));
        }
        Ok(Self { id, start, input })
    }

    pub(crate) fn prepare(
        &self,
        snapshot: &Snapshot,
        capture: &Capture,
    ) -> Result<Option<(ProjectEdit, Value)>> {
        let (edit, details) = match (self.input, capture) {
            (Input::Pcm(input), Capture::Pcm(bytes)) => {
                let frames = bytes.len() / input.stride();
                let edit =
                    ProjectEdit::record_pcm(&snapshot.document, input, bytes, &self.id, self.start);
                (edit, json!({"input_frames":frames}))
            }
            (Input::Midi { track }, Capture::Midi(capture)) => {
                let Some(capture) = capture else {
                    return Ok(None);
                };
                let edit = ProjectEdit::record_midi(
                    &snapshot.document,
                    capture.clone(),
                    &self.id,
                    self.start,
                    track,
                );
                let warnings = match &edit {
                    Ok(ProjectEdit::RecordMidi(recording)) => recording.warnings(),
                    _ => &[],
                };
                let details = json!({"warnings":warnings});
                (edit, details)
            }
            _ => unreachable!("captured data must match its input"),
        };
        Ok(Some((edit.map_err(|error| error.to_string())?, details)))
    }

    fn preserve(
        &self,
        project: &ProjectFile,
        snapshot: &Snapshot,
        capture: &Capture,
        current_revision: u64,
    ) -> Result<String> {
        let (filename, data, verb, input, input_flags) = match (self.input, capture) {
            (Input::Pcm(config), Capture::Pcm(bytes)) => (
                "take.pcm",
                Cow::Borrowed(bytes.as_slice()),
                "record-pcm",
                json!({"sample_rate":config.input_rate(),"channels":config.channels(),"format":config.format()}),
                format!(
                    "--sample-rate {} --channels {} --format {}",
                    config.input_rate(),
                    config.channels(),
                    config.format()
                ),
            ),
            (Input::Midi { track }, Capture::Midi(Some(capture))) => {
                let mut bytes = Vec::new();
                capture.write(&mut bytes)?;
                (
                    "take.ndjson",
                    Cow::Owned(bytes),
                    "record-midi",
                    json!({"track":track}),
                    format!("--track {track}"),
                )
            }
            _ => unreachable!("only a completed take can reach a conflicting commit"),
        };
        let (rate, bpm) = snapshot.document.recording_clock();
        let metadata = serde_json::to_vec_pretty(&json!({
            "action":verb,"source":filename,"id":self.id,"start":self.start,
            "capture_revision":snapshot.revision,"current_revision":current_revision,
            "project_sample_rate":rate,"project_bpm":bpm,"input":input
        }))
        .map_err(|error| error.to_string())?;
        let folder = project
            .preserve_recording(filename, &data, &metadata)
            .map_err(|error| error.to_string())?;
        let folder = std::path::absolute(&folder).unwrap_or(folder);
        let project_path =
            std::path::absolute(project.path()).unwrap_or_else(|_| project.path().to_owned());
        let source = folder.join(filename);
        let command = format!(
            "liris audio {verb} {} {} {} --start {} {input_flags} --if-revision {current_revision}",
            shell_argument(&project_path.to_string_lossy()),
            shell_argument(&self.id),
            shell_argument(&source.to_string_lossy()),
            self.start
        );
        Ok(format!(
            "Take retained at {} with options in {}.\nAfter reviewing the latest project revision, reuse it with:\n{command}\nRemove the private recovery directory when you no longer need the take.",
            source.display(),
            folder.join("capture.json").display()
        ))
    }
}

fn shell_argument(value: &str) -> String {
    let escaped = if cfg!(windows) {
        value.replace('\'', "''")
    } else {
        value.replace('\'', "'\\''")
    };
    format!("'{escaped}'")
}

pub(crate) enum Capture {
    Pcm(Vec<u8>),
    Midi(Option<MidiCapture>),
}

impl Capture {
    fn read(input: Input, source: impl Read, frames: Option<u32>) -> Result<Self> {
        match input {
            Input::Midi { .. } => Ok(Self::Midi(MidiCapture::read(source)?)),
            Input::Pcm(config) => {
                let mut source = source;
                let samples = if let Some(frames) = frames {
                    let mut buffer = vec![0; frames as usize * config.stride()];
                    source
                        .read_exact(&mut buffer)
                        .map_err(|error| format!("Incomplete PCM capture: {error}"))?;
                    buffer
                } else {
                    let mut buffer = Vec::new();
                    source
                        .take(config.max_bytes() as u64 + 1)
                        .read_to_end(&mut buffer)
                        .map_err(|error| format!("Cannot read PCM capture: {error}"))?;
                    if buffer.len() > config.max_bytes() {
                        return Err(format!(
                            "PCM capture exceeds {RECORDING_MAX_SECONDS} seconds"
                        ));
                    }
                    buffer
                };
                Ok(Self::Pcm(samples))
            }
        }
    }
}

fn required_number(fields: &mut BTreeMap<String, String>, key: &str) -> Result<u32> {
    integer(
        &fields
            .remove(key)
            .ok_or_else(|| format!("Missing --{key}"))?,
        key,
    )
}

fn integer(value: &str, key: &str) -> Result<u32> {
    if !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!("--{key} requires a nonnegative integer"));
    }
    value
        .parse()
        .map_err(|_| format!("--{key} integer is missing or out of range"))
}

pub(crate) fn run(
    project: &ProjectFile,
    verb: &str,
    args: &[String],
    expected: Option<u64>,
) -> Result<Value> {
    let [id, source, flags @ ..] = args else {
        return Err(format!(
            "Expected {verb} PROJECT ID SOURCE with capture options"
        ));
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Provide a value for each capture option".into());
    }
    let mut fields = BTreeMap::new();
    for pair in flags.chunks_exact(2) {
        let key = pair[0]
            .strip_prefix("--")
            .ok_or("Expected a capture option")?;
        if fields.insert(key.to_owned(), pair[1].clone()).is_some() {
            return Err(format!("Repeated capture option --{key}"));
        }
    }
    let timeout = fields
        .remove("timeout")
        .map(|value| integer(&value, "timeout"))
        .transpose()?
        .unwrap_or(DEFAULT_TIMEOUT);
    if !(1..=MAX_TIMEOUT).contains(&timeout) {
        return Err(format!(
            "Capture timeout must be between 1 and {MAX_TIMEOUT} seconds"
        ));
    }
    let frames = if verb == "record-pcm" {
        fields
            .remove("frames")
            .map(|value| integer(&value, "frames"))
            .transpose()?
    } else {
        None
    };
    let options = TakeOptions::parse(verb, id.clone(), fields)?;
    if let (Some(frames), Input::Pcm(config)) = (frames, options.input)
        && !(1..=config.max_frames()).contains(&frames)
    {
        return Err(format!(
            "Capture frame count must be between 1 and {}",
            config.max_frames()
        ));
    }
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if expected.is_some_and(|revision| revision != snapshot.revision) {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }

    // The worker owns the pipe or file and cannot touch the project. A blocked
    // producer can be timed out even if it never delivers a complete frame.
    let (send, receive) = mpsc::sync_channel(1);
    let piped = source == "-";
    let source = source.clone();
    let input = options.input;
    thread::Builder::new()
        .name("liris-capture".into())
        .spawn(move || {
            let capture = if source == "-" {
                Capture::read(input, io::stdin().lock(), frames)
            } else {
                File::open(&source)
                    .map_err(|error| format!("Cannot open {source}: {error}"))
                    .and_then(|file| Capture::read(input, file, frames))
            };
            let _ = send.send(capture);
        })
        .map_err(|error| format!("Cannot start the capture reader: {error}"))?;
    let capture = receive
        .recv_timeout(Duration::from_secs(u64::from(timeout)))
        .map_err(|error| match error {
            mpsc::RecvTimeoutError::Timeout => "Recording input timed out. The take was discarded.",
            mpsc::RecvTimeoutError::Disconnected => {
                "Recording reader exited before completing the take."
            }
        })??;
    let Some((edit, mut report)) = options.prepare(&snapshot, &capture)? else {
        return Ok(json!({"action":verb,"revision":snapshot.revision,"cancelled":true}));
    };
    let saved = match project.update(Some(snapshot.revision), edit) {
        Ok(saved) => saved,
        Err(error @ ProjectError::Conflict { current_revision }) if piped => {
            return Err(
                match options.preserve(project, &snapshot, &capture, current_revision) {
                    Ok(recovery) => format!("{error}. {recovery}"),
                    Err(recovery) => format!("{error}. Cannot retain the take: {recovery}"),
                },
            );
        }
        Err(error) => return Err(error.to_string()),
    };
    report["action"] = json!(verb);
    report["revision"] = json!(saved.revision);
    report["id"] = json!(id);
    report["start"] = json!(options.start);
    Ok(report)
}

pub(crate) fn describe(verb: &str) -> (Vec<Value>, Vec<Value>, &'static str, String) {
    let common = [
        option("start", "absolute-project-sample-frame", true),
        json!({"name":"--timeout","required":false,"type":"integer","unit":"wall-clock seconds","minimum":1,"maximum":MAX_TIMEOUT,"default":DEFAULT_TIMEOUT}),
    ];
    if verb == "record-pcm" {
        (
            vec![argument("id", "new-clip-id", true), argument("source", "raw-pcm-file-or-stdin", true)],
            [
                common.to_vec(),
                vec![
                    json!({"name":"--sample-rate","type":"integer","minimum":PCM_CAPTURE_MIN_RATE,"maximum":PCM_CAPTURE_MAX_RATE,"required":true}),
                    json!({"name":"--channels","type":"enum","values":[1,2],"required":true}),
                    json!({"name":"--format","type":"enum","values":PCM_CAPTURE_FORMATS,"required":true}),
                    option("frames", "number-of-input-frames-to-capture", false),
                ],
            ].concat(),
            "ID SOURCE|- --start FRAME --sample-rate HZ --channels 1|2 --format s16le|s24le|f32le [--frames N] [--timeout SEC]",
            "song.json mic - --start 48000 --sample-rate 48000 --channels 1 --format s16le --frames 48000".into(),
        )
    } else {
        (
            vec![
                argument("id", "new-pattern-and-placement-id", true),
                argument("source", "ndjson-file-or-stdin", true),
            ],
            [
                common.to_vec(),
                vec![
                    json!({"name":"--track","required":false,"type":"integer","minimum":0,"maximum":15,"default":0}),
                ],
            ]
            .concat(),
            "ID SOURCE|- --start FRAME [--track N] [--timeout SEC]",
            "song.json phrase take.ndjson --start 48000 --track 1".into(),
        )
    }
}

pub(crate) fn help() -> Value {
    json!({
        "timing":{
            "start":"Absolute, zero-based sample frame at the project sample rate.",
            "midi_frames":"Nondecreasing offsets from the start of capture, at the project sample rate.",
            "midi_quantization":"Start and relative event offsets round to the nearest 96-PPQ tick using project tempo. Notes keep at least one tick and the take plays without added swing."
        },
        "pcm":{
            "maximum_seconds":RECORDING_MAX_SECONDS,"maximum_bytes":PCM_CAPTURE_MAX_BYTES,
            "formats":PCM_CAPTURE_FORMATS,
            "input":"Raw interleaved little-endian audio, with one or two channels. f32le samples must be finite and between -1 and 1.",
            "stop":"EOF completes an open-length take. --frames reads exactly that many source frames and stops without waiting for EOF.",
            "conversion":"The first captured sample is placed at the requested frame. Matching rates keep the original PCM depth and bytes. Other rates are converted to the project rate, with duration rounded up to a whole project frame. A project without audio starts at 44.1 kHz for a 44.1 kHz source and 48 kHz otherwise."
        },
        "midi":{
            "maximum_seconds":RECORDING_MAX_SECONDS,"maximum_bars":liris::SEQUENCE_MAX_BARS,
            "maximum_bytes":MIDI_CAPTURE_MAX_BYTES,"maximum_messages":MIDI_CAPTURE_MAX_EVENTS,
            "message":"Send one complete MIDI 1.0 channel message per JSON line. Note on/off, sustain, all notes/sound off, and program changes feed the editable note recorder.",
            "example":[{"type":"message","frame":0,"data":[144,60,100]},
                       {"type":"message","frame":24000,"data":[128,60,0]},
                       {"type":"stop","frame":24000}],
            "stop":"A stop record closes any notes still held. A cancel record discards the take. EOF without stop is an error."
        },
        "commit":"Takes save as one undoable edit only after completed capture, with a revision guard against edits made since capture began. A stale stdin take and its capture options are retained in a new private recovery directory beside the project. Interrupting or timing out while reading leaves the project untouched."
    })
}
