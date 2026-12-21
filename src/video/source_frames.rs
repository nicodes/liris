use liris::{ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option, write_binary_stdout};

pub(crate) const VERBS: &[&str] = &[
    "match-source-frame",
    "reverse-match-source-frame",
    "list-duplicate-frames",
    "render-source-frame",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let mut args = vec![argument("file", "project-file", true)];
    let (fields, example) = match verb {
        "list-duplicate-frames" => ("", "edit.json --if-revision 8"),
        "reverse-match-source-frame" => {
            args.extend([
                argument("clip", "editable-sequence-clip-id", true),
                argument("source-frame", "original-zero-based-frame", true),
            ]);
            (" CLIP SOURCE_FRAME", "edit.json take 12 --if-revision 8")
        }
        _ => {
            args.extend([
                argument("clip", "editable-sequence-clip-id", true),
                argument("timeline-frame", "zero-based-frame", true),
            ]);
            (" CLIP FRAME", "edit.json take 14 --if-revision 8")
        }
    };
    Some(json!({
        "verb":verb,"syntax":format!("liris video {verb} FILE{fields} --if-revision N"),"arguments":args,
        "options":[option("if-revision","nonnegative-integer",true)],
        "examples":[format!("liris video {verb} {example}")],"requires_revision":true,"read_only":true,
        "model":"Match the sample of an explicit saved clip before compositing. Source identity is the complete ordered original frame asset manifest, not just a matching image. Reverse match lists every active occurrence, including repeats on one clip. Duplicate ranges require use by at least two distinct clips. Hidden uses are included. Ranges are half-open and frames are zero based.",
        "scope":"Standalone timed PNG sequences and supported imported movies, including trimmed, retimed and reversed sequences. Static, generated, grouped, nested and multicamera pictures are excluded. render-source-frame writes the sampled original normalized PNG to stdout.",
        "limits":{"active_clips":256,"active_frames":128000,"ranges":4096},
    }))
}

pub(crate) fn run(project: &ProjectFile, verb: &str, args: &[String]) -> Result<Option<Value>> {
    let (point, flag, revision) = match args {
        [flag, revision] if verb == "list-duplicate-frames" => (None, flag, revision),
        [clip, frame, flag, revision] if verb != "list-duplicate-frames" => {
            let frame = frame
                .parse::<u32>()
                .map_err(|_| "Expected an unsigned frame number")?;
            (Some((clip.as_str(), frame)), flag, revision)
        }
        _ => {
            return Err(format!(
                "Expected arguments ending in --if-revision N. Run liris video describe {verb}"
            ));
        }
    };
    if flag != "--if-revision" {
        return Err("--if-revision is required".into());
    }
    let revision = revision.parse::<u64>().map_err(|_| "Invalid revision")?;
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let document = &snapshot.document;
    let mut result = match (verb, point) {
        ("render-source-frame", Some((clip, frame))) => {
            return write_binary_stdout(document.source_frame_png(clip, frame)?);
        }
        ("reverse-match-source-frame", Some((clip, frame))) => {
            document.reverse_match_source_frame(clip, frame as usize)?
        }
        (_, Some((clip, frame))) => document.match_source_frame(clip, frame)?,
        (_, None) => document.duplicate_source_frames()?,
    };
    result["revision"] = json!(revision);
    Ok(Some(result))
}
