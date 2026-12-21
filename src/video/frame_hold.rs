use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile, VideoFrameHold};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["read-frame-hold", "preview-frame-hold", "set-frame-hold"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let read = verb == VERBS[0];
    let preview = verb == VERBS[1];
    let mut options = vec![option("if-revision", "nonnegative-integer", true)];
    if !read {
        options.extend([
            option("at", "first|last|timeline|source|off", true),
            option("frame", "zero-based-frame", false),
        ]);
    }
    if preview {
        options.push(option("preview-png", "true|false", false));
    }
    let mut syntax = format!("liris video {verb} PROJECT CLIP");
    if !read {
        syntax.push_str(" --at first|last|timeline|source|off [--frame N]");
    }
    if preview {
        syntax.push_str(" [--preview-png true]");
    }
    syntax.push_str(" --if-revision N");
    let selection = if read {
        ""
    } else {
        " --at timeline --frame 17"
    };
    let result = json!({
        "verb":verb,"syntax":syntax,
        "arguments":[argument("project","project-file",true),argument("clip","timed-picture-layer-id-or-@selection",true)],
        "options":options,
        "behavior":"Hold a single stored picture across the unchanged visible clip span. Use first or last visible frame, an absolute timeline frame inside the span, or any zero-based original source frame including trimmed material. Turning off restores normal picture playback. The saved source frames, source trim, picture timing, linked audio and other timed effects keep their existing values.",
        "limits":"Ordinary PNG sequences and embedded movie frames. Frame hold supports a full clip, independent of filters, with no inserted segment. Retimed and multicam sources are refused. Editable OTIO, FCPXML and AAF interchange refuses clips with a hold. Preview PNG is the exact stored source image before clip transforms and effects.",
        "examples":[format!("liris video {verb} edit.json shot{selection} --if-revision 7")],
        "batch_example":[{"op":"set_frame_hold","id":"shot","hold":{"at":"timeline","frame":17}}],
        "route":"GET [PROJECT_PREFIX]/video-frame-hold?revision=N&id=ID[&hold=JSON]",
    });
    Some(result)
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [project, id, flags @ ..] = args else {
        return Err("Provide PROJECT and CLIP".into());
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Provide a value for each frame hold option".into());
    }
    let mut at = None;
    let mut frame = None;
    let mut preview_png = None;
    let mut revision = None;
    let read = verb == VERBS[0];
    for pair in flags.chunks_exact(2) {
        match pair[0].as_str() {
            "--at" if !read && at.is_none() => at = Some(pair[1].as_str()),
            "--frame" if !read && frame.is_none() => frame = Some(super::frame_number(&pair[1])?),
            "--preview-png" if verb == VERBS[1] && preview_png.is_none() => {
                preview_png = Some(
                    pair[1]
                        .parse::<bool>()
                        .map_err(|_| "--preview-png requires true or false")?,
                );
            }
            "--if-revision" if revision.is_none() => {
                revision = Some(
                    pair[1]
                        .parse::<u64>()
                        .map_err(|_| "Expected a nonnegative revision")?,
                );
            }
            flag => return Err(format!("Unexpected or repeated frame hold option {flag}")),
        }
    }
    let revision = revision.ok_or("Frame hold requires --if-revision")?;
    let file = ProjectFile::new(project);
    let snapshot = file.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    if read {
        return Ok(Some(
            json!({"revision":revision,"review":snapshot.document.read_frame_hold(id)?}),
        ));
    }
    let hold = match (at, frame) {
        (Some("first"), None) => VideoFrameHold::First,
        (Some("last"), None) => VideoFrameHold::Last,
        (Some("off"), None) => VideoFrameHold::Off,
        (Some("timeline"), Some(frame)) => VideoFrameHold::Timeline { frame },
        (Some("source"), Some(frame)) => VideoFrameHold::Source { frame },
        _ => {
            return Err(
                "Choose first, last or off, or choose timeline or source with --frame N".into(),
            );
        }
    };
    let review = snapshot.document.preview_frame_hold(id, hold)?;
    if preview_png.unwrap_or(false) {
        let bytes = snapshot
            .document
            .asset_png(&review.sample_asset)
            .ok_or("Missing frame hold preview asset")?;
        return crate::write_binary_stdout(bytes);
    }
    let revision = if verb == VERBS[2] {
        let batch = EditBatch::try_from(vec![json!({"op":"set_frame_hold","id":id,"hold":hold})])
            .map_err(|error| error.to_string())?;
        file.update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
            .revision
    } else {
        revision
    };
    Ok(Some(json!({"revision":revision,"review":review})))
}
