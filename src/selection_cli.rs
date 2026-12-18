use std::{
    collections::BTreeMap,
    io::{self, Write},
    path::Path,
};

use liris::{MAX_SELECTION_BYTES, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option, read_source};

pub(crate) const VERBS: &[&str] = &["copy-selection", "preview-paste", "paste-selection"];

pub(crate) fn describe(workspace: &str, verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let copy = verb == "copy-selection";
    let (filename, flags, example) = if copy {
        (
            "OUTPUT",
            "[--ids ID,ID] [--if-revision N]",
            "source.json artwork.liris-selection --ids poster",
        )
    } else {
        (
            "INPUT",
            "[--dx X] [--dy Y] --if-revision N",
            "target.json artwork.liris-selection --dx 12 --if-revision 3",
        )
    };
    let mut options = vec![option("if-revision", "nonnegative-integer", !copy)];
    if copy {
        options.push(option("ids", "comma-separated-layer-or-group-ids", false));
    } else {
        options.extend([
            option("dx", "document-coordinate", false),
            option("dy", "document-coordinate", false),
        ]);
    }
    Some(json!({
        "verb":verb,
        "syntax":format!("liris {workspace} {verb} PROJECT {filename}|- {flags}"),
        "arguments":[argument("file","project-file",true),argument(&filename.to_ascii_lowercase(),"selection-file-or-stdin-stdout",true)],
        "options":options,
        "maximum_bytes":MAX_SELECTION_BYTES,
        "behavior":match verb {
            "copy-selection" => "Writes the current selection or specified static layers and groups with their referenced assets. Use - for stdout. Existing outputs are protected.",
            "preview-paste" => "Checks the guarded destination and reports the proposed IDs and document bounds. Use - for stdin.",
            _ => "Pastes static editable artwork with fresh IDs as one undoable edit. Use - for stdin.",
        },
        "examples":[format!("liris {workspace} {verb} {example}")],
    }))
}

pub(crate) fn run(project: &ProjectFile, verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, flags @ ..] = args else {
        return Err("Provide a selection file or -".into());
    };
    let copy = verb == "copy-selection";
    let mut pairs = flags.chunks_exact(2);
    let mut options = BTreeMap::new();
    for pair in &mut pairs {
        if options.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("Duplicate selection option {:?}", pair[0]));
        }
    }
    if !pairs.remainder().is_empty() {
        return Err("Selection options require values".into());
    }
    let expected = options
        .remove("--if-revision")
        .map(|revision| {
            revision
                .parse::<u64>()
                .ok()
                .filter(|_| revision.bytes().all(|byte| byte.is_ascii_digit()))
                .ok_or("Expected a nonnegative --if-revision integer")
        })
        .transpose()?;
    if copy {
        let ids: Vec<_> = options
            .remove("--ids")
            .map(|value| value.split(',').map(str::to_owned).collect())
            .unwrap_or_default();
        if !options.is_empty() {
            return Err("Unknown copy-selection options".into());
        }
        if file == "-" {
            let bytes = project
                .copy_selection(&ids, expected)
                .map_err(|error| error.to_string())?;
            io::stdout()
                .lock()
                .write_all(&bytes)
                .map_err(|error| error.to_string())?;
            return Ok(None);
        }
        let bytes = project
            .write_selection(Path::new(file), &ids, expected)
            .map_err(|error| error.to_string())?;
        return Ok(Some(json!({"action":verb,"bytes":bytes})));
    }

    let expected = expected.ok_or("Paste requires --if-revision")?;
    let mut coordinate = |name| {
        options.remove(name).map_or(Ok(0.0), |value| {
            value
                .parse::<f64>()
                .map_err(|_| format!("{name} requires a document coordinate"))
        })
    };
    let offset = [coordinate("--dx")?, coordinate("--dy")?];
    if !options.is_empty() {
        return Err("Unknown paste selection options".into());
    }
    let data = read_source(file, MAX_SELECTION_BYTES, "Liris selection")?;
    let plan = if verb == "preview-paste" {
        project.preview_paste_selection(expected, &data, offset)
    } else {
        project.paste_selection(expected, &data, offset)
    }
    .map_err(|error| error.to_string())?;
    Ok(Some(json!(plan)))
}
