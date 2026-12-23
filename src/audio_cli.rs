pub(crate) mod analyze;
pub(crate) mod beat_export;
pub(crate) mod clip_gain;
pub(crate) mod consolidate;
pub(crate) mod editor_report;
pub(crate) mod instruments;
pub(crate) mod midi_import;
pub(crate) mod mix_range;
pub(crate) mod mix_transfer;
pub(crate) mod mixer;
pub(crate) mod monitor;
pub(crate) mod note;
pub(crate) mod offline_clap;
pub(crate) mod operations;
pub(crate) mod return_test;
pub(crate) mod roundtrip;
pub(crate) mod take_timing;
pub(crate) mod waveform_sync;
pub(crate) use offline_clap::stream as approved_stream;
pub(crate) mod plugin_bounce;
#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
pub(crate) use offline_clap::linux::{
    VST3_WORKER_ARGUMENT, WORKER_ARGUMENT as CLAP_WORKER_ARGUMENT, worker as run_plugin_worker,
};
pub(crate) mod arrangements;
pub(crate) mod heal;
pub(crate) mod punch;
pub(crate) mod range_audition;
pub(crate) mod recording;
pub(crate) mod repeat;
pub(crate) mod sample_browser;
pub(crate) mod split_mono;
pub(crate) mod stereo_review;
pub(crate) mod strip_preset;
pub(crate) mod strip_silence;
pub(crate) mod track_print;
pub(crate) mod transients;
pub(crate) mod unique_pattern;
pub(crate) mod vst3;

use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

use liris::{
    AIFF_IMPORT_MAX_BYTES, Document, FLAC_IMPORT_MAX_BYTES, MasteredFile, ProjectEdit, ProjectFile,
    Snapshot, WAV_IMPORT_MAX_BYTES, WavDepth,
};
use serde_json::{Value, json};

use crate::Result;

pub(super) const VERBS: &[&str] = &[
    "read-aaf",
    "read-aaf-export",
    "export-aaf",
    "import-aaf",
    "place-aaf",
    "new",
    "import",
    "place-midi",
    "record-pcm",
    monitor::VERB,
    roundtrip::VERB,
    "preview-take-timing",
    "correct-take-timing",
    return_test::VERB,
    approved_stream::VERB,
    "record-midi",
    "midi-info",
    "place",
    "inspect",
    analyze::VERB,
    note::VERB,
    "read-mixer",
    "read-clip-gain",
    "edit-clip-gain",
    "preview-render-clip-gain",
    "render-clip-gain",
    range_audition::VERB,
    stereo_review::VERB,
    transients::VERB,
    arrangements::LIST,
    arrangements::PREVIEW,
    arrangements::APPLY,
    editor_report::VERB,
    "export-mix-strip",
    "inspect-mix-strip",
    "preview-mix-strip",
    "apply-mix-strip",
    "preview-mix-range",
    "write-mix-range",
    "preview-mix-thinning",
    "thin-mix-automation",
    "preview-mix-transfer",
    "transfer-mix-automation",
    "preview-track-print",
    "print-track",
    "preview-split-mono",
    "split-track-mono",
    "set-mix-track",
    "add-mix-bus",
    "remove-mix-bus",
    "read-mix-effects",
    "browse-samples",
    "favorite-sample",
    "inspect-sample",
    "preview-sample",
    "place-sample",
    "save-tracks",
    "add-track",
    "set-track",
    "remove-track",
    "move-to-track",
    "move-clip",
    "trim-clip",
    "split-clip",
    "preview-heal-clip",
    "heal-clip",
    "preview-punch-range",
    "punch-range",
    "preview-repeat-clip",
    "repeat-clip",
    "fade-clip",
    "set-clip",
    "remove-clip",
    "set-tempo",
    "set-tempo-map",
    "read-beat-clock",
    "read-beat-instruments",
    "set-instrument",
    "set-beat-sample",
    "set-beat-synth",
    "set-beat-sample-controls",
    "reset-beat-instrument",
    "add-pattern",
    "set-pattern",
    "remove-pattern",
    "add-note",
    "set-note",
    "note-tool",
    "preview-note-tool",
    "remove-note",
    "place-pattern",
    "set-placement",
    "split-placement",
    "preview-split-placement",
    "preview-make-pattern-unique",
    "make-pattern-unique",
    "remove-placement",
    "bounce",
    "export-midi",
    "export-stems",
    "strip-silence-tracks",
    "preview-strip-silence",
    "strip-silence",
    "preview-waveform-sync",
    "apply-waveform-sync",
    "preview-consolidate-clips",
    "consolidate-clips",
    "plugin-bounce-tracks",
    "export-plugin-bounce",
    "read-plugin-automation",
    "edit-plugin-automation",
    "preview-plugin-automation-transfer",
    "transfer-plugin-automation",
    "inspect-plugin-bounce",
    "audition-plugin-bounce",
    "render-plugin-audition",
    "import-plugin-bounce",
    "process-plugin-bounce",
    "discover-plugin-parameters",
    "review-clap-editor",
    "interact-clap-editor",
    "inspect-vst3",
    "apply",
    "undo",
    "redo",
    "describe",
    "help",
];
pub(super) const FADE_SIDES: &[&str] = &["in", "out"];
pub(super) const FADE_SHAPES: &[&str] = &[
    "linear",
    "equal-power",
    "s-curve",
    "exponential",
    "logarithmic",
];
pub(super) const DEFAULT_ID: &str = "clip-1";
pub(super) const BATCH_EXAMPLE: &str = r#"[{"op":"move_clip","id":"clip-1","start":2400},{"op":"trim_clip","id":"clip-1","start":3600,"end":12000},{"op":"set_clip","id":"clip-1","gain_db":-6,"muted":false}]"#;

