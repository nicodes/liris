use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::Read,
    path::Path,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{
    ProjectEdit, SEQUENCE_MAX_BYTES, SEQUENCE_MAX_FRAMES, SEQUENCE_MAX_PIXELS, SEQUENCE_MIN_FRAMES,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, finite_number};

pub(crate) const UPLOAD_MAX_BYTES: usize = 24 * 1024 * 1024;

pub(crate) fn help() -> Value {
    json!({
        "minimum_frames":SEQUENCE_MIN_FRAMES,
        "maximum_frames":SEQUENCE_MAX_FRAMES,
        "maximum_total_png_bytes":SEQUENCE_MAX_BYTES,
        "maximum_total_decoded_pixels":SEQUENCE_MAX_PIXELS,
        "project_png_asset_limits":{"ordinary":liris::PNG_MAX_STATIC_ASSETS,"footage_only":liris::PNG_MAX_FOOTAGE_ASSETS},
        "behavior":"Places one PNG per timeline frame in an existing timeline. Filenames share the same case-sensitive prefix and end in consecutive numbers before a case-insensitive .png extension. Files are sorted by number and must have matching dimensions.",
        "timing":"The sequence sets an initial exclusive-end layer span. Clearing the span restores available footage within the timeline. Moving the span also moves the source origin.",
        "sample_assets":asset_help()
    })
}

pub(crate) fn asset_help() -> Value {
    json!({
        "raster.asset":"The first source frame asset, used for untimed artwork.",
        "raster.frame_asset":"The sampled source frame asset when the sequence is active. Omitted outside its visible range."
    })
}

fn frame_count(count: usize) -> Result<()> {
    if !(SEQUENCE_MIN_FRAMES..=SEQUENCE_MAX_FRAMES).contains(&count) {
        return Err(format!(
            "A PNG sequence requires {SEQUENCE_MIN_FRAMES} to {SEQUENCE_MAX_FRAMES} frames"
        ));
    }
    Ok(())
}

pub(crate) fn place(args: &[String]) -> Result<ProjectEdit> {
    let [id, source, flags @ ..] = args else {
        return Err("Expected liris video place-sequence PROJECT ID DIRECTORY".into());
    };
    let mut start = None;
    let mut x = None;
    let mut y = None;
    if !flags.len().is_multiple_of(2) {
        return Err("Expected a value for each sequence option".into());
    }
    for pair in flags.chunks_exact(2) {
        let flag = pair[0].as_str();
        match flag {
            "--start" if start.is_none() => start = Some(super::frame_number(&pair[1])?),
            "--x" if x.is_none() => x = Some(finite_number(&pair[1], flag)?),
            "--y" if y.is_none() => y = Some(finite_number(&pair[1], flag)?),
            _ => return Err(format!("Unknown or repeated sequence option {flag}")),
        }
    }
    let frames = read_directory(Path::new(source))?;
    ProjectEdit::place_sequence(
        &frames,
        id,
        start.unwrap_or(0),
        x.unwrap_or(0.0),
        y.unwrap_or(0.0),
    )
    .map_err(|error| error.to_string())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Upload {
    pub revision: u64,
    pub id: String,
    #[serde(default)]
    start: u32,
    #[serde(default)]
    x: f64,
    #[serde(default)]
    y: f64,
    frames: Vec<EncodedFrame>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EncodedFrame {
    name: String,
    png: String,
}

impl Upload {
    pub(crate) fn edit(self) -> Result<ProjectEdit> {
        frame_count(self.frames.len())?;
        let mut remaining = SEQUENCE_MAX_BYTES;
        let mut frames = Vec::with_capacity(self.frames.len());
        for frame in self.frames {
            if frame.png.len() > base64::encoded_len(remaining, true).expect("bounded byte count") {
                return Err(sequence_size_error());
            }
            let bytes = STANDARD
                .decode(frame.png.as_bytes())
                .map_err(|error| format!("Invalid PNG base64 for {:?}: {error}", frame.name))?;
            remaining = remaining
                .checked_sub(bytes.len())
                .ok_or_else(sequence_size_error)?;
            frames.push((frame.name, bytes));
        }
        ProjectEdit::place_sequence(&frames, &self.id, self.start, self.x, self.y)
            .map_err(|error| error.to_string())
    }
}

fn sequence_size_error() -> String {
    format!("PNG sequence exceeds {SEQUENCE_MAX_BYTES} total input bytes")
}

fn read_directory(path: &Path) -> Result<Vec<(String, Vec<u8>)>> {
    let metadata = |path: &Path| {
        path.symlink_metadata()
            .map_err(|error| format!("Cannot inspect {}: {error}", path.display()))
    };
    if !metadata(path)?.is_dir() {
        return Err("Expected a regular sequence directory, without a symbolic link".into());
    }
    let mut entries = Vec::new();
    for entry in
        fs::read_dir(path).map_err(|error| format!("Cannot read {}: {error}", path.display()))?
    {
        let entry =
            entry.map_err(|error| format!("Cannot read sequence directory entry: {error}"))?;
        let frame = entry.path();
        if !frame
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
        {
            continue;
        }
        let info = metadata(&frame)?;
        if info.is_dir() {
            continue;
        }
        if !info.is_file() {
            return Err(format!(
                "Expected a regular PNG file, without a symbolic link: {}",
                frame.display()
            ));
        }
        if entries.len() == SEQUENCE_MAX_FRAMES {
            return Err(format!("PNG sequence exceeds {SEQUENCE_MAX_FRAMES} frames"));
        }
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "PNG sequence filenames must be UTF-8")?;
        entries.push((name, frame, info));
    }
    frame_count(entries.len())?;
    let mut remaining = SEQUENCE_MAX_BYTES;
    let mut frames = Vec::with_capacity(entries.len());
    for (name, path, before) in entries {
        let mut bytes = Vec::new();
        let file = open_frame(&path)
            .map_err(|error| format!("Cannot open {}: {error}", path.display()))?;
        let after = file
            .metadata()
            .map_err(|error| format!("Cannot inspect {}: {error}", path.display()))?;
        let observed = metadata(&path)?;
        if !after.is_file()
            || !observed.is_file()
            || !same_file(&before, &after)
            || !same_file(&after, &observed)
        {
            return Err(format!(
                "Sequence file changed while opening: {}",
                path.display()
            ));
        }
        if after.len() > remaining as u64 {
            return Err(sequence_size_error());
        }
        file.take((remaining + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
        remaining = remaining
            .checked_sub(bytes.len())
            .ok_or_else(sequence_size_error)?;
        frames.push((name, bytes));
    }
    Ok(frames)
}

fn open_frame(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        // Refuse a swapped-in symlink and never block on a swapped-in FIFO.
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    options.open(path)
}

#[cfg(unix)]
fn same_file(before: &Metadata, after: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    (before.dev(), before.ino()) == (after.dev(), after.ino())
}

#[cfg(not(unix))]
fn same_file(before: &Metadata, after: &Metadata) -> bool {
    before.len() == after.len() && before.modified().ok() == after.modified().ok()
}
