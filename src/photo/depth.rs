use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

use liris::{
    DepthExport, DepthFormat, Document, EditBatch, PHOTO_DEPTH_MAX_BYTES, ProjectEdit,
    ProjectError, ProjectFile,
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "read-depth-source",
    "import-depth",
    "read-depth",
    "set-depth",
    "convert-depth-to-eight",
    "preview-depth-export",
    "export-depth",
];

pub(crate) fn help() -> Value {
    json!({
        "workflow":["read-depth-source","import-depth","read-depth","set-depth","preview-depth-export","export-depth"],
        "native":"A single original image retained as linear f32 RGBA. Exposure and native integer crop are undoable. The 8-bit display proxy is not the export source. Convert explicitly to 8-bit to use conventional raster tools.",
        "formats":{
            "png":"RGB or grayscale with optional straight alpha, 8 or 16 bits; standard sRGB or linear sRGB metadata accepted. Exports 8- or 16-bit tagged sRGB.",
            "tiff":"Single uncompressed, chunky classic TIFF with RGB/grayscale and optional unassociated alpha. Exports sRGB integer 8/16 or linear sRGB float32 with ICC.",
            "jpeg":"8-bit JPEG with accepted sRGB/linear-sRGB profile, or sRGB assumed. Export is baseline sRGB 8-bit with ICC, lossy over white.",
            "hdr":"Radiance RGBE scanlines in linear sRGB, 8-bit mantissas with one shared exponent. Supports real values above linear white. No alpha channel."
        },
        "limits":{"maximum_side":4096,"maximum_pixels":750000,"maximum_input_bytes":PHOTO_DEPTH_MAX_BYTES,"source_linear_rgb_range":[0.0,65536.0],"exposure_stops":[-12,12]},
        "profiles":"Canonical sRGB and linear-sRGB matrix profiles only. Unsupported gamuts, LUT profiles and unsupported transfer curves are refused. Missing color tags receive a reported format-appropriate assumption.",
        "losses":"Preview export for the exact clipping, reduced precision, loss of alpha, or lossy compression diagnostics. Use --allow-loss true to accept these changes.",
        "edit_example":{"op":"edit_depth_photo","edit":{"action":"adjust","exposure":-1.5,"crop":[10,10,64,32]}}
    })
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let project = argument("project", "project-file", true);
    let source = argument("source", "image-file-or-stdin", true);
    let dest = argument("output", "image-file-or-stdout", true);
    let format = option("format", "png|tiff|jpeg|hdr", false);
    let revision = option("if-revision", "nonnegative-integer", false);
    let depth = option("depth", "8|16|32", false);
    let quality = option("quality", "integer-1-to-100", false);
    let allow = option("allow-loss", "boolean", false);
    let (syntax, args, options, example) = match verb {
        "read-depth-source" => (
            "SOURCE|- [--format png|tiff|jpeg|hdr]",
            vec![source],
            vec![format],
            "liris photo read-depth-source chart16.png",
        ),
        "import-depth" => (
            "PROJECT SOURCE|- [--format png|tiff|jpeg|hdr]",
            vec![project, source],
            vec![format],
            "liris photo import-depth chart.json chart16.png",
        ),
        "read-depth" => (
            "PROJECT [--if-revision N]",
            vec![project],
            vec![revision],
            "liris photo read-depth chart.json --if-revision 0",
        ),
        "set-depth" => (
            "PROJECT [--exposure STOPS] [--crop X,Y,WIDTH,HEIGHT | --full true] [--if-revision N]",
            vec![project],
            vec![
                option("exposure", "signed-number", false),
                option("crop", "integer-rectangle", false),
                option("full", "boolean", false),
                revision,
            ],
            "liris photo set-depth chart.json --exposure -1.5 --crop 10,10,64,32 --if-revision 0",
        ),
        "convert-depth-to-eight" => (
            "PROJECT [--if-revision N]",
            vec![project],
            vec![revision],
            "liris photo convert-depth-to-eight chart.json --if-revision 1",
        ),
        "preview-depth-export" => (
            "PROJECT --format png|tiff|jpeg|hdr [--depth 8|16|32] [--quality N] [--if-revision N]",
            vec![project],
            vec![
                option("format", "png|tiff|jpeg|hdr", true),
                depth,
                quality,
                revision,
            ],
            "liris photo preview-depth-export chart.json --format jpeg --quality 96 --if-revision 1",
        ),
        "export-depth" => (
            "PROJECT OUTPUT|- [--format png|tiff|jpeg|hdr] [--depth 8|16|32] [--quality N] [--allow-loss true|false] [--if-revision N]",
            vec![project, dest],
            vec![format, depth, quality, allow, revision],
            "liris photo export-depth chart.json graded.tiff --depth 32 --if-revision 1",
        ),
        _ => return None,
    };
    Some(
        json!({"verb":verb,"syntax":format!("liris photo {verb} {syntax}"),"arguments":args,"options":options,"examples":[example],"depth_photo":help()}),
    )
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let count = if matches!(verb, "import-depth" | "export-depth") {
        2
    } else {
        1
    };
    if args.len() < count {
        return Err(format!(
            "Missing arguments. Run liris photo describe {verb}"
        ));
    }
    let (positionals, flags) = args.split_at(count);
    if !flags.len().is_multiple_of(2) {
        return Err("Expected one value for each Photo depth option".into());
    }
    let mut revisions = None;
    let mut values = json!({});
    for pair in flags.chunks_exact(2) {
        let name = pair[0]
            .strip_prefix("--")
            .ok_or("expected a named Photo depth option")?;
        let value = &pair[1];
        let import = matches!(verb, "read-depth-source" | "import-depth");
        let encode = matches!(verb, "preview-depth-export" | "export-depth");
        let field = if name == "allow-loss" {
            "allow_loss"
        } else {
            name
        };
        if values.get(field).is_some() {
            return Err(format!("repeated option --{name}"));
        }
        let parsed = match name {
            "if-revision" if !import && revisions.is_none() => {
                revisions = Some(value.parse::<u64>().map_err(|_| "invalid revision")?);
                continue;
            }
            "format" if import || encode => json!(DepthFormat::parse(value)?),
            "depth" | "quality" if encode => {
                json!(value.parse::<u8>().map_err(|_| format!("invalid {name}"))?)
            }
            "allow-loss" if verb == "export-depth" => json!(
                value
                    .parse::<bool>()
                    .map_err(|_| "--allow-loss expects true or false")?
            ),
            "exposure" if verb == "set-depth" => json!(crate::finite_number(value, name)?),
            "crop" if verb == "set-depth" => {
                let parts = value
                    .split(',')
                    .map(str::parse::<u32>)
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(|_| "enter an integer crop X,Y,WIDTH,HEIGHT")?;
                let [x, y, w, h] = parts.as_slice() else {
                    return Err("enter an integer crop X,Y,WIDTH,HEIGHT".into());
                };
                json!([x, y, w, h])
            }
            "full" if verb == "set-depth" => json!(
                value
                    .parse::<bool>()
                    .map_err(|_| "--full expects true or false")?
            ),
            _ => return Err(format!("unknown or repeated option --{name}")),
        };
        values[field] = parsed;
    }
    let explicit_format = values
        .get("format")
        .map(|format| serde_json::from_value::<DepthFormat>(format.clone()))
        .transpose()
        .map_err(|error| error.to_string())?;
    if verb == "read-depth-source" {
        return Ok(Some(Document::inspect_depth_source(
            &input(&positionals[0])?,
            explicit_format,
        )?));
    }
    let project = ProjectFile::new(&positionals[0]);
    if verb == "import-depth" {
        project
            .check_new_destination()
            .map_err(|error| error.to_string())?;
        let document = Document::from_depth_photo(&input(&positionals[1])?, explicit_format)?;
        let mut info = document.photo_depth_state()?;
        let saved = project
            .create(document)
            .map_err(|error| error.to_string())?;
        info["revision"] = json!(saved.revision);
        info["action"] = json!(verb);
        return Ok(Some(info));
    }
    if matches!(verb, "set-depth" | "convert-depth-to-eight") {
        values["action"] = json!(if verb == "set-depth" {
            "adjust"
        } else {
            "convert_to_eight"
        });
        let batch = EditBatch::try_from(vec![json!({"op":"edit_depth_photo","edit":values})])
            .map_err(|error| error.to_string())?;
        let saved = project
            .update(revisions, ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?;
        let mut info = if verb == "set-depth" {
            saved.document.photo_depth_state()?
        } else {
            json!({})
        };
        info["revision"] = json!(saved.revision);
        info["action"] = json!(verb);
        return Ok(Some(info));
    }
    let saved = project.read().map_err(|error| error.to_string())?;
    if revisions.is_some_and(|expected| expected != saved.revision) {
        return Err(ProjectError::Conflict {
            current_revision: saved.revision,
        }
        .to_string());
    }
    if verb == "read-depth" {
        let mut info = saved.document.photo_depth_state()?;
        info["revision"] = json!(saved.revision);
        return Ok(Some(info));
    }
    let target = positionals.get(1);
    let suffix = target
        .filter(|target| target.as_str() != "-")
        .map(|path| {
            Path::new(path)
                .extension()
                .and_then(|ext| ext.to_str())
                .ok_or("output requires png, tiff, jpeg or hdr extension")
        })
        .transpose()?
        .map(DepthFormat::parse)
        .transpose()?;
    if explicit_format
        .zip(suffix)
        .is_some_and(|(explicit, suffix)| explicit != suffix)
    {
        return Err("Photo output extension and --format disagree".into());
    }
    let format = explicit_format
        .or(suffix)
        .ok_or("give a supported --format")?;
    if values.get("quality").is_some() && format != DepthFormat::Jpeg {
        return Err("--quality is available for JPEG only".into());
    }
    values["format"] = json!(format);
    let options: DepthExport = serde_json::from_value(values).map_err(|error| error.to_string())?;
    let mut report = saved.document.depth_export_report(&options)?;
    report["revision"] = json!(saved.revision);
    if verb == "preview-depth-export" {
        return Ok(Some(report));
    }
    let target = target.expect("validated output path");
    let bytes = saved.document.export_depth_photo(&options)?;
    if target == "-" {
        return crate::write_binary_stdout(&bytes);
    }
    let count = saved
        .write_depth_photo(Path::new(target), &bytes)
        .map_err(|error| error.to_string())?;
    report["bytes"] = json!(count);
    report["output"] = json!(target);
    Ok(Some(report))
}

fn input(source: &str) -> Result<Vec<u8>> {
    fn read(reader: impl Read) -> Result<Vec<u8>> {
        let mut data = Vec::new();
        reader
            .take((PHOTO_DEPTH_MAX_BYTES + 1) as u64)
            .read_to_end(&mut data)
            .map_err(|error| error.to_string())?;
        Ok(data)
    }
    if source == "-" {
        read(io::stdin().lock())
    } else {
        read(File::open(source).map_err(|error| format!("Cannot read {source}: {error}"))?)
    }
}