pub(super) fn import(project: &ProjectFile, args: &[String]) -> Result<Document> {
    let [source, flags @ ..] = args else {
        return Err(
            "Expected liris audio import PROJECT SOURCE.wav|SOURCE.bwf|SOURCE.aiff|SOURCE.flac|SOURCE.m4a|SOURCE.mid|-"
                .into(),
        );
    };
    let mut options = midi_import::parse_flags(flags)?;
    let split_requested = options.contains_key("--split");
    let split = midi_import::extract_split(&mut options)?;
    let id = options.remove("--id");
    let aac = options.remove("--format");
    if aac.is_some_and(|format| format != "m4a") {
        return Err("Use --format m4a for AAC in an M4A container".into());
    }
    if !options.is_empty() {
        return Err(
            "audio import accepts --id for recordings, --format m4a for AAC, or --split for MIDI"
                .into(),
        );
    }
    project
        .check_new_destination()
        .map_err(|error| error.to_string())?;
    if aac.is_some() || is_m4a(source) {
        if split_requested {
            return Err("--split requires Standard MIDI input".into());
        }
        let bytes = read_input(source, liris::CODEC_INPUT_MAX_BYTES, true)?;
        let recording = liris::CodecTools::discover()?.read_aac(&bytes)?;
        return Document::from_wav(&recording.wav, id.unwrap_or(DEFAULT_ID));
    }
    let bytes = read_input(
        source,
        WAV_IMPORT_MAX_BYTES
            .max(AIFF_IMPORT_MAX_BYTES)
            .max(FLAC_IMPORT_MAX_BYTES),
        true,
    )?;
    if bytes.starts_with(b"MThd") {
        if id.is_some() {
            return Err(
                "--id is for WAV, AIFF or FLAC import. Use place-midi for a MIDI ID prefix".into(),
            );
        }
        Document::from_midi(&bytes, split)
    } else {
        if split_requested {
            return Err("--split requires Standard MIDI input".into());
        }
        Document::from_audio(&bytes, id.unwrap_or(DEFAULT_ID))
    }
}

pub(super) fn place(args: &[String]) -> Result<ProjectEdit> {
    let [id, source, flags @ ..] = args else {
        return Err(format!("Expected liris audio place PROJECT {PLACE_USAGE}"));
    };
    let (start, settings) = place_options(flags)?;
    let edit = if is_m4a(source) {
        let bytes = read_input(source, liris::CODEC_INPUT_MAX_BYTES, true)?;
        let recording = liris::CodecTools::discover()?.read_aac(&bytes)?;
        ProjectEdit::place_wav(&recording.wav, id, start)
    } else {
        ProjectEdit::place_audio(&read_audio(source)?, id, start)
    };
    edit.and_then(|edit| edit.with_clip_settings(settings))
        .map_err(|error| error.to_string())
}

pub(super) const PLACE_USAGE: &str = "ID SOURCE.wav|SOURCE.bwf|SOURCE.aiff|SOURCE.flac|SOURCE.m4a|- --start N [--track TRACK] [--from N] [--to N] [--gain-db DB] [--fade-in N] [--fade-out N] [--muted true|false]";

pub(super) fn place_descriptions() -> Vec<Value> {
    let samples = |name: &str, scope: &str| json!({"name":name,"type":"sample-frame","required":false,"scope":scope});
    vec![
        json!({"name":"--start","type":"sample-frame","required":true}),
        json!({"name":"--track","type":"audio-track-id","required":false,
            "scope":"A track that does not exist is created. Without this option, the clip gets a new track. In a project with a timeline, it gets the first track that is free at its time."}),
        samples("--from", "first sample of the file that the clip plays"),
        samples("--to", "end of the part of the file that the clip plays"),
        json!({"name":"--gain-db","type":"number","required":false,"default":0,
            "minimum":liris::AUDIO_MIN_GAIN_DB,"maximum":liris::AUDIO_MAX_GAIN_DB}),
        samples("--fade-in", "length of a linear fade"),
        samples("--fade-out", "length of a linear fade"),
        json!({"name":"--muted","type":"boolean","required":false,"default":false}),
    ]
}

fn place_options(flags: &[String]) -> Result<(u32, liris::ClipSettings)> {
    let mut settings = liris::ClipSettings::default();
    let mut start = None;
    let mut seen = Vec::new();
    for pair in flags.chunks(2) {
        let name = pair[0].as_str();
        let Some(value) = pair.get(1).map(String::as_str) else {
            return Err(format!("{name} needs a value"));
        };
        if seen.contains(&name) {
            return Err(format!("Repeated option {name}"));
        }
        seen.push(name);
        let frame = || {
            sample_frame(value)
                .map_err(|_| format!("{name}: {value} is not a whole number of sample frames"))
        };
        match name {
            "--start" => start = Some(frame()?),
            "--track" => settings.track = Some(value.to_owned()),
            "--from" => settings.from = Some(frame()?),
            "--to" => settings.to = Some(frame()?),
            "--fade-in" => settings.fade_in = Some(frame()?),
            "--fade-out" => settings.fade_out = Some(frame()?),
            "--gain-db" => {
                let gain = value
                    .parse()
                    .map_err(|_| format!("{name}: {value} is not a number"))?;
                settings.gain_db = Some(gain);
            }
            "--muted" => {
                let muted = value.parse();
                settings.muted =
                    Some(muted.map_err(|_| format!("{name}: {value} is not true or false"))?);
            }
            _ => return Err(format!("Unknown option {name}. Use {PLACE_USAGE}")),
        }
    }
    Ok((start.ok_or("Audio placement requires --start N")?, settings))
}

