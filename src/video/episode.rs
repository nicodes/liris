use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

use liris::{
    ProjectError, ProjectFile, Snapshot,
    episode::{EpisodeEdit, EpisodeProposal},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "read-episode",
    "preview-episode",
    "save-episode-draft",
    "edit-episode-choice",
    "review-episode-draft",
    "apply-episode",
];
pub(crate) const MAX_BODY: u64 = 256 * 1024;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Request {
    Read,
    Preview { proposal: EpisodeProposal },
    Edit { edit: EpisodeEdit },
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let (payload, behavior) = match verb {
        "read-episode" => (
            false,
            "Inspect the saved draft, choices, program and resolved source ranges.",
        ),
        "preview-episode" => (
            true,
            "Resolve a proposed cut against the current project without saving.",
        ),
        "save-episode-draft" => (
            true,
            "Save an independent proposal for review without changing the timeline.",
        ),
        "edit-episode-choice" => (
            true,
            "Accept, reject, trim, replace a linked source, reorder, add a centered dissolve, or lock a choice in the reviewed draft.",
        ),
        "review-episode-draft" => (
            false,
            "Re-review a draft against the current project revision.",
        ),
        "apply-episode" => (
            false,
            "Apply the accepted choices in one undoable edit and set the saved timeline length.",
        ),
        _ => return None,
    };
    let mut options = vec![option(
        "if-revision",
        "nonnegative-integer",
        verb != "read-episode",
    )];
    if payload {
        options.extend([
            option("spec", "json", false),
            option("input", "json-file-or-stdin", false),
        ]);
    }
    let media_option = matches!(verb, "edit-episode-choice" | "apply-episode");
    if media_option {
        options.push(option("media-root", "local-directory", false));
    }
    let payload = if payload {
        " (--spec JSON|--input FILE|-)"
    } else {
        ""
    };
    let revision = if verb == "read-episode" {
        "[--if-revision N]"
    } else {
        "--if-revision N"
    };
    let examples = if verb == "edit-episode-choice" {
        vec![
            r#"liris video edit-episode-choice review.json --if-revision 3 --spec '{"action":"dissolve","id":"arrival","to":"room","frames":12}'"#.to_owned(),
            r#"liris video edit-episode-choice review.json --if-revision 4 --spec '{"action":"dissolve","id":"arrival","to":"room","frames":null}'"#.to_owned(),
            r#"liris video edit-episode-choice review.json --if-revision 5 --media-root recordings --spec '{"action":"replace_source","id":"arrival","source":{"recording":"alternate","start_us":500000,"end_us":1500000}}'"#.to_owned(),
        ]
    } else {
        vec![format!(
            "liris video {verb} review.json{}{}",
            if payload.is_empty() {
                ""
            } else {
                " --input choices.json"
            },
            if verb == "read-episode" {
                ""
            } else {
                " --if-revision 3"
            }
        )]
    };
    let media = if media_option {
        " [--media-root DIR]"
    } else {
        ""
    };
    let mut description = json!({
        "verb":verb,"syntax":format!("liris video {verb} PROJECT{payload} {revision}{media}"),
        "arguments":[argument("project","project-file",true)],"options":options,"behavior":behavior,
        "examples":examples,
    });
    if media_option {
        description["replacement"] = json!({
            "action":"replace_source",
            "source":{"recording":"linked-recording-id","start_us":"integer microseconds","end_us":"exclusive integer microseconds"},
            "media_root":"Use --media-root DIR or LIRIS_MEDIA_ROOT. The replacement must be an available unchanged linked recording. Apply verifies changed sources again.",
            "approval":"The shot keeps its ID, output duration and speed. Replacing the source resets its decision to Pending. Review and explicitly accept the replacement before applying.",
            "discard":{"action":"discard_replacement","id":"arrival"},
            "discard_all":{"action":"discard_all_replacements"},
            "discard_behavior":"Restore the approved original source and its accepted decision. Discard a staged replacement before rejecting the original shot."
        });
    }
    Some(description)
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let invalid = || format!("Invalid arguments. Run liris video describe {verb}");
    let [path, flags @ ..] = args else {
        return Err(invalid());
    };
    if !flags.len().is_multiple_of(2) {
        return Err(invalid());
    }
    let mut revision = None;
    let mut data = None;
    let mut media_root = None;
    for pair in flags.chunks_exact(2) {
        match pair[0].as_str() {
            "--if-revision" if revision.is_none() => {
                revision = Some(pair[1].parse().map_err(|_| invalid())?)
            }
            "--media-root"
                if media_root.is_none()
                    && matches!(verb, "edit-episode-choice" | "apply-episode") =>
            {
                media_root = Some(Path::new(&pair[1]));
            }
            "--spec" if data.is_none() => data = Some(pair[1].as_bytes().to_vec()),
            "--input" if data.is_none() => {
                let mut bytes = Vec::new();
                if pair[1] == "-" {
                    io::stdin()
                        .lock()
                        .take(MAX_BODY + 1)
                        .read_to_end(&mut bytes)
                } else {
                    File::open(&pair[1])
                        .and_then(|file| file.take(MAX_BODY + 1).read_to_end(&mut bytes))
                }
                .map_err(|error| format!("Cannot read episode JSON: {error}"))?;
                data = Some(bytes);
            }
            _ => return Err(invalid()),
        }
    }
    if data
        .as_ref()
        .is_some_and(|bytes| bytes.len() as u64 > MAX_BODY)
    {
        return Err("Episode JSON exceeds 256 KiB".into());
    }
    let proposal = |bytes: Vec<u8>| {
        serde_json::from_slice(&bytes).map_err(|error| format!("Invalid episode proposal: {error}"))
    };
    let request = match (verb, data) {
        ("read-episode", None) => Request::Read,
        ("preview-episode", Some(bytes)) => Request::Preview {
            proposal: proposal(bytes)?,
        },
        ("save-episode-draft", Some(bytes)) => Request::Edit {
            edit: EpisodeEdit::Save {
                proposal: proposal(bytes)?,
            },
        },
        ("edit-episode-choice", Some(bytes)) => {
            let edit = serde_json::from_slice(&bytes)
                .map_err(|error| format!("Invalid episode choice edit: {error}"))?;
            if !matches!(
                edit,
                EpisodeEdit::Decide { .. }
                    | EpisodeEdit::Trim { .. }
                    | EpisodeEdit::ReplaceSource { .. }
                    | EpisodeEdit::DiscardReplacement { .. }
                    | EpisodeEdit::DiscardAllReplacements
                    | EpisodeEdit::TrimSpeech { .. }
                    | EpisodeEdit::StageSpeech { .. }
                    | EpisodeEdit::Move { .. }
                    | EpisodeEdit::Dissolve { .. }
                    | EpisodeEdit::Lock { .. }
            ) {
                return Err("Expected a decide, trim, source replacement or discard, speech selection, move, dissolve, or lock edit".into());
            }
            Request::Edit { edit }
        }
        ("review-episode-draft", None) => Request::Edit {
            edit: EpisodeEdit::Review,
        },
        ("apply-episode", None) => Request::Edit {
            edit: EpisodeEdit::Apply,
        },
        _ => return Err(invalid()),
    };
    execute(&ProjectFile::new(path), revision, request, media_root)
        .map(Some)
        .map_err(|error| error.to_string())
}

