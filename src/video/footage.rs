use std::path::{Path, PathBuf};

use liris::{
    Document, FootagePlacement, ProjectEdit, ProjectFile,
    recordings::{ColorMatrix, PreparedRecording, RecordingRoot},
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERB: &str = "place-recording";
pub(crate) const CROP: &str = "crop-recording";
/// What `--matrix` accepts.
pub(super) const MATRIX: &str =
    "bt601, bt709 or auto (the tag of the file, or bt601 without a tag)";
const CROP_SYNTAX: &str = "PROJECT LAYER X,Y,WIDTH,HEIGHT|none [--if-revision N]";
const SYNTAX: &str = "PROJECT LAYER RECORDING [--start FRAME] [--from FRAME] [--to FRAME | --frames N] [--rate PERCENT] [--reverse BOOL] [--crop X,Y,WIDTH,HEIGHT] [--x X] [--y Y] [--width W] [--height H] [--matrix bt601|bt709|auto] [--media-root DIR] [--if-revision N]";

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if verb == CROP {
        return Some(json!({
            "verb":CROP,"syntax":format!("liris video {CROP} {CROP_SYNTAX}"),
            "arguments":[
                argument("project","project-file",true),
                argument("layer","footage-layer-id",true),
                argument("crop","x,y,width,height in pixels of the recording, or none",true),
            ],
            "options":[option("if-revision","nonnegative-integer",false)],
            "examples":[
                "liris video crop-recording edit.json shot 420,0,1080,1080",
                "liris video crop-recording edit.json shot none",
            ],
            "behavior":"Uses another part of the recording in a footage layer. The part that stays visible keeps its place and scale on the artboard. Keys, span and speed stay. In a batch: {\"op\":\"crop_recording\",\"id\":\"shot\",\"crop\":[420,0,1080,1080]}, or null for the full picture.",
        }));
    }
    (verb == VERB).then(|| {
        json!({
            "verb":VERB,"syntax":format!("liris video {VERB} {SYNTAX}"),
            "arguments":[
                argument("project","project-file",true),
                argument("layer","new-layer-id",true),
                argument("recording","linked-recording-id-or-mov-or-mp4-path",true),
            ],
            "options":[
                option("start","zero-based-timeline-frame",false),
                option("from","zero-based-recording-frame",false),
                option("to","inclusive-recording-frame",false),
                option("frames","positive-integer",false),
                option("rate","1-to-1000-percent",false),
                option("reverse","boolean",false),
                option("crop","x,y,width,height in pixels of the recording",false),
                option("x","number",false),option("y","number",false),
                option("width","positive-number",false),option("height","positive-number",false),
                option("matrix",MATRIX,false),
                option("media-root",crate::video::MEDIA_ROOT,false),
                option("if-revision","nonnegative-integer",false),
            ],
            "examples":[
                "liris video place-recording edit.json shot take.mp4",
                "liris video place-recording edit.json shot take.mp4 --start 120 --from 300 --to 479 --rate 75",
                "liris video place-recording edit.json inset take --x 1240 --y 640 --width 640",
            ],
            "behavior":"Adds footage of any length as one picture layer above the others. The pictures stay in the recording: the project keeps its path, digest and used range. A path that is new to the project is linked first. Position, scale, opacity, keys, blend modes, clip grades, clip groups, compositions, set-span, move-span, slip, split, ripple and retime-clip work on it as on an image sequence. For a mask, put it in a group with a shape and use clip.",
            "frames":"--start and --frames count timeline frames. --from and --to count project frames in the recording at normal speed, also if the recording has a different frame rate. The default range ends with the recording or the timeline.",
            "speed":"--rate 50 plays at half speed, so the range --from to --to fills twice as many timeline frames. Change it later with retime-clip. --reverse true plays the range from its end to its start.",
            "batch_example":[{"op":"place_recording","id":"shot","recording":"take","start":120,"from":300,"to":479,"rate":75,"width":1920}],
            "batch":"liris video apply takes place_recording with the same names. There, recording is the ID of a linked recording: use attach-recording first.",
            "size":"Without a position and size, the picture fits inside the artboard and is centred. With only --width or --height, it keeps its proportions.",
            "crop":"--crop 420,0,1080,1080 uses only this part of the picture. The layer size is then the size of this part. Change it later with crop-recording.",
            "matrix":"--matrix sets the color matrix of a recording that is new to the project. It wins over the tag of the file. A file without a tag is bt601, and the answer has a warning. Change it later with set-recording-matrix.",
            "sound":"The sound of the recording is not placed. Extract it to a WAV and use liris audio place.",
            "render":"Render commands find the recording in LIRIS_MEDIA_ROOT or in the folder of the project, check its digest and stream it through FFmpeg.",
            "limits":{"picture_pixels":liris::PNG_MAX_PIXELS,"recordings":liris::recordings::MAX_RECORDINGS},
        })
    })
}