pub(super) fn fade(id: &str, flags: &[String]) -> Result<Value> {
    if !flags.len().is_multiple_of(2) {
        return Err("Expected a value for each fade option".into());
    }
    let mut side = None;
    let mut length = None;
    let mut shape = None;
    for pair in flags.chunks_exact(2) {
        let value = pair[1].as_str();
        match pair[0].as_str() {
            "--side" if side.is_none() => {
                if !FADE_SIDES.contains(&value) {
                    return Err("Fade side must be in or out".into());
                }
                side = Some(value);
            }
            "--length" if length.is_none() => length = Some(sample_frame(value)?),
            "--shape" if shape.is_none() => {
                if !FADE_SHAPES.contains(&value) {
                    return Err(format!(
                        "Fade shape must be one of {}",
                        FADE_SHAPES.join(", ")
                    ));
                }
                shape = Some(value);
            }
            flag @ ("--side" | "--length" | "--shape") => {
                return Err(format!("Repeated fade option {flag}"));
            }
            flag => return Err(format!("Unknown fade option {flag}")),
        }
    }
    let (Some(side), Some(length)) = (side, length) else {
        return Err("Provide --side and --length for the fade".into());
    };
    Ok(json!({"id":id,"side":side,"length":length,"shape":shape.unwrap_or("linear")}))
}

pub(super) const WAV_DEPTHS: [WavDepth; 3] = [WavDepth::Pcm16, WavDepth::Pcm24, WavDepth::Float32];

pub(super) fn depth_option() -> Value {
    json!({"name":"--bit-depth","type":"enum","required":false,
        "values":WAV_DEPTHS.map(|depth| depth.as_str()),"default":"16"})
}

pub(super) fn depth_frame_limits() -> Value {
    Value::Object(
        WAV_DEPTHS
            .into_iter()
            .map(|depth| (depth.as_str().to_owned(), json!(depth.max_frames())))
            .collect(),
    )
}

#[derive(Clone, Copy)]
pub(crate) enum AudioFormat {
    Wav,
    Aiff,
    Flac,
    Bwf,
    M4a,
}

fn is_m4a(path: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case("m4a"))
}

impl AudioFormat {
    /// The format of a file from its ending. An ending that nobody knows is an error,
    /// or a file named .mp3 would hold a WAV.
    fn of_output(target: &str) -> Result<Self> {
        let ending = Path::new(target)
            .extension()
            .filter(|_| target != "-")
            .map(|ending| ending.to_string_lossy().to_ascii_lowercase());
        match ending.as_deref() {
            None | Some("wav" | "wave") => Ok(Self::Wav),
            Some("aif" | "aiff" | "aifc") => Ok(Self::Aiff),
            Some("flac") => Ok(Self::Flac),
            Some("bwf") => Ok(Self::Bwf),
            Some("m4a") => Ok(Self::M4a),
            Some(ending) => Err(format!(
                "Cannot write a .{ending} file. End the name with .wav, .aiff, .flac, .bwf or .m4a, or add --format wav|aiff|flac|bwf|m4a"
            )),
        }
    }

    pub(crate) fn media_type(self) -> &'static str {
        match self {
            Self::Wav | Self::Bwf => "audio/wav",
            Self::Aiff => "audio/aiff",
            Self::Flac => "audio/flac",
            Self::M4a => "audio/mp4",
        }
    }

    pub(crate) fn suffix(self) -> &'static str {
        match self {
            Self::Wav => ".wav",
            Self::Aiff => ".aiff",
            Self::Flac => ".flac",
            Self::Bwf => ".bwf",
            Self::M4a => ".m4a",
        }
    }

    pub(crate) fn validate_depth(self, depth: WavDepth) -> Result<()> {
        if matches!(self, Self::Flac) && matches!(depth, WavDepth::Float32) {
            return Err("FLAC bounce requires bit depth 16 or 24".into());
        }
        if matches!(self, Self::M4a) && !matches!(depth, WavDepth::Pcm16) {
            return Err(
                "M4A uses AAC encoding from the PCM16 mix. Omit --bit-depth or use 16.".into(),
            );
        }
        Ok(())
    }

    pub(crate) fn render(
        self,
        document: &Document,
        start: Option<u32>,
        end: Option<u32>,
        depth: WavDepth,
        bwf_from: Option<&str>,
    ) -> Result<Vec<u8>> {
        match self {
            Self::Wav => document.bounce_wav_with_depth(start, end, depth),
            Self::Aiff => document.bounce_aiff_with_depth(start, end, depth),
            Self::Flac => document.bounce_flac_with_depth(start, end, depth),
            Self::Bwf => document.bounce_bwf_with_depth(start, end, depth, bwf_from),
            Self::M4a => liris::CodecTools::discover()?.render_aac(document, start, end, || false),
        }
    }
}

pub(crate) fn aiff_depth_frame_limits() -> Value {
    Value::Object(
        WAV_DEPTHS
            .into_iter()
            .map(|depth| (depth.as_str().to_owned(), json!(depth.max_aiff_frames())))
            .collect(),
    )
}

pub(crate) fn aiff_help() -> Value {
    json!({
        "input":"Import and place accept WAV or AIFF/AIFF-C by container signature. AIFF assets are normalized to embedded WAV in the project.",
        "maximum_input_bytes":AIFF_IMPORT_MAX_BYTES,
        "output":"Audio bounce chooses AIFF for .aif, .aiff or .aifc filenames, or use --format aiff. Stdout defaults to WAV. PCM16 and PCM24 use AIFF, and 32f uses AIFF-C.",
        "maximum_output_bytes":liris::AUDIO_EXPORT_MAX_BYTES,
        "maximum_output_sample_frames_by_bit_depth":aiff_depth_frame_limits()
    })
}

