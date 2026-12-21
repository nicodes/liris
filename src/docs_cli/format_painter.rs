use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "pick-text-format",
    "preview-format-painter",
    "paint-text-format",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    VERBS.contains(&verb).then(|| {
        let source=json!({"id":"p-1","start":0,"end":5});
        let change=if verb=="pick-text-format" {source} else {
            json!({"source":source,"targets":[{"id":"p-2","start":1,"end":4}]})
        };
        json!({
            "verb":verb,"syntax":format!("liris docs {verb} PROJECT {}|- --if-revision N",
                if verb=="pick-text-format" {"SOURCE_JSON"} else {"EDIT_JSON"}),
            "arguments":[argument("project","project-file",true),argument("selection","format-painter-json-or-stdin",true)],
            "options":[option("if-revision","nonnegative-integer",true)],
            "examples":[format!("liris docs {verb} report.json '{change}' --if-revision 4")],
            "behavior":"Pick the direct marks on the first selected character. Preview or replace direct marks on up to 32 target ranges in one undoable edit. Includes explicit off and absent marks. Leaves paragraph styles, prose and anchored metadata intact.",
            "limits":"Ordinary saved Docs paragraphs, using inclusive start and exclusive end Unicode scalar offsets. Omit source end to pick one scalar. Mixed source ranges report their first character's marks. Target ranges in each paragraph must be disjoint. The four supported marks are bold, italic, underline and strike.",
            "batch_example":[{"op":"paint_text_format","source":{"id":"p-1","start":0},"targets":[{"id":"p-2","start":1,"end":4}]}]
        })
    })
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, input, flag, revision] = args else {
        return Err("Provide PROJECT selection JSON or - and --if-revision N".into());
    };
    if flag != "--if-revision" {
        return Err("Supply --if-revision N".into());
    }
    let revision = revision.parse::<u64>().map_err(|_| "Invalid revision")?;
    let file = ProjectFile::new(file);
    let snapshot = file.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    const LIMIT: usize = 8 * 1024;
    let loaded;
    let data = if input == "-" {
        loaded = crate::read_source("-", LIMIT, "format painter edit")?;
        loaded.as_slice()
    } else {
        if input.len() > LIMIT {
            return Err("Format painter edit exceeds 8 KiB".into());
        }
        input.as_bytes()
    };
    let decoded: Value = serde_json::from_slice(data)
        .map_err(|error| format!("Invalid format painter selection: {error}"))?;
    let change = if verb == "pick-text-format" {
        json!({"op":"paint_text_format","source":decoded})
    } else {
        let mut decoded = decoded;
        let fields = decoded
            .as_object_mut()
            .ok_or("Provide a format painter edit object")?;
        if fields
            .insert("op".into(), json!("paint_text_format"))
            .is_some()
        {
            return Err("Provide the edit fields without an op field".into());
        }
        decoded
    };
    let mut report = snapshot.document.preview_edit(change.clone())?;
    let revision = if verb == "paint-text-format" {
        let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
        file.update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
            .revision
    } else {
        revision
    };
    report["revision"] = json!(revision);
    Ok(Some(report))
}
