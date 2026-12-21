use liris::{
    EditBatch, ProjectEdit, ProjectError, ProjectFile, VideoGapScope, VideoRangeEdit,
    VideoRangeMode,
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-range-edit", "lift-range", "extract-range"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let preview = verb == VERBS[0];
    let (mode, example) = if preview {
        (" --mode lift|extract", " --mode extract")
    } else {
        ("", "")
    };
    let mut flags = vec![
        option("track", "saved-picture-track-id", true),
        option("start", "inclusive-frame", true),
        option("end", "exclusive-frame", true),
        option("scope", "sync|track", false),
        option("if-revision", "nonnegative-integer", true),
    ];
    if preview {
        flags.push(option("mode", "lift|extract", true));
    }
    Some(json!({
        "verb":verb,
        "syntax":format!("liris video {verb} PROJECT --track TRACK --start N --end N{mode} [--scope sync|track] --if-revision N"),
        "arguments":[argument("project","project-file",true)],
        "options":flags,
        "examples":[format!("liris video {verb} cut.json --track video-1 --start 3 --end 10{example} --scope track --if-revision 7")],
        "batch_example":[{"op":"video_range_edit","track":"video-1","start":3,"end":10,"mode":"extract","scope":"track"}],
        "behavior":"Remove a half-open frame interval from saved picture tracks and linked sound. Lift retains later timeline positions. Extract shifts later participating material left. Both keep the saved timeline length; preview shows the selected track's resulting blank tail. Apply is one Undo.",
        "scope":"Default sync follows participating saved tracks. It refuses projects with saved Beats/MIDI patterns and protects markers and captions during extract. Explicit track scope edits selected picture and its linked audio; patterns, markers, caption cues and other tracks stay at their saved times.",
        "report":"Picture and linked sample windows use half-open ranges. Each picture row lists linked_audio_before, linked_audio_removed and retained fragments with their linked_audio sample ranges. fixed_timing reports unchanged sequenced sound, markers, caption cues and mixer controls. Original audio samples are preserved in retained windows. Mixer automation keeps its timeline positions and effects process the edited sound, so the rendered mix can change.",
        "limits":"Ordinary image-sequence shots only. Refuses protected layers, split fades, unrepresentable fractional PCM moves, and cuts through independent sound in sync scope. Preview and apply require a saved revision. Clipboard contents are unaffected."
    }))
}

pub(crate) fn run(project: &ProjectFile, verb: &str, args: &[String]) -> Result<Option<Value>> {
    if !args.len().is_multiple_of(2) {
        return Err("Provide a value for every range edit option".into());
    }
    let preview = verb == VERBS[0];
    let mut mode = match verb {
        "lift-range" => Some(VideoRangeMode::Lift),
        "extract-range" => Some(VideoRangeMode::Extract),
        _ => None,
    };
    let (mut track, mut start, mut end, mut scope, mut revision) = (None, None, None, None, None);
    for pair in args.chunks_exact(2) {
        let value = &pair[1];
        match pair[0].as_str() {
            "--track" if track.is_none() => track = Some(value.to_owned()),
            "--start" if start.is_none() => start = Some(super::frame_number(value)?),
            "--end" if end.is_none() => end = Some(super::frame_number(value)?),
            "--scope" if scope.is_none() => {
                scope = Some(match value.as_str() {
                    "sync" => VideoGapScope::Sync,
                    "track" => VideoGapScope::Track,
                    _ => return Err("Range scope must be sync or track".into()),
                })
            }
            "--mode" if preview && mode.is_none() => {
                mode = Some(match value.as_str() {
                    "lift" => VideoRangeMode::Lift,
                    "extract" => VideoRangeMode::Extract,
                    _ => return Err("Range mode must be lift or extract".into()),
                })
            }
            "--if-revision" if revision.is_none() => {
                revision = Some(value.parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            flag => return Err(format!("Unexpected or repeated range option {flag}")),
        }
    }
    let revision = revision.ok_or("Range edits require --if-revision")?;
    let edit = VideoRangeEdit {
        track: track.ok_or("Provide --track")?,
        start: start.ok_or("Provide --start")?,
        end: end.ok_or("Provide --end")?,
        scope: scope.unwrap_or_default(),
        mode: mode.ok_or("Provide --mode lift or extract")?,
    };
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let plan = snapshot.document.preview_video_range_edit(&edit)?;
    let revision = if preview {
        revision
    } else {
        let mut change = serde_json::to_value(edit).expect("serializable Video range edit");
        change["op"] = json!("video_range_edit");
        let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
        project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
            .revision
    };
    Ok(Some(json!({"revision":revision,"plan":plan})))
}