pub(crate) fn flac_help() -> Value {
    json!({
        "input":"Import and place detect native FLAC by container signature. Supports 16-bit and 24-bit integer mono or stereo at 44.1 or 48 kHz. Embedded assets are normalized to WAV. Ogg FLAC and metadata retention are unsupported.",
        "maximum_input_bytes":FLAC_IMPORT_MAX_BYTES,
        "maximum_decoded_wav_bytes":WAV_IMPORT_MAX_BYTES,
        "output":"Audio bounce chooses FLAC for .flac filenames or --format flac. Output is stereo PCM16 by default; use --bit-depth 24 for PCM24.",
        "maximum_output_bytes":liris::AUDIO_EXPORT_MAX_BYTES,
        "maximum_output_sample_frames_by_bit_depth":{
            "16":WavDepth::Pcm16.max_flac_frames(),
            "24":WavDepth::Pcm24.max_flac_frames()
        }
    })
}

pub(crate) fn aac_help() -> Value {
    json!({
        "input":"Import or place .m4a AAC-LC at 44.1 or 48 kHz. Import accepts --format m4a for stdin. Prepared audio is embedded PCM16 and honors the audio edit list.",
        "output":"Audio bounce accepts an .m4a output or --format m4a with stdout. AAC-LC output uses the stereo saved mix and preserves the requested audible sample count.",
        "availability":liris::CodecTools::availability(),
    })
}

pub(crate) fn bwf_help() -> Value {
    let frame_limits: serde_json::Map<String, Value> = WAV_DEPTHS
        .into_iter()
        .map(|depth| (depth.as_str().to_owned(), json!(depth.max_bwf_frames())))
        .collect();
    json!({
        "input":"WAV import and place preserve the six common Broadcast Wave fields as clip.bwf. Time reference is an exact decimal string measured in source samples. Metadata does not change clip placement.",
        "output":"Use a .bwf filename or --format bwf for stereo Broadcast Wave. WAV exports omit Broadcast Wave metadata.",
        "metadata":"By default the fields are blank and time reference is the bounce start. Opt in with --bwf-from ID to copy metadata and rebase its sample clock to the bounce start.",
        "maximum_input_bytes":WAV_IMPORT_MAX_BYTES,
        "maximum_output_bytes":liris::AUDIO_EXPORT_MAX_BYTES,
        "maximum_output_sample_frames_by_bit_depth":frame_limits
    })
}

pub(super) struct BounceOptions {
    pub start: Option<u32>,
    pub end: Option<u32>,
    pub depth: Option<WavDepth>,
    format: Option<AudioFormat>,
    bwf_from: Option<String>,
    target: liris::LoudnessTarget,
}

pub(super) fn bounce_options(
    flags: &[String],
    first: &str,
    last: &str,
    boundary: fn(&str) -> Result<u32>,
) -> Result<BounceOptions> {
    parse_bounce(flags, first, last, boundary, false)
}

fn parse_bounce(
    flags: &[String],
    first: &str,
    last: &str,
    boundary: fn(&str) -> Result<u32>,
    allow_format: bool,
) -> Result<BounceOptions> {
    if !flags.len().is_multiple_of(2) {
        return Err("Expected a value for each bounce option".into());
    }
    let mut options = BounceOptions {
        start: None,
        end: None,
        depth: None,
        format: None,
        bwf_from: None,
        target: liris::LoudnessTarget::default(),
    };
    for pair in flags.chunks_exact(2) {
        let flag = pair[0].as_str();
        if flag == "--bit-depth" {
            if options.depth.is_some() {
                return Err("Repeated bounce option --bit-depth".into());
            }
            options.depth = Some(WavDepth::parse(&pair[1])?);
            continue;
        }
        if allow_format && matches!(flag, "--loudness" | "--true-peak") {
            let field = if flag == "--loudness" {
                &mut options.target.lufs
            } else {
                &mut options.target.true_peak_db
            };
            if field
                .replace(crate::finite_number(&pair[1], flag)?)
                .is_some()
            {
                return Err(format!("Repeated bounce option {flag}"));
            }
            continue;
        }
        if allow_format && flag == "--bwf-from" {
            if options.bwf_from.is_some() || pair[1].is_empty() {
                return Err("Specify one nonempty clip ID with --bwf-from".into());
            }
            options.bwf_from = Some(pair[1].clone());
            continue;
        }
        if allow_format && flag == "--format" {
            if options.format.is_some() {
                return Err("Repeated bounce option --format".into());
            }
            options.format = Some(match pair[1].as_str() {
                "wav" => AudioFormat::Wav,
                "aiff" => AudioFormat::Aiff,
                "flac" => AudioFormat::Flac,
                "bwf" => AudioFormat::Bwf,
                "m4a" => AudioFormat::M4a,
                _ => return Err("Bounce format must be wav, aiff, flac, bwf or m4a".into()),
            });
            continue;
        }
        let field = match flag {
            flag if flag == first => &mut options.start,
            flag if flag == last => &mut options.end,
            flag => return Err(format!("Unknown bounce option {flag}")),
        };
        if field.is_some() {
            return Err(format!("Repeated bounce option {flag}"));
        }
        *field = Some(boundary(&pair[1])?);
    }
    Ok(options)
}

pub(super) fn bounce(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let [target, flags @ ..] = args else {
        return Err(
            "Expected liris audio bounce PROJECT OUTPUT.wav|OUTPUT.aiff|OUTPUT.flac|OUTPUT.bwf|OUTPUT.m4a|- [--start N] [--end N] [--bit-depth 16|24|32f] [--format wav|aiff|flac|bwf|m4a] [--bwf-from ID] [--loudness LUFS] [--true-peak DB]".into(),
        );
    };
    let options = parse_bounce(flags, "--start", "--end", sample_frame, true)?;
    let format = match options.format {
        Some(format) => format,
        None => AudioFormat::of_output(target)?,
    };
    if !options.target.is_none() {
        return bounce_mastered(snapshot, target, &options, format);
    }
    bounce_output_as(
        snapshot,
        target,
        options.start,
        options.end,
        options.depth,
        format,
        options.bwf_from.as_deref(),
    )
}

