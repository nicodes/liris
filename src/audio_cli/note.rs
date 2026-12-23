use liris::{NoteTest, ProjectFile, TestedNote};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERB: &str = "test-instrument";
const MAX_INSTRUMENT_BYTES: usize = 256 * 1024;

/// Reads JSON from the argument itself, from a file or from standard input.
pub(super) fn read_instrument(source: &str) -> Result<String> {
    if source.trim_start().starts_with('{') {
        return Ok(source.to_owned());
    }
    String::from_utf8(super::read_input(source, MAX_INSTRUMENT_BYTES, false)?)
        .map_err(|_| format!("{source} is not a JSON file"))
}

pub(super) fn instrument_help() -> Value {
    json!({
        "layers":{
            "maximum":liris::INSTRUMENT_MAX_LAYERS,
            "wave":"sine, triangle, saw, square or noise",
            "ratio":"Frequency as a multiple of the note. Default 1. A bell has ratios such as 0.5, 1, 1.2, 1.5, 2 and 2.7.",
            "hz":"A fixed frequency instead of ratio",
            "cents":"Detune. Two layers with -7 and 7 sound wide and beat slowly.",
            "db":"Level. Default 0. A full-scale wave has 0 dB.",
            "t60":"Seconds in which the layer falls by 60 dB. Without it, the layer holds.",
            "attack_ms":"Rise of this layer. Default 0.",
            "pan":"-1 to 1",
            "band_hz":"[low, high] of a noise layer",
            "soft_db":"Extra loss at velocity 0. Give it to high layers, so that soft notes are dull.",
        },
        "gain_db":"Level of the complete instrument, -96 to 36. Default 0.",
        "amp":{
            "attack_ms":"Default 2", "decay_ms":"Time to fall to sustain_db. Default 0.",
            "sustain_db":"Level while the key is held. Default 0.", "release_ms":"Fall after the key. Default 30.",
            "ring":"With true, the note ignores its length and sounds until its layers are silent. Each layer needs t60.",
        },
        "pitch":{"semitones":"Start above the note. A drum uses 12 to 48.", "decay_ms":"Time to fall back"},
        "vibrato":{"hz":"Speed", "cents":"Depth", "delay_ms":"Start. Default 0."},
        "filter":{
            "type":"lowpass, highpass or bandpass", "hz":"Cutoff", "q":"0.1 to 30. Default 0.707.",
            "semitones":"The cutoff starts this much higher and falls back in decay_ms. With attack_ms it rises first.",
            "attack_ms":"Default 0", "decay_ms":"Default 0",
            "follow":"0 to 1. With 1, the cutoff moves with the key. C4 keeps hz.",
            "soft_semitones":"The cutoff is this much lower at velocity 0.",
        },
        "falls":"Each decay_ms, release_ms and t60 is the time of a 60 dB fall.",
        "examples":{
            "bell":{"gain_db":-14,"layers":[{"wave":"sine","ratio":0.5,"db":-8,"t60":7},{"wave":"sine","t60":4},{"wave":"sine","ratio":1.2,"db":-4,"t60":2.6,"cents":3},{"wave":"sine","ratio":2,"db":-3,"t60":1.8},{"wave":"sine","ratio":2.7,"db":-9,"t60":0.9},{"wave":"noise","db":-20,"t60":0.03,"band_hz":[3000,9000]}],"amp":{"attack_ms":0,"ring":true}},
            "deep_drum":{"gain_db":-6,"layers":[{"wave":"sine","hz":48,"t60":0.9},{"wave":"noise","db":-16,"t60":0.05,"band_hz":[500,4000]}],"pitch":{"semitones":24,"decay_ms":90},"amp":{"attack_ms":1,"ring":true}},
            "strings":{"gain_db":-20,"layers":[{"wave":"saw","cents":-8,"pan":-0.6},{"wave":"saw"},{"wave":"saw","cents":7,"pan":0.6}],"filter":{"type":"lowpass","hz":1800,"semitones":12,"attack_ms":250,"decay_ms":1500,"follow":0.5},"amp":{"attack_ms":180,"release_ms":900},"vibrato":{"hz":5.2,"cents":9,"delay_ms":300}},
            "pluck":{"gain_db":-12,"layers":[{"wave":"saw"},{"wave":"square","ratio":0.5,"db":-8}],"filter":{"type":"lowpass","hz":500,"q":2,"semitones":36,"decay_ms":500,"follow":0.6,"soft_semitones":18},"amp":{"attack_ms":1,"decay_ms":1800,"sustain_db":-60,"release_ms":150}},
        },
    })
}

