use std::path::Path;

use liris::{PhotoSlidesOptions, Snapshot};
use serde_json::{Value, json};

use crate::{Result, write_binary_stdout};

pub(crate) const LAYOUTS: &[&str] = &["fit", "1", "2", "4", "1title", "2title", "4title"];

pub(crate) fn help() -> Value {
    json!({
        "layouts":LAYOUTS,
        "default_layout":"fit",
        "default_captions":false,
        "scope":"Select one album or saved filter. Omit both to include the whole Photo library in its current order.",
        "preview":"Returns slide geometry in points with 960 × 540 dimensions. Preview and export leave the project and its Docs deck unchanged.",
        "output":"New editable widescreen PPTX with committed Photo pixels as embedded pictures. Title layouts and optional captions show photo name stems. .pptx files must be new. Use - for binary stdout.",
        "maximum_photos":liris::PHOTO_MAX_PHOTOS,
        "maximum_output_bytes":liris::PPTX_MAX_BYTES
    })
}

pub(crate) fn revision_index(args: &[String], mut index: usize) -> Option<usize> {
    while let Some(flag) = args.get(index).map(String::as_str) {
        match flag {
            "--if-revision" => return Some(index),
            "--captions" => index += 1,
            _ => index += 2,
        }
    }
    None
}

fn options(args: &[String]) -> Result<PhotoSlidesOptions> {
    let mut value = json!({});
    let mut flags = args.iter();
    while let Some(flag) = flags.next().map(String::as_str) {
        let key = match flag {
            "--album" => "album",
            "--filter" => "filter",
            "--layout" => "layout",
            "--captions" => "captions",
            _ => return Err(format!("Unknown Photo slideshow option {flag}")),
        };
        if value.get(key).is_some() {
            return Err(format!("Repeated Photo slideshow option {flag}"));
        }
        value[key] = if flag == "--captions" {
            json!(true)
        } else {
            json!(
                flags
                    .next()
                    .ok_or_else(|| format!("{flag} requires a value"))?
            )
        };
    }
    if value.get("album").is_some() && value.get("filter").is_some() {
        return Err("Choose either --album or --filter".into());
    }
    serde_json::from_value(value).map_err(|error| error.to_string())
}

pub(crate) fn preview(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let mut preview = snapshot.document.preview_photo_slides(&options(args)?)?;
    preview["revision"] = json!(snapshot.revision);
    Ok(Some(preview))
}

pub(crate) fn export(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let [output, flags @ ..] = args else {
        return Err("Expected liris photo export-slides PROJECT OUTPUT.pptx|-".into());
    };
    let options = options(flags)?;
    if output == "-" {
        return write_binary_stdout(&snapshot.document.export_photo_slides(&options)?);
    }
    let path = Path::new(output);
    if !path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pptx"))
    {
        return Err("Photo slideshow output requires a .pptx extension".into());
    }
    let bytes = snapshot
        .write_photo_slides(path, &options)
        .map_err(|error| error.to_string())?;
    Ok(Some(json!({
        "revision":snapshot.revision, "output":output, "format":"pptx", "bytes":bytes,
        "layout":options.layout, "captions":options.captions
    })))
}