/// Bounces to a loudness and a true peak. The report says what the limiter did.
fn bounce_mastered(
    snapshot: &Snapshot,
    target: &str,
    options: &BounceOptions,
    format: AudioFormat,
) -> Result<Option<Value>> {
    let depth = options.depth.unwrap_or(WavDepth::Pcm16);
    format.validate_depth(depth)?;
    let bwf_from = options.bwf_from.as_deref();
    if bwf_from.is_some() && !matches!(format, AudioFormat::Bwf) {
        return Err("--bwf-from requires Broadcast Wave output".into());
    }
    let master = snapshot
        .document
        .master_audio(options.start, options.end, options.target)?;
    let file = match format {
        AudioFormat::Wav | AudioFormat::M4a => MasteredFile::Wav,
        AudioFormat::Aiff => MasteredFile::Aiff,
        AudioFormat::Flac => MasteredFile::Flac,
        AudioFormat::Bwf => MasteredFile::Bwf(bwf_from),
    };
    let mut bytes =
        snapshot
            .document
            .bounce_mastered(options.start, options.end, depth, file, &master)?;
    if matches!(format, AudioFormat::M4a) {
        bytes = liris::CodecTools::discover()?.encode_aac(&bytes, || false)?;
    }
    if target == "-" {
        return crate::write_binary_stdout(&bytes);
    }
    let size = snapshot
        .write_export(Path::new(target), &bytes)
        .map_err(|error| error.to_string())?;
    Ok(Some(json!({
        "revision":snapshot.revision, "output":target, "bytes":size,
        "bit_depth":depth.as_str(), "mastering":master.report(),
    })))
}

pub(super) fn bounce_output(
    snapshot: &Snapshot,
    target: &str,
    start: Option<u32>,
    end: Option<u32>,
    depth: Option<WavDepth>,
) -> Result<Option<Value>> {
    bounce_output_as(snapshot, target, start, end, depth, AudioFormat::Wav, None)
}

fn bounce_output_as(
    snapshot: &Snapshot,
    target: &str,
    start: Option<u32>,
    end: Option<u32>,
    depth: Option<WavDepth>,
    format: AudioFormat,
    bwf_from: Option<&str>,
) -> Result<Option<Value>> {
    let output_depth = depth.unwrap_or(WavDepth::Pcm16);
    format.validate_depth(output_depth)?;
    if bwf_from.is_some() && !matches!(format, AudioFormat::Bwf) {
        return Err("--bwf-from requires Broadcast Wave output".into());
    }
    if target == "-" {
        let data = format.render(&snapshot.document, start, end, output_depth, bwf_from)?;
        return crate::write_binary_stdout(&data);
    }

    let path = Path::new(target);
    let bytes = match format {
        AudioFormat::Wav => snapshot.write_wav_bounce_with_depth(path, start, end, output_depth),
        AudioFormat::Aiff => snapshot.write_aiff_bounce_with_depth(path, start, end, output_depth),
        AudioFormat::Flac => snapshot.write_flac_bounce_with_depth(path, start, end, output_depth),
        AudioFormat::M4a => snapshot.write_aac(path, start, end),
        AudioFormat::Bwf => {
            snapshot.write_bwf_bounce_with_depth(path, start, end, output_depth, bwf_from)
        }
    }
    .map_err(|error| error.to_string())?;
    let mut output = json!({"revision":snapshot.revision,"output":target,"bytes":bytes});
    match format {
        AudioFormat::Wav => {}
        AudioFormat::Aiff => output["format"] = json!("aiff"),
        AudioFormat::Flac => output["format"] = json!("flac"),
        AudioFormat::Bwf => output["format"] = json!("bwf"),
        AudioFormat::M4a => {
            output["format"] = json!("m4a");
            output["audio_codec"] = json!("aac");
        }
    }
    if let Some(id) = bwf_from {
        output["bwf_from"] = json!(id);
    }
    if let Some(start) = start {
        output["start"] = json!(start);
    }
    if let Some(end) = end {
        output["end"] = json!(end);
    }
    if let Some(depth) = depth {
        output["bit_depth"] = json!(depth.as_str());
    }
    Ok(Some(output))
}

pub(super) fn sample_frame(value: &str) -> Result<u32> {
    value
        .parse::<u32>()
        .ok()
        .filter(|_| value.bytes().all(|byte| byte.is_ascii_digit()))
        .ok_or_else(|| "Expected an integer sample frame".into())
}

fn read_audio(source: &str) -> Result<Vec<u8>> {
    read_input(
        source,
        WAV_IMPORT_MAX_BYTES
            .max(AIFF_IMPORT_MAX_BYTES)
            .max(FLAC_IMPORT_MAX_BYTES),
        false,
    )
}

fn read_input(source: &str, maximum: usize, detect_midi: bool) -> Result<Vec<u8>> {
    fn read(mut source: impl Read, maximum: usize, detect_midi: bool) -> Result<Vec<u8>> {
        let mut data = Vec::new();
        let maximum = if detect_midi {
            source
                .by_ref()
                .take(4)
                .read_to_end(&mut data)
                .map_err(|error| error.to_string())?;
            if data == b"MThd" {
                liris::MIDI_IMPORT_MAX_BYTES
            } else {
                maximum
            }
        } else {
            maximum
        };
        source
            .take((maximum + 1 - data.len()) as u64)
            .read_to_end(&mut data)
            .map_err(|error| error.to_string())?;
        if data.len() > maximum {
            return Err(format!(
                "Audio input exceeds {} MiB",
                maximum / (1024 * 1024)
            ));
        }
        Ok(data)
    }
    if source == "-" {
        read(io::stdin().lock(), maximum, detect_midi)
    } else {
        let file = File::open(source).map_err(|error| format!("Cannot open {source}: {error}"))?;
        read(file, maximum, detect_midi)
    }
}

