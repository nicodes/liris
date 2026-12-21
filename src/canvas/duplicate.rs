use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile, PublicationDuplicate};
use serde_json::{Value, json};

use crate::{Result, argument, option};

const PREVIEW: &str = "preview-publication-duplicate";
const APPLY: &str = "duplicate-publication-pages";
pub(crate) const VERBS: &[&str] = &[PREVIEW, APPLY];
pub(crate) const MAX_BODY: usize = 4096;

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    Some(json!({
        "verb":verb,
        "syntax":format!("liris canvas {verb} PROJECT PAGE --if-revision N [--scope page|spread] [--at end|N] [--new-ids ID,ID]"),
        "arguments":[argument("file","project-file",true),argument("page","saved-publication-page-id",true)],
        "options":[option("if-revision","nonnegative-integer",true),option("scope","page|spread",false),
            option("at","end|one-based-insertion-position",false),option("new-ids","comma-separated-page-ids",false)],
        "examples":[
            format!("liris canvas {verb} booklet.json page-2 --scope spread --new-ids left-copy,right-copy --if-revision 5"),
            format!("liris canvas {verb} booklet.json page-1 --at end --if-revision 5"),
        ],
        "behavior":"Default placement follows the source. Copy artwork, parent assignment, overrides, guides and complete story threads with new stable IDs. Keep embedded asset bytes shared. A facing pair needs a matching spread boundary; adding one page can change later sides and inherited folios. Review the returned order and mapping before applying as one undoable edit.",
        "refusals":"No partial story threads, selected index-marked/generated stories, unverified artwork, interactive prototypes or linked derived artwork. Spine-dependent wrap cannot be flipped by insertion. Existing boards keep their coordinates."
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [path, page, flags @ ..] = args else {
        return Err(format!(
            "Expected a project and source page. Run liris canvas describe {verb}"
        ));
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Expected a value for each publication copy option".into());
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut revision = None;
    let mut request = json!({"page":page});
    for pair in flags.chunks_exact(2) {
        let (flag, value) = (pair[0].as_str(), pair[1].as_str());
        if !seen.insert(flag) {
            return Err(format!("Repeated publication copy option {flag}"));
        }
        match flag {
            "--scope" => request["scope"] = json!(value),
            "--at" if value == "end" => request["at_end"] = json!(true),
            "--at" => {
                request["at"] = json!(
                    value
                        .parse::<usize>()
                        .map_err(|_| "--at requires end or a one-based position")?
                )
            }
            "--new-ids" => request["new_ids"] = json!(value.split(',').collect::<Vec<_>>()),
            "--if-revision" => {
                revision = Some(
                    value
                        .parse::<u64>()
                        .map_err(|_| "Invalid publication revision")?,
                )
            }
            _ => return Err(format!("Unknown publication copy option {flag}")),
        }
    }
    let revision = revision.ok_or("Publication copies require --if-revision")?;
    let edit: PublicationDuplicate =
        serde_json::from_value(request.clone()).map_err(|error| error.to_string())?;
    let project = ProjectFile::new(path);
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let mut preview = snapshot.document.preview_publication_duplicate(&edit)?;
    preview["revision"] = json!(revision);
    if verb == APPLY {
        let change = json!({"op":"publication_duplicate","edit":request});
        let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
        let saved = project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?;
        preview["revision"] = json!(saved.revision);
    }
    Ok(Some(preview))
}
