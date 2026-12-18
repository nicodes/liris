use liris::{Snapshot, VideoSeekOptions, VideoSeekTarget};
use serde_json::{Value, json};

use crate::Result;

pub(crate) fn help() -> Value {
    json!({
        "positions":"Zero-based positions are bounded by the declared timeline length. The last playable frame is frames minus one. End and a final edit can reach the exclusive boundary at frames; preview_frame then holds the last image. Steps clamp at both bounds.",
        "edits":"Previous and next edit search strictly before and after the source position, using clip starts and exclusive ends. No directional boundary leaves the position where it was. Audio uses the same outward-rounded positions as the lanes view.",
        "tracks":"Use saved track IDs or automatic video-N and audio-N lane IDs. Omit targeting to search all tracks. The all variants always search all tracks. Hidden picture and muted audio still have edit points. Track locking and sync lock govern edits and still allow navigation.",
        "clips":"Clip start and clip end use the earliest start and latest included frame of the chosen clips. The saved picture selection is used when --clip is omitted. Use video:ID or audio:ID to disambiguate.",
        "route":"GET [PROJECT_PREFIX]/video-seek?revision=N&from=FRAME&to=TARGET[&track=ID[,ID...]][&clip=ID[,ID...]]",
    })
}

pub(crate) fn parse<'a>(
    pairs: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<VideoSeekOptions> {
    let (mut from, mut target, mut tracks, mut clips) = (None, None, None, None);
    let list = |value: &str| -> Result<Vec<String>> {
        let ids = value.split(',').map(str::to_owned).collect::<Vec<_>>();
        if ids.len() > 256 || ids.iter().any(String::is_empty) {
            return Err("Use a list of one to 256 comma-separated IDs".into());
        }
        Ok(ids)
    };
    for (key, value) in pairs {
        match key {
            "from" if from.is_none() => from = Some(value.parse().map_err(|_| "Expected a nonnegative source position")?),
            "to" if target.is_none() => target = Some(match value {
                "start" => VideoSeekTarget::Start,
                "end" => VideoSeekTarget::End,
                "forward" => VideoSeekTarget::Step(1),
                "back" => VideoSeekTarget::Step(-1),
                "forward-5" => VideoSeekTarget::Step(5),
                "back-5" => VideoSeekTarget::Step(-5),
                "previous-edit" => VideoSeekTarget::PreviousEdit,
                "next-edit" => VideoSeekTarget::NextEdit,
                "previous-edit-all" => VideoSeekTarget::PreviousEditAll,
                "next-edit-all" => VideoSeekTarget::NextEditAll,
                "clip-start" => VideoSeekTarget::ClipStart,
                "clip-end" => VideoSeekTarget::ClipEnd,
                _ => VideoSeekTarget::Frame(value.parse().map_err(|_| "Unknown seek target. Use a nonnegative frame or liris video describe seek.")?),
            }),
            "track" if tracks.is_none() => tracks = Some(list(value)?),
            "clip" if clips.is_none() => clips = Some(list(value)?),
            _ => return Err(format!("Unexpected or repeated seek option {key}")),
        }
    }
    Ok(VideoSeekOptions {
        from: from.ok_or("Seek requires a from position")?,
        target: target.ok_or("Seek requires a to target")?,
        tracks: tracks.unwrap_or_default(),
        clips: clips.unwrap_or_default(),
    })
}

pub(crate) fn resolve(snapshot: &Snapshot, options: &VideoSeekOptions) -> Result<Value> {
    let result = snapshot.document.video_seek(options)?;
    let mut receipt = serde_json::to_value(result).map_err(|error| error.to_string())?;
    receipt["revision"] = json!(snapshot.revision);
    Ok(receipt)
}

pub(crate) fn cli(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let mut flags = args.chunks_exact(2);
    if !flags.remainder().is_empty() {
        return Err("Expected a value after each seek option".into());
    }
    let pairs = flags
        .by_ref()
        .map(|pair| {
            pair[0]
                .strip_prefix("--")
                .map(|flag| (flag, pair[1].as_str()))
                .ok_or("Expected a seek option beginning with --")
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    resolve(snapshot, &parse(pairs)?).map(Some)
}
