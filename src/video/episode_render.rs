use std::{collections::BTreeMap, path::Path, str::FromStr};

use liris::{
    ProjectFile,
    recordings::RecordingRoot,
    render_queue::{
        JobState,
        episode::{
            EpisodeMasteringOptions, EpisodeRenderJob, EpisodeRenderOptions, EpisodeRenderQueue,
        },
    },
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "render-episode",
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
        #[serde(default)]
        draft: bool,
        #[serde(default)]
        from: Option<f64>,
        #[serde(default)]
        to: Option<f64>,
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

/// The options that say what to render.
fn render_options() -> Vec<Value> {
    vec![
        json!({"name":"--draft","type":"boolean","default":false,"required":false,"note":"Half the width and height with fast compression, to look at the film"}),
        json!({"name":"--from","type":"seconds","required":false,"note":"Start of the part to render, in seconds of the film"}),
        json!({"name":"--to","type":"seconds","required":false,"note":"End of the part to render, in seconds of the film"}),
        option("burn-captions", "boolean", false),
        option("mastering", "boolean", false),
        json!({"name":"--recover-limiter-loss","type":"boolean","default":false,"requires":"--mastering true","required":false}),
        json!({"name":"--max-makeup-db","type":"number","minimum":0,"maximum":30,"default":24,"requires":"--mastering true","required":false}),
        json!({"name":"--aac-headroom-db","type":"number","minimum":0.5,"maximum":6,"default":0.5,"requires":"--mastering true","required":false}),
    ]
}

fn jobs_option() -> Value {
    json!({"name":"--jobs","type":"integer","minimum":1,"maximum":liris::RENDER_MAX_JOBS,"default":liris::default_render_jobs(),"required":false,"note":"Parts of the film that are made at one time. The default is half of the processor cores. The film does not depend on it"})
}

fn root_option() -> Value {
    option("media-root", crate::video::MEDIA_ROOT, false)
}

const RENDER_SYNTAX: &str = " [--draft true] [--from SECONDS] [--to SECONDS] [--burn-captions true|false] [--mastering true [--max-makeup-db N] [--aac-headroom-db N] [--recover-limiter-loss true]]";
const FILM: &str =
    "The film goes into the folder of the project. Give its name, or a path to that folder";
const MASTERING: &str = "Mastering is off unless requested. It measures the full postmix PCM and uses the saved advisory targets for episodes up to 12 hours. The PCM report identifies capped gain, peak reduction and unmet targets. AAC headroom lowers the PCM peak ceiling before encoding. Recover limiter loss measures a bounded set of candidate gains before writing PCM, within the same makeup limit. Verify the resulting MP4 separately. If encoded peaks exceed the target, render a new filename with more headroom and verify again.";

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if verb == "render-episode" {
        let mut options = render_options();
        options.extend([
            jobs_option(),
            root_option(),
            option("if-revision", "nonnegative-integer", false),
        ]);
        return Some(json!({
            "verb":verb,
            "syntax":format!("liris video {verb} PROJECT FILM.mp4{RENDER_SYNTAX} [--jobs N] [--media-root DIR] [--if-revision N]"),
            "arguments":[argument("project", "project-file", true), json!({"name":"film","type":"local-mp4-file","required":true,"note":FILM})],
            "options":options,
            "behavior":format!("Render the approved episode to an MP4 beside the project, in one command. Use --draft true, --from and --to to look at the film or at one part of it. If a full render stops, give the same command again: it continues after the last finished part. The answer names the job, which verify-episode-delivery and package-episode need. A draft or a part leaves no job. {MASTERING}"),
            "examples":[
                format!("liris video {verb} review.json film.mp4"),
                format!("liris video {verb} review.json look.mp4 --draft true --from 12 --to 20"),
            ],
        }));
    }
    let (position, options, extra, behavior) = match verb {
        "queue-episode-render" => {
            let mut options = vec![
                json!({"name":"--filename","type":"local-mp4-file","required":true,"note":FILM}),
                option("if-revision", "nonnegative-integer", true),
            ];
            options.extend(render_options());
            (
                "",
                options,
                format!(" --filename OUTPUT.mp4 --if-revision N{RENDER_SYNTAX}"),
                format!("Queue a pinned approved episode. {MASTERING}"),
            )
        }
        "list-episode-renders" => (
            "",
            Vec::new(),
            String::new(),
            "List local episode jobs and their verified frame and sample progress."
                .into(),
        ),
        "run-episode-render" => (
            " JOB_ID",
            vec![root_option(), jobs_option()],
            " [--media-root DIR] [--jobs N]".into(),
            "Run or resume a pinned job from verified originals and publish the inspected H.264/AAC master."
                .into(),
        ),
        "cancel-episode-render" => (
            " JOB_ID",
            Vec::new(),
            String::new(),
            "Cancel a job while retaining its verified checkpoints."
                .into(),
        ),
        "inspect-episode-render" => (
            " JOB_ID",
            Vec::new(),
            String::new(),
            "Inspect progress and the verified final media clocks and dimensions."
                .into(),
        ),
        "remove-episode-render" => (
            " JOB_ID",
            Vec::new(),
            String::new(),
            "Remove a terminal job and private checkpoints. The published master remains beside the project."
                .into(),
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

/// Flags with one value each, in any order.
struct Flags<'a> {
    values: BTreeMap<&'a str, &'a str>,
    verb: &'a str,
}

impl<'a> Flags<'a> {
    fn new(verb: &'a str, args: &'a [String]) -> Result<Self> {
        let mut values = BTreeMap::new();
        for pair in args.chunks(2) {
            let [flag, value] = pair else {
                return Err(format!(
                    "{} needs a value. Run liris video describe {verb}",
                    pair[0]
                ));
            };
            if !flag.starts_with("--") {
                return Err(format!(
                    "Unexpected {flag:?}. Run liris video describe {verb}"
                ));
            }
            if values.insert(flag.as_str(), value.as_str()).is_some() {
                return Err(format!("Give {flag} one time"));
            }
        }
        Ok(Self { values, verb })
    }

    fn take<T: FromStr>(&mut self, flag: &str) -> Result<Option<T>> {
        self.values
            .remove(flag)
            .map(|value| {
                value.parse().map_err(|_| {
                    format!(
                        "{value:?} is not a value for {flag}. Run liris video describe {}",
                        self.verb
                    )
                })
            })
            .transpose()
    }

    fn need<T: FromStr>(&mut self, flag: &str) -> Result<T> {
        self.take(flag)?
            .ok_or_else(|| format!("{flag} is missing. Run liris video describe {}", self.verb))
    }

    fn render_options(&mut self) -> Result<EpisodeRenderOptions> {
        let mastering = self.take("--mastering")?.unwrap_or(false);
        let defaults = EpisodeMasteringOptions::default();
        let mut given = false;
        let mut number = |flag: &str, default: f64| -> Result<f64> {
            let value = self.take(flag)?;
            given |= value.is_some();
            Ok(value.unwrap_or(default))
        };
        let max_makeup_db = number("--max-makeup-db", defaults.max_makeup_db)?;
        let aac_headroom_db = number("--aac-headroom-db", defaults.aac_headroom_db)?;
        let recover = self.take("--recover-limiter-loss")?;
        if !mastering && (given || recover.is_some()) {
            return Err(
                "--max-makeup-db, --aac-headroom-db and --recover-limiter-loss require --mastering true"
                    .into(),
            );
        }
        Ok(EpisodeRenderOptions {
            burn_captions: self.take("--burn-captions")?.unwrap_or(false),
            mastering: mastering.then_some(EpisodeMasteringOptions {
                max_makeup_db,
                aac_headroom_db,
                recover_limiter_loss: recover.unwrap_or(false),
            }),
            draft: self.take("--draft")?.unwrap_or(false),
            from: self.take("--from")?,
            to: self.take("--to")?,
        })
    }

    fn jobs(&mut self) -> Result<u32> {
        let jobs = self
            .take("--jobs")?
            .unwrap_or_else(liris::default_render_jobs);
        if !(1..=liris::RENDER_MAX_JOBS).contains(&jobs) {
            return Err(format!(
                "The number of jobs must be from 1 to {}",
                liris::RENDER_MAX_JOBS
            ));
        }
        Ok(jobs)
    }

    fn root(&mut self) -> Option<&'a Path> {
        self.values.remove("--media-root").map(Path::new)
    }

    fn end(&self) -> Result<()> {
        match self.values.keys().next() {
            None => Ok(()),
            Some(flag) => Err(format!(
                "Unknown option {flag}. Run liris video describe {}",
                self.verb
            )),
        }
    }
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let invalid = || format!("Invalid arguments. Run liris video describe {verb}");
    let [path, rest @ ..] = args else {
        return Err(invalid());
    };
    let path = Path::new(path);
    let request = match (verb, rest) {
        ("render-episode", [film, flags @ ..]) => {
            return render_film(path, film, Flags::new(verb, flags)?).map(Some);
        }
        ("queue-episode-render", flags) => {
            let mut flags = Flags::new(verb, flags)?;
            let options = flags.render_options()?;
            let revision = flags.need("--if-revision")?;
            let filename: String = flags.need("--filename")?;
            flags.end()?;
            let filename = film_name(path, &filename)?;
            let queue = EpisodeRenderQueue::new(path)?;
            return Ok(Some(
                json!({"job":queue.enqueue(revision, &filename, options)?}),
            ));
        }
        ("run-episode-render", [id, flags @ ..]) => {
            let mut flags = Flags::new(verb, flags)?;
            let jobs = flags.jobs()?;
            let given = flags.root();
            flags.end()?;
            let (_, root) = open(path, given)?;
            let job = EpisodeRenderQueue::new(path)?.run(id, &root, jobs)?;
            return Ok(Some(finished(path, &job, given)));
        }
        ("list-episode-renders", []) => Request::List,
        ("cancel-episode-render", [id]) => Request::Cancel { id: id.clone() },
        ("inspect-episode-render", [id]) => Request::Inspect { id: id.clone() },
        ("remove-episode-render", [id]) => Request::Remove { id: id.clone() },
        _ => return Err(invalid()),
    };
    execute(path, request).map(Some)
}

/// The revision of a project, and the folder with its recordings.
fn open(project: &Path, given: Option<&Path>) -> Result<(u64, RecordingRoot)> {
    let file = ProjectFile::new(project);
    let snapshot = file.read().map_err(|error| error.to_string())?;
    let root = file.recording_root(&snapshot.document, given)?;
    Ok((snapshot.revision, root))
}

/// The name of a film. A path is right only if it leads to the folder of the
/// project, because the film always goes there.
fn film_name(project: &Path, film: &str) -> Result<String> {
    let path = Path::new(film);
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return Ok(film.into());
    };
    if folder.as_os_str().is_empty() {
        return Ok(film.into());
    }
    let name = name.to_string_lossy();
    let project = std::fs::canonicalize(project)
        .map_err(|error| format!("Cannot open {}: {error}", project.display()))?;
    if std::fs::canonicalize(folder).ok().as_deref() != project.parent() {
        return Err(format!(
            "{film} is not in the folder of the project. The film goes into that folder: give only the name, {name}"
        ));
    }
    Ok(name.into_owned())
}

