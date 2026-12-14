use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

use liris::{
    Document, JPEG_IMPORT_MAX_BYTES, ORA_MAX_BYTES, PNG_IMPORT_MAX_BYTES, ProjectEdit, ProjectFile,
    Snapshot,
};
use serde_json::{Value, json};

use crate::{Result, finite_number, props};

pub(super) const VERBS: &[&str] = &[
    "new",
    "import",
    "place",
    "adjust",
    "inspect",
    "bounds",
    "select",
    "selection",
    "move",
    "set",
    "transform",
    "duplicate",
    "delete",
    "reorder",
    "group",
    "ungroup",
    "apply",
    "undo",
    "redo",
    "render",
    "export",
    "describe",
    "help",
];

pub(super) const ADJUST_FLAGS: &[&str] = &[
    "--exposure",
    "--posterize",
    "--threshold",
    "--desaturate",
    "--invert",
    "--reset",
];
pub(super) const MAX_EXPOSURE_STOPS: f64 = 20.0;
pub(super) const MIN_POSTERIZE_LEVELS: u32 = 2;
pub(super) const MAX_POSTERIZE_LEVELS: u32 = 255;
pub(super) const MIN_THRESHOLD_LEVEL: u32 = 1;
pub(super) const MAX_THRESHOLD_LEVEL: u32 = 255;

pub(super) const DEFAULT_ID: &str = "image-1";
pub(super) const BATCH_EXAMPLE: &str =
    r#"[{"op":"move","id":"image-1","x":4,"y":6},{"op":"set","id":"image-1","opacity":0.8}]"#;

pub(super) const JPEG_SCOPE: &str = "Imports 8-bit grayscale and three-channel baseline or progressive JPEG, applying EXIF orientations 1–8. Layers store normalized PNG pixels. CMYK, YCCK and embedded ICC profiles are unsupported. Source metadata is discarded. JPEG export is unavailable.";

#[derive(Clone, Copy)]
pub(super) enum RasterInput {
    Png,
    Jpeg,
}

impl RasterInput {
    pub(super) fn document(self, bytes: &[u8], id: &str) -> Result<Document> {
        match self {
            Self::Png => Document::from_png(bytes, id),
            Self::Jpeg => Document::from_jpeg(bytes, id),
        }
    }

    pub(super) fn edit(
        self,
        bytes: &[u8],
        id: &str,
        x: f64,
        y: f64,
    ) -> std::result::Result<ProjectEdit, liris::ProjectError> {
        match self {
            Self::Png => ProjectEdit::place_png(bytes, id, x, y),
            Self::Jpeg => ProjectEdit::place_jpeg(bytes, id, x, y),
        }
    }

    fn read(self, source: &str) -> Result<Vec<u8>> {
        match self {
            Self::Png => read_png(source),
            Self::Jpeg => read_input(source, JPEG_IMPORT_MAX_BYTES, "JPEG"),
        }
    }
}

pub(super) const ORA_SCOPE: &str = "OpenRaster preserves supported raster layers and groups with integer offsets, names, opacity, visibility, and blend modes. Export requires native-size raster layers and a single origin-zero artboard with whole-pixel dimensions. Masks, group transforms, and affine raster transforms other than integer translation are outside the export scope.";

pub(super) fn import(project: &ProjectFile, args: &[String]) -> Result<Document> {
    let [source, flags @ ..] = args else {
        return Err(
            "Expected liris photo import PROJECT INPUT|- [--format png|jpeg|jpg|ora] [--id ID]"
                .into(),
        );
    };
    let (format, rest) = extract_format(flags)?;
    let input = input_format(source, format.as_deref(), true)?;
    project
        .check_new_destination()
        .map_err(|error| error.to_string())?;
    let Some(input) = input else {
        if !rest.is_empty() {
            return Err(
                "--id and other raster import options are unavailable for OpenRaster".into(),
            );
        }
        return Document::from_ora(&read_input(source, ORA_MAX_BYTES, "OpenRaster")?);
    };
    let id = match rest.as_slice() {
        [] => DEFAULT_ID,
        [flag, id] if flag == "--id" => id,
        _ => {
            return Err(
                "Expected liris photo import PROJECT IMAGE|- [--format png|jpeg|jpg] [--id ID]"
                    .into(),
            );
        }
    };
    input.document(&input.read(source)?, id)
}

pub(super) fn export(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let [target, flags @ ..] = args else {
        return Err("Expected liris photo export PROJECT OUTPUT|- [--format svg|ora]".into());
    };
    let (format, rest) = extract_format(flags)?;
    check_output_extension(target)?;
    if !is_ora(target, format.as_deref(), "svg")? {
        let mut svg_args = vec![target.clone()];
        svg_args.extend(rest);
        return crate::canvas::export(snapshot, &svg_args);
    }
    if !rest.is_empty() {
        return Err(
            "--board, --range and other SVG export options are unavailable for OpenRaster".into(),
        );
    }
    if target == "-" {
        return crate::write_binary_stdout(&snapshot.document.export_ora()?);
    }
    let bytes = snapshot
        .write_ora(Path::new(target))
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":snapshot.revision,"output":target,"format":"ora","bytes":bytes}),
    ))
}

pub(super) fn check_output_extension(target: &str) -> Result<()> {
    if Path::new(target).extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("jpg") || extension.eq_ignore_ascii_case("jpeg")
    }) {
        return Err("JPEG export is unavailable. Use photo render for PNG or photo export for SVG or OpenRaster".into());
    }
    Ok(())
}

