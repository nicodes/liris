use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["read-project-font-labels", "edit-project-font-labels"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let edit = verb == VERBS[1];
    let mut arguments = vec![argument("project", "project-file", true)];
    let mut options = vec![option("if-revision", "nonnegative-integer", edit)];
    if edit {
        arguments.push(argument("edit", "font-label-edit-json-or-stdin", true));
    } else {
        options.push(option("filter", "saved-filter-id-or-@favorites", false));
    }
    Some(json!({
        "verb":verb,"arguments":arguments,"options":options,"requires_revision":edit,
        "syntax":if edit {"liris canvas edit-project-font-labels PROJECT EDIT_JSON|- --if-revision N"}
               else {"liris canvas read-project-font-labels PROJECT [--filter ID|@favorites] [--if-revision N]"},
        "examples":if edit {vec![
            r#"liris canvas edit-project-font-labels design.json "{\"action\":\"set_family\",\"font\":\"$FONT\",\"tags\":[\"Editorial\"],\"favorite\":true}" --if-revision 3"#,
            r#"liris canvas edit-project-font-labels design.json '{"action":"save_filter","id":"shortlist","name":"Editorial shortlist","tags":["Editorial"],"tag_match":"all","favorite":true}' --if-revision 4"#,
            r#"liris canvas edit-project-font-labels design.json '{"action":"remove_filter","id":"shortlist"}' --if-revision 5"#,
        ]} else {vec!["liris canvas read-project-font-labels design.json --filter @favorites --if-revision 4",
            "liris canvas read-project-font-labels design.json --filter shortlist --if-revision 5"]},
        "behavior":"Use a real face digest returned by read-project-font-labels as FONT. Save complete family tags and favorite state. Families and exact tags distinguish different Unicode spellings; unnamed fallback faces stay separate. Save or remove named live filters. All/any applies to their tags, optionally intersected with a favorite condition. This changes project metadata without changing fonts or static collections.",
        "limits":{"family_label_records":128,"filters":32,"tags_per_family_or_filter":12,"characters_per_tag":48}
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let applying = verb == VERBS[1];
    let positional = if applying { 2 } else { 1 };
    if args.len() < positional {
        return Err("Provide a project and, when editing, one font label edit object".into());
    }
    let mut revision = None;
    let mut filter = None;
    for pair in args[positional..].chunks(2) {
        match pair {
            [flag, value] if flag == "--if-revision" && revision.is_none() => {
                revision = Some(value.parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            [flag, value] if flag == "--filter" && !applying && filter.is_none() => {
                filter = Some(value.as_str())
            }
            _ => return Err("Unknown or repeated project font labels option".into()),
        }
    }
    let file = ProjectFile::new(&args[0]);
    let snapshot = file.read().map_err(|error| error.to_string())?;
    if revision.is_some_and(|wanted| wanted != snapshot.revision) {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let snapshot = if applying {
        let revision = revision.ok_or("Project font label edits require --if-revision")?;
        let data = if args[1] == "-" {
            crate::data(std::io::stdin().lock())?
        } else {
            args[1].as_bytes().to_vec()
        };
        if data.len() > 8192 {
            return Err("Project font label edit exceeds 8 KiB".into());
        }
        let edit: Value = serde_json::from_slice(&data)
            .map_err(|error| format!("Invalid font label edit: {error}"))?;
        let edit = EditBatch::try_from(vec![json!({"op":"edit_font_labels","edit":edit})])
            .map_err(|error| error.to_string())?;
        file.update(Some(revision), ProjectEdit::Batch(edit))
            .map_err(|error| error.to_string())?
    } else {
        snapshot
    };
    let mut report = snapshot.document.read_project_font_labels(filter)?;
    report["revision"] = json!(snapshot.revision);
    Ok(Some(report))
}
