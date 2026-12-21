use liris::punch::PunchAudioRange;
use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-punch-range", "punch-range"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let preview = verb == VERBS[0];
    let output = if preview {
        " [--output json|before-beginning|after-beginning|before-end|after-end]"
    } else {
        ""
    };
    let mut options = vec![
        option("from", "inclusive-timeline-sample-frame", true),
        option("to", "exclusive-timeline-sample-frame", true),
        option("take-from", "sample-frame-relative-to-alternate-trim", true),
        option("if-revision", "nonnegative-integer", true),
    ];
    if preview {
        options.push(option(
            "output",
            "json|before-beginning|after-beginning|before-end|after-end",
            false,
        ));
    }
    VERBS.contains(&verb).then(|| json!({
        "verb":verb,
        "syntax":format!("liris audio {verb} PROJECT TARGET TAKE --from SAMPLE --to SAMPLE --take-from SAMPLE --if-revision N{output}"),
        "arguments":[argument("project","project-file",true),argument("target","destination-audio-clip-id",true),argument("take","alternate-audio-clip-id",true)],
        "options":options,
        "examples":[format!("liris audio {verb} take.json voice alternate --from 2400 --to 9600 --take-from 120 --if-revision 7")],
        "behavior":"Replace a half-open timeline range with an equal-length range starting at a trim-relative sample position in another clip. Report all source IDs, source offsets, resulting clips and audition windows. The take and its placement remain unchanged, and the original clip ID stays on one untouched flank. Both source WAVs stay embedded and are reused without copying.",
        "audition":"Preview writes JSON or an exact stereo float32 WAV of the before or after mix around either boundary. Each preview is limited to eight seconds, with up to 100 ms outside the punch inside the original clip. Long edits can audition both ends.",
        "scope":"Ordinary standalone WAV clips with matching rates and channel counts, no fades, protected provenance, audio links, automation or effects. The original clip must retain a nonempty flank. An audible overlapping take or other overlapping clip on the destination lane is refused. This uses hard cuts without crossfades.",
        "batch_example":[{"op":"punch_audio_range","target":"voice","take":"alternate","start":2400,"end":9600,"take_from":120}],
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, target, take, flags @ ..] = args else {
        return Err("Choose a project, destination clip, and alternate take".into());
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Specify values for the punch options".into());
    }
    let mut start = None;
    let mut end = None;
    let mut take_from = None;
    let mut revision = None;
    let mut output = None;
    for pair in flags.chunks_exact(2) {
        let integer = || {
            pair[1]
                .parse::<u32>()
                .map_err(|_| format!("Invalid sample frame for {}", pair[0]))
        };
        match pair[0].as_str() {
            "--from" if start.is_none() => start = Some(integer()?),
            "--to" if end.is_none() => end = Some(integer()?),
            "--take-from" if take_from.is_none() => take_from = Some(integer()?),
            "--if-revision" if revision.is_none() => {
                revision = Some(pair[1].parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            "--output" if output.is_none() && verb == VERBS[0] => output = Some(pair[1].as_str()),
            flag => return Err(format!("Unexpected or repeated punch option {flag}")),
        }
    }
    let edit = PunchAudioRange {
        target: target.clone(),
        take: take.clone(),
        start: start.ok_or("Specify --from SAMPLE")?,
        end: end.ok_or("Specify --to SAMPLE")?,
        take_from: take_from.ok_or("Specify --take-from SAMPLE")?,
    };
    let revision = revision.ok_or("Specify --if-revision N")?;
    let project = ProjectFile::new(file);
    let pinned = || {
        let snapshot = project.read().map_err(|error| error.to_string())?;
        if snapshot.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        Ok(snapshot)
    };
    let snapshot = pinned()?;
    if let Some(output) = output.filter(|&name| name != "json") {
        let variant =
            serde_json::from_value(json!(output)).map_err(|_| "Unknown punch audition choice")?;
        let bytes = snapshot
            .document
            .audition_punch_audio_range(&edit, variant, || false)?;
        pinned()?;
        return crate::write_binary_stdout(&bytes);
    }
    let mut report = snapshot.document.preview_punch_audio_range(&edit)?;
    let revision = if verb == VERBS[1] {
        let mut change = serde_json::to_value(edit).map_err(|error| error.to_string())?;
        change["op"] = json!("punch_audio_range");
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
