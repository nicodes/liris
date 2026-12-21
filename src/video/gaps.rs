use liris::{CloseVideoGap, EditBatch, ProjectEdit, ProjectError, ProjectFile, VideoGapScope};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["find-video-gaps", "preview-close-gap", "close-gap"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let discovery = verb == VERBS[0];
    let mut flags = vec![
        option("track", "picture-track-id", !discovery),
        option("if-revision", "nonnegative-integer", true),
    ];
    let (syntax, example) = if discovery {
        flags.push(option("frame", "absolute-frame-index", false));
        ("[--track TRACK] [--frame N]", "--track video-1 --frame 8")
    } else {
        flags.extend([
            option("start", "inclusive-frame", true),
            option("end", "exclusive-frame", true),
            option("scope", "sync|track", false),
        ]);
        (
            "--track TRACK --start N --end N [--scope sync|track]",
            "--track video-1 --start 8 --end 13 --scope sync",
        )
    };
    let mut help = json!({
        "verb":verb, "syntax":format!("liris video {verb} PROJECT {syntax} --if-revision N"),
        "arguments":[argument("project","project-file",true)],"options":flags,
        "examples":[format!("liris video {verb} cut.json {example} --if-revision 7")],
        "behavior":"Find leading and internal empty picture intervals and show trailing padding separately. Previous and next use strictly earlier or later gap starts. Preview a complete saved-track gap in half-open timeline frames. Apply shifts following clips left without changing their source ranges; the edit is one Undo.",
        "scope":"Sync moves participating unlocked, sync-locked tracks with the edited track and linked audio. Excluded tracks stay fixed. Track scope must be chosen explicitly and preserves all unrelated clips and the timeline duration. The selected picture and its linked audio always travel together.",
        "limits":"Closing requires saved tracks and a following clip. A participating clip overlapping the gap, a separated linked pair, incompatible source samples, or mixed timing refuses. Default sync leaves markers and captions protected and refuses if they would be affected. Explicit track scope leaves those absolute times fixed.",
        "route":"GET [PROJECT_PREFIX]/video-gaps?revision=N[&track=ID&frame=N] or &track=ID&start=N&end=N&scope=sync|track for preview",
    });
    if !discovery {
        help["batch_example"] =
            json!([{"op":"close_video_gap","track":"video-1","start":8,"end":13,"scope":"sync"}]);
    }
    Some(help)
}

pub(crate) fn run(project: &ProjectFile, verb: &str, args: &[String]) -> Result<Option<Value>> {
    if !args.len().is_multiple_of(2) {
        return Err("Provide a value for every gap option".into());
    }
    let discovery = verb == VERBS[0];
    let mut track = None;
    let mut frame = None;
    let mut start = None;
    let mut end = None;
    let mut scope = None;
    let mut revision = None;
    for pair in args.chunks_exact(2) {
        let value = &pair[1];
        match pair[0].as_str() {
            "--track" if track.is_none() => track = Some(value.clone()),
            "--frame" if discovery && frame.is_none() => frame = Some(super::frame_number(value)?),
            "--start" if !discovery && start.is_none() => start = Some(super::frame_number(value)?),
            "--end" if !discovery && end.is_none() => end = Some(super::frame_number(value)?),
            "--scope" if !discovery && scope.is_none() => {
                scope = Some(match value.as_str() {
                    "sync" => VideoGapScope::Sync,
                    "track" => VideoGapScope::Track,
                    _ => return Err("Gap scope must be sync or track".into()),
                })
            }
            "--if-revision" if revision.is_none() => {
                revision = Some(
                    value
                        .parse::<u64>()
                        .map_err(|_| "Expected a nonnegative revision")?,
                )
            }
            flag => return Err(format!("Unexpected or repeated gap option {flag}")),
        }
    }
    let revision = revision.ok_or("Gap operations require --if-revision")?;
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    if discovery {
        let report = snapshot
            .document
            .find_video_gaps(track.as_deref(), frame.unwrap_or(0))?;
        return Ok(Some(json!({"revision":revision,"report":report})));
    }
    let edit = CloseVideoGap {
        track: track.ok_or("Provide --track")?,
        start: start.ok_or("Provide --start")?,
        end: end.ok_or("Provide --end")?,
        scope: scope.unwrap_or_default(),
    };
    let plan = snapshot.document.preview_close_video_gap(&edit)?;
    let revision = if verb == VERBS[2] {
        let mut change = serde_json::to_value(edit).expect("serializable gap edit");
        change["op"] = json!("close_video_gap");
        let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
        project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
            .revision
    } else {
        revision
    };
    Ok(Some(json!({"revision":revision,"plan":plan})))
}
