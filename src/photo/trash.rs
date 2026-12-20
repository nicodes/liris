use liris::{PhotoTrashEdit, Snapshot};
use serde_json::{Value, json};

use crate::{Result, option, read_source};

const MAX_BODY: usize = 1024;
pub(crate) const TRASH_EXAMPLE: &str =
    r#"shoot.json --spec '{"action":"trash","id":"cedar"}' --if-revision 6"#;
pub(crate) const RESTORE_EXAMPLE: &str =
    r#"shoot.json --spec '{"action":"restore","id":"cedar"}' --if-revision 8"#;

pub(crate) fn options() -> Vec<Value> {
    vec![option("spec", "photo-trash-json-or-stdin", true)]
}

pub(crate) fn help() -> Value {
    json!({
        "action":["trash","restore"],
        "required_fields":["action","id"],
        "trash":"Move the complete active catalog photo to Recently deleted. Live filters, albums and exports exclude it.",
        "restore":"Return the same stable ID, source, saved edits and metadata at its retained order. Available album memberships return in their previous order. A deleted album is skipped, including when a new album uses the same ID.",
        "preview":"Report the photo and its available or removed album memberships without saving.",
        "guards":"Unassign from the print layout, remove stack membership, and detach any linked virtual copies before moving a photo to Recently deleted. The ID is reserved while in Recently deleted.",
        "limits":{"maximum_recently_deleted":liris::PHOTO_MAX_TRASH,"input_bytes":MAX_BODY},
        "batch_example":{"op":"edit_photo_trash","edit":{"action":"trash","id":"cedar"}}
    })
}

fn spec(args: &[String]) -> Result<PhotoTrashEdit> {
    let [flag, value] = args else {
        return Err("Supply --spec JSON or --spec - for stdin.".into());
    };
    if flag != "--spec" || value.len() > MAX_BODY {
        return Err(format!(
            "Supply --spec JSON up to {MAX_BODY} bytes or --spec - for stdin."
        ));
    }
    if value == "-" {
        serde_json::from_slice(&read_source(value, MAX_BODY, "Photo recovery")?)
    } else {
        serde_json::from_str(value)
    }
    .map_err(|error| error.to_string())
}

pub(crate) fn read(snapshot: &Snapshot, args: &[String]) -> Result<Value> {
    let id = match args {
        [] => None,
        [id] => Some(id.as_str()),
        _ => return Err("Expected photo read-photo-trash PROJECT [PHOTO]".into()),
    };
    let mut report = snapshot.document.read_photo_trash(id)?;
    report["revision"] = json!(snapshot.revision);
    Ok(report)
}

pub(crate) fn preview(snapshot: &Snapshot, args: &[String]) -> Result<Value> {
    let mut report = snapshot.document.preview_photo_trash(&spec(args)?)?;
    report["revision"] = json!(snapshot.revision);
    Ok(report)
}

pub(crate) fn change(args: &[String]) -> Result<Value> {
    Ok(json!({"op":"edit_photo_trash","edit":spec(args)?}))
}
