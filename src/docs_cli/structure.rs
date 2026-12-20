use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile, ReportStructureAction};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "read-report-structure",
    "preview-report-structure",
    "apply-report-structure",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let read = verb == VERBS[0];
    let mut arguments = vec![argument("project", "project-file", true)];
    let mut options = vec![option("if-revision", "nonnegative-integer", true)];
    if !read {
        arguments.push(argument("heading", "heading-paragraph-id", true));
        options.push(option("action", "move-up|move-down|promote|demote", true));
    }
    let (select, example) = if read {
        ("", "")
    } else {
        (
            " HEADING --action move-up|move-down|promote|demote",
            " p-2 --action move-down",
        )
    };
    let mut result = json!({
        "verb":verb,
        "syntax":format!("liris docs {verb} PROJECT{select} --if-revision N"),
        "arguments":arguments,
        "options":options,
        "behavior":"Read stable paragraph IDs, heading levels, parents and exclusive subtree end indices in document order. Preview or apply swaps two adjacent heading sibling subtrees, or changes every heading level in the selected subtree by one. Body styles and ID-anchored content are kept. Preview shows affected order and levels; apply is one Undo.",
        "limits":"Heading levels 1–3. Level changes cannot reassign other headings or body paragraphs. Moves crossing named section starts or the table of contents anchor, and affected paragraphs with pending revisions, are refused.",
        "examples":[format!("liris docs {verb} report.json{example} --if-revision 4")],
        "route":"GET [PROJECT_PREFIX]/report-structure?revision=N[&heading=ID&action=ACTION]"
    });
    if !read {
        result["batch_example"] =
            json!([{"op":"edit_report_structure","heading":"p-2","action":"move-down"}]);
    }
    Some(result)
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let (path, flags) = args.split_first().ok_or("Provide a project path")?;
    let (heading, flags) = if verb == VERBS[0] {
        (None, flags)
    } else {
        let (heading, flags) = flags
            .split_first()
            .ok_or("Provide a heading paragraph ID")?;
        (Some(heading.as_str()), flags)
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Provide a value for each report structure option".into());
    }
    let mut revision = None;
    let mut action: Option<ReportStructureAction> = None;
    for pair in flags.chunks_exact(2) {
        match pair[0].as_str() {
            "--if-revision" if revision.is_none() => {
                revision = Some(
                    pair[1]
                        .parse::<u64>()
                        .map_err(|_| "Expected a nonnegative revision")?,
                );
            }
            "--action" if action.is_none() && heading.is_some() => {
                action = Some(
                    serde_json::from_value(json!(pair[1]))
                        .map_err(|_| "Action must be move-up, move-down, promote, or demote")?,
                );
            }
            flag => return Err(format!("Unknown or repeated option {flag}")),
        }
    }
    let expected = revision.ok_or("Report structure requires --if-revision")?;
    let file = ProjectFile::new(path);
    let snapshot = file.read().map_err(|error| error.to_string())?;
    if snapshot.revision != expected {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let Some(heading) = heading else {
        return Ok(Some(
            json!({"revision":expected,"blocks":snapshot.document.read_report_structure()?}),
        ));
    };
    let action = action.ok_or("Provide --action")?;
    let plan = snapshot
        .document
        .preview_report_structure(heading, action)?;
    let revision = if verb == VERBS[2] {
        let changes = EditBatch::try_from(vec![
            json!({"op":"edit_report_structure","heading":heading,"action":action}),
        ])
        .map_err(|error| error.to_string())?;
        file.update(Some(expected), ProjectEdit::Batch(changes))
            .map_err(|error| error.to_string())?
            .revision
    } else {
        expected
    };
    Ok(Some(json!({"revision":revision,"plan":plan})))
}
