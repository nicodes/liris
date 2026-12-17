use std::{collections::HashSet, path::Path};

use liris::{PhotoContactSheetOptions, PhotoContactSheetPaper, Snapshot};
use serde_json::{Value, json};

use crate::{Result, write_binary_stdout};

pub(crate) const FLAGS: &[(&str, &str)] = &[
    ("album", "album-id"),
    ("filter", "saved-filter-id"),
    ("photos", "comma-separated-photo-ids"),
    ("paper", "a4|letter"),
    ("columns", "integer-1-to-8"),
    ("rows", "integer-1-to-10"),
];

pub(crate) const SWITCHES: &[&str] = &["landscape", "captions", "no-captions", "page-numbers"];

pub(crate) fn help() -> Value {
    json!({
        "scope":"Omit the source to use the whole Photo library. Choose an album, saved filter, or comma-separated list of photo IDs. The ID list keeps its supplied order. Albums and filters use library order.",
        "default_layout":"A4 portrait, 3 columns by 4 rows, with filename captions.",
        "preview":"Omit output to read every page's placement in points. Supply a PNG output and optional one-based --page to preview one page.",
        "export":"The printable PDF places all pages at the selected A4 or Letter dimensions using the same 144 DPI page artwork as the PNG. Both commands use the committed photo development. Use a new path or - for binary stdout.",
        "maximum_photos":liris::PHOTO_MAX_PHOTOS,
        "maximum_output_bytes":liris::PDF_MAX_BYTES
    })
}

pub(crate) fn revision_index(args: &[String]) -> Option<usize> {
    let mut index = usize::from(args.first().is_some_and(|arg| !arg.starts_with("--")));
    while let Some(flag) = args.get(index).map(String::as_str) {
        if flag == "--if-revision" {
            return Some(index);
        }
        index += if flag
            .strip_prefix("--")
            .is_some_and(|name| SWITCHES.contains(&name))
        {
            1
        } else {
            2
        };
    }
    None
}

pub(crate) fn run(snapshot: &Snapshot, args: &[String], export: bool) -> Result<Option<Value>> {
    let (output, args) = match args {
        [output, flags @ ..] if !output.starts_with("--") => (Some(output.as_str()), flags),
        _ if export => {
            return Err("Expected liris photo export-contact-sheet PROJECT OUTPUT.pdf|-".into());
        }
        _ => (None, args),
    };
    let mut options = PhotoContactSheetOptions::default();
    let mut page = None;
    let mut flags = args.iter();
    let mut seen = HashSet::new();
    while let Some(flag) = flags.next().map(String::as_str) {
        if !seen.insert(flag) {
            return Err(format!("Repeated contact sheet option {flag}"));
        }
        let mut argument = || {
            flags
                .next()
                .map(String::as_str)
                .ok_or_else(|| format!("{flag} requires a value"))
        };
        match flag {
            "--album" => options.album = Some(argument()?.to_owned()),
            "--filter" => options.filter = Some(argument()?.to_owned()),
            "--photos" => {
                options.photos = Some(argument()?.split(',').map(str::to_owned).collect())
            }
            "--paper" => {
                options.paper = match argument()? {
                    "a4" => PhotoContactSheetPaper::A4,
                    "letter" => PhotoContactSheetPaper::Letter,
                    _ => return Err("--paper requires a4 or letter".into()),
                }
            }
            "--columns" => {
                options.columns = argument()?
                    .parse()
                    .map_err(|_| "--columns requires an integer from 1 to 8")?
            }
            "--rows" => {
                options.rows = argument()?
                    .parse()
                    .map_err(|_| "--rows requires an integer from 1 to 10")?
            }
            "--landscape" => options.landscape = true,
            "--captions" => options.captions = true,
            "--no-captions" => options.captions = false,
            "--page-numbers" => options.page_numbers = true,
            "--page" if !export && output.is_some() => {
                page = Some(
                    argument()?
                        .parse::<usize>()
                        .map_err(|_| "--page requires a positive page number")?,
                );
            }
            _ => return Err(format!("Unknown contact sheet option {flag}")),
        }
    }
    if seen.contains("--captions") && seen.contains("--no-captions") {
        return Err("Choose --captions or --no-captions".into());
    }
    let Some(output) = output else {
        let mut report =
            serde_json::to_value(snapshot.document.plan_photo_contact_sheet(&options)?)
                .map_err(|error| error.to_string())?;
        report["revision"] = json!(snapshot.revision);
        return Ok(Some(report));
    };
    let page = if export {
        None
    } else {
        Some(page.unwrap_or(1))
    };
    let extension = if export { "pdf" } else { "png" };
    if output == "-" {
        let bytes = if let Some(page) = page {
            snapshot
                .document
                .render_photo_contact_sheet(&options, page)?
        } else {
            snapshot.document.export_photo_contact_sheet(&options)?
        };
        return write_binary_stdout(&bytes);
    }
    let path = Path::new(output);
    if !path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
    {
        return Err(format!(
            "Contact sheet output requires a .{extension} extension"
        ));
    }
    let bytes = snapshot
        .write_photo_contact_sheet(path, &options, page)
        .map_err(|error| error.to_string())?;
    let mut report =
        json!({"revision":snapshot.revision,"output":output,"format":extension,"bytes":bytes});
    if let Some(page) = page {
        report["page"] = json!(page);
    }
    Ok(Some(report))
}
