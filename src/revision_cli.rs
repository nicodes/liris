use liris::{ProjectEdit, ProjectFile, RevisionLayer};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "list-revisions",
    "compare-revisions",
    "preview-revision-jump",
    "jump-revision",
    "render-revision",
    "copy-revision",
    "comment-revision",
    "revert-revision-layer",
];

pub(crate) fn describe(namespace: &str, verb: &str) -> Option<Value> {
    let (positions, detail) = match verb {
        "list-revisions" => (
            "",
            "Lists retained saved revisions in navigation order, with the current write guard and any unidentified legacy entries.",
        ),
        "compare-revisions" => (
            " FROM TO",
            "Compares two saved revision IDs in history order. Layer details include changed fields and whether the inverse can be applied.",
        ),
        "preview-revision-jump" => (
            " SAVED",
            "Reviews the exact Undo or Redo steps and changed content for a retained saved revision ID without writing.",
        ),
        "jump-revision" => (
            " SAVED",
            "Moves the history cursor to the selected saved revision in one guarded write. Retains Undo and Redo states so you can jump back.",
        ),
        "render-revision" => (
            " SAVED",
            "Writes the first artwork board as PNG to stdout using the native renderer.",
        ),
        "copy-revision" => (
            " SAVED OUTPUT",
            "Copies a retained Undo, current or Redo document into a new editable revision-zero project. Use a new .json path or - for stdout. Local review, handoff, sync and history metadata and assets used only by other revisions are excluded. Layers, including hidden layers and their assets, are retained in the copy. An embedded Smart Object must already be a canonical standalone snapshot. Original referenced media bytes can contain their own metadata.",
        ),
        "comment-revision" => (
            " FROM TO LAYER TEXT",
            "Stores a local comment of up to 512 characters on a changed layer. The note remains available while both revisions are retained.",
        ),
        "revert-revision-layer" => (
            " FROM TO LAYER",
            "Reverts the selected layer fields of a supported vector edit in one Undo step, preserving unrelated properties and edits.",
        ),
        _ => return None,
    };
    let writes = matches!(
        verb,
        "comment-revision" | "revert-revision-layer" | "jump-revision" | "copy-revision"
    );
    let args = std::iter::once(argument("file", "project-file", true))
        .chain(positions.split_whitespace().map(|word| {
            argument(
                &word.to_ascii_lowercase(),
                match word {
                    "LAYER" => "layer-id",
                    "TEXT" => "text",
                    "OUTPUT" => "new-project-file-or-stdout",
                    _ => "saved-revision-id",
                },
                true,
            )
        }))
        .collect::<Vec<_>>();
    let example = match verb {
        "list-revisions" => "",
        "compare-revisions" => " 1 2",
        "preview-revision-jump" | "jump-revision" => " 1 --if-revision 2",
        "render-revision" => " 1 > before.png",
        "copy-revision" => " 1 edit-copy.json --if-revision 2",
        "comment-revision" => " 1 2 emblem 'Review the fill' --if-revision 2",
        _ => " 1 2 emblem --if-revision 2",
    };
    let guard = if writes {
        " --if-revision N"
    } else {
        " [--if-revision N]"
    };
    Some(json!({
        "verb": verb, "syntax": format!("liris {namespace} {verb} FILE{positions}{guard}"),
        "arguments":args, "options":[option("if-revision","nonnegative-integer",writes)],
        "examples":[format!("liris {namespace} {verb} drawing.json{example}")], "behavior":detail,
    }))
}

fn revision(value: &str) -> Result<u64> {
    if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
        return value.parse().map_err(|_| "invalid revision number".into());
    }
    Err("invalid revision number".into())
}

pub(crate) fn run(project: &ProjectFile, verb: &str, input: &[String]) -> Result<Option<Value>> {
    let (args, expected) = match input {
        [args @ .., flag, number] if flag == "--if-revision" => (args, Some(revision(number)?)),
        args => (args, None),
    };
    let result = match (verb, args) {
        ("list-revisions", []) => json!(
            project
                .revision_history(expected)
                .map_err(|error| error.to_string())?
        ),
        ("compare-revisions", [from, to]) => json!(
            project
                .compare_revisions(revision(from)?, revision(to)?, expected)
                .map_err(|error| error.to_string())?
        ),
        ("preview-revision-jump", [id]) => json!(
            project
                .preview_revision_jump(revision(id)?, expected)
                .map_err(|error| error.to_string())?
        ),
        ("jump-revision", [id]) => {
            let expected = expected.ok_or("jump-revision requires --if-revision")?;
            let id = revision(id)?;
            let saved = project
                .update(Some(expected), ProjectEdit::JumpRevision(id))
                .map_err(|error| error.to_string())?;
            json!({"revision":saved.revision,"current":id,"action":verb})
        }
        ("render-revision", [id]) => {
            let data = project
                .render_revision(revision(id)?, expected)
                .map_err(|error| error.to_string())?;
            return crate::write_binary_stdout(&data);
        }
        ("copy-revision", [id, output]) => {
            let expected = expected.ok_or("copy-revision requires --if-revision")?;
            let saved = revision(id)?;
            if output == "-" {
                let data = project
                    .copy_revision(saved, expected)
                    .map_err(|error| error.to_string())?;
                return crate::write_binary_stdout(&data);
            }
            let bytes = project
                .write_revision_copy(saved, expected, std::path::Path::new(output))
                .map_err(|error| error.to_string())?;
            json!({"source_revision":expected,"saved":saved,"revision":0,"bytes":bytes})
        }
        ("comment-revision", [from, to, layer, _])
        | ("revert-revision-layer", [from, to, layer]) => {
            let expected = expected.ok_or("revision edits require --if-revision")?;
            let target = RevisionLayer {
                from: revision(from)?,
                to: revision(to)?,
                layer: layer.clone(),
            };
            let edit = if let [_, _, _, text] = args {
                ProjectEdit::CommentRevision(target, text.clone())
            } else {
                ProjectEdit::RevertRevisionLayer(target)
            };
            let saved = project
                .update(Some(expected), edit)
                .map_err(|error| error.to_string())?;
            json!({"revision":saved.revision,"action":verb})
        }
        _ => return Err(format!("invalid arguments for {verb}. Run {verb} --help")),
    };
    Ok(Some(result))
}
