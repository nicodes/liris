use std::{
    collections::BTreeMap,
    io::{self, IsTerminal, Write},
};

use liris::{MonitorFilterPlan, MonitorOptions, PcmCapture};
use serde_json::{Value, json};

use crate::{Result, option};

pub(crate) const VERB: &str = "monitor-pcm";

pub(crate) fn describe() -> Value {
    json!({
        "verb":VERB,
        "syntax":"liris audio monitor-pcm --sample-rate HZ --channels 1|2 --format s16le|s24le|f32le --gain-db DB [--meter-ms N] [--frames N] [--low-pass-hz HZ]",
        "arguments":[],
        "options":[option("sample-rate","integer-8000-to-96000",true),option("channels","1|2",true),
            option("format","s16le|s24le|f32le",true),option("gain-db","number-minus96-to-0",true),
            option("meter-ms","integer-20-to-1000",false),option("frames","positive-frame-cap",false),
            option("low-pass-hz","integer-500-to-12000",false)],
        "examples":["liris audio monitor-pcm --sample-rate 48000 --channels 2 --format f32le --gain-db -24 < input.pcm > monitor.pcm 2> peaks.ndjson"],
        "streams":"Raw interleaved PCM from standard input to standard output, in the same format. Redirect both. The operation opens no device and has no project or plug-in state. Complete frames already emitted cannot be withdrawn after a later read or input error.",
        "filter":"Optional built-in FIR low-pass, at exactly 44100 or 48000 Hz. Zero initialized with a 16-sample group delay. Affects only monitor output. Full-scale overshoot is clamped before monitor gain. No tail is added.",
        "meter":"Standard error emits one JSON object per peak window with frame count and exclusive end frame. Input and attenuated monitor peaks are linear per channel, measured before output quantization. Default window is 50 ms.",
        "bounds":"Uses small fixed chunks with no whole-take buffering. Stops at end of input or the configured cap of at most 30 seconds."
    })
}

pub(crate) fn run(flags: &[String]) -> Result<Option<Value>> {
    let mut fields = BTreeMap::new();
    let mut pairs = flags.chunks_exact(2);
    for pair in &mut pairs {
        if fields.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("Repeated monitor option {}", pair[0]));
        }
    }
    if !pairs.remainder().is_empty() {
        return Err("Monitor options require values".into());
    }
    let rate = required(&mut fields, "--sample-rate")?
        .parse()
        .map_err(|_| "Invalid sample rate")?;
    let channels = required(&mut fields, "--channels")?
        .parse()
        .map_err(|_| "Invalid channel count")?;
    let format = required(&mut fields, "--format")?;
    let input = PcmCapture::new(rate, channels, format)?;
    let gain_db = crate::finite_number(required(&mut fields, "--gain-db")?, "--gain-db")?;
    let meter_ms = fields
        .remove("--meter-ms")
        .unwrap_or("50")
        .parse()
        .map_err(|_| "Invalid meter interval")?;
    let max_frames = fields
        .remove("--frames")
        .map(str::parse)
        .transpose()
        .map_err(|_| "Invalid frame cap")?
        .unwrap_or(input.max_frames());
    let filter = fields
        .remove("--low-pass-hz")
        .map(|value| {
            let cutoff = value
                .parse()
                .map_err(|_| "Invalid monitor low-pass cutoff")?;
            MonitorFilterPlan::low_pass(rate, cutoff)
        })
        .transpose()?;
    if let Some((name, _)) = fields.first_key_value() {
        return Err(format!("Unexpected monitor option {name}"));
    }
    let stdin = io::stdin();
    let stdout = io::stdout();
    if stdin.is_terminal() || stdout.is_terminal() {
        return Err("Redirect PCM input and output before monitoring".into());
    }
    let mut meter = io::stderr().lock();
    input.monitor_with_filter(
        MonitorOptions {
            gain_db,
            meter_ms,
            max_frames,
        },
        filter,
        stdin.lock(),
        stdout.lock(),
        |window| {
            serde_json::to_writer(&mut meter, &window).map_err(|error| error.to_string())?;
            meter
                .write_all(b"\n")
                .and_then(|()| meter.flush())
                .map_err(|error| error.to_string())
        },
    )?;
    Ok(None)
}

fn required<'a>(fields: &mut BTreeMap<&str, &'a str>, flag: &str) -> Result<&'a str> {
    fields.remove(flag).ok_or_else(|| format!("Specify {flag}"))
}