type OptionSpec = (&'static str, &'static str, bool);

pub(super) struct SequenceCommand {
    positions: &'static [&'static str],
    options: Vec<OptionSpec>,
    syntax: &'static str,
    example: &'static str,
    requires_option: bool,
}

pub(super) fn sequence_command(verb: &str) -> Option<SequenceCommand> {
    let pattern_opts = [
        ("name", "string", false),
        ("bars", "integer-1-through-16", false),
    ];
    let note_opts = |required| {
        [
            (
                "voice",
                "kick, snare, hat, bass, keys or a named instrument",
                required,
            ),
            ("start", "tick", required),
            ("length", "positive-ticks", false),
            ("key", "midi-key-0-through-127", false), // gitleaks:allow MIDI note range
            ("velocity", "number-0-through-1", false),
            ("pan", "number-minus-1-through-1", false),
            ("cents", "fine-tuning-minus-1200-through-1200", false),
            ("brightness", "number-minus-1-dull-through-1-bright", false),
        ]
    };
    let placement_opts = |required| {
        [
            ("pattern", "pattern-id", required),
            ("start", "tick", required),
            ("track", "integer-0-through-15", false),
            ("muted", "true|false", false),
            ("offset", "source-tick", false),
            ("length", "positive-ticks", false),
        ]
    };
    let (positions, options, syntax, example, requires_option): (
        &[&str],
        Vec<OptionSpec>,
        _,
        _,
        _,
    ) = match verb {
        "set-tempo" => (
            &[],
            vec![
                ("bpm", "number-10-through-522", false),
                ("swing", "number-0-through-1", false),
            ],
            "[--bpm N] [--swing N]",
            "--bpm 108 --swing 0.25",
            true,
        ),
        "set-tempo-map" => (
            &[],
            vec![("points", "json-array", true)],
            "--points JSON",
            r#"--points '[{"tick":96,"bpm":60},{"tick":192,"bpm":180}]'"#,
            true,
        ),
        "add-pattern" => (
            &["id"],
            pattern_opts.to_vec(),
            "ID [--name NAME] [--bars N]",
            "intro --name Intro --bars 2",
            false,
        ),
        "set-pattern" => (
            &["id"],
            pattern_opts.to_vec(),
            "ID [--name NAME] [--bars N]",
            "intro --bars 4",
            true,
        ),
        "remove-pattern" => (&["id"], vec![], "ID", "intro", false),
        "add-note" => (
            &["pattern", "id"],
            note_opts(true).to_vec(),
            "PATTERN ID --voice VOICE --start TICK [--length TICKS] [--key N] [--velocity N] [--pan N]",
            "intro hit --voice kick --start 0",
            false,
        ),
        "set-note" => (
            &["pattern", "id"],
            note_opts(false).to_vec(),
            "PATTERN ID [--voice VOICE] [--start TICK] [--length TICKS] [--key N] [--velocity N] [--pan N]",
            "intro hit --velocity 0.7",
            true,
        ),
        "remove-note" => (&["pattern", "id"], vec![], "PATTERN ID", "intro hit", false),
        "note-tool" | "preview-note-tool" => (
            &["pattern"],
            vec![
                ("notes", "json-array-of-note-ids", true),
                ("tool", "json-note-tool", true),
            ],
            "PATTERN --notes JSON --tool JSON",
            r#"intro --notes '["first","second"]' --tool '{"kind":"quantize","grid":24,"strength":0.5}'"#,
            true,
        ),
        "place-pattern" => (
            &["id"],
            placement_opts(true).to_vec(),
            "ID --pattern PATTERN --start TICK [--track N] [--muted BOOL] [--offset TICK] [--length TICKS]",
            "opening --pattern intro --start 0",
            false,
        ),
        "set-placement" => (
            &["id"],
            placement_opts(false)
                .into_iter()
                .chain([("full-length", "true|false", false)])
                .collect(),
            "ID [--pattern PATTERN] [--start TICK] [--track N] [--muted BOOL] [--offset TICK] [--length TICKS | --full-length true]",
            "opening --muted true",
            true,
        ),
        "remove-placement" => (&["id"], vec![], "ID", "opening", false),
        "split-placement" | "preview-split-placement" => (
            &["id", "new_id"],
            vec![("at", "absolute-sequence-tick", true)],
            "ID NEW_ID --at TICK",
            "phrase phrase-right --at 120",
            false,
        ),
        _ => return None,
    };
    Some(SequenceCommand {
        positions,
        options,
        syntax,
        example,
        requires_option,
    })
}

impl SequenceCommand {
    pub(super) fn position_count(&self) -> usize {
        self.positions.len()
    }

    pub(super) fn describe(&self) -> (Vec<Value>, Vec<Value>, &'static str, String) {
        (
            self.positions
                .iter()
                .map(|&name| crate::argument(name, "sequencer-id", true))
                .collect(),
            self.options
                .iter()
                .map(|&(name, kind, required)| crate::option(name, kind, required))
                .collect(),
            self.syntax,
            format!("song.json {}", self.example),
        )
    }

