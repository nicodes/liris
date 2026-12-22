use liris::{
    ProjectError, ProjectFile,
    transients::{DEFAULT_SENSITIVITY, Seek, SeekDirection, TransientRequest},
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERB: &str = "find-transients";

pub(crate) fn describe() -> Value {
    json!({
        "verb":VERB,
        "syntax":"liris audio find-transients PROJECT CLIP --from SAMPLE --to SAMPLE --if-revision N [--sensitivity 0..1] [--at SAMPLE --seek next|previous|exact]",
        "arguments":[argument("project","project-file",true),argument("clip","saved-pcm-clip-id",true)],
        "options":[option("from","inclusive-absolute-sample",true),option("to","exclusive-absolute-sample",true),
            option("if-revision","nonnegative-integer",true),option("sensitivity","number-0-to-1-default-0.5",false),
            option("at","absolute-sample-anchor",false),option("seek","next|previous|exact",false)],
        "examples":["liris audio find-transients session.json recording --from 0 --to 9600 --if-revision 2",
                   "liris audio find-transients session.json recording --from 0 --to 9600 --at 400 --seek next --if-revision 2"],
        "behavior":"Review probable attacks in one saved PCM clip. Dry peak magnitude is the maximum absolute sample across channels. An attack must rise above the preceding 12 ms peak and a sensitivity-dependent floor. Candidates less than 25 ms apart are grouped. The report includes absolute timeline sample, zero-based source sample, strongest channel, magnitude and rise. No project edits.",
        "limits":"Review up to eight seconds inside the clip's saved trim. Uses up to 37 ms of earlier samples from the stored source for boundary context. Clip gain, fades, mute and mixer processing are excluded. Previous and next skip the anchor itself, exact requires a hit at the anchor. The navigation result is empty when no eligible attack exists in the review."
    })
}

pub(crate) fn run(args: &[String]) -> Result<Option<Value>> {
    let [path, clip, options @ ..] = args else {
        return Err("Provide a saved project, clip ID and transient review window".into());
    };
    let mut flags = super::plugin_bounce::flags(options)?;
    let mut integer = |name| -> Result<u32> {
        super::plugin_bounce::required(&mut flags, name)?
            .parse()
            .map_err(|_| format!("{name} requires a nonnegative sample position"))
    };
    let from = integer("--from")?;
    let to = integer("--to")?;
    let revision: u64 = super::plugin_bounce::required(&mut flags, "--if-revision")?
        .parse()
        .map_err(|_| "Invalid project revision")?;
    let sensitivity = flags
        .remove("--sensitivity")
        .map(str::parse)
        .transpose()
        .map_err(|_| "Sensitivity must be a number from 0 to 1")?
        .unwrap_or(DEFAULT_SENSITIVITY);
    let seek = match (flags.remove("--at"), flags.remove("--seek")) {
        (Some(at), Some(direction)) => Some(Seek {
            at: at.parse().map_err(|_| "Invalid navigation sample")?,
            direction: match direction {
                "next" => SeekDirection::Next,
                "previous" => SeekDirection::Previous,
                "exact" => SeekDirection::Exact,
                _ => return Err("Choose --seek next, previous or exact".into()),
            },
        }),
        (None, None) => None,
        _ => return Err("Use --at and --seek together".into()),
    };
    super::plugin_bounce::no_leftover(flags)?;
    let snapshot = ProjectFile::new(path)
        .read()
        .map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let report = snapshot.document.find_transients(&TransientRequest {
        clip: clip.clone(),
        from,
        to,
        sensitivity,
        seek,
    })?;
    Ok(Some(json!({"revision":revision,"report":report})))
}
