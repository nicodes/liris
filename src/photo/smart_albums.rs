use liris::{PhotoSmartAlbumEdit, Snapshot};
use serde_json::{Value, json};

use crate::{Result, option, read_source};

const MAX_BODY: usize = 16 * 1024;

pub(crate) const EXAMPLE: &str = r#"shoot.json --spec '{"action":"create","id":"keepers","name":"Reviewed keepers","rule":{"kind":"all","rules":[{"kind":"any","rules":[{"kind":"rating","op":"at-least","value":4},{"kind":"flag","value":"pick"}]},{"kind":"not","rule":{"kind":"flag","value":"reject"}}]}}' --if-revision 7"#;

pub(crate) fn options() -> Vec<Value> {
    vec![option("spec", "smart-album-json-or-stdin", true)]
}

pub(crate) fn help() -> Value {
    json!({
        "edits": ["create", "update", "remove"],
        "identity": "Create and update take id, name and rule. Remove takes id. ID is shared with manual albums and an update preserves ID.",
        "matching": "Groups all and any take nonempty rules arrays. A not node takes one rule. Matches are recomputed from current saved catalog data and returned in library order.",
        "rating": {"op":["at-least","exactly","at-most"],"value":"integer from 0 (unrated) through 5"},
        "flag": {"value":["none","pick","reject"]},
        "label": {"value":["none","red","yellow","green","blue","purple"]},
        "text": {"field":["name","title","caption","creator","copyright","keyword"],"value":"case-insensitive substring"},
        "use": "Choose the saved ID with photo photos --album ID. Additional filters are applied to the matches.",
        "limits": {"albums":liris::PHOTO_MAX_SMART_ALBUMS,"depth":liris::PHOTO_SMART_MAX_DEPTH,"nodes":liris::PHOTO_SMART_MAX_NODES,"text_characters":liris::PHOTO_SMART_MAX_TEXT,"input_bytes":MAX_BODY},
        "batch_example": {"op":"edit_photo_smart_album","edit":{"action":"create","id":"keepers","name":"Keepers","rule":{"kind":"flag","value":"pick"}}}
    })
}

fn spec(args: &[String]) -> Result<PhotoSmartAlbumEdit> {
    let [flag, value] = args else {
        return Err("Supply --spec JSON or --spec - for stdin.".into());
    };
    if flag != "--spec" || value.len() > MAX_BODY {
        return Err(format!(
            "Supply --spec JSON up to {MAX_BODY} bytes or --spec - for stdin."
        ));
    }
    if value == "-" {
        serde_json::from_slice(&read_source(value, MAX_BODY, "Photo smart album")?)
    } else {
        serde_json::from_str(value)
    }
    .map_err(|error| error.to_string())
}

pub(crate) fn read(snapshot: &Snapshot, args: &[String]) -> Result<Value> {
    let id = match args {
        [] => None,
        [id] => Some(id.as_str()),
        _ => return Err("Expected photo read-smart-albums PROJECT [ALBUM]".into()),
    };
    let mut report = snapshot.document.read_photo_smart_albums(id)?;
    report["revision"] = json!(snapshot.revision);
    Ok(report)
}

pub(crate) fn preview(snapshot: &Snapshot, args: &[String]) -> Result<Value> {
    let mut report = snapshot.document.preview_photo_smart_album(&spec(args)?)?;
    report["revision"] = json!(snapshot.revision);
    Ok(report)
}

pub(crate) fn change(args: &[String]) -> Result<Value> {
    Ok(json!({"op":"edit_photo_smart_album","edit":spec(args)?}))
}