    pub(super) fn edit(&self, args: &[String]) -> Result<Value> {
        let (positionals, flags) = args
            .split_at_checked(self.position_count())
            .ok_or("Missing sequencer ID")?;
        if !flags.len().is_multiple_of(2) || (self.requires_option && flags.is_empty()) {
            return Err("Provide a value for each sequence edit option".into());
        }
        let mut edit = json!({});
        for (&name, value) in self.positions.iter().zip(positionals) {
            edit[name] = json!(value);
        }
        for pair in flags.chunks_exact(2) {
            let flag = pair[0].strip_prefix("--").unwrap_or_default();
            let raw = pair[1].as_str();
            let key = if flag == "full-length" {
                "full_length"
            } else {
                flag
            };
            if !self.options.iter().any(|&(option, _, _)| option == flag) || edit.get(key).is_some()
            {
                return Err(format!("Unknown or duplicate option {}", pair[0]));
            }
            edit[key] = match flag {
                "points" => serde_json::from_str(raw)
                    .map_err(|_| "--points requires a JSON array of tick and bpm pairs")?,
                "notes" | "tool" => {
                    serde_json::from_str(raw).map_err(|_| format!("--{flag} requires JSON"))?
                }
                "bpm" | "swing" | "velocity" | "pan" | "cents" | "brightness" => {
                    let value = raw
                        .parse::<f64>()
                        .ok()
                        .filter(|v| v.is_finite())
                        .ok_or_else(|| format!("--{flag} requires a finite number"))?;
                    json!(value)
                }
                "bars" | "start" | "length" | "key" | "track" | "at" | "offset" => json!(
                    raw.parse::<u32>()
                        .map_err(|_| format!("--{flag} requires a nonnegative integer"))?
                ),
                "muted" | "full-length" => json!(
                    raw.parse::<bool>()
                        .map_err(|_| format!("--{flag} requires true or false"))?
                ),
                _ => json!(raw),
            };
        }
        for &(flag, _, required) in &self.options {
            if required && edit.get(flag).is_none() {
                return Err(format!("Missing --{flag}"));
            }
        }
        Ok(edit)
    }
}

pub(super) fn note_tool_help() -> Value {
    json!({
        "selection":"Provide a nonempty array of distinct note IDs from one pattern and one voice.",
        "tools":[
            {"kind":"quantize","grid":24,"strength":1,"ends":false},
            {"kind":"transpose","semitones":12},
            {"kind":"legato"},
            {"kind":"staccato","factor":0.5},
            {"kind":"set-length","length":24},
            {"kind":"arpeggiate","grid":12,"direction":"up","range":1},
            {"kind":"arpeggiate","grid":12,"direction":"up","range":1,"grouping":"by-onset"},
            {"kind":"slice","tick":48},
            {"kind":"chop","grid":12,"gate":0.5},
            {"kind":"glue"}
        ],
        "arpeggiate":"Select one simultaneous chord with distinct pitches, or set grouping to by-onset to process every selected exact-onset chord independently. Grouped preview reports chord_groups and skipped_singletons. Singletons and unselected notes are unchanged. Groups keep their own duration and can overlap. An all-singleton preview makes no changes, and apply requires a chord and the reviewed --if-revision.",
        "arpeggio_settings":"Grid is in ticks, direction is up, down or up-down, and range is 1–4 octaves. A group ends at its longest source note end; its final step can be shorter than the grid. Original IDs stay on their first step. Added notes inherit their source velocity and pan. Duplicate pitches or an insufficient grid refuse the whole edit.",
        "slice":"Split selected notes strictly crossing a pattern-local tick. The first part keeps its ID. Both parts retain pitch, velocity and pan and play as separate notes.",
        "chop":"Divide selected notes longer than grid into repeated notes from their own onsets. Gate is a fraction of each piece, including the shorter last piece, rounded to at least one tick. Original IDs stay on first pieces.",
        "glue":"Merge touching or overlapping selected notes of the same pitch. The earliest selected note keeps its ID, velocity and pan. Gaps and unselected notes stay as they are.",
        "cuts":"Slice, chop and glue require --if-revision for preview and apply. Reports include changes, any added or removed notes, and the IDs left unchanged. A no-op preview is permitted and a no-op apply is refused. Every placement of the edited pattern uses the updated notes.",
        "boundary":"Notes stay inside the fixed pattern duration. Transpose applies one shift to the whole selection and reports the applied shift. Review clamped note IDs in the reply.",
        "batch":{"op":"note_tool","pattern":"intro","notes":["first","second"],"tool":{"kind":"quantize","grid":24,"strength":0.5}}
    })
}

