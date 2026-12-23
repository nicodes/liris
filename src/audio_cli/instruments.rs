use liris::{
    BEAT_SAMPLE_MAX_BYTES, BeatSampleOptions, EditBatch, ProjectEdit, ProjectError, ProjectFile,
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "read-beat-clock",
    "read-beat-instruments",
    "set-instrument",
    "set-beat-sample",
    "set-beat-synth",
    "set-beat-sample-controls",
    "reset-beat-instrument",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let mut args = vec![argument("project", "project-file", true)];
    let mut options = vec![option("if-revision", "nonnegative-integer", false)];
    if matches!(
        verb,
        "set-instrument"
            | "set-beat-sample"
            | "set-beat-synth"
            | "set-beat-sample-controls"
            | "reset-beat-instrument"
    ) {
        args.push(argument(
            "voice",
            "kick, snare, hat, bass, keys or any name",
            true,
        ));
    }
    let (syntax, example) = match verb {
        "read-beat-clock" => {
            options.push(option("tick", "song-tick", false));
            ("PROJECT [--tick TICK]", "song.json --tick 192")
        }
        "read-beat-instruments" => ("PROJECT", "song.json"),
        "set-instrument" => {
            args.push(argument(
                "instrument",
                "instrument JSON, a file with it, or - for standard input",
                true,
            ));
            (
                "PROJECT VOICE INSTRUMENT_JSON|FILE|-",
                "song.json bell bell.json",
            )
        }
        "set-beat-sample" => {
            args.push(argument("source", "audio-file-or-stdin", true));
            options.extend(sample_options(false));
            (
                "PROJECT VOICE SOURCE|- [--name NAME] [--root-key KEY] [--playback gate|one-shot] [--tune-cents N] [--gain-db N] [--attack-ms N] [--release-ms N] [--start-ms N] [--loop-ms FROM:TO] [--keys LOW:HIGH] [--velocities LOW:HIGH]",
                "song.json horn horn-a3.wav --root-key 57 --tune-cents -12 --release-ms 250 --loop-ms 400:1900",
            )
        }
        "set-beat-sample-controls" => {
            options.extend(sample_options(true));
            (
                "PROJECT VOICE --name NAME --root-key KEY --playback gate|one-shot [--tune-cents N] [--gain-db N] [--attack-ms N] [--release-ms N] [--start-ms N] [--loop-ms FROM:TO]",
                "song.json keys --name Bells --root-key 62 --playback one-shot",
            )
        }
        "set-beat-synth" => {
            options.extend([
                option("waveform", "sine|triangle|saw|square", true),
                option("attack-ms", "number-0-through-500", false),
                option("release-ms", "number-0-through-500", false),
                option("gain", "number-0-through-1", false),
            ]);
            (
                "PROJECT VOICE --waveform sine|triangle|saw|square [--attack-ms MS] [--release-ms MS] [--gain N]",
                "song.json bass --waveform triangle --attack-ms 4 --release-ms 15 --gain 0.5",
            )
        }
        "reset-beat-instrument" => ("PROJECT VOICE", "song.json keys"),
        _ => return None,
    };
    let mut description = json!({
        "verb":verb,"syntax":format!("liris audio {verb} {syntax} [--if-revision N]"),
        "arguments":args,"options":options,"examples":[format!("liris audio {verb} {example}")],
        "sequencer":super::sequence_help(),
    });
    if verb == "set-instrument" {
        description["behavior"] = json!(
            "Define the instrument of a voice from layers of waves and noise. Any number of notes can use it."
        );
        description["instrument"] = super::note::instrument_help();
    }
    Some(description)
}

fn sample_options(required: bool) -> Vec<Value> {
    let mut options = vec![
        option("name", "string", required),
        option("root-key", "midi-key", required),
        option("playback", "gate|one-shot", required),
        option("tune-cents", "number-minus-1200-through-1200", false),
        option("gain-db", "number-minus-96-through-36", false),
        option("attack-ms", "number-0-through-20000", false),
        option(
            "release-ms",
            "fall of 60 dB after the note, default 5",
            false,
        ),
        option("start-ms", "position in the sample", false),
        option("loop-ms", "FROM:TO positions in the sample", false),
    ];
    if !required {
        options.push(option("keys", "LOW:HIGH midi keys of a zone", false));
        options.push(option("velocities", "LOW:HIGH of a zone, 0 to 1", false));
    }
    options
}

