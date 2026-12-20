use std::path::Path;

use liris::{PhotoDevelopmentEdit, PhotoExportFormat, PhotoLocalMask, PhotoToneCurve, Snapshot};
use serde_json::{Value, json};

use crate::{Result, finite_number, jpeg_cli};

pub(crate) const MASK_INPUT_MAX_BYTES: usize = 64 * 1024;
const CURVE_INPUT_MAX_BYTES: usize = 4096;

pub(crate) fn help() -> Value {
    json!({
        "controls":{
            "exposure":{"minimum":-5,"maximum":5,"default":0,"unit":"EV"},
            "temperature":{"minimum":2000,"maximum":50000,"default":6500,"unit":"K"},
            "tint":{"minimum":-150,"maximum":150,"default":0}
        },
        "settings":"Edits patch the current settings and render again from the original. Use --reset alone to clear global settings and local masks and restore the original PNG. Existing placed layers retain the pixels they had when placed.",
        "sections":{"light":"Exposure", "white_balance":"Temperature and tint",
                    "options":["--light-enabled true|false","--white-balance-enabled true|false"],
                    "scope":"Bypass retains the saved sliders and uses neutral settings for that global section. Local masks, master tone curve, optics and crop remain active. Reset returns both sections to enabled defaults.",
                    "revision":"Pass --if-revision for bypass previews, changes to section states or edits to a photo with a bypassed section."},
        "inputs":"Add-photo and add-photos recognize PNG, JPEG and the supported DNG subset by content.",
        "dng":"Classic TIFF DNG with a single full-image directory, uncompressed stripped 16-bit unsigned RGB LinearRaw or one of four Bayer layouts, standard orientation, black and white levels, ColorMatrix1 and AsShotNeutral. Dimensions 2–16,384 per axis and at most 9 million pixels. Other RAW formats are outside scope.",
        "privacy":"DNG imports embed the original file, including its metadata, in the saved project. Photo queries, inspect and Studio assets expose only normalized PNGs or digests.",
        "limits":{"maximum_batch_import_bytes":liris::PHOTO_IMPORT_MAX_BATCH_BYTES,"maximum_project_bytes":liris::MAX_FILE_BYTES},
        "crop":{
            "input":"--crop X,Y,WIDTH,HEIGHT in integer pixels. Use --clear-crop to preview or restore the full frame without removing other adjustments.",
            "coordinates":"Half-open rectangle relative to the top-left of the full developed canvas, after manual optics. Masks remain in original source coordinates.",
            "behavior":"No scaling or rotation. The saved width/height refer to the committed result. Crop metadata records the retained source size. Future placement, exports and print use the result.",
            "example":[16,9,87,67],
            "revision":"Pass --if-revision when saving or clearing the crop."
        },
        "optics":{
            "controls":{
                "distortion":{"minimum":-100,"maximum":100,"default":0},
                "vignetting":{"minimum":-100,"maximum":100,"default":0,"positive":"lightens corners"}
            },
            "frame":"The original canvas dimensions are preserved. Distortion uses centered bicubic correction with extended edges. Local masks keep their original source positions.",
            "illumination":"Radial fourth-power falloff in linear light, reaching ±1.5 EV at the normalized corners. Runs before lens resampling.",
            "reset":"--reset-optics clears only catalog lens settings. Pass --if-revision when saving or resetting optics."
        },
        "master_curve":{
            "input":"--master-curve FILE|- reads ordered [input,output] pairs in 0–1. Use [] or --clear-master-curve to clear only the curve.",
            "limits":{"max_points":liris::PHOTO_MAX_TONE_POINTS,"minimum_input_spacing":1.0/1024.0,"maximum_input_bytes":CURVE_INPUT_MAX_BYTES},
            "endpoints":[[0,0],[1,1]],
            "interpolation":"Monotone cubic on rendered sRGB Rec.709-weighted code luma. Outputs are nondecreasing. Chroma is preserved within gamut.",
            "example":[[0,0],[0.22,0.32],[0.75,0.70],[1,1]],
            "revision":"Supply --if-revision when saving a master curve or local saturation/shadows."
        },
        "local_masks":{
            "input":"--masks FILE|- reads a UTF-8 JSON array. It replaces all masks. Use [] or --clear-masks to clear masks while retaining global settings.",
            "max_input_bytes":MASK_INPUT_MAX_BYTES,
            "max_masks":liris::PHOTO_MAX_LOCAL_MASKS,
            "max_components_per_mask":liris::PHOTO_MAX_MASK_COMPONENTS,
            "max_total_components":liris::PHOTO_MAX_LOCAL_COMPONENTS,
            "max_pixel_component_work":liris::PHOTO_MAX_MASK_WORK,
            "mask":"Unique id, printable name (1–80 characters), optional exposure (-5..5 EV), shadows and saturation (-100..100), visible, invert, and components. Shadows affect dark tones most, taper toward highlights, and leave black/white fixed.",
            "geometry":"Linear: start and end normalized pairs, full at start and fading to zero at end. Radial: center normalized pair, rx and ry in (0,2] relative to longer side, optional angle (-360..360 clockwise) and feather (0..100).",
            "component_ops":"add (default), subtract, intersect. First component must add. Optional invert applies before combining."
        },
        "preview":"Read-only PNG of the proposed settings. It shares the same development logic as apply.",
        "export":{"formats":["png","jpeg"],"stdout_default":"png","file_inference":"JPEG for .jpg or .jpeg; otherwise PNG",
            "jpeg_quality":jpeg_cli::quality_info(),"jpeg_matte":"white","source":"current saved development"},
        "batch_examples":{
            "develop":{"op":"develop_photo","id":"frame","exposure":1.25,"temperature":7200,"tint":-12},
            "masks":{"op":"develop_photo","id":"frame","masks":[{"id":"sky","name":"Sky","exposure":-1,"components":[{"kind":"linear","start":[0,0],"end":[0,0.6]}]}]},
            "curve":{"op":"develop_photo","id":"frame","master_curve":[[0,0],[0.25,0.35],[1,1]]},
            "crop":{"op":"develop_photo","id":"frame","crop":{"x":16,"y":9,"width":87,"height":67}},
            "optics":{"op":"develop_photo","id":"frame","optics":{"distortion":-35,"vignetting":45}},
            "reset":{"op":"develop_photo","id":"frame","reset":true}
        }
    })
}

