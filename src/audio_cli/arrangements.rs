use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const LIST: &str = "list-arrangements";
pub(crate) const PREVIEW: &str = "preview-arrangement-edit";
pub(crate) const APPLY: &str = "edit-arrangements";
pub(crate) const VERBS: &[&str] = &[LIST, PREVIEW, APPLY];

pub(crate) fn describe(verb: &str) -> Value {
    let (syntax, example, options, behavior) = if verb == LIST {
        (
            "PROJECT [--if-revision N]",
            "song.json",
            vec![option("if-revision", "nonnegative-integer", false)],
            "Lists ordered pattern arrangements, the active layout and each arrangement's placements.",
        )
    } else {
        (
            "PROJECT --spec JSON --if-revision N",
            r#"song.json --spec '{"action":"clone","source":"main","id":"bridge","name":"Bridge"}' --if-revision 5"#,
            vec![
                option("spec", "arrangement-edit-json", true),
                option("if-revision", "nonnegative-integer", true),
            ],
            if verb == PREVIEW {
                "Reviews the before and after arrangement lists and active pattern duration without saving."
            } else {
                "Applies one revision-guarded arrangement edit. Undo restores the previous layouts and active arrangement."
            },
        )
    };
    json!({
        "verb":verb,"syntax":format!("liris audio {verb} {syntax}"),
        "examples":[format!("liris audio {verb} {example}")],
        "arguments":[argument("project","project-file",true)],"options":options,
        "read_only":verb!=APPLY,"behavior":behavior,
        "scope":"Eight named pattern playlists with stable IDs, with up to 1024 placements per playlist and 4096 in total. Placement IDs are local to a playlist. Patterns, tempo, instruments, audio clips and mix controls are shared.",
        "operations":[{"action":"add","id":"intro","name":"Intro"},{"action":"clone","source":"main","id":"bridge","name":"Bridge"},
            {"action":"select","id":"bridge"},{"action":"rename","id":"bridge","name":"Lift"},
            {"action":"move","id":"bridge","to":0},{"action":"remove","id":"bridge"}],
        "playback":"Only the active playlist contributes pattern audio or song MIDI. Empty layouts contribute no notes. Explicit pattern MIDI export still uses the chosen pattern. Move uses a zero-based list position.",
    })
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [path, flags @ ..] = args else {
        return Err("Provide a project file".into());
    };
    let mut revision = None;
    let mut spec = None;
    for pair in flags.chunks(2) {
        match pair {
            [flag, value] if flag == "--if-revision" && revision.is_none() => {
                revision = Some(value.parse::<u64>().map_err(|_| "Invalid revision")?);
            }
            [flag, value]
                if flag == "--spec" && spec.is_none() && verb != LIST && value.len() <= 1024 =>
            {
                spec =
                    Some(serde_json::from_str::<Value>(value).map_err(|error| error.to_string())?);
            }
            _ => {
                return Err(
                    "Supply --if-revision N and, for an edit, --spec JSON up to 1 KiB".into(),
                );
            }
        }
    }
    let project = ProjectFile::new(path);
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if revision.is_some_and(|expected| expected != snapshot.revision) {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    if verb == LIST {
        let mut report = snapshot.document.read_pattern_arrangements()?;
        report["revision"] = json!(snapshot.revision);
        return Ok(Some(report));
    }
    let revision = revision.ok_or("Arrangement edits require --if-revision N")?;
    let edit = spec.ok_or("Provide the arrangement edit with --spec JSON")?;
    let change = json!({"op":"edit_arrangements","edit":edit});
    let mut report = snapshot.document.preview_edit(change.clone())?;
    let revision = if verb == APPLY {
        let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
        project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
            .revision
    } else {
        revision
    };
    report["revision"] = json!(revision);
    Ok(Some(report))
}
