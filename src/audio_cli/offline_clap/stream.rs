use std::{
    collections::BTreeMap,
    io::{self, IsTerminal},
};

use liris::plugin_bounce::PluginAutomation;
use serde_json::{Value, json};

use super::{Job, process, selection};
use crate::{Result, option};

pub(crate) const VERB: &str = "stream-approved-effect";

#[derive(Clone, Copy)]
pub(super) struct Monitor {
    pub(super) wet: f64,
    pub(super) gain_db: f64,
}

fn monitor_flags(flags: &mut BTreeMap<&str, &str>) -> Result<Option<Monitor>> {
    match (
        flags.remove("--monitor-wet"),
        flags.remove("--monitor-gain-db"),
    ) {
        (None, None) => Ok(None),
        (Some(wet), Some(gain_db)) => {
            let wet = crate::finite_number(wet, "--monitor-wet")?;
            let gain_db = crate::finite_number(gain_db, "--monitor-gain-db")?;
            if !(0.0..=1.0).contains(&wet) || !(-96.0..=0.0).contains(&gain_db) {
                return Err(
                    "Monitor wet fraction must be from 0 through 1 and gain from -96 through 0 dB"
                        .into(),
                );
            }
            Ok(Some(Monitor { wet, gain_db }))
        }
        _ => Err("Specify both --monitor-wet and --monitor-gain-db to monitor".into()),
    }
}

pub(crate) fn describe() -> Value {
    json!({
        "verb":VERB,
        "syntax":"liris audio stream-approved-effect (--clap FILE --effect ID | --vst3 BUNDLE --class-id CID) --sha256 HEX --execute true --sample-rate 44100|48000 --frames N [--automation FILE] [--monitor-wet FRACTION --monitor-gain-db DB]",
        "arguments":[],
        "examples":["liris audio stream-approved-effect --vst3 ./Gain.vst3 --class-id 00000000000000000000000000000001 --sha256 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef --execute true --sample-rate 48000 --frames 1024 < authored.pcm > wet.pcm 2> status.ndjson",
            "liris audio stream-approved-effect --clap ./Gain.clap --effect org.example.gain --sha256 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef --execute true --sample-rate 44100 --frames 1024 --monitor-wet 0.5 --monitor-gain-db -18 < authored.pcm > monitor.pcm 2> status.ndjson"],
        "options":[option("vst3","local-vst3-bundle",false),option("class-id","vst3-class-id",false),
            option("clap","local-regular-clap-file",false),option("effect","clap-effect-id",false),
            option("sha256","sha256-hex",true),option("execute","true",true),option("sample-rate","44100|48000",true),
            option("frames","1-to-ten-seconds-at-sample-rate",true),
            option("automation","version-1-plugin-automation-json",false),
            option("monitor-wet","number-0-through-1",false),option("monitor-gain-db","number-minus96-through-0",false)],
        "required_option_groups":[["--vst3","--class-id"],["--clap","--effect"]],
        "mutually_exclusive":["--vst3","--clap"],
        "paired_options":[["--monitor-wet","--monitor-gain-db"]],
        "platform":"x86-64 GNU/Linux with the supported Bubblewrap and glibc runtime paths",
        "protocol":{"version":1,"input":"Raw interleaved stereo f32le, exactly the declared frames, then close stdin.",
            "output":"Raw stereo f32le in the original order. For interactive clients, send one 1024-frame block (or the final short block) and read its exact byte count before sending another. Output is provisional until the process exits successfully and stderr emits complete.",
            "status":"Without monitoring, standard error emits ready and complete. With monitoring it also emits a parent-authored meter line after each PCM block. Read the corresponding meter after its PCM before sending more. A failed session exits nonzero and has no complete acknowledgment."},
        "monitor":{
            "scope":"Explicitly opt in with both monitor options. Only the parent blends and meters. Worker input, effect state, automation and approval are identical, including with wet fraction 0. No audio device is opened.",
            "mix":"Linear dry and wet blend with dry weight 1 minus wet. Apply attenuation first and clamp the output to [-1,1]. Gain 0 dB can still clamp.",
            "meter":"Each meter reports the block start frame and frame count. Input, processed and monitor peaks are linear left/right PCM magnitudes. Per-channel counts distinguish input, processed and pre-attenuation mix overages from actual output clamping."
        },
        "limits":{"block_frames":1024,"input_seconds":10,"startup_or_idle_ms":2000,"worker_reply_ms":250,"session_seconds":30},
        "scope":"One explicitly selected immutable CLAP or VST3 effect with one stereo input/output and zero reported latency and tail. CLAP streaming requires explicit clap.latency and clap.tail reports and refuses host restart or callback requests. No device, project, live rack, compensation, post-roll or output file publication."
    })
}

