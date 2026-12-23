use std::path::Path;

use liris::{CONTACT_SHEET_MAX_FRAMES, ContactSheetOptions, Snapshot};
use serde_json::{Value, json};

use crate::{Result, jpeg_cli, write_binary_stdout};

pub(crate) const FORMAT: &str = "contact-sheet";

pub(crate) fn help() -> Value {
    json!({
        "format":FORMAT,
        "behavior":"Draws evenly spread frames of the range into one picture, with the frame number and the time under each. Use it to look at a whole shot in one step. The first and the last frame are always in it.",
        "output":"Use a .png or .jpg filename, or - for PNG on stdout.",
        "count":{"minimum":1,"maximum":CONTACT_SHEET_MAX_FRAMES,"default":12},
        "scale":"Without --scale, the frames shrink until the sheet is at most 1536 pixels wide.",
        "file_response":["revision","output","format","width","height","columns","rows","scale","frames","bytes"]
    })
}

pub(crate) fn render(
    snapshot: &Snapshot,
    target: &str,
    options: ContactSheetOptions<'_>,
) -> Result<Option<Value>> {
    let jpeg = jpeg_cli::has_jpeg_extension(target);
    let png = Path::new(target)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("png"));
    if target != "-" && !jpeg && !png {
        return Err("A contact sheet requires a .png or .jpg filename or -".into());
    }
    if options.quality.is_some() && !jpeg {
        return Err("--quality requires a .jpg contact sheet".into());
    }
    let options = ContactSheetOptions {
        quality: jpeg.then(|| options.quality.unwrap_or(liris::JPEG_DEFAULT_QUALITY)),
        ..options
    };
    if target == "-" {
        let (bytes, _) = snapshot.document.render_contact_sheet(options)?;
        return write_binary_stdout(&bytes);
    }
    let sheet = snapshot
        .write_contact_sheet(Path::new(target), options)
        .map_err(|error| error.to_string())?;
    let mut report = json!(sheet);
    report["revision"] = json!(snapshot.revision);
    report["output"] = json!(target);
    report["format"] = json!(FORMAT);
    if let Some(board) = options.animation.board {
        report["board"] = json!(board);
    }
    Ok(Some(report))
}
