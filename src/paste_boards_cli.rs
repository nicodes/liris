use liris::{
    EditBatch, PasteBoardDestinations, PasteToArtboards, ProjectEdit, ProjectError, ProjectFile,
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

const PREVIEW: &str = "preview-paste-to-artboards";
const APPLY: &str = "paste-to-artboards";
pub(crate) const VERBS: &[&str] = &[PREVIEW, APPLY];
pub(crate) const MAX_BODY: usize = 24 * 1024;

pub(crate) fn describe(workspace: &str, verb: &str) -> Value {
    json!({
        "verb":verb,
        "syntax":format!("liris {workspace} {verb} PROJECT SOURCE LAYER... --to all|others|ID,ID --if-revision N"),
        "arguments":[argument("project","project-file",true),argument("source","source-artboard-id",true),
            argument("layers","one-or-more-top-level-layer-or-group-ids-or-@selection",true)],
        "options":[option("to","all|others|comma-separated-destination-artboard-ids-with-optional-ids-prefix",true),
            option("if-revision","nonnegative-integer",true)],
        "examples":[format!("liris {workspace} {verb} poster.json main emblem caption --to others --if-revision 6"),
                    format!("liris {workspace} {verb} poster.json main @selection --to all --if-revision 6")],
        "behavior":"Append independent editable copies at the same artboard-local offset in saved artboard order. All includes a duplicate on the source. Others leaves the source without a duplicate. Copied artwork retains project paint references. The report lists exact destination deltas, unique names and stable IDs for each node. The guarded edit uses one Undo.",
        "limits":"Up to 64 artboards and 256 copied nodes. Static visible vector layers and ordinary groups only. Refuses locked boards, artwork that cannot fit or whose paint bounds overlap another board, frames, clips, derived/inherited artwork, live effects and managed publication layouts."
    })
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [path, source, args @ ..] = args else {
        return Err("Choose a project, source artboard and at least one selected root".into());
    };
    let (ids, flags) = args.split_at(crate::arrange_cli::option_start(args));
    if !flags.len().is_multiple_of(2) {
        return Err("Provide a value for every artboard paste option".into());
    }
    let mut revision = None;
    let mut destination = None;
    for pair in flags.chunks_exact(2) {
        let (flag, value) = (pair[0].as_str(), pair[1].as_str());
        match flag {
            "--if-revision" if revision.is_none() => {
                revision = Some(value.parse::<u64>().map_err(|_| "Invalid saved revision")?)
            }
            "--to" if destination.is_none() => {
                destination = Some(match value {
                    "all" => PasteBoardDestinations::All,
                    "others" => PasteBoardDestinations::Others,
                    _ => PasteBoardDestinations::Boards(
                        value
                            .strip_prefix("ids:")
                            .unwrap_or(value)
                            .split(',')
                            .map(str::to_owned)
                            .collect(),
                    ),
                })
            }
            _ => return Err(format!("Unknown or repeated artboard paste option {flag}")),
        }
    }
    let revision = revision.ok_or("Artboard paste requires --if-revision")?;
    let spec = PasteToArtboards {
        source: source.to_owned(),
        ids: ids.to_vec(),
        destinations: destination.ok_or("Choose destinations with --to")?,
    };
    let project = ProjectFile::new(path);
    let saved = project.read().map_err(|error| error.to_string())?;
    if saved.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: saved.revision,
        }
        .to_string());
    }
    let mut plan = saved.document.preview_paste_to_artboards(&spec)?;
    plan["revision"] = json!(revision);
    if verb == APPLY {
        let batch = EditBatch::try_from(vec![json!({"op":"paste_to_artboards","spec":spec})])
            .map_err(|error| error.to_string())?;
        let saved = project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?;
        plan["revision"] = json!(saved.revision);
    }
    Ok(Some(plan))
}