/// Queues and renders a film. Only a finished film leaves a job behind.
fn render_film(path: &Path, film: &str, mut flags: Flags<'_>) -> Result<Value> {
    let options = flags.render_options()?;
    let jobs = flags.jobs()?;
    let given = flags.root();
    let revision: Option<u64> = flags.take("--if-revision")?;
    flags.end()?;
    let film = &film_name(path, film)?;
    let (current, root) = open(path, given)?;
    let revision = revision.unwrap_or(current);
    let queue = EpisodeRenderQueue::new(path)?;
    let look = options.draft || options.from.is_some() || options.to.is_some();
    let job = match queue.unfinished(film)? {
        Some(job) if job.revision == revision && job.renders(&options) => job,
        old => {
            if let Some(old) = old {
                queue.discard(&old.id, true)?;
            }
            queue.enqueue(revision, film, options)?
        }
    };
    let id = job.id;
    let job = queue.run(&id, &root, jobs)?;
    if job.status != JobState::Done {
        let error = job.error.as_deref().unwrap_or("The render was cancelled");
        if look {
            queue.remove(&id)?;
            return Err(error.into());
        }
        return Err(format!(
            "{error}. Remove the cause, then give the same command again. It continues after the last finished part"
        ));
    }
    let media = job.inspection.as_ref().ok_or("The render has no report")?;
    let rate = f64::from(media.clock.numerator) / f64::from(media.clock.denominator);
    let mut result = json!({
        "film":path.with_file_name(film),
        "revision":job.revision,
        "width":media.width,
        "height":media.height,
        "frames":media.frames,
        "seconds":f64::from(media.frames) / rate,
    });
    if look {
        queue.remove(&id)?;
    } else {
        result["job"] = json!(id);
        if let Some(mastering) = &job.pcm_mastering {
            result["pcm_mastering"] = json!(mastering);
        }
    }
    Ok(result)
}

