use std::collections::BTreeMap;

use liris::{
    EditBatch, PHOTO_IMPORT_MAX_BATCH_BYTES, PHOTO_MAX_PHOTOS, PhotoQuery, ProjectEdit,
    ProjectError, ProjectFile,
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

const PREVIEW: &str = "preview-import-photos";
const IMPORT: &str = "import-photos";
pub(crate) const VERBS: &[&str] = &[PREVIEW, IMPORT];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let mut options = vec![
        json!({"name":"--duplicates","type":"enum","values":["skip","keep"],"required":true}),
        option("if-revision", "nonnegative-integer", true),
        option("recipe", "sparse-develop-json-file-or-stdin", false),
    ];
    if verb == IMPORT {
        options.push(option("if-batch", "reviewed-batch-sha256", true));
    }
    let receipt = if verb == IMPORT {
        " --if-batch BATCH_SHA256"
    } else {
        ""
    };
    Some(json!({
        "verb":verb,
        "syntax":format!("liris photo {verb} PROJECT ID IMAGE [ID IMAGE ...] --duplicates skip|keep --if-revision N{receipt} [--recipe FILE|-]"),
        "arguments":[argument("project","project-file",true),argument("photos","photo-id-and-local-file-pairs",true)],
        "options":options,"examples":[format!("liris photo {verb} catalog.json shoreline coast.png --duplicates skip --if-revision 4{receipt} --recipe recipe.json")],
        "scope":"Matching PNG/JPEG originals use normalized pixel content. Matching supported DNG originals use exact retained source bytes. Paths and names never establish matches. Skip filters matching sources and conflicting IDs. Keep admits matching sources with distinct new IDs and refuses ID conflicts.",
        "recipe":{"example":{"exposure":0.5},"allowed":["exposure","temperature","tint"],"scope":"Accepted new photos only"},
        "review":"Import requires the reviewed project revision and content receipt. The receipt binds the ordered transfer, exact supplied files, policy and recipe.",
        "limits":{"maximum_photos":PHOTO_MAX_PHOTOS,"maximum_input_bytes":PHOTO_IMPORT_MAX_BATCH_BYTES}
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [path, args @ ..] = args else {
        return Err("Specify a native Photo catalog and ID/file pairs".into());
    };
    let split = args
        .iter()
        .position(|item| item.starts_with("--"))
        .unwrap_or(args.len());
    let (pairs, flags) = args.split_at(split);
    if pairs.is_empty()
        || !pairs.len().is_multiple_of(2)
        || pairs.len() / 2 > PHOTO_MAX_PHOTOS
        || pairs.chunks_exact(2).any(|pair| pair[1] == "-")
    {
        return Err(format!(
            "Supply up to {PHOTO_MAX_PHOTOS} Photo ID and local file pairs"
        ));
    }
    if !flags.len().is_multiple_of(2) {
        return Err("Supply a value for each photo import option".into());
    }
    let mut options = BTreeMap::new();
    for pair in flags.chunks_exact(2) {
        let key = pair[0].as_str();
        if !(matches!(key, "--duplicates" | "--recipe" | "--if-revision")
            || verb == IMPORT && key == "--if-batch")
        {
            return Err(format!("Unknown photo import option {key:?}"));
        }
        if options.insert(key, pair[1].as_str()).is_some() {
            return Err(format!("Repeated photo import option {key}"));
        }
    }
    let duplicates = options
        .get("--duplicates")
        .copied()
        .filter(|value| matches!(*value, "skip" | "keep"))
        .ok_or("Use --duplicates skip or --duplicates keep")?;
    let revision = options
        .get("--if-revision")
        .and_then(|value| value.parse::<u64>().ok())
        .ok_or("Reviewed photo imports require --if-revision N")?;
    let expected = if verb == IMPORT {
        Some(
            options
                .get("--if-batch")
                .copied()
                .ok_or("Import requires --if-batch from its preview")?,
        )
    } else {
        None
    };
    let file = ProjectFile::new(path);
    let snapshot = file.read().map_err(|error| error.to_string())?;
    if revision != snapshot.revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let mut remaining = PHOTO_IMPORT_MAX_BATCH_BYTES;
    let photos: Vec<_> = pairs
        .chunks_exact(2)
        .map(|pair| {
            let mut photo = super::library::import_photo(&pair[0], &pair[1], None, &mut remaining)?;
            photo
                .as_object_mut()
                .expect("photo import operation")
                .remove("op");
            Ok::<_, String>(photo)
        })
        .collect::<Result<_>>()?;
    let mut change = json!({"op":"import_photo_choices","duplicates":duplicates,"photos":photos});
    if let Some(path) = options.get("--recipe") {
        let raw = super::read_input(path, 4096, "photo import recipe")?;
        change["recipe"] = serde_json::from_slice(&raw)
            .map_err(|error| format!("Invalid photo import recipe: {error}"))?;
    }
    let mut report = if let Some(expected) = expected {
        change["if_batch"] = json!(expected);
        let before = snapshot.document.photos(&PhotoQuery::default(), None)?;
        let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
        let updated = file
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?;
        let after = updated.document.photos(&PhotoQuery::default(), None)?;
        let start = before["photos"].as_array().expect("photo list").len();
        let added: Vec<_> = after["photos"]
            .as_array()
            .expect("photo list")
            .iter()
            .skip(start)
            .map(|row| &row["id"])
            .collect();
        json!({"revision":updated.revision,"batch_sha256":expected,"added":added})
    } else {
        let mut plan = snapshot.document.preview_edit(change)?;
        plan["revision"] = json!(revision);
        plan
    };
    report["command"] = json!(verb);
    Ok(Some(report))
}
