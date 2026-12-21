use std::{
    collections::BTreeMap,
    io::{self, Write},
    path::Path,
};

use liris::{MAX_SELECTION_BYTES, ProjectFile, SelectionExportFormat, SelectionExportRequest};
use serde_json::{Value, json};

use crate::{Result, argument, option, read_source};

pub(crate) const VERBS: &[&str] = &[
    "copy-selection",
    "preview-paste",
    "paste-selection",
    "preview-selection-export",
    "export-selection",
];

pub(crate) fn describe(workspace: &str, verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    if matches!(verb, "preview-selection-export" | "export-selection") {
        let export = verb == "export-selection";
        let destination = if export { " OUTPUT|-" } else { "" };
        let example = if export { " mark.png" } else { "" };
        let mut arguments = vec![argument("file", "project-file", true)];
        if export {
            arguments.push(argument("output", "new-file-or-stdout", true));
        }
        return Some(json!({
            "verb":verb,
            "syntax":format!("liris {workspace} {verb} PROJECT{destination} --format png|svg|pdf [--ids ID,ID] --if-revision N"),
            "arguments":arguments,
            "options":[option("format","png|svg|pdf",true),option("ids","comma-separated-layer-or-group-ids",false),option("if-revision","nonnegative-integer",true)],
            "behavior":"Review or export the saved still selection, or explicit IDs, without editing the project. Export uses a local origin and a whole-unit crop around the isolated artwork. Visible locked art is included. Hidden objects and guides are excluded. Choose the owner of a clip to preserve the clip. Unsupported backdrop, timed and live dependencies fail. PNG is transparent, SVG is standalone, PDF is vector only. Background, neighboring art and source names are omitted. Existing output files are protected.",
            "examples":[format!("liris {workspace} {verb} artwork.json{example} --format png --ids mark --if-revision 0")]
        }));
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
    let export = verb == "export-selection";
    let review = verb == "preview-selection-export";
    let (file, flags) = if review {
        ("", args)
    } else if let Some((file, flags)) = args.split_first() {
        (file.as_str(), flags)
    } else {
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
    if export || review {
        let request = SelectionExportRequest {
            revision: expected.ok_or("Selection export requires --if-revision")?,
            ids: options
                .remove("--ids")
                .map(|value| value.split(',').map(str::to_owned).collect())
                .unwrap_or_default(),
            format: SelectionExportFormat::parse(
                options
                    .remove("--format")
                    .ok_or("Selection export requires --format")?,
            )?,
        };
        if !options.is_empty() {
            return Err("Unknown selection export options".into());
        }
        if review {
            let preview = project
                .review_selection_export(&request)
                .map_err(|error| error.to_string())?;
            return Ok(Some(json!(preview)));
        }
        if file == "-" {
            let bytes = project
                .export_selection(&request)
                .map_err(|error| error.to_string())?;
            io::stdout()
                .lock()
                .write_all(&bytes)
                .map_err(|error| error.to_string())?;
            return Ok(None);
        }
        let bytes = project
            .write_selection_export(Path::new(file), &request)
            .map_err(|error| error.to_string())?;
        return Ok(Some(
            json!({"action":verb,"bytes":bytes,"revision":request.revision}),
        ));
    }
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
