use std::{fs::File, io::Read, path::Path};

use liris::{
    recordings::RecordingRoot,
    render_queue::episode::{DeliveryCaptionCue, EpisodeRenderQueue, delivery_preset},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["episode-delivery-preset", "verify-episode-delivery"];
pub(crate) const MAX_CAPTION_BYTES: usize = 256 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    pub id: String,
    pub captions: Option<Vec<DeliveryCaptionCue>>,
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    match verb {
        "episode-delivery-preset" => Some(json!({
            "verb":verb,"syntax":"liris video episode-delivery-preset","arguments":[],"options":[],
            "behavior":"Inspect the local progressive H.264 and stereo AAC-LC episode preset.",
            "examples":["liris video episode-delivery-preset"],"preset":delivery_preset(),
        })),
        "verify-episode-delivery" => Some(json!({
            "verb":verb,"syntax":"liris video verify-episode-delivery PROJECT JOB_ID [--media-root DIR] [--candidate FILE.mp4] [--caption-timing FILE.json]",
            "arguments":[argument("project","project-file",true),argument("job_id","episode-render-job-id",true)],
            "options":[option("media-root",crate::video::MEDIA_ROOT,false),
                option("candidate","downloaded-local-mp4-copy",false),option("caption-timing","bounded-json-array",false)],
            "behavior":"Verify the approved revision, original identities, download bytes, and fully decoded picture and sound against the delivery preset. Reports advisory whole-master post-encode loudness and true peak against any saved mix references.",
            "examples":["liris video verify-episode-delivery review.json JOB_ID --candidate downloaded.mp4"],
            "caption_timing":[{"id":"cue-1","start_us":100_000,"end_us":800_000}],
        })),
        _ => None,
    }
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let invalid = || format!("Invalid arguments. Run liris video describe {verb}");
    if verb == "episode-delivery-preset" {
        return if args.is_empty() {
            Ok(Some(delivery_preset()))
        } else {
            Err(invalid())
        };
    }
    let [project, id, flags @ ..] = args else {
        return Err(invalid());
    };
    if !flags.len().is_multiple_of(2) {
        return Err(invalid());
    }
    let mut root = None;
    let mut candidate = None;
    let mut captions = None;
    for flag in flags.chunks_exact(2) {
        match flag[0].as_str() {
            "--media-root" if root.is_none() => root = Some(Path::new(&flag[1])),
            "--candidate" if candidate.is_none() => candidate = Some(Path::new(&flag[1])),
            "--caption-timing" if captions.is_none() => {
                let mut bytes = Vec::new();
                File::open(&flag[1])
                    .and_then(|file| {
                        file.take(MAX_CAPTION_BYTES as u64 + 1)
                            .read_to_end(&mut bytes)
                    })
                    .map_err(|error| format!("Cannot read caption timing JSON: {error}"))?;
                if bytes.len() > MAX_CAPTION_BYTES {
                    return Err("Caption timing JSON exceeds 256 KiB".into());
                }
                captions = Some(
                    serde_json::from_slice(&bytes)
                        .map_err(|error| format!("Invalid caption timing: {error}"))?,
                );
            }
            _ => return Err(invalid()),
        }
    }
    execute(
        Path::new(project),
        Request {
            id: id.clone(),
            captions,
        },
        candidate,
        root,
    )
    .map(Some)
}

pub(crate) fn execute(
    project: &Path,
    request: Request,
    candidate: Option<&Path>,
    root: Option<&Path>,
) -> Result<Value> {
    let file = ProjectFile::new(project);
    let document = file.read().map_err(|error| error.to_string())?.document;
    let root = file.recording_root(&document, root);
    let queue = EpisodeRenderQueue::new(project)?;
    let root_warning = root.as_ref().err().cloned();
    let mut report = queue.verify_delivery(
        &request.id,
        candidate,
        root.as_ref().ok(),
        request.captions.as_deref(),
    )?;
    if let Some(warning) = root_warning {
        report.warnings.push(warning);
    }
    Ok(json!(report))
}