pub(crate) fn run(args: &[String]) -> Result<Option<Value>> {
    let usage = || format!("Expected liris video {VERB} {SYNTAX}");
    let [project, layer, recording, flags @ ..] = args else {
        return Err(usage());
    };
    if flags.len() % 2 != 0 {
        return Err(usage());
    }
    let mut placement = FootagePlacement {
        id: layer.clone(),
        ..Default::default()
    };
    let (mut root, mut revision, mut matrix) = (None, None, None);
    let mut seen = std::collections::HashSet::new();
    for flag in flags.chunks_exact(2) {
        let (name, value) = (flag[0].as_str(), &flag[1]);
        if !seen.insert(name) {
            return Err(format!("{name} is given twice"));
        }
        let frame = || super::frame_number(value).map_err(|error| format!("{name}: {error}"));
        let number = || {
            value
                .parse::<f64>()
                .map(Some)
                .map_err(|_| format!("{name} needs a number, not {value:?}"))
        };
        match name {
            "--start" => placement.start = frame()?,
            "--from" => placement.from = frame()?,
            "--to" => placement.to = Some(frame()?),
            "--frames" => placement.frames = Some(frame()?),
            "--rate" => placement.rate = number()?,
            "--reverse" => {
                placement.reverse = value
                    .parse()
                    .map_err(|_| "--reverse expects true or false")?;
            }
            "--crop" => placement.crop = crop(value)?,
            "--x" => placement.x = number()?,
            "--y" => placement.y = number()?,
            "--width" => placement.width = number()?,
            "--height" => placement.height = number()?,
            "--matrix" => matrix = Some(ColorMatrix::parse(value)?),
            "--media-root" => root = Some(PathBuf::from(value)),
            "--if-revision" => {
                revision = Some(
                    value
                        .parse::<u64>()
                        .map_err(|_| "--if-revision needs a revision number")?,
                );
            }
            _ => return Err(format!("Unknown option {name}. {}", usage())),
        }
    }
    let file = ProjectFile::new(project);
    let before = file.read().map_err(|error| error.to_string())?;
    let new = if before.document.recording(recording).is_ok() {
        placement.recording.clone_from(recording);
        None
    } else {
        let folders = root.map_or_else(|| file.media_folders(&before.document), |root| vec![root]);
        let (id, source) = link(&before.document, &folders, recording)?;
        placement.recording = id;
        source
    };
    let new = match (new, matrix) {
        (Some(link), Some(matrix)) => Some(link.with_matrix(matrix)),
        (None, Some(matrix))
            if before.document.recording(&placement.recording)?.matrix != matrix =>
        {
            return Err(format!(
                "The project already has the recording {:?}. Change its matrix for each use with set-recording-matrix",
                placement.recording
            ));
        }
        (new, _) => new,
    };
    let warning = new.as_ref().and_then(PreparedRecording::matrix_warning);
    let saved = file
        .update(
            revision.or(Some(before.revision)),
            ProjectEdit::PlaceFootage(new, placement),
        )
        .map_err(|error| error.to_string())?;
    let mut result = json!({"revision":saved.revision,"action":VERB});
    let placed = saved.document.footage_report(layer)?;
    result
        .as_object_mut()
        .expect("result object")
        .extend(placed.as_object().expect("footage report").clone());
    if let Some(warning) = warning {
        result["warning"] = json!(warning);
    }
    Ok(Some(result))
}

fn crop(value: &str) -> Result<Option<[u32; 4]>> {
    if value == "none" {
        return Ok(None);
    }
    value
        .split(',')
        .map(|part| part.trim().parse::<u32>())
        .collect::<std::result::Result<Vec<_>, _>>()
        .ok()
        .and_then(|parts| <[u32; 4]>::try_from(parts).ok())
        .map(Some)
        .ok_or_else(|| format!("A crop is X,Y,WIDTH,HEIGHT in whole pixels, not {value:?}"))
}

/// The batch change of `crop-recording LAYER X,Y,WIDTH,HEIGHT|none`.
pub(crate) fn crop_edit(args: &[String]) -> Result<Value> {
    let [layer, area] = args else {
        return Err(format!("Expected liris video {CROP} {CROP_SYNTAX}"));
    };
    Ok(json!({"id":layer,"crop":crop(area)?}))
}

/// The ID of the recording at a path, and its link if it is new to the project.
/// Accepts a path below a media folder, or any path to a file inside one.
fn link(
    document: &Document,
    folders: &[PathBuf],
    recording: &str,
) -> Result<(String, Option<PreparedRecording>)> {
    let given = Path::new(recording);
    if !given.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("mp4") || extension.eq_ignore_ascii_case("mov")
    }) {
        let known = document
            .recordings()
            .iter()
            .map(|source| source.id.as_str())
            .collect::<Vec<_>>();
        return Err(format!(
            "No linked recording has the ID {recording:?}. Give the path of an .mp4 or .mov file{}",
            if known.is_empty() {
                String::new()
            } else {
                format!(", or one of: {}", known.join(", "))
            }
        ));
    }
    for folder in folders {
        let folder = std::fs::canonicalize(folder)
            .map_err(|error| format!("Media folder {}: {error}", folder.display()))?;
        let inside = if folder.join(given).is_file() && given.is_relative() {
            given.to_path_buf()
        } else if let Some(path) = std::fs::canonicalize(given)
            .ok()
            .and_then(|path| path.strip_prefix(&folder).map(Path::to_path_buf).ok())
        {
            path
        } else {
            continue;
        };
        let path = inside
            .components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        if let Some(saved) = document
            .recordings()
            .iter()
            .find(|source| source.path == path)
        {
            return Ok((saved.id.clone(), None));
        }
        let id = fresh_id(document, &inside);
        let source = RecordingRoot::new(&folder)?.prepare_with_id(&path, &id)?;
        return Ok((id, Some(source)));
    }
    Err(format!(
        "{recording:?} is not in the media folder {}. Move the file there, or pass --media-root DIR",
        folders
            .iter()
            .map(|folder| folder.display().to_string())
            .collect::<Vec<_>>()
            .join(" or ")
    ))
}

/// A readable ID from the file name.
fn fresh_id(document: &Document, path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let mut id: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .take(100)
        .collect();
    if !id.starts_with(|c: char| c.is_ascii_alphabetic()) {
        id.insert_str(0, "take-");
    }
    let base = id.clone();
    let mut number = 2;
    while document.recording(&id).is_ok() {
        id = format!("{base}-{number}");
        number += 1;
    }
    id
}