pub(crate) fn execute(
    project: &ProjectFile,
    revision: Option<u64>,
    request: Request,
    media_root: Option<&Path>,
) -> std::result::Result<Value, ProjectError> {
    let invalid = ProjectError::InvalidEdit;
    let require_revision = || {
        revision.ok_or_else(|| {
            invalid("An episode proposal or edit requires an expected revision".into())
        })
    };
    if let Request::Edit { edit } = request {
        return inspect(project.update_episode(require_revision()?, edit, media_root)?);
    }
    let snapshot = project.read()?;
    if let Some(expected) = revision
        && expected != snapshot.revision
    {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        });
    }
    if let Request::Preview { proposal } = request {
        require_revision()?;
        let report = snapshot
            .document
            .preview_episode_proposal(&proposal)
            .map_err(invalid)?;
        return Ok(json!({"revision":snapshot.revision,"proposal":proposal,"preview":report}));
    }
    inspect(snapshot)
}

fn inspect(snapshot: Snapshot) -> std::result::Result<Value, ProjectError> {
    let draft = snapshot.document.episode_draft();
    let draft_stale = draft.is_some_and(|draft| draft.reviewed_revision != snapshot.revision);
    let (preview, error) = match snapshot.document.resolve_episode_draft() {
        Ok(resolved) => (resolved, None),
        Err(error) => (None, Some(error)),
    };
    let program = snapshot
        .document
        .resolve_episode_program()
        .map_err(ProjectError::InvalidEdit)?;
    Ok(json!({
        "revision":snapshot.revision,"draft":draft,"draft_stale":draft_stale,
        "draft_preview":preview,"draft_preview_error":error,"program":program,
    }))
}
