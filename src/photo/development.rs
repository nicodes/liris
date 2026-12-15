use std::path::Path;

use liris::{PhotoDevelopmentEdit, PhotoExportFormat, Snapshot};
use serde_json::{Value, json};

use crate::{Result, finite_number, jpeg_cli};

pub(crate) fn help() -> Value {
    json!({
        "controls":{
            "exposure":{"minimum":-5,"maximum":5,"default":0,"unit":"EV"},
            "temperature":{"minimum":2000,"maximum":50000,"default":6500,"unit":"K"},
            "tint":{"minimum":-150,"maximum":150,"default":0}
        },
        "settings":"Edits patch the current settings and render again from the original. Use --reset alone to restore the original PNG. Existing placed layers retain the pixels they had when placed.",
        "inputs":"Add-photo and add-photos recognize PNG, JPEG and the supported DNG subset by content.",
        "dng":"Classic TIFF DNG with a single full-image directory, uncompressed stripped 16-bit unsigned RGB LinearRaw or one of four Bayer layouts, standard orientation, black and white levels, ColorMatrix1 and AsShotNeutral. Dimensions 2–16,384 per axis and at most 9 million pixels. Other RAW formats are outside scope.",
        "privacy":"DNG imports embed the original file, including its metadata, in the saved project. Photo queries, inspect and Studio assets expose only normalized PNGs or digests.",
        "limits":{"maximum_batch_import_bytes":liris::PHOTO_IMPORT_MAX_BATCH_BYTES,"maximum_project_bytes":liris::MAX_FILE_BYTES},
        "preview":"Read-only PNG of the proposed settings. It shares the same development logic as apply.",
        "export":{"formats":["png","jpeg"],"stdout_default":"png","file_inference":"JPEG for .jpg or .jpeg; otherwise PNG",
            "jpeg_quality":jpeg_cli::quality_info(),"jpeg_matte":"white","source":"current saved development"},
        "batch_examples":{
            "develop":{"op":"develop_photo","id":"frame","exposure":1.25,"temperature":7200,"tint":-12},
            "reset":{"op":"develop_photo","id":"frame","reset":true}
        }
    })
}

pub(crate) fn options() -> Vec<Value> {
    vec![
        json!({"name":"--exposure","type":"number","minimum":-5,"maximum":5,"required":false}),
        json!({"name":"--temperature","type":"integer","minimum":2000,"maximum":50000,"required":false}),
        json!({"name":"--tint","type":"number","minimum":-150,"maximum":150,"required":false}),
        json!({"name":"--reset","type":"switch","required":false,"exclusive":true}),
    ]
}

fn patch(id: &str, flags: &[String]) -> Result<PhotoDevelopmentEdit> {
    let mut patch = json!({"id":id});
    if flags == ["--reset"] {
        patch["reset"] = json!(true);
    } else {
        if flags.is_empty() || !flags.len().is_multiple_of(2) {
            return Err("Supply development setting/value pairs or --reset alone".into());
        }
        for pair in flags.chunks_exact(2) {
            let flag = pair[0].as_str();
            let field = flag.strip_prefix("--").unwrap_or_default();
            if patch.get(field).is_some() {
                return Err(format!("Repeated development option {flag}"));
            }
            patch[field] = match flag {
                "--exposure" | "--tint" => json!(finite_number(&pair[1], flag)?),
                "--temperature" => json!(
                    pair[1]
                        .parse::<u32>()
                        .ok()
                        .filter(|_| pair[1].bytes().all(|byte| byte.is_ascii_digit()))
                        .ok_or("--temperature requires an integer in kelvin")?
                ),
                _ => return Err(format!("Unknown development option {flag}")),
            };
        }
    }
    serde_json::from_value(patch).map_err(|error| error.to_string())
}

pub(crate) fn change(args: &[String]) -> Result<Value> {
    let [id, flags @ ..] = args else {
        return Err("Expected liris photo develop PROJECT ID and settings".into());
    };
    let mut change = json!(patch(id, flags)?);
    change["op"] = json!("develop_photo");
    Ok(change)
}

pub(crate) fn preview(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let [id, output, flags @ ..] = args else {
        return Err(
            "Expected liris photo preview-development PROJECT ID OUTPUT|- and settings".into(),
        );
    };
    let edit = patch(id, flags)?;
    if output == "-" {
        return crate::write_binary_stdout(&snapshot.document.preview_development(edit)?);
    }
    jpeg_cli::check_extension(output, false)?;
    let bytes = snapshot
        .write_photo_development(Path::new(output), edit)
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":snapshot.revision,"id":id,"output":output,"format":"png","bytes":bytes}),
    ))
}

pub(crate) fn export(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let [id, output, flags @ ..] = args else {
        return Err("Expected liris photo export-photo PROJECT ID OUTPUT|-".into());
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Supply one value for each photo export option".into());
    }
    let mut format = None;
    let mut quality = None;
    for pair in flags.chunks_exact(2) {
        match pair[0].as_str() {
            "--format" if format.is_none() => {
                format = Some(match pair[1].as_str() {
                    "png" => PhotoExportFormat::Png,
                    "jpeg" => PhotoExportFormat::Jpeg,
                    _ => return Err("Photo export format must be png or jpeg".into()),
                });
            }
            "--quality" if quality.is_none() => quality = Some(jpeg_cli::quality(&pair[1])?),
            flag => return Err(format!("Unknown or repeated photo export option {flag}")),
        }
    }
    let format = format.unwrap_or_else(|| {
        if jpeg_cli::has_jpeg_extension(output) {
            PhotoExportFormat::Jpeg
        } else {
            PhotoExportFormat::Png
        }
    });
    let jpeg = matches!(format, PhotoExportFormat::Jpeg);
    jpeg_cli::check_extension(output, jpeg)?;
    if output == "-" {
        return crate::write_binary_stdout(&snapshot.document.export_photo(id, format, quality)?);
    }
    let bytes = snapshot
        .write_photo(Path::new(output), id, format, quality)
        .map_err(|error| error.to_string())?;
    let format = if jpeg { "jpeg" } else { "png" };
    Ok(Some(
        json!({"revision":snapshot.revision,"id":id,"output":output,"format":format,"bytes":bytes}),
    ))
}