pub(super) fn validate_timing(rate: u32, frames: u32) -> Result<()> {
    if !matches!(rate, 44_100 | 48_000) || !(1..=10 * rate).contains(&frames) {
        return Err(
            "Approved effect streaming requires 44100 or 48000 Hz and between one frame and ten seconds"
                .into(),
        );
    }
    Ok(())
}

pub(crate) fn run(args: &[String]) -> Result<Option<Value>> {
    let mut flags = crate::audio::plugin_bounce::flags(args)?;
    let mut number = |name| {
        flags
            .remove(name)
            .and_then(|value| value.parse::<u32>().ok())
            .ok_or_else(|| format!("Specify an integer {name}"))
    };
    let rate = number("--sample-rate")?;
    let frames = number("--frames")?;
    validate_timing(rate, frames)?;
    let automation = flags.remove("--automation");
    let monitor = monitor_flags(&mut flags)?;
    let (format, path, effect, digest) = selection(flags)?;
    if io::stdin().is_terminal() || io::stdout().is_terminal() {
        return Err("Redirect both PCM input and output before streaming an effect".into());
    }
    let automation = automation
        .map(|path| -> Result<PluginAutomation> {
            let bytes = read_automation(path)?;
            let automation = PluginAutomation::parse(&bytes)?;
            automation.validate(frames)?;
            if automation.format != format
                || automation.effect != effect
                || automation.plugin_sha256 != digest
            {
                return Err(
                    "Stream automation does not match the selected plug-in format, ID and SHA-256"
                        .into(),
                );
            }
            Ok(automation)
        })
        .transpose()?;
    process(
        format,
        path,
        digest,
        &effect,
        Job::Stream {
            rate,
            frames,
            automation: automation.as_ref(),
            monitor,
        },
    )?;
    Ok(None)
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
fn read_automation(path: &str) -> Result<Vec<u8>> {
    super::linux::read_stream_automation(std::path::Path::new(path))
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu")))]
fn read_automation(_: &str) -> Result<Vec<u8>> {
    Err("Approved plug-in streaming is available only on supported x86-64 GNU/Linux hosts".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_is_opt_in_and_bounds_both_controls_before_opening_the_worker() {
        assert!(monitor_flags(&mut BTreeMap::new()).unwrap().is_none());
        let mut values = BTreeMap::from([
            ("--monitor-wet", "0.25"),
            ("--monitor-gain-db", "-18"),
            ("--execute", "true"),
        ]);
        let monitor = monitor_flags(&mut values).unwrap().unwrap();
        assert_eq!((monitor.wet, monitor.gain_db), (0.25, -18.0));
        assert_eq!(values, BTreeMap::from([("--execute", "true")]));
        for (wet, gain) in [
            ("NaN", "-18"),
            ("0.5", "inf"),
            ("1.001", "0"),
            ("-0.1", "-96"),
            ("0.5", "1"),
            ("1", "-96.1"),
        ] {
            assert!(
                monitor_flags(&mut BTreeMap::from([
                    ("--monitor-wet", wet),
                    ("--monitor-gain-db", gain),
                ]))
                .is_err()
            );
        }
        assert!(monitor_flags(&mut BTreeMap::from([("--monitor-wet", "0")])).is_err());
        assert!(monitor_flags(&mut BTreeMap::from([("--monitor-gain-db", "0")])).is_err());
    }
}
