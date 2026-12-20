use liris::{ProjectEdit, ProjectError, ProjectFile};
use serde::Deserialize;
use serde_json::{Value, json};

pub(crate) const VERBS: &[&str] = &["preview-link-windows", "link-windows"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    pub(crate) revision: u64,
    pub(crate) picture: String,
    pub(crate) audio: String,
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    Some(json!({
        "verb":verb,
        "syntax":format!("liris video {verb} PROJECT PICTURE AUDIO --if-revision N"),
        "arguments":[crate::argument("project","project-file",true),
            crate::argument("picture","timed-layer-id",true),crate::argument("audio","audio-clip-id",true)],
        "options":[crate::option("if-revision","nonnegative-integer",true)],
        "examples":[format!("liris video {verb} edit.json camera recorder --if-revision 8")],
        "behavior":"Check or link already aligned active picture and recorder windows. Their complete source lengths and source offsets may differ. The current audio is kept sample-for-sample. Later linked trims and moves use the original fractional calibration phase.",
        "limits":"No automatic alignment, padding, time stretching or out-of-source edits. Unlink before retiming or editable OTIO/FCPXML export.",
    }))
}

pub(crate) fn execute(
    project: &ProjectFile,
    request: Request,
    preview: bool,
) -> Result<Value, ProjectError> {
    if preview {
        let snapshot = project.read()?;
        if snapshot.revision != request.revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        let plan = snapshot
            .document
            .preview_audio_window_link(&request.picture, &request.audio)
            .map_err(ProjectError::InvalidEdit)?;
        Ok(json!({"revision":snapshot.revision,"plan":plan}))
    } else {
        let snapshot = project.update(
            Some(request.revision),
            ProjectEdit::LinkAudioWindows {
                picture: request.picture,
                audio: request.audio,
            },
        )?;
        Ok(json!({"revision":snapshot.revision,"action":"link-windows"}))
    }
}

pub(crate) fn run(
    project: &ProjectFile,
    verb: &str,
    args: &[String],
) -> crate::Result<Option<Value>> {
    let [picture, audio, flag, revision] = args else {
        return Err(format!("Use {verb} PROJECT PICTURE AUDIO --if-revision N"));
    };
    if flag != "--if-revision" {
        return Err(format!("{verb} requires --if-revision"));
    }
    let request = Request {
        revision: revision.parse().map_err(|_| "Invalid revision")?,
        picture: picture.clone(),
        audio: audio.clone(),
    };
    let mut result = execute(project, request, verb == "preview-link-windows")
        .map_err(|error| error.to_string())?;
    result["action"] = json!(verb);
    Ok(Some(result))
}