fn finished(path: &Path, job: &EpisodeRenderJob, given: Option<&Path>) -> Value {
    let mut result = json!({"job":job});
    if matches!(job.status, JobState::Failed | JobState::Cancelled) {
        let mut next = format!(
            "liris video run-episode-render {} {}",
            super::shell_word(&path.to_string_lossy()),
            job.id
        );
        if let Some(folder) = given {
            next.push_str(" --media-root ");
            next.push_str(&super::shell_word(&folder.to_string_lossy()));
        }
        result["next"] = json!(next);
        result["note"] =
            json!("Remove the cause first. The render continues after the last finished part.");
    }
    result
}

/// Does a request of Studio. A render continues in the background.
pub(crate) fn execute(path: &Path, request: Request) -> Result<Value> {
    let queue = EpisodeRenderQueue::new(path)?;
    let result = match request {
        Request::Queue {
            revision,
            filename,
            burn_captions,
            mastering,
            draft,
            from,
            to,
        } => {
            let options = EpisodeRenderOptions {
                burn_captions,
                mastering,
                draft,
                from,
                to,
            };
            json!({"job":queue.enqueue(revision, &filename, options)?})
        }
        Request::List => json!({"jobs":queue.list()?}),
        Request::Run { id } => {
            let (_, root) = open(path, None)?;
            let job = queue.start(id, root, liris::default_render_jobs())?;
            finished(path, &job, None)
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
