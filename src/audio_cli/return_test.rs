use std::path::Path;

use liris::roundtrip::prepare_return_test;
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERB: &str = "prepare-return-test";

pub(crate) fn describe() -> Value {
    json!({
        "verb":VERB,
        "syntax":"liris audio prepare-return-test [OUTPUT.wav] [--sample-rate 44100|48000] [--max-delay-ms N] [--output json|wav]",
        "arguments":[argument("output_wav","new-wav-file",false)],
        "options":[option("sample-rate","44100|48000",false), option("max-delay-ms","integer-4-to-500",false),
            option("output","json|wav",false)],
        "examples":[
            "liris audio prepare-return-test reference.wav --sample-rate 48000 --max-delay-ms 120 > settings.json",
            "liris audio prepare-return-test --sample-rate 48000 --max-delay-ms 120 --output wav > reference.wav",
            "liris audio measure-roundtrip reference.wav returned.wav --test-settings settings.json --same-origin true --return-channel 0"
        ],
        "signal":"The 2.5-second mono PCM16 file contains three different, tapered noise packets. Its peak is at most 1024/32768 of full scale (−30.10 dBFS). The gaps are longer than the full delay search. JSON includes the source SHA-256, exact zero-based window starts and minimum return length.",
        "defaults":{"sample_rate":48000,"max_delay_ms":100,"output":"json"},
        "output":"Supply a new WAV path to save the reference and write settings JSON to stdout. Omit the path to choose settings JSON or raw reference WAV on stdout with --output. Run the redirection examples in a new empty directory because the shell may truncate a settings file before Liris checks the WAV path.",
        "workflow":"Record or render the return in a setup with an established shared clock and frame-zero origin. Preserve that origin and sufficient trailing time, and keep the unmodified reference WAV. The return may be mono or stereo. Separate playback and capture with independent starts cannot establish device latency from these files.",
        "record_return":"Place the unmodified reference at sample zero on a timeline at the selected rate. Record the return in the same transport pass and clock. Start with low playback volume and mute input monitoring on the return track to avoid feedback. Export the return from the same sample-zero instant and keep its leading silence, trailing silence and original sample rate.",
        "measure_return":"Keep the reference WAV, settings JSON and recorded return together. Measure with --test-settings settings.json --same-origin true. Use --return-channel 0 for mono or left, or --return-channel 1 for right. The preset sets the reference channel, exact window starts and search limit. Save the report beside the files to compare later, and repeat calibration after changing the signal path.",
        "scope":"Generate files only. The command does not play audio, access devices, or change compensation settings."
    })
}

pub(crate) fn run(args: &[String]) -> Result<Option<Value>> {
    let (path, flags) = match args {
        [path, flags @ ..] if !path.starts_with("--") => (Some(Path::new(path)), flags),
        _ => (None, args),
    };
    if path == Some(Path::new("-")) {
        return Err("Use --output wav to send the reference to stdout".into());
    }
    let mut sample_rate = None;
    let mut search = None;
    let mut output = None;
    if !flags.len().is_multiple_of(2) {
        return Err("Return test options require values".into());
    }
    for pair in flags.chunks_exact(2) {
        match pair[0].as_str() {
            "--sample-rate" if sample_rate.is_none() => {
                sample_rate = Some(
                    pair[1]
                        .parse::<u32>()
                        .map_err(|_| "Invalid return test rate")?,
                );
            }
            "--max-delay-ms" if search.is_none() => {
                search = Some(
                    pair[1]
                        .parse::<u32>()
                        .map_err(|_| "Invalid maximum return test delay")?,
                );
            }
            "--output" if output.is_none() && matches!(pair[1].as_str(), "json" | "wav") => {
                output = Some(pair[1].as_str());
            }
            flag => {
                return Err(format!(
                    "Unknown, repeated, or invalid return test option {flag}"
                ));
            }
        }
    }
    if path.is_some() && output.is_some() {
        return Err("Use --output only when omitting the WAV path".into());
    }
    let test = prepare_return_test(sample_rate.unwrap_or(48_000), search.unwrap_or(100))?;
    if output == Some("wav") {
        return crate::write_binary_stdout(&test.wav);
    }
    if let Some(path) = path {
        test.write_reference(path)?;
    }
    Ok(Some(
        serde_json::to_value(test.settings).map_err(|error| error.to_string())?,
    ))
}
