use liris::roundtrip::prepare_return_test;
use serde_json::{Value, json};

use crate::{Result, option};

pub(crate) const VERB: &str = "prepare-return-test";

pub(crate) fn describe() -> Value {
    json!({
        "verb":VERB,
        "syntax":"liris audio prepare-return-test [--sample-rate 44100|48000] [--max-delay-ms N] [--output json|wav]",
        "arguments":Vec::<Value>::new(),
        "options":[option("sample-rate","44100|48000",false), option("max-delay-ms","integer-4-to-500",false),
            option("output","json|wav",false)],
        "examples":[
            "liris audio prepare-return-test --sample-rate 48000 --max-delay-ms 120 --output wav > reference.wav",
            "liris audio prepare-return-test --sample-rate 48000 --max-delay-ms 120 > settings.json",
            "liris audio measure-roundtrip reference.wav returned.wav --test-settings settings.json --same-origin true"
        ],
        "signal":"The 2.5-second mono PCM16 file contains three different, tapered noise packets. Its peak is at most 1024/32768 of full scale (−30.10 dBFS). The gaps are longer than the full delay search. JSON includes the source SHA-256, exact zero-based window starts and minimum return length.",
        "defaults":{"sample_rate":48000,"max_delay_ms":100,"output":"json"},
        "workflow":"Record or render the return in a setup with an established shared clock and frame-zero origin. Preserve that origin and sufficient trailing time, and keep the unmodified reference WAV. The return may be mono or stereo. Separate playback and capture with independent starts cannot establish device latency from these files.",
        "scope":"Generate files only. The command does not play audio, access devices, or change compensation settings."
    })
}

pub(crate) fn run(flags: &[String]) -> Result<Option<Value>> {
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
    let test = prepare_return_test(sample_rate.unwrap_or(48_000), search.unwrap_or(100))?;
    if output == Some("wav") {
        crate::write_binary_stdout(&test.wav)
    } else {
        Ok(Some(
            serde_json::to_value(test.settings).map_err(|error| error.to_string())?,
        ))
    }
}