pub(crate) fn describe() -> Value {
    json!({
        "verb":VERB,
        "behavior":"Play one note of an instrument alone and measure its level, length, tones and brightness.",
        "syntax":"liris audio test-instrument INSTRUMENT_JSON|FILE|- | PROJECT VOICE [--key KEY] [--velocity N] [--seconds N] [--cents N] [--brightness N] [--wav OUTPUT.wav]",
        "arguments":[argument("source","instrument JSON, a file with it, - for standard input, or project-file",true),
            argument("voice","voice of the project",false)],
        "options":[
            option("key","midi-key, default 60",false), option("velocity","number-0-through-1, default 0.78",false),
            option("seconds","time that the key is held, default 0.5",false),
            option("cents","fine tuning, default 0",false), option("brightness","-1 dull to 1 bright, default 0",false), option("wav","new-or-existing-wav-file",false),
        ],
        "examples":[
            "liris audio test-instrument bell.json --key 69",
            "liris audio test-instrument song.json bell --key 57 --velocity 0.3 --wav bell.wav",
        ],
        "read_only":true,
        "answer":{
            "loudest_db":"Loudest ten milliseconds. A full-scale sine has -3 dB.",
            "rise_ms":"Time to half of the peak",
            "falls_60_db_seconds":"Time until the note stays 60 dB below its loudest part. It is null if the note ends earlier.",
            "center_hz":"Brightness: the middle of the spectrum on a logarithmic scale",
            "octaves":"Level of each octave against the strongest one, in dB",
            "partials":"Up to 12 separate tones, from low to high. ratio is against the note, and db against the strongest. fall_seconds is the time of a 60 dB fall.",
        },
        "instrument":instrument_help(),
    })
}

pub(crate) fn run(args: &[String]) -> Result<Option<Value>> {
    let split = args
        .iter()
        .position(|value| value.starts_with("--"))
        .unwrap_or(args.len());
    let (positional, flags) = args.split_at(split);
    let mut flags = super::midi_import::parse_flags(flags)?;
    let mut test = NoteTest::default();
    if let Some(key) = flags.remove("--key") {
        test.key = key
            .parse()
            .ok()
            .filter(|key| *key <= 127)
            .ok_or("--key needs a MIDI key from 0 to 127")?;
    }
    if let Some(value) = flags.remove("--velocity") {
        test.velocity = crate::finite_number(value, "--velocity")?;
    }
    if let Some(value) = flags.remove("--seconds") {
        test.seconds = crate::finite_number(value, "--seconds")?;
    }
    if let Some(value) = flags.remove("--cents") {
        test.cents = crate::finite_number(value, "--cents")?;
    }
    if let Some(value) = flags.remove("--brightness") {
        test.brightness = crate::finite_number(value, "--brightness")?;
    }
    let wav = flags.remove("--wav");
    if let Some(unknown) = flags.keys().next() {
        return Err(format!(
            "Unknown option {unknown}. Run liris audio describe {VERB}"
        ));
    }
    let note = match positional {
        [instrument] => TestedNote::of_instrument(&read_instrument(instrument)?, test)?,
        [project, voice] => ProjectFile::new(project)
            .read()
            .map_err(|error| error.to_string())?
            .document
            .test_note(voice, test)?,
        _ => return Err("Expected INSTRUMENT_JSON|FILE|- or PROJECT VOICE".into()),
    };
    let mut report = note.report();
    if let Some(path) = wav {
        std::fs::write(path, note.wav()?)
            .map_err(|error| format!("Cannot write {path}: {error}"))?;
        report["wav"] = json!(path);
    }
    Ok(Some(report))
}
