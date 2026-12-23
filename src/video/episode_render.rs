use std::path::Path;

use liris::{
    recordings::RecordingRoot,
    render_queue::{
        JobState,
        episode::{EpisodeMasteringOptions, EpisodeRenderQueue},
    },
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "queue-episode-render",
    "list-episode-renders",
    "run-episode-render",
    "cancel-episode-render",
    "inspect-episode-render",
    "remove-episode-render",
];

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Request {
    Queue {
        revision: u64,
        filename: String,
        #[serde(default)]
        burn_captions: bool,
        #[serde(default)]
        mastering: Option<EpisodeMasteringOptions>,
    },
    List,
    Run {
        id: String,
    },
    Cancel {
        id: String,
    },
    Inspect {
        id: String,
    },
    Remove {
        id: String,
    },
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let (position, options, extra, behavior) = match verb {
        "queue-episode-render" => (
            "",
            vec![
                option("filename", "local-mp4-basename", true),
                option("if-revision", "nonnegative-integer", true),
                option("burn-captions", "boolean", false),
                option("mastering", "boolean", false),
                json!({"name":"--recover-limiter-loss","type":"boolean","default":false,"requires":"--mastering true","required":false}),
                json!({"name":"--max-makeup-db","type":"number","minimum":0,"maximum":30,"default":24,"requires":"--mastering true","required":false}),
                json!({"name":"--aac-headroom-db","type":"number","minimum":0.5,"maximum":6,"default":0.5,"requires":"--mastering true","required":false}),
            ],
            " --filename OUTPUT.mp4 --if-revision N [--burn-captions true|false] [--mastering true [--max-makeup-db N] [--aac-headroom-db N] [--recover-limiter-loss true]]",
            "Queue a pinned approved episode. Mastering is off unless requested. It measures the full postmix PCM and uses the saved advisory targets for episodes up to 12 hours. The PCM report identifies capped gain, peak reduction and unmet targets. AAC headroom lowers the PCM peak ceiling before encoding. Recover limiter loss measures a bounded set of candidate gains before writing PCM, within the same makeup limit. Verify the resulting MP4 separately. If encoded peaks exceed the target, queue a new filename with more headroom and verify again.",
        ),
        "list-episode-renders" => (
            "",
            Vec::new(),
            "",
            "List local episode jobs and their verified frame and sample progress.",
        ),
        "run-episode-render" => (
            " JOB_ID",
            vec![option(
                "media-root",
                "local-directory (defaults to LIRIS_MEDIA_ROOT)",
                false,
            )],
            " [--media-root DIR]",
            "Run or resume a pinned job from verified originals and publish the inspected H.264/AAC master.",
        ),
        "cancel-episode-render" => (
            " JOB_ID",
            Vec::new(),
            "",
            "Cancel a job while retaining its verified checkpoints.",
        ),
        "inspect-episode-render" => (
            " JOB_ID",
            Vec::new(),
            "",
            "Inspect progress and the verified final media clocks and dimensions.",
        ),
        "remove-episode-render" => (
            " JOB_ID",
            Vec::new(),
            "",
            "Remove a terminal job and private checkpoints. The published master remains beside the project.",
        ),
        _ => return None,
    };
    let mut arguments = vec![argument("project", "project-file", true)];
    if !position.is_empty() {
        arguments.push(argument("job_id", "episode-render-job-id", true));
    }
    Some(json!({
        "verb":verb,"syntax":format!("liris video {verb} PROJECT{position}{extra}"),
        "arguments":arguments,"options":options,"behavior":behavior,
        "examples":[format!("liris video {verb} review.json{}{}", if position.is_empty() {""} else {" JOB_ID"},
            if verb=="queue-episode-render" {" --filename master.mp4 --if-revision 9"} else {""})],
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let invalid = || format!("Invalid arguments. Run liris video describe {verb}");
    let [path, rest @ ..] = args else {
        return Err(invalid());
    };
    let mut root = None;
    let request = match (verb, rest) {
        ("queue-episode-render", flags) if matches!(flags.len(), 4 | 6 | 8 | 10 | 12 | 14) => {
            let mut filename = None;
            let mut revision = None;
            let mut burn_captions = None;
            let mut mastering = None;
            let mut max_makeup_db = None;
            let mut aac_headroom_db = None;
            let mut recover_limiter_loss = None;
            for flag in flags.chunks_exact(2) {
                match flag[0].as_str() {
                    "--filename" if filename.is_none() => filename = Some(flag[1].clone()),
                    "--if-revision" if revision.is_none() => {
                        revision = Some(flag[1].parse().map_err(|_| invalid())?)
                    }
                    "--burn-captions" if burn_captions.is_none() => {
                        burn_captions = Some(flag[1].parse().map_err(|_| invalid())?)
                    }
                    "--mastering" if mastering.is_none() => {
                        mastering = Some(flag[1].parse::<bool>().map_err(|_| invalid())?);
                    }
                    "--max-makeup-db" if max_makeup_db.is_none() => {
                        max_makeup_db = Some(flag[1].parse::<f64>().map_err(|_| invalid())?);
                    }
                    "--recover-limiter-loss" if recover_limiter_loss.is_none() => {
                        recover_limiter_loss =
                            Some(flag[1].parse::<bool>().map_err(|_| invalid())?);
                    }
                    "--aac-headroom-db" if aac_headroom_db.is_none() => {
                        aac_headroom_db = Some(flag[1].parse::<f64>().map_err(|_| invalid())?);
                    }
                    _ => return Err(invalid()),
                }
            }
            if mastering != Some(true) && max_makeup_db.is_some() {
                return Err("--max-makeup-db requires --mastering true".into());
            }
            if mastering != Some(true) && aac_headroom_db.is_some() {
                return Err("--aac-headroom-db requires --mastering true".into());
            }
            if mastering != Some(true) && recover_limiter_loss.is_some() {
                return Err("--recover-limiter-loss requires --mastering true".into());
            }
            let mastering = mastering.unwrap_or(false).then(|| {
                let defaults = EpisodeMasteringOptions::default();
                EpisodeMasteringOptions {
                    max_makeup_db: max_makeup_db.unwrap_or(defaults.max_makeup_db),
                    aac_headroom_db: aac_headroom_db.unwrap_or(defaults.aac_headroom_db),
                    recover_limiter_loss: recover_limiter_loss.unwrap_or(false),
                }
            });
            Request::Queue {
                mastering,
                revision: revision.ok_or_else(invalid)?,
                filename: filename.ok_or_else(invalid)?,
                burn_captions: burn_captions.unwrap_or(false),
            }
        }
        ("list-episode-renders", []) => Request::List,
        ("run-episode-render", [id]) => Request::Run { id: id.clone() },
        ("run-episode-render", [id, flag, path]) if flag == "--media-root" => {
            root = Some(Path::new(path));
            Request::Run { id: id.clone() }
        }
        ("cancel-episode-render", [id]) => Request::Cancel { id: id.clone() },
        ("inspect-episode-render", [id]) => Request::Inspect { id: id.clone() },
        ("remove-episode-render", [id]) => Request::Remove { id: id.clone() },
        _ => return Err(invalid()),
    };
    execute(Path::new(path), request, root, false).map(Some)
}

pub(crate) fn execute(
    path: &Path,
    request: Request,
    root: Option<&Path>,
    background: bool,
) -> Result<Value> {
    let queue = EpisodeRenderQueue::new(path)?;
    let result = match request {
        Request::Queue {
            revision,
            filename,
            burn_captions,
            mastering,
        } => {
            json!({"job":queue.enqueue_with_options(revision, &filename, burn_captions,mastering)?})
        }
        Request::List => json!({"jobs":queue.list()?}),
        Request::Run { id } => {
            let root = match root {
                Some(path) => RecordingRoot::new(path)?,
                None => RecordingRoot::from_env()?,
            };
            let job = if background {
                queue.start(id, root)?
            } else {
                queue.run(&id, &root)?
            };
            let mut result = json!({"job":job});
            if matches!(job.status, JobState::Failed | JobState::Cancelled) {
                result["next"] = json!(format!(
                    "Remove the cause, then run liris video run-episode-render {} {}. It continues after the last finished part.",
                    path.display(),
                    job.id
                ));
            }
            result
        }
        Request::Cancel { id } => json!({"job":queue.cancel(&id)?}),
        Request::Inspect { id } => json!({"job":queue.inspect(&id)?}),
        Request::Remove { id } => {
            queue.remove(&id)?;
            json!({"removed":id})
        }
    };
    Ok(result)
}
