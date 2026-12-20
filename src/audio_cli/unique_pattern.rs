use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-make-pattern-unique", "make-pattern-unique"];

pub(crate) fn describe(verb: &str) -> Value {
    json!({
        "verb":verb,
        "syntax":format!("liris audio {verb} PROJECT PLACEMENT NEW_PATTERN [--name NAME] --if-revision N"),
        "arguments":[argument("project","project-file",true),argument("placement","placement-id",true),
            argument("new_pattern","unused-pattern-id",true)],
        "options":[option("name","pattern-display-name",false),option("if-revision","nonnegative-integer",true)],
        "examples":[format!("liris audio {verb} song.json second verse-copy --name 'Verse variation' --if-revision 4")],
        "behavior":"Copies the complete source pattern, rebinds only the selected playlist placement, and reports the placements that stay on the original. Preserves note IDs within the new pattern, note order, timing, expressive values, recorded take length, and all placement settings. One Undo restores the original shared pattern.",
        "limits":"The source must have at least one other playlist placement. The new ID must be unused by patterns and placements. Without --name, the new ID is the display name. The usual pattern and note budgets apply."
    })
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, placement, new_pattern, flags @ ..] = args else {
        return Err("Specify a project, a placement ID, and a new pattern ID".into());
    };
    let mut fields = super::plugin_bounce::flags(flags)?;
    let revision = fields
        .remove("--if-revision")
        .ok_or("Specify --if-revision")?
        .parse::<u64>()
        .map_err(|_| "Invalid revision")?;
    let name = fields.remove("--name");
    super::plugin_bounce::no_leftover(fields)?;
    let mut change = json!({"op":"make_pattern_unique","id":placement,"new_id":new_pattern});
    if let Some(name) = name {
        change["name"] = json!(name);
    }
    let project = ProjectFile::new(file);
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let mut report = snapshot.document.preview_edit(change.clone())?;
    let result_revision = if verb == "make-pattern-unique" {
        let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
        project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
            .revision
    } else {
        revision
    };
    report["revision"] = json!(result_revision);
    Ok(Some(report))
}
