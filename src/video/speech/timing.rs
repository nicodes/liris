use liris::ProjectFile;
use liris::episode::{TimingKind, WordTimingQuery};
use serde_json::{Value, json};

use super::{Request, execute};
use crate::{Result, argument, option};

pub(super) const VERB: &str = "check-transcript-timing";

pub(super) fn describe() -> Value {
    json!({
        "verb":VERB,
        "syntax":"PROJECT RECORDING --if-revision N [--kind zero|overlap|all] [--approved-only BOOL] [--clip ID] [--from-us N --to-us N] [--offset N --limit N] [--min-overlap-us N]",
        "arguments":[argument("project","project-file",true),argument("recording","stable-recording-id",true)],
        "options":[option("if-revision","nonnegative-integer",true),option("kind","zero|overlap|all",false),
                   option("approved-only","true|false",false),option("clip","approved-clip-id",false),
                   option("from-us","source-microseconds-inclusive",false),option("to-us","source-microseconds-exclusive",false),
                   option("offset","nonnegative-result-index",false),option("limit","1-through-50",false),
                   option("min-overlap-us","1-through-5000000",false)],
        "examples":["liris video check-transcript-timing episode.json take --approved-only true --if-revision 7"],
        "behavior":"Read zero-duration stamps or meaningful overlaps. Each zero-duration point at a clip start is included, and a point at its exclusive end is excluded. Repeated approved clips are listed separately with source and speed-mapped output times. Nonzero overlaps report the strongest earlier word and affected interval. Saved timing is unchanged.",
        "defaults":{"kind":"zero","offset":0,"limit":20,"min_overlap_us":40000}
    })
}

pub(super) fn run(args: &[String]) -> Result<Option<Value>> {
    let invalid = || "Invalid arguments. Run liris video describe check-transcript-timing";
    let [project, recording, flags @ ..] = args else {
        return Err(invalid().into());
    };
    if !flags.len().is_multiple_of(2) {
        return Err(invalid().into());
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut revision = None;
    let mut query = WordTimingQuery {
        recording: recording.clone(),
        kind: TimingKind::Zero,
        approved_only: false,
        clip: None,
        from_us: None,
        to_us: None,
        offset: 0,
        limit: None,
        min_overlap_us: None,
    };
    for flag in flags.chunks_exact(2) {
        let name = flag[0].as_str();
        let value = flag[1].as_str();
        if !seen.insert(name) {
            return Err(format!("Repeated transcript timing option {name}"));
        }
        match name {
            "--if-revision" => revision = Some(value.parse::<u64>().map_err(|_| invalid())?),
            "--kind" => {
                query.kind = match value {
                    "zero" => TimingKind::Zero,
                    "overlap" => TimingKind::Overlap,
                    "all" => TimingKind::All,
                    _ => return Err(invalid().into()),
                }
            }
            "--approved-only" => query.approved_only = value.parse().map_err(|_| invalid())?,
            "--clip" => query.clip = Some(value.to_owned()),
            "--from-us" => query.from_us = Some(value.parse().map_err(|_| invalid())?),
            "--to-us" => query.to_us = Some(value.parse().map_err(|_| invalid())?),
            "--offset" => query.offset = value.parse().map_err(|_| invalid())?,
            "--limit" => query.limit = Some(value.parse().map_err(|_| invalid())?),
            "--min-overlap-us" => {
                query.min_overlap_us = Some(value.parse().map_err(|_| invalid())?)
            }
            _ => return Err(invalid().into()),
        }
    }
    let revision = revision.ok_or("Transcript timing checks require --if-revision")?;
    execute(
        &ProjectFile::new(project),
        revision,
        Request::Timing { query },
        None,
        &mut || false,
    )
    .map(Some)
    .map_err(|error| error.to_string())
}
