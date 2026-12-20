use liris::Snapshot;
use serde_json::{Value, json};

use crate::Result;

const GROUPS: &[&str] = &["exposure", "white-balance", "masks"];

pub(crate) fn options() -> Vec<Value> {
    vec![
        json!({"name":"--target","type":"photo-id","required":true,"repeatable":true}),
        json!({"name":"--group","type":"enum","values":GROUPS,"required":true,"repeatable":true}),
    ]
}

pub(crate) fn help() -> Value {
    json!({
        "groups":{
            "exposure":"Saved exposure (EV) and Light enabled state",
            "white-balance":"Saved temperature (K), tint and White balance enabled state",
            "masks":"Replace the entire destination mask list, including its geometry and order. An empty source list clears destination masks. Normalized coordinates are reused with each destination's dimensions."
        },
        "maximum_targets":liris::PHOTO_SYNC_MAX_TARGETS,
        "preview":"Read-only dry run showing changed groups and saved before/after values per destination. It does not render images.",
        "apply":"Copy the selected groups from the saved source in one undoable edit. Use the preview revision to guard apply. Refuses a transfer with no changes.",
        "scope":"Same project catalog. Source and original assets, virtual-copy relationships, ratings, labels, flags, album membership, placed raster layers and unselected development settings are preserved. Other development controls are outside these groups.",
        "batch_example":{
            "op":"sync_photo_catalog",
            "source":"ridge","targets":["harbor","orchard"],"groups":["exposure"]
        }
    })
}

pub(crate) fn selection(args: &[String]) -> Result<Value> {
    let [source, flags @ ..] = args else {
        return Err("Select a source photo, destination photos and development groups".into());
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Supply a value for each catalog sync option".into());
    }
    let mut targets = Vec::new();
    let mut groups = Vec::new();
    for pair in flags.chunks_exact(2) {
        match pair[0].as_str() {
            "--target" => targets.push(&pair[1]),
            "--group" if GROUPS.contains(&pair[1].as_str()) => groups.push(&pair[1]),
            "--group" => return Err(format!("Unknown development group {:?}", pair[1])),
            other => return Err(format!("Unknown catalog sync option {other:?}")),
        }
    }
    Ok(json!({"source":source,"targets":targets,"groups":groups}))
}

pub(crate) fn preview(snapshot: &Snapshot, args: &[String]) -> Result<Value> {
    let selection = serde_json::from_value(selection(args)?).map_err(|error| error.to_string())?;
    let mut result = snapshot.document.preview_photo_catalog_sync(selection)?;
    result["revision"] = json!(snapshot.revision);
    Ok(result)
}