/// Reads the settings of a sample from the flags that are present.
fn sample_settings(
    fields: &mut std::collections::BTreeMap<&str, &str>,
    name: &str,
) -> Result<Value> {
    let mut settings = json!({"name":name});
    for (flag, field) in [
        ("--root-key", "root_key"),
        ("--tune-cents", "tune_cents"),
        ("--gain-db", "gain_db"),
        ("--attack-ms", "attack_ms"),
        ("--release-ms", "release_ms"),
        ("--start-ms", "start_ms"),
    ] {
        if let Some(value) = fields.remove(flag) {
            settings[field] = if field == "root_key" {
                json!(
                    value
                        .parse::<u8>()
                        .map_err(|_| "sample root key must be between 0 and 127")?
                )
            } else {
                json!(crate::finite_number(value, flag)?)
            };
        }
    }
    for (flag, field) in [
        ("--loop-ms", "loop_ms"),
        ("--keys", "keys"),
        ("--velocities", "velocities"),
    ] {
        if let Some(value) = fields.remove(flag) {
            let (low, high) = value
                .split_once(':')
                .ok_or_else(|| format!("{flag} needs two values, such as 0:1"))?;
            settings[field] = if field == "keys" {
                let key = |text: &str| {
                    text.parse::<u8>()
                        .map_err(|_| "--keys needs two MIDI keys, such as 60:71")
                };
                json!([key(low)?, key(high)?])
            } else {
                json!([
                    crate::finite_number(low, flag)?,
                    crate::finite_number(high, flag)?
                ])
            };
        }
    }
    if let Some(playback) = fields.remove("--playback") {
        settings["playback"] = json!(playback);
    }
    Ok(settings)
}

pub(crate) fn run(verb: &str, project: &ProjectFile, input: &[String]) -> Result<Option<Value>> {
    let count = match verb {
        "set-beat-sample" | "set-instrument" => 2,
        "set-beat-synth" | "set-beat-sample-controls" | "reset-beat-instrument" => 1,
        _ => 0,
    };
    let (positional, flags) = input
        .split_at_checked(count)
        .ok_or("missing Beats command arguments")?;
    let mut fields = super::midi_import::parse_flags(flags)?;
    let expected = fields
        .remove("--if-revision")
        .map(str::parse::<u64>)
        .transpose()
        .map_err(|_| "invalid revision")?;
    if matches!(verb, "read-beat-clock" | "read-beat-instruments") {
        let tick = if verb == "read-beat-clock" {
            fields
                .remove("--tick")
                .map(super::midi_import::tick)
                .transpose()?
        } else {
            None
        };
        if !fields.is_empty() {
            return Err("unknown Beats read option".into());
        }
        let saved = project.read().map_err(|error| error.to_string())?;
        if expected.is_some_and(|revision| revision != saved.revision) {
            return Err(ProjectError::Conflict {
                current_revision: saved.revision,
            }
            .to_string());
        }
        let mut state = if verb == "read-beat-clock" {
            saved.document.read_beat_clock(tick)?
        } else {
            saved.document.read_beat_instruments()
        };
        state["revision"] = json!(saved.revision);
        return Ok(Some(state));
    }
    let voice = &positional[0];
    let edit = if verb == "set-beat-sample" {
        let name = fields.remove("--name").unwrap_or(voice);
        let mut settings = sample_settings(&mut fields, name)?;
        if settings["root_key"].is_null() {
            settings["root_key"] = json!(60);
        }
        let options: BeatSampleOptions =
            serde_json::from_value(settings).map_err(|error| error.to_string())?;
        if !fields.is_empty() {
            return Err("unknown sample instrument option".into());
        }
        let bytes = super::read_input(&positional[1], BEAT_SAMPLE_MAX_BYTES, false)?;
        ProjectEdit::set_beat_sample(&bytes, voice, options).map_err(|error| error.to_string())?
    } else {
        let change = if verb == "set-instrument" {
            let instrument = super::note::read_instrument(&positional[1])?;
            let instrument: Value = serde_json::from_str(&instrument)
                .map_err(|error| format!("instrument: {error}"))?;
            json!({"op":"set_instrument","voice":voice,"instrument":instrument})
        } else if verb == "set-beat-synth" {
            let waveform = fields
                .remove("--waveform")
                .ok_or("set-beat-synth requires --waveform")?;
            let mut number = |field, fallback| {
                fields
                    .remove(field)
                    .map(|value| crate::finite_number(value, field))
                    .transpose()
                    .map(|value| value.unwrap_or(fallback))
            };
            json!({"op":"set_beat_synth","voice":voice,"synth":{
                "waveform":waveform,"attack_ms":number("--attack-ms",4.0)?,
                "release_ms":number("--release-ms",15.0)?,"gain":number("--gain",0.5)?
            }})
        } else if verb == "set-beat-sample-controls" {
            let name = fields
                .remove("--name")
                .ok_or("sample controls require --name")?;
            let options = sample_settings(&mut fields, name)?;
            for (field, flag) in [("root_key", "--root-key"), ("playback", "--playback")] {
                if options[field].is_null() {
                    return Err(format!("sample controls require {flag}"));
                }
            }
            json!({"op":"set_beat_sample_controls","voice":voice,"options":options})
        } else {
            json!({"op":"reset_beat_instrument","voice":voice})
        };
        if !fields.is_empty() {
            return Err("unknown Beats instrument option".into());
        }
        ProjectEdit::Batch(EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?)
    };
    let saved = project
        .update(expected, edit)
        .map_err(|error| error.to_string())?;
    let mut state = saved.document.read_beat_instruments();
    state["revision"] = json!(saved.revision);
    state["action"] = json!(verb);
    Ok(Some(state))
}