pub(super) fn run_note_tool(
    project: &ProjectFile,
    op: &str,
    args: &[String],
    expected: Option<u64>,
) -> Result<Option<Value>> {
    let command = sequence_command(op).ok_or("unknown note tool command")?;
    let mut change = command.edit(args)?;
    change["op"] = json!("note_tool");
    if op == "note-tool" && change["tool"]["grouping"] == "by-onset" && expected.is_none() {
        return Err("Grouped arpeggiation requires the reviewed --if-revision".into());
    }
    if matches!(
        change["tool"]["kind"].as_str(),
        Some("slice" | "chop" | "glue")
    ) && expected.is_none()
    {
        return Err("Slicing, chopping and gluing notes require --if-revision".into());
    }
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if expected.is_some_and(|revision| revision != snapshot.revision) {
        return Err(liris::ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let mut report = snapshot.document.preview_edit(change.clone())?;
    let revision = if op == "note-tool" {
        let batch = liris::EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
        project
            .update(Some(snapshot.revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
            .revision
    } else {
        snapshot.revision
    };
    report["revision"] = json!(revision);
    Ok(Some(report))
}

pub(super) fn run_split_placement(
    project: &ProjectFile,
    op: &str,
    args: &[String],
    expected: Option<u64>,
) -> Result<Option<Value>> {
    let mut change = sequence_command(op)
        .ok_or("Unknown split command")?
        .edit(args)?;
    change["op"] = json!("split_placement");
    if op == "preview-split-placement" && expected.is_none() {
        return Err("Preview requires --if-revision".into());
    }
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if expected.is_some_and(|revision| revision != snapshot.revision) {
        return Err(liris::ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let mut report = snapshot.document.preview_edit(change.clone())?;
    let revision = if op == "split-placement" {
        if report["kind"] == "authored" && expected.is_none() {
            return Err("Authored placement splitting requires the reviewed --if-revision".into());
        }
        let batch = liris::EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
        project
            .update(Some(snapshot.revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
            .revision
    } else {
        snapshot.revision
    };
    report["revision"] = json!(revision);
    if op == "split-placement" {
        report["action"] = json!(op);
    }
    Ok(Some(report))
}

pub(super) fn sequence_help() -> Value {
    json!({
        "state":"audio.sequence",
        "note_tools":note_tool_help(),
        "operations":["set_tempo","set_tempo_map","set_instrument","set_beat_synth","set_beat_sample_controls","reset_beat_instrument","add_pattern","set_pattern","remove_pattern","add_note","set_note","remove_note","note_tool","place_pattern","set_placement","split_placement","remove_placement"],
        "ticks_per_quarter":liris::SEQUENCE_TICKS_PER_QUARTER,
        "ticks_per_bar":liris::SEQUENCE_TICKS_PER_BAR,
        "defaults":{"sample_rate":48000,"bpm":120,"swing":0,"bars":1,"length":24,"key":60,"velocity":0.78,"pan":0,"track":0,"muted":false},
        "limits":{
            "bpm":[10,522], "swing":[0,1], "bars":[1,liris::SEQUENCE_MAX_BARS],
            "key":[0,127], "velocity":[0,1], "pan":[-1,1], "track":[0,15],
            "maximum_patterns":liris::SEQUENCE_MAX_PATTERNS,
            "maximum_notes_total":liris::SEQUENCE_MAX_NOTES,
            "maximum_placements":liris::SEQUENCE_MAX_PLACEMENTS,
            "maximum_name_utf8_bytes":liris::SEQUENCE_MAX_NAME_BYTES,
            "maximum_expanded_events":liris::SEQUENCE_MAX_EXPANDED_EVENTS,
            "maximum_total_event_sample_frames":liris::SEQUENCE_MAX_EVENT_FRAMES,
            "maximum_sample_endpoint":liris::AUDIO_MAX_END
        },
        "work_budget":"Counts nonzero-velocity notes in unmuted placements or in the auditioned pattern. Sums their rendered lengths in sample frames, including overlaps.",
        "voices":"kick, snare, hat, bass and keys always exist. Every other name needs set_instrument first.",
        "tempo_map":"Stepped song tempo changes use ascending absolute ticks. Set BPM before the first point with set-tempo. Replace the points with set-tempo-map and clear them with []. Linear or curved tempo is outside this workflow.",
        "maximum_tempo_points":liris::TEMPO_MAX_POINTS,
        "placement_trim":"Offset and length are in source pattern ticks. Trimming omits notes starting before the left edge and ends all notes at the right edge. Set --full-length true to restore the remaining pattern length.",
        "pitch":"The built-in kick, snare and hat have fixed pitch. Built-in bass and keys, local samples and custom synths follow the note key.",
        "instruments":{"maximum":liris::SEQUENCE_MAX_INSTRUMENTS,"maximum_name_bytes":liris::VOICE_MAX_NAME_BYTES,
            "layers":"Give a voice of any name its own instrument with set-instrument: up to 32 layers of waves and noise with envelopes, filter, vibrato and pitch fall. describe set-instrument lists the fields. test-instrument plays and measures one note. Notes ring on after their placement, up to the end of the arrangement.",
            "maximum_sample_input_bytes":liris::BEAT_SAMPLE_MAX_BYTES,
            "samples":"Attach up to 10 seconds of local mono/stereo WAV, AIFF or FLAC at 44.1/48 kHz. Source is embedded. Gate ends at note-off or the clip edge. One-shot runs to the sample end or clip edge. Both are pitched from the root key.",
            "synth":"Set sine, triangle, saw or square with gain, attack and release. All voices share playlist mixer and stem routing.",
            "midi":"MIDI stores written pitches and stepped tempo. It cannot encode embedded samples, custom oscillator sounds, gain envelopes or one-shot tails."},
        "swing":"Pattern-local ticks at 24 modulo 48 delay by round(8 × swing) ticks. Swing can carry the end of a note past a placement boundary, up to the end of the arrangement.",
        "unique_pattern":"Make one playlist placement independent while preserving timings, takes, and note IDs. Preview lists siblings that stay on the original.",
        "split_take":"split-placement cuts a recorded take into two editable patterns. A crossing note ends on the left and retriggers on the right.",
        "split_authored":"An authored split keeps both placements on the shared pattern, preserves the original outer trim, and continues held notes without a new attack or release at the split. Edits to placement geometry, source or track detach the changed fragment. Muting opens the seam until neighboring mute states match again. Deleting a fragment opens the exposed edge. Detached edges use normal trim, with no attack for a note that began before the fragment.",
        "bounce":"Bounce mixes the active arrangement and audio clips, retaining the duration of muted placements. Legacy projects without saved arrangements or placements still audition their first pattern.",
        "batch_example":[
            {"op":"set_tempo","bpm":108,"swing":0.25},
            {"op":"add_pattern","id":"intro","bars":2},
            {"op":"add_note","pattern":"intro","id":"first","voice":"kick","start":0},
            {"op":"place_pattern","id":"opening","pattern":"intro","start":0,"track":0}
        ]
    })
}
