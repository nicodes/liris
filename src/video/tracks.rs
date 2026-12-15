use serde_json::{Value, json};

use crate::Result;

pub(crate) fn help() -> Value {
    json!({
        "limits":{
            "maximum_tracks_per_kind":liris::VIDEO_MAX_TRACKS_PER_KIND,
            "maximum_name_characters":liris::VIDEO_TRACK_MAX_NAME_CHARS
        },
        "adopt":"Save-tracks requires a timeline and saves its current automatic lanes as ordered tracks. New timelines keep automatic lanes until you save tracks.",
        "positions":"Positions start at 1 within video or audio. Add-track appends by default. Higher picture tracks paint above lower tracks. Empty tracks persist and can be removed.",
        "membership":"Move-to-track uses the destination kind to select a timed picture layer or audio clip. A move keeps timings and linked media keep their own tracks. Overlapping items cannot share a track. Audio overlap uses sample-accurate ranges, independent of display rounding.",
        "state":"Inspect and the video lanes response include tracks.video and tracks.audio arrays when saved. Lane numbers correspond to one-based positions in those arrays.",
        "interchange":"OTIO and FCPXML honor picture stacking on compatible timelines. Track names and empty tracks stay in the project.",
        "batch_examples":{
            "save-tracks":{"op":"save_tracks"},
            "add-track":{"op":"add_track","id":"titles","kind":"video","name":"Titles","position":2},
            "set-track":{"op":"set_track","id":"titles","name":"On-screen text","position":1},
            "remove-track":{"op":"remove_track","id":"titles"},
            "move-to-track":{"op":"move_to_track","id":"caption","track":"titles"}
        }
    })
}

pub(crate) fn change(verb: &str, args: &[String]) -> Result<Value> {
    match (verb, args) {
        ("save-tracks", []) => Ok(json!({})),
        ("remove-track", [id]) => Ok(json!({"id":id})),
        ("move-to-track", [id, track]) => Ok(json!({"id":id,"track":track})),
        ("add-track" | "set-track", [id, options @ ..])
            if !options.is_empty() && options.len().is_multiple_of(2) =>
        {
            let mut fields = json!({"id":id});
            for pair in options.chunks_exact(2) {
                let flag = pair[0].as_str();
                let key = flag.strip_prefix("--").unwrap_or_default();
                if fields.get(key).is_some() {
                    return Err(format!("Repeated track option {flag}"));
                }
                fields[key] = match flag {
                    "--kind"
                        if verb == "add-track" && matches!(pair[1].as_str(), "video" | "audio") =>
                    {
                        json!(pair[1])
                    }
                    "--kind" if verb == "add-track" => {
                        return Err("Track kind must be video or audio".into());
                    }
                    "--name" => json!(pair[1]),
                    "--position" => {
                        let position = pair[1]
                            .parse::<usize>()
                            .ok()
                            .filter(|position| {
                                (1..=liris::VIDEO_MAX_TRACKS_PER_KIND).contains(position)
                            })
                            .filter(|_| pair[1].bytes().all(|byte| byte.is_ascii_digit()))
                            .ok_or_else(|| {
                                format!(
                                    "Track position must be an integer from 1 to {}",
                                    liris::VIDEO_MAX_TRACKS_PER_KIND
                                )
                            })?;
                        json!(position)
                    }
                    _ => return Err(format!("Unknown {verb} option {flag}")),
                };
            }
            if verb == "add-track" && (fields.get("kind").is_none() || fields.get("name").is_none())
            {
                return Err("add-track requires --kind and --name".into());
            }
            Ok(fields)
        }
        _ => Err(format!("Invalid arguments. Run liris video {verb} --help")),
    }
}