pub(crate) fn options() -> Vec<Value> {
    vec![
        json!({"name":"--exposure","type":"number","minimum":-5,"maximum":5,"required":false}),
        json!({"name":"--temperature","type":"integer","minimum":2000,"maximum":50000,"required":false}),
        json!({"name":"--light-enabled","type":"boolean","required":false,"requires_revision":true}),
        json!({"name":"--white-balance-enabled","type":"boolean","required":false,"requires_revision":true}),
        json!({"name":"--tint","type":"number","minimum":-150,"maximum":150,"required":false}),
        json!({"name":"--masks","type":"file-or-stdin","required":false,"maximum_bytes":MASK_INPUT_MAX_BYTES,"conflicts_with":["--reset","--clear-masks"]}),
        json!({"name":"--clear-masks","type":"switch","required":false,"conflicts_with":["--reset","--masks"]}),
        json!({"name":"--master-curve","type":"file-or-stdin","required":false,"maximum_bytes":CURVE_INPUT_MAX_BYTES,"conflicts_with":["--reset","--clear-master-curve"]}),
        json!({"name":"--clear-master-curve","type":"switch","required":false,"conflicts_with":["--reset","--master-curve"]}),
        json!({"name":"--distortion","type":"number","minimum":-100,"maximum":100,"required":false,"conflicts_with":["--reset-optics"]}),
        json!({"name":"--vignetting","type":"number","minimum":-100,"maximum":100,"required":false,"conflicts_with":["--reset-optics"]}),
        json!({"name":"--crop","type":"x,y,width,height-integer-pixels","required":false,"conflicts_with":["--clear-crop","--reset"]}),
        json!({"name":"--clear-crop","type":"switch","required":false,"conflicts_with":["--crop","--reset"]}),
        json!({"name":"--reset-optics","type":"switch","required":false,"conflicts_with":["--distortion","--vignetting"]}),
        json!({"name":"--reset","type":"switch","required":false,"exclusive":true}),
    ]
}

pub(crate) fn revision_index(args: &[String], mut index: usize) -> Option<usize> {
    while let Some(option) = args.get(index).map(String::as_str) {
        match option {
            "--if-revision" => return Some(index),
            "--reset"
            | "--clear-masks"
            | "--clear-master-curve"
            | "--reset-optics"
            | "--clear-crop" => index += 1,
            _ => index += 2,
        }
    }
    None
}

