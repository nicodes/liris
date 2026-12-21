use liris::{
    EditBatch, PictureReplacement, PictureReplacementView, ProjectEdit, ProjectError, ProjectFile,
};
use serde_json::{Value, json};

use crate::{Result, argument, option, write_binary_stdout};

pub(crate) const VERBS: &[&str] = &["preview-clip-picture-replacement", "replace-clip-picture"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let preview = verb == VERBS[0];
    let views = if preview {
        " [--view before-first|before-last|after-first|after-last]"
    } else {
        ""
    };
    let mut options = vec![
        option("source-frame", "zero-based-original-donor-frame", false),
        option("if-revision", "nonnegative-integer", true),
    ];
    if preview {
        options.push(option(
            "view",
            "before-first|before-last|after-first|after-last",
            false,
        ));
    }
    Some(json!({
        "verb":verb,"syntax":format!("liris video {verb} PROJECT CLIP DONOR [--source-frame N]{views} --if-revision N"),
        "arguments":[argument("project","project-file",true),argument("clip","timed-layer-id-or-@selection",true),
            argument("donor","saved-picture-layer-id",true)],
        "options":options,"requires_revision":true,"read_only":preview,
        "examples":[format!("liris video {verb} edit.json arrival alternate --source-frame 2 --if-revision 7")],
        "behavior":"Replace picture only on a fixed cut. Keeps the layer identity, timeline span, stacking, position, sizing, effects, keys and existing audio. The donor is a saved layer in this project; its full embedded original sequence is available even if its placed instance is trimmed. Still donors use frame zero.",
        "limits":"Timed root raster targets and same-aspect ordinary saved root rasters. Retimed, held, multicam, Smart Object, developed original and grouped sources are excluded. No short-source padding for moving donors. If existing audio alignment must change, the editor requires the exact same PCM window and an unlocked recorder. Donor sound and layer effects are never copied.",
        "preview":"Optional --view writes one composited PNG to stdout using the real timeline renderer, capped at 1280 × 720. The JSON reports the half-open cut and first and last inclusive source ordinals.",
    }))
}

pub(crate) fn view(name: &str) -> Result<PictureReplacementView> {
    match name {
        "before-first" => Ok(PictureReplacementView::BeforeFirst),
        "before-last" => Ok(PictureReplacementView::BeforeLast),
        "after-first" => Ok(PictureReplacementView::AfterFirst),
        "after-last" => Ok(PictureReplacementView::AfterLast),
        _ => Err("Use a before-first, before-last, after-first or after-last view".into()),
    }
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [project, clip, donor, flags @ ..] = args else {
        return Err("Provide PROJECT, CLIP and DONOR. See video describe.".into());
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Provide one value for each picture replacement option".into());
    }
    let mut source_frame = None;
    let mut revision = None;
    let mut sample = None;
    let preview = verb == VERBS[0];
    for pair in flags.chunks_exact(2) {
        match pair[0].as_str() {
            "--source-frame" if source_frame.is_none() => {
                source_frame = Some(super::frame_number(&pair[1])?)
            }
            "--if-revision" if revision.is_none() => {
                revision = Some(
                    pair[1]
                        .parse::<u64>()
                        .map_err(|_| "Expected a nonnegative revision")?,
                )
            }
            "--view" if preview && sample.is_none() => sample = Some(view(&pair[1])?),
            flag => {
                return Err(format!(
                    "Unexpected or repeated picture replacement option {flag}"
                ));
            }
        }
    }
    let revision = revision.ok_or("Picture replacement requires --if-revision")?;
    let file = ProjectFile::new(project);
    let snapshot = file.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let replacement = PictureReplacement {
        source: donor.clone(),
        source_frame,
    };
    if let Some(sample) = sample {
        return write_binary_stdout(&snapshot.document.render_picture_replacement(
            clip,
            &replacement,
            sample,
        )?);
    }
    let review = snapshot
        .document
        .preview_picture_replacement(clip, &replacement)?;
    let revision = if preview {
        revision
    } else {
        let batch = EditBatch::try_from(vec![
            json!({"op":"replace_clip_picture","id":clip,"replacement":replacement}),
        ])
        .map_err(|error| error.to_string())?;
        file.update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
            .revision
    };
    Ok(Some(json!({"revision":revision,"review":review})))
}
