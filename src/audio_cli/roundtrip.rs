use liris::roundtrip::{MAX_WAV_BYTES, Options, ReturnTestSettings, SETTINGS_MAX_BYTES, measure};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERB: &str = "measure-roundtrip";

pub(crate) fn describe() -> Value {
    json!({
        "verb":VERB,
        "syntax":"liris audio measure-roundtrip REFERENCE.wav RETURN.wav --same-origin true [--reference-channel N] [--return-channel N] [--max-delay-ms N] [--window-ms N] [--starts JSON] [--test-settings FILE]",
        "arguments":[argument("reference","local-wav-file",true),argument("return","local-wav-file",true)],
        "options":[option("same-origin","true",true),option("reference-channel","zero-based-channel",false),
            option("return-channel","zero-based-channel",false),option("max-delay-ms","integer-4-to-500",false),
            option("window-ms","integer-64-to-250",false),option("starts","array-of-1-to-8-window-start-sample-frames",false),option("test-settings","prepared-return-test-json-file",false)],
        "examples":["liris audio measure-roundtrip send.wav captured.wav --same-origin true --max-delay-ms 80",
            "liris audio measure-roundtrip send.wav captured.wav --same-origin true --return-channel 1 --starts '[0,6000]' --window-ms 64"],
        "prepared_test":"Save the reference and matching settings with audio prepare-return-test reference.wav > settings.json. Use both exact files with --test-settings settings.json. The preset supplies the reference channel, windows, and search limit; set --return-channel separately when needed.",
        "basis":"Use two WAVs recorded on the same clock with sample frame zero representing the same instant. This measures their relative signal delay, without device playback, capture or calibration. File timestamps and BWF time references do not establish alignment.",
        "limits":"Ordinary mono or stereo PCM 16-bit, 24-bit or float32 WAVs at the same 44100 or 48000 Hz, at most 4 MiB each. Defaults to first channel in both WAVs, 100 ms nonnegative search and three separated 125 ms comparison windows. Explicit starts are zero-based reference sample-frame positions, sorted and nonoverlapping. Windows must have room in the return file for the entire search. Millisecond bounds quantize down to integer frames.",
        "report":"Each reliable window reports best and distinct second peaks, polarity and amplitude gain. Weak, silent, ambiguous or inconsistent material does not produce an overall delay. Multiple reliable windows report spread and change from first to last; one window cannot check for drift. An inconsistent delay can reflect differing clocks or changing signal paths.",
        "read_only":true,
    })
}

pub(crate) fn run(args: &[String]) -> Result<Option<Value>> {
    let [reference, returned, flags @ ..] = args else {
        return Err("Specify reference and return WAV paths".into());
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Provide a value for each round-trip option".into());
    }
    let mut options = Options::default();
    let mut seen = std::collections::BTreeSet::new();
    let mut test_settings = None;
    for pair in flags.chunks_exact(2) {
        let key = pair[0].as_str();
        let value = &pair[1];
        if !seen.insert(key) {
            return Err(format!("Repeated round-trip option {key}"));
        }
        let integer = || {
            value
                .parse::<u32>()
                .map_err(|_| format!("Expected an integer for {key}"))
        };
        let channel = || {
            value
                .parse::<u16>()
                .map_err(|_| format!("Expected a zero-based channel for {key}"))
        };
        match key {
            "--same-origin" if value == "true" => options.same_origin = true,
            "--same-origin" => {
                return Err("Confirm a common sample-zero origin with --same-origin true".into());
            }
            "--test-settings" => test_settings = Some(value),
            "--reference-channel" => options.reference_channel = channel()?,
            "--return-channel" => options.return_channel = channel()?,
            "--max-delay-ms" => options.max_delay_ms = integer()?,
            "--window-ms" => options.window_ms = integer()?,
            "--starts" if value.len() <= 128 => {
                options.starts = Some(
                    serde_json::from_str(value)
                        .map_err(|_| "Expected a JSON array of sample-frame starts")?,
                );
            }
            _ => {
                return Err(format!(
                    "Unexpected or out-of-range round-trip option {key}"
                ));
            }
        }
    }
    if !options.same_origin {
        return Err("Confirm a common sample-zero origin with --same-origin true".into());
    }
    if test_settings.is_some()
        && [
            "--reference-channel",
            "--max-delay-ms",
            "--window-ms",
            "--starts",
        ]
        .into_iter()
        .any(|key| seen.contains(key))
    {
        return Err(
            "--test-settings supplies the measurement windows, reference channel and search limit"
                .into(),
        );
    }
    let reference = read_local(reference, MAX_WAV_BYTES, "Each WAV must be at most 4 MiB")?;
    if let Some(settings) = test_settings {
        let bytes = read_local(
            settings,
            SETTINGS_MAX_BYTES,
            "Return test settings exceed 4 KiB",
        )?;
        let settings = ReturnTestSettings::read(&bytes)?;
        options = settings.measurement_options(
            &reference,
            options.return_channel,
            options.same_origin,
        )?;
    }
    let returned = read_local(returned, MAX_WAV_BYTES, "Each WAV must be at most 4 MiB")?;
    let report = measure(&reference, &returned, &options, || false)?;
    Ok(Some(
        serde_json::to_value(report).map_err(|error| error.to_string())?,
    ))
}

pub(super) fn read_local(path: &str, limit: usize, too_large: &str) -> Result<Vec<u8>> {
    let metadata =
        std::fs::symlink_metadata(path).map_err(|error| format!("Cannot read {path}: {error}"))?;
    if !metadata.is_file() {
        return Err("Choose local regular WAV or settings files".into());
    }
    if metadata.len() > limit as u64 {
        return Err(too_large.into());
    }
    super::read_input(path, limit, false)
}