fn patch(id: &str, flags: &[String]) -> Result<PhotoDevelopmentEdit> {
    let mut patch = json!({"id":id});
    if flags == ["--reset"] {
        patch["reset"] = json!(true);
    } else {
        if flags.is_empty() {
            return Err("Supply development settings, a selective clear, or --reset alone".into());
        }
        let mut flags = flags.iter();
        while let Some(flag) = flags.next().map(String::as_str) {
            if matches!(flag, "--distortion" | "--vignetting" | "--reset-optics") {
                if patch.get("optics").is_none() {
                    patch["optics"] = json!({});
                }
                let optics = patch["optics"]
                    .as_object_mut()
                    .expect("optics options object");
                if flag == "--reset-optics" {
                    if !optics.is_empty() {
                        return Err("--reset-optics cannot be combined with optical amounts".into());
                    }
                    optics.insert("reset".into(), json!(true));
                } else {
                    let field = &flag[2..];
                    if optics.contains_key("reset") || optics.contains_key(field) {
                        return Err(format!("Repeated or conflicting development option {flag}"));
                    }
                    let value = flags
                        .next()
                        .ok_or_else(|| format!("{flag} requires a value"))?;
                    optics.insert(field.into(), json!(finite_number(value, flag)?));
                }
                continue;
            }

            let field = match flag {
                "--exposure" => "exposure",
                "--tint" => "tint",
                "--light-enabled" => "light_enabled",
                "--white-balance-enabled" => "white_balance_enabled",
                "--temperature" => "temperature",
                "--masks" | "--clear-masks" => "masks",
                "--master-curve" | "--clear-master-curve" => "master_curve",
                "--crop" | "--clear-crop" => "crop",
                "--reset" => return Err("--reset must be used alone".into()),
                _ => return Err(format!("Unknown development option {flag}")),
            };
            if patch.get(field).is_some() {
                return Err(format!("Repeated or conflicting development option {flag}"));
            }
            if flag == "--clear-crop" {
                patch[field] = json!({"reset":true});
                continue;
            }
            if matches!(flag, "--clear-masks" | "--clear-master-curve") {
                patch[field] = json!([]);
                continue;
            }
            let value = flags
                .next()
                .ok_or_else(|| format!("{flag} requires a value"))?;
            patch[field] = match flag {
                "--light-enabled" | "--white-balance-enabled" => json!(match value.as_str() {
                    "true" => true,
                    "false" => false,
                    _ => return Err(format!("{flag} requires true or false")),
                }),
                "--exposure" | "--tint" => json!(finite_number(value, flag)?),
                "--temperature" => json!(
                    value
                        .parse::<u32>()
                        .ok()
                        .filter(|_| value.bytes().all(|byte| byte.is_ascii_digit()))
                        .ok_or("--temperature requires an integer in kelvin")?
                ),
                "--master-curve" => {
                    let bytes = crate::read_source(
                        value,
                        CURVE_INPUT_MAX_BYTES,
                        "Photo master curve JSON",
                    )?;
                    let curve: PhotoToneCurve = serde_json::from_slice(&bytes)
                        .map_err(|error| format!("Invalid photo master curve JSON: {error}"))?;
                    json!(curve)
                }
                "--crop" => {
                    let values=value.split(',').map(|part|part.trim().parse::<u32>()
                        .map_err(|_|"--crop requires X,Y,WIDTH,HEIGHT as nonnegative integer pixels"))
                        .collect::<std::result::Result<Vec<_>,_>>()?;
                    let [x, y, width, height] = values.as_slice() else {
                        return Err("--crop requires X,Y,WIDTH,HEIGHT".into());
                    };
                    json!({"x":x,"y":y,"width":width,"height":height})
                }
                "--masks" => {
                    let bytes =
                        crate::read_source(value, MASK_INPUT_MAX_BYTES, "Photo masks JSON")?;
                    let masks: Vec<PhotoLocalMask> = serde_json::from_slice(&bytes)
                        .map_err(|error| format!("Invalid photo masks JSON: {error}"))?;
                    json!(masks)
                }
                _ => unreachable!(),
            };
        }
    }
    serde_json::from_value(patch).map_err(|error| error.to_string())
}

pub(crate) fn requires_revision(change: &Value) -> bool {
    change["op"] == "develop_photo"
        && (change.get("master_curve").is_some()
            || change.get("optics").is_some()
            || change.get("crop").is_some()
            || change.get("light_enabled").is_some()
            || change.get("white_balance_enabled").is_some()
            || change["masks"].as_array().is_some_and(|masks| {
                masks
                    .iter()
                    .any(|mask| mask.get("saturation").is_some() || mask.get("shadows").is_some())
            }))
}

pub(crate) fn change(args: &[String]) -> Result<Value> {
    let [id, flags @ ..] = args else {
        return Err("Expected liris photo develop PROJECT ID and settings".into());
    };
    let mut change = json!(patch(id, flags)?);
    change["op"] = json!("develop_photo");
    Ok(change)
}

pub(crate) fn preview(
    snapshot: &Snapshot,
    args: &[String],
    guarded: bool,
) -> Result<Option<Value>> {
    let [id, output, flags @ ..] = args else {
        return Err(
            "Expected liris photo preview-development PROJECT ID OUTPUT|- and settings".into(),
        );
    };
    let edit = patch(id, flags)?;
    if !guarded && edit.changes_sections() {
        return Err("Previewing a development section enabled state requires --if-revision".into());
    }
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
