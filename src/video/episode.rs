use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{
    ProjectError, ProjectFile, Snapshot,
    episode::{EpisodeEdit, EpisodePictureHold, EpisodeProposal},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "read-episode",
    "preview-episode",
    "preview-episode-picture-hold",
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
    Preview {
        proposal: EpisodeProposal,
    },
    PreviewPictureHold {
        id: String,
        hold: EpisodePictureHold,
    },
    Edit {
        edit: EpisodeEdit,
    },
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
        "preview-episode-picture-hold" => (
            true,
            "Preview the selected still for a picture-only hold without saving the draft. --output writes a new PNG file, or the PNG to stdout with -, in place of the base64 field.",
        ),
        "save-episode-draft" => (
            true,
            "Save an independent proposal for review without changing the timeline.",
        ),
        "edit-episode-choice" => (
            true,
            "Accept, reject, trim, replace a linked source, reorder, add a centered dissolve, hold or clear a picture interval, or lock a choice in the reviewed draft.",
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
    let media_option = matches!(
        verb,
        "edit-episode-choice" | "apply-episode" | "preview-episode-picture-hold"
    );
    if media_option {
        options.push(option("media-root", "local-directory", false));
    }
    let png_option = verb == "preview-episode-picture-hold";
    if png_option {
        options.push(option("output", "new-png-file-or-stdout", false));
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
            r#"liris video edit-episode-choice review.json --if-revision 4 --spec '{"action":"dissolve","id":"arrival","to":"room","frames":12,"blend":"linear_light"}'"#.to_owned(),
            r#"liris video edit-episode-choice review.json --if-revision 4 --spec '{"action":"dissolve","id":"arrival","to":"room","frames":null}'"#.to_owned(),
            r#"liris video edit-episode-choice review.json --if-revision 6 --spec '{"action":"set_picture_hold","id":"arrival","hold":{"start_frame":8,"end_frame":24,"picture_frame":7}}'"#.to_owned(),
            r#"liris video edit-episode-choice review.json --if-revision 5 --media-root recordings --spec '{"action":"replace_source","id":"arrival","source":{"recording":"alternate","start_us":500000,"end_us":1500000}}'"#.to_owned(),
        ]
    } else if verb == "preview-episode-picture-hold" {
        vec![r#"liris video preview-episode-picture-hold review.json --if-revision 6 --spec '{"id":"arrival","hold":{"start_frame":8,"end_frame":24,"picture_frame":7}}'"#.to_owned()]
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
    let png = if png_option {
        " [--output FILE.png|-]"
    } else {
        ""
    };
    let mut description = json!({
        "verb":verb,"syntax":format!("liris video {verb} PROJECT{payload} {revision}{media}{png}"),
        "arguments":[argument("project","project-file",true)],"options":options,"behavior":behavior,
        "examples":examples,
    });
    if verb == "edit-episode-choice" {
        description["dissolve"] = json!({
            "action":"dissolve","id":"outgoing-choice","to":"incoming-choice","frames":"even 2..60 or null to clear",
            "blend":["encoded","linear_light"],
            "default":"Encoded for new dissolves. Omit to retain the current blend when editing the same pair.",
            "timing":"Both modes retain the half-open centered interval, scene timing and audio. Encoded reaches full incoming on the last included frame. Linear light reaches it at the end boundary.",
            "media":"Two different recordings, and linear light, need square pixels, BT.709 primaries and the same sRGB or BT.709 transfer. A recording without a color tag counts as BT.709. Picture is opaque. Existing graphics are composited afterward.",
        });
    }
    if matches!(verb, "edit-episode-choice" | "apply-episode") {
        description["replacement"] = json!({
            "action":"replace_source",
            "source":{"recording":"linked-recording-id","start_us":"integer microseconds","end_us":"exclusive integer microseconds"},
            "media_root":"--media-root DIR names the folder of the recordings. Without it, Liris looks in the folder that the project keeps, LIRIS_MEDIA_ROOT and the project folder. The replacement must be an available unchanged linked recording. Apply verifies changed sources again.",
            "approval":"The shot keeps its ID, output duration and speed. Replacing the source resets its decision to Pending. Review and explicitly accept the replacement before applying.",
            "discard":{"action":"discard_replacement","id":"arrival"},
            "discard_all":{"action":"discard_all_replacements"},
            "discard_behavior":"Restore the approved original source and its accepted decision. Discard a staged replacement before rejecting the original shot."
        });
    }
    if matches!(verb, "edit-episode-choice" | "preview-episode-picture-hold") {
        description["picture_hold"] = json!({
            "hold":{"start_frame":"inclusive shot-relative output frame","end_frame":"exclusive shot-relative output frame","picture_frame":"shot-relative ordinary output frame to hold"},
            "clear":{"action":"set_picture_hold","id":"arrival","hold":null},
            "discard":{"action":"discard_picture_hold","id":"arrival"},
            "audio":"Original narration, captions and source-linked graphics keep their normal playback time. Approve and apply the changed choice before it changes the program."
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
    let mut output = None;
    for pair in flags.chunks_exact(2) {
        match pair[0].as_str() {
            "--if-revision" if revision.is_none() => {
                revision = Some(pair[1].parse().map_err(|_| invalid())?)
            }
            "--media-root"
                if media_root.is_none()
                    && matches!(
                        verb,
                        "edit-episode-choice" | "apply-episode" | "preview-episode-picture-hold"
                    ) =>
            {
                media_root = Some(Path::new(&pair[1]));
            }
            "--output" if output.is_none() && verb == "preview-episode-picture-hold" => {
                output = Some(pair[1].as_str());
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
        ("preview-episode-picture-hold", Some(bytes)) => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Preview {
                id: String,
                hold: EpisodePictureHold,
            }
            let preview: Preview = serde_json::from_slice(&bytes)
                .map_err(|error| format!("Invalid picture hold preview: {error}"))?;
            Request::PreviewPictureHold {
                id: preview.id,
                hold: preview.hold,
            }
        }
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
                    | EpisodeEdit::SetPictureHold { .. }
                    | EpisodeEdit::DiscardPictureHold { .. }
                    | EpisodeEdit::TrimSpeech { .. }
                    | EpisodeEdit::StageSpeech { .. }
                    | EpisodeEdit::Move { .. }
                    | EpisodeEdit::Dissolve { .. }
                    | EpisodeEdit::Lock { .. }
            ) {
                return Err("Expected a decide, trim, source replacement or discard, picture hold, speech selection, move, dissolve, or lock edit".into());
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
    let value = execute(&ProjectFile::new(path), revision, request, media_root)
        .map_err(|error| error.to_string())?;
    super::deliver_png(value, output)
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
    if let Request::PreviewPictureHold { id, hold } = request {
        let revision = require_revision()?;
        let root = project
            .recording_root(&snapshot.document, media_root)
            .map_err(invalid)?;
        let preview = snapshot
            .document
            .preview_episode_picture_hold(&root, revision, &id, hold, &mut || false)
            .map_err(invalid)?;
        let current = project.read()?.revision;
        if current != revision {
            return Err(ProjectError::Conflict {
                current_revision: current,
            });
        }
        return Ok(json!({
            "revision":revision,"id":id,"hold":hold,"recording":preview.source_recording,
            "requested_source_time_us":format!("{}/{}",preview.requested_source_us_numerator,preview.requested_source_us_denominator),
            "png":STANDARD.encode(preview.png)
        }));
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
