use liris::{PhotoStackEdit, Snapshot};
use serde_json::{Value, json};

use crate::{Result, option, read_source};

const MAX_BODY: usize = 8 * 1024;

pub(crate) const EXAMPLE: &str = r#"shoot.json --spec '{"action":"create","id":"bracket","name":"Window bracket","members":["middle","dark","bright"],"collapsed":true}' --if-revision 3"#;

pub(crate) fn options() -> Vec<Value> {
    vec![option("spec", "photo-stack-json-or-stdin", true)]
}

pub(crate) fn help() -> Value {
    json!({
        "create":"Supply a stable id, name, ordered members and optional collapsed flag (default false). The first member is the cover.",
        "update":"Supply an existing id, new name and full ordered members. The collapse state is preserved.",
        "set_cover":"Supply id and photo. Move an existing member to the front while preserving other member order.",
        "set_collapsed":"Supply id and boolean collapsed.",
        "unstack":"Supply id. Remove stack metadata while retaining every photo and other catalog metadata.",
        "browse":"A collapsed stack shows its cover and member count in the unfiltered Studio library. Show all photos for editing individual members. Photo queries, albums and output selections still include all matching photos.",
        "protect":"Photos belong to at most one stack. Update or unstack before deleting any member. Virtual copies start outside stacks.",
        "limits":{"stacks":liris::PHOTO_MAX_STACKS,"members_per_stack":liris::PHOTO_STACK_MAX_MEMBERS,"input_bytes":MAX_BODY},
        "batch_example":{"op":"edit_photo_stack","edit":{"action":"create","id":"bracket","name":"Window bracket","members":["middle","dark","bright"],"collapsed":true}}
    })
}

fn spec(args: &[String]) -> Result<PhotoStackEdit> {
    let [flag, value] = args else {
        return Err("Supply --spec JSON or --spec - for stdin.".into());
    };
    if flag != "--spec" || value.len() > MAX_BODY {
        return Err(format!(
            "Supply --spec JSON up to {MAX_BODY} bytes or --spec - for stdin."
        ));
    }
    if value == "-" {
        serde_json::from_slice(&read_source(value, MAX_BODY, "Photo stack")?)
    } else {
        serde_json::from_str(value)
    }
    .map_err(|error| error.to_string())
}

pub(crate) fn read(snapshot: &Snapshot, args: &[String]) -> Result<Value> {
    let id = match args {
        [] => None,
        [id] => Some(id.as_str()),
        _ => return Err("Expected photo read-photo-stacks PROJECT [STACK]".into()),
    };
    let mut report = snapshot.document.read_photo_stacks(id)?;
    report["revision"] = json!(snapshot.revision);
    Ok(report)
}

pub(crate) fn preview(snapshot: &Snapshot, args: &[String]) -> Result<Value> {
    let mut report = snapshot.document.preview_photo_stack(&spec(args)?)?;
    report["revision"] = json!(snapshot.revision);
    Ok(report)
}

pub(crate) fn change(args: &[String]) -> Result<Value> {
    Ok(json!({"op":"edit_photo_stack","edit":spec(args)?}))
}
