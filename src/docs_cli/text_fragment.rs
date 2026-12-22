use std::path::Path;

use liris::{
    EditBatch, ProjectEdit, ProjectError, ProjectFile, TEXT_FRAGMENT_MAX_BYTES, TextFragment,
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "copy-text-fragment",
    "inspect-text-fragment",
    "preview-paste-text-fragment",
    "paste-text-fragment",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let fragment = argument("fragment", "text-fragment-json-file-or-stdin", true);
    let project = argument("project", "project-file", true);
    let range = argument("range", "paragraph-range-json", true);
    let revision = option("if-revision", "nonnegative-integer", true);
    let (syntax, example, arguments, options, behavior) = match verb {
        "inspect-text-fragment" => (
            "FRAGMENT",
            "quote.json",
            vec![fragment],
            vec![],
            "Validates and returns the portable fragment without opening a project.",
        ),
        "copy-text-fragment" => (
            "PROJECT RANGE_JSON --if-revision N [--output NEW_JSON]",
            r#"report.json '{"id":"p-1","start":0,"end":5}' --if-revision 2 --output quote.json"#,
            vec![project, range],
            vec![revision, option("output", "new-json-file", false)],
            "Copies text and direct inline marks to stdout or a new file without editing the project.",
        ),
        "preview-paste-text-fragment" | "paste-text-fragment" => (
            "PROJECT FRAGMENT RANGE_JSON --mode rich|plain --if-revision N",
            r#"brief.json quote.json '{"id":"p-1","start":5,"end":5}' --mode rich --if-revision 0"#,
            vec![project, fragment, range],
            vec![option("mode", "rich|plain", true), revision],
            if verb.starts_with("preview") {
                "Reports the proposed text, formatting and anchor shifts without saving."
            } else {
                "Inserts or replaces the selected text and saves one undoable edit."
            },
        ),
        _ => return None,
    };
    Some(json!({
        "verb":verb,"syntax":format!("liris docs {verb} {syntax}"),
        "examples":[format!("liris docs {verb} {example}")],
        "arguments":arguments,"options":options,"behavior":behavior,
        "limits":"One saved paragraph per range, with half-open Unicode scalar offsets at grapheme boundaries. Both paste seams must also remain grapheme boundaries. Equal target offsets insert at the caret. Rich preserves direct bold, italic, underline and strikethrough, while plain inserts with no direct marks. Both follow the target paragraph style. Review comments and note bodies stay local. Protected ranges and pending proposals may refuse edits. Fragment JSON up to 64 KiB with at most 16 KiB prose."
    }))
}

fn read_fragment(path: &str) -> Result<Vec<u8>> {
    if path != "-"
        && !std::fs::metadata(path)
            .map_err(|error| error.to_string())?
            .is_file()
    {
        return Err("Text fragment input must be a regular file or stdin".into());
    }
    crate::read_source(path, TEXT_FRAGMENT_MAX_BYTES, "text fragment")
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    if verb == "inspect-text-fragment" {
        let [source] = args else {
            return Err("Provide FRAGMENT or -".into());
        };
        return Ok(Some(
            serde_json::to_value(TextFragment::read(&read_fragment(source)?)?)
                .map_err(|error| error.to_string())?,
        ));
    }
    let (path, range, flag, revision, output, fragment) = match (verb, args) {
        ("copy-text-fragment", [path, range, flag, revision]) => {
            (path, range, flag, revision, None, None)
        }
        ("copy-text-fragment", [path, range, flag, revision, name, output])
            if name == "--output" =>
        {
            (path, range, flag, revision, Some(output), None)
        }
        (
            "preview-paste-text-fragment" | "paste-text-fragment",
            [path, source, range, name, mode, flag, revision],
        ) if name == "--mode" && matches!(mode.as_str(), "rich" | "plain") => {
            (path, range, flag, revision, None, Some((source, mode)))
        }
        _ => return Err("Check the command syntax with liris docs describe".into()),
    };
    if flag != "--if-revision" || range.len() > 1024 {
        return Err("Supply a bounded range JSON and --if-revision N".into());
    }
    let revision = revision.parse::<u64>().map_err(|_| "Invalid revision")?;
    let project = ProjectFile::new(path);
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let range: Value = serde_json::from_str(range).map_err(|error| error.to_string())?;
    let Some((source, mode)) = fragment else {
        let mut change = match range {
            Value::Object(fields) => fields,
            _ => return Err("Provide a paragraph range object".into()),
        };
        if change
            .insert("op".into(), json!("copy_text_fragment"))
            .is_some()
        {
            return Err("Supply range fields without an op field".into());
        }
        let fragment = snapshot.document.preview_edit(Value::Object(change))?;
        if let Some(output) = output {
            let bytes = serde_json::to_vec(&fragment).map_err(|error| error.to_string())?;
            TextFragment::read(&bytes)?.write_new(Path::new(output))?;
        }
        return Ok(Some(fragment));
    };
    let fragment = String::from_utf8(read_fragment(source)?).map_err(|error| error.to_string())?;
    let change = json!({"op":"paste_text_fragment","target":range,"mode":mode,"fragment":fragment});
    let mut report = snapshot.document.preview_edit(change.clone())?;
    let saved = if verb == "paste-text-fragment" {
        let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
        project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
            .revision
    } else {
        revision
    };
    report["revision"] = json!(saved);
    Ok(Some(report))
}