fn extract_format(flags: &[String]) -> Result<(Option<String>, Vec<String>)> {
    if !flags.len().is_multiple_of(2) {
        return Err("Expected a value for each Photo option".into());
    }
    let mut format = None;
    let mut rest = Vec::new();
    for pair in flags.chunks_exact(2) {
        if pair[0] == "--format" {
            if format.replace(pair[1].clone()).is_some() {
                return Err("Repeated --format".into());
            }
        } else {
            rest.extend_from_slice(pair);
        }
    }
    Ok((format, rest))
}

fn is_ora(path: &str, format: Option<&str>, default: &str) -> Result<bool> {
    let extension = Path::new(path).extension().and_then(|extension| {
        ["ora", "png", "svg"]
            .into_iter()
            .find(|name| extension.eq_ignore_ascii_case(name))
    });
    if let Some(format) = format {
        if format != "ora" && format != default {
            return Err(format!("Expected --format {default} or ora"));
        }
        if let Some(extension) = extension
            && extension != format
        {
            return Err(format!(
                "--format {format} conflicts with .{extension} extension"
            ));
        }
        Ok(format == "ora")
    } else {
        Ok(extension == Some("ora"))
    }
}

fn input_format(path: &str, format: Option<&str>, allow_ora: bool) -> Result<Option<RasterInput>> {
    let extension = Path::new(path).extension().and_then(|extension| {
        ["ora", "png", "jpg", "jpeg", "svg"]
            .into_iter()
            .find(|name| extension.eq_ignore_ascii_case(name))
    });
    let canonical = |name| if name == "jpg" { "jpeg" } else { name };
    let format = format.map(canonical);
    let extension = extension.map(canonical);
    if let (Some(format), Some(extension)) = (format, extension)
        && format != extension
    {
        return Err(format!(
            "--format {format} conflicts with .{extension} extension"
        ));
    }
    match format
        .or(extension.filter(|extension| *extension != "svg"))
        .unwrap_or("png")
    {
        "png" => Ok(Some(RasterInput::Png)),
        "jpeg" => Ok(Some(RasterInput::Jpeg)),
        "ora" if allow_ora => Ok(None),
        _ if allow_ora => Err("Expected --format png, jpeg, jpg, or ora".into()),
        _ => Err("Expected --format png, jpeg, or jpg".into()),
    }
}

pub(super) fn place(args: &[String]) -> Result<ProjectEdit> {
    let [id, source, flags @ ..] = args else {
        return Err(
            "Expected liris photo place PROJECT ID IMAGE|- --x X --y Y [--format png|jpeg|jpg]"
                .into(),
        );
    };
    let (format, coordinates) = extract_format(flags)?;
    let input =
        input_format(source, format.as_deref(), false)?.ok_or("Expected a PNG or JPEG image")?;
    let fields = props(&coordinates)?;
    if coordinates.len() != 4 {
        return Err("Provide --x and --y for image placement".into());
    }
    let x = fields["x"].as_f64().ok_or("Expected a number for --x")?;
    let y = fields["y"].as_f64().ok_or("Expected a number for --y")?;
    input
        .edit(&input.read(source)?, id, x, y)
        .map_err(|error| error.to_string())
}

pub(super) fn adjustment(flags: &[String]) -> Result<Value> {
    match flags {
        [flag] if matches!(flag.as_str(), "--desaturate" | "--invert" | "--reset") => {
            Ok(json!({"kind": &flag[2..]}))
        }
        [flag, value] if flag == "--exposure" => {
            let stops = finite_number(value, flag)?;
            if !(-MAX_EXPOSURE_STOPS..=MAX_EXPOSURE_STOPS).contains(&stops) {
                return Err(format!(
                    "Exposure stops must be from -{MAX_EXPOSURE_STOPS} to {MAX_EXPOSURE_STOPS}"
                ));
            }
            Ok(json!({"kind":"exposure","stops":stops}))
        }
        [flag, value] if flag == "--posterize" => {
            let levels =
                adjustment_integer(value, MIN_POSTERIZE_LEVELS, MAX_POSTERIZE_LEVELS, flag)?;
            Ok(json!({"kind":"posterize","levels":levels}))
        }
        [flag, value] if flag == "--threshold" => {
            let level = adjustment_integer(value, MIN_THRESHOLD_LEVEL, MAX_THRESHOLD_LEVEL, flag)?;
            Ok(json!({"kind":"threshold","level":level}))
        }
        _ => Err(format!(
            "Provide exactly one of {}",
            ADJUST_FLAGS.join(", ")
        )),
    }
}

fn adjustment_integer(value: &str, min: u32, max: u32, flag: &str) -> Result<u32> {
    value
        .parse::<u32>()
        .ok()
        .filter(|number| {
            value.bytes().all(|byte| byte.is_ascii_digit()) && (min..=max).contains(number)
        })
        .ok_or_else(|| format!("{flag} requires an integer from {min} to {max}"))
}

pub(super) fn read_png(source: &str) -> Result<Vec<u8>> {
    read_input(source, PNG_IMPORT_MAX_BYTES, "PNG")
}

fn read_input(source: &str, limit: usize, kind: &str) -> Result<Vec<u8>> {
    fn read(source: impl Read, limit: usize, kind: &str) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        source
            .take((limit + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        if bytes.len() > limit {
            return Err(format!(
                "{kind} input exceeds {} MiB",
                limit / (1024 * 1024)
            ));
        }
        Ok(bytes)
    }

    if source == "-" {
        read(io::stdin().lock(), limit, kind)
    } else {
        let file = File::open(source).map_err(|error| format!("Cannot open {source}: {error}"))?;
        read(file, limit, kind)
    }
}
