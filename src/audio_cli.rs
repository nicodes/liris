use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

use liris::{
    AIFF_IMPORT_MAX_BYTES, Document, ProjectEdit, ProjectFile, Snapshot, WAV_IMPORT_MAX_BYTES,
    WavDepth,
};
use serde_json::{Value, json};

use crate::Result;

pub(super) const VERBS: &[&str] = &[
    "import",
    "place",
    "inspect",
    "move-clip",
    "trim-clip",
    "split-clip",
    "fade-clip",
    "set-clip",
    "remove-clip",
    "bounce",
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
    let (source, id) = match args {
        [source] => (source, DEFAULT_ID),
        [source, flag, id] if flag == "--id" => (source, id.as_str()),
        _ => {
            return Err(
                "Expected liris audio import PROJECT SOURCE.wav|SOURCE.aiff|- [--id ID]".into(),
            );
        }
    };
    project
        .check_new_destination()
        .map_err(|error| error.to_string())?;
    Document::from_audio(&read_audio(source)?, id)
}

pub(super) fn place(args: &[String]) -> Result<ProjectEdit> {
    let [id, source, flag, start] = args else {
        return Err(
            "Expected liris audio place PROJECT ID SOURCE.wav|SOURCE.aiff|- --start N".into(),
        );
    };
    if flag != "--start" {
        return Err("Audio placement requires --start N".into());
    }
    let start = sample_frame(start)?;
    ProjectEdit::place_audio(&read_audio(source)?, id, start).map_err(|error| error.to_string())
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
}

impl AudioFormat {
    fn infer(target: &str) -> Self {
        if Path::new(target).extension().is_some_and(|suffix| {
            ["aif", "aiff", "aifc"]
                .iter()
                .any(|extension| suffix.eq_ignore_ascii_case(extension))
        }) {
            Self::Aiff
        } else {
            Self::Wav
        }
    }

    pub(crate) fn media_type(self) -> &'static str {
        match self {
            Self::Wav => "audio/wav",
            Self::Aiff => "audio/aiff",
        }
    }

    pub(crate) fn suffix(self) -> &'static str {
        match self {
            Self::Wav => ".wav",
            Self::Aiff => ".aiff",
        }
    }

    pub(crate) fn render(
        self,
        document: &Document,
        start: Option<u32>,
        end: Option<u32>,
        depth: WavDepth,
    ) -> Result<Vec<u8>> {
        match self {
            Self::Wav => document.bounce_wav_with_depth(start, end, depth),
            Self::Aiff => document.bounce_aiff_with_depth(start, end, depth),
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
        "output":"Audio bounce chooses AIFF for .aif, .aiff or .aifc filenames, or use --format aiff. Other filenames and stdout default to WAV. PCM16 and PCM24 use AIFF, and 32f uses AIFF-C.",
        "maximum_output_bytes":liris::MAX_FILE_BYTES,
        "maximum_output_sample_frames_by_bit_depth":aiff_depth_frame_limits()
    })
}

pub(super) struct BounceOptions {
    pub start: Option<u32>,
    pub end: Option<u32>,
    pub depth: Option<WavDepth>,
    format: Option<AudioFormat>,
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
        if allow_format && flag == "--format" {
            if options.format.is_some() {
                return Err("Repeated bounce option --format".into());
            }
            options.format = Some(match pair[1].as_str() {
                "wav" => AudioFormat::Wav,
                "aiff" => AudioFormat::Aiff,
                _ => return Err("Bounce format must be wav or aiff".into()),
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
            "Expected liris audio bounce PROJECT OUTPUT.wav|OUTPUT.aiff|- [--start N] [--end N] [--bit-depth 16|24|32f] [--format wav|aiff]".into(),
        );
    };
    let options = parse_bounce(flags, "--start", "--end", sample_frame, true)?;
    let format = options.format.unwrap_or_else(|| AudioFormat::infer(target));
    bounce_output_as(
        snapshot,
        target,
        options.start,
        options.end,
        options.depth,
        format,
    )
}

pub(super) fn bounce_output(
    snapshot: &Snapshot,
    target: &str,
    start: Option<u32>,
    end: Option<u32>,
    depth: Option<WavDepth>,
) -> Result<Option<Value>> {
    bounce_output_as(snapshot, target, start, end, depth, AudioFormat::Wav)
}

fn bounce_output_as(
    snapshot: &Snapshot,
    target: &str,
    start: Option<u32>,
    end: Option<u32>,
    depth: Option<WavDepth>,
    format: AudioFormat,
) -> Result<Option<Value>> {
    let output_depth = depth.unwrap_or(WavDepth::Pcm16);
    if target == "-" {
        let data = format.render(&snapshot.document, start, end, output_depth)?;
        return crate::write_binary_stdout(&data);
    }

    let path = Path::new(target);
    let bytes = match format {
        AudioFormat::Wav => snapshot.write_wav_bounce_with_depth(path, start, end, output_depth),
        AudioFormat::Aiff => snapshot.write_aiff_bounce_with_depth(path, start, end, output_depth),
    }
    .map_err(|error| error.to_string())?;
    let mut output = json!({"revision":snapshot.revision,"output":target,"bytes":bytes});
    if matches!(format, AudioFormat::Aiff) {
        output["format"] = json!("aiff");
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
    fn read(source: impl Read) -> Result<Vec<u8>> {
        let maximum = WAV_IMPORT_MAX_BYTES.max(AIFF_IMPORT_MAX_BYTES);
        let mut data = Vec::new();
        source
            .take((maximum + 1) as u64)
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
        read(io::stdin().lock())
    } else {
        let file = File::open(source).map_err(|error| format!("Cannot open {source}: {error}"))?;
        read(file)
    }
}
