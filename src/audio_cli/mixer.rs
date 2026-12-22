use liris::{
    AUDIO_MAX_END, MIXER_MAX_ECHO_MS, MIXER_MAX_KEYS, MIXER_MAX_LOW_PASS_HZ, MIXER_MAX_RENDER_WORK,
    MIXER_MIN_LOW_PASS_HZ,
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) fn describe(verb: &str) -> (Vec<Value>, Vec<Value>, &'static str, String) {
    let id = || argument("id", "bus-id", true);
    if verb == "add-mix-bus" {
        return (
            vec![id()],
            vec![option("name", "bus-name", true)],
            "ID --name NAME",
            "song.json room --name 'Room return'".into(),
        );
    }
    if verb == "remove-mix-bus" {
        return (vec![id()], vec![], "ID", "song.json room".into());
    }
    if verb == "read-mixer" {
        (vec![], vec![], "", "song.json".into())
    } else {
        (
            vec![argument("track", "audio:ID|beats:1-through-16|bus:ID|master", true)],
            vec![
                option("gain-db", "number-minus-144-through-36", false),
                option("pan", "number-minus-1-through-1", false),
                option("mute", "true|false", false),
                option("solo", "true|false", false),
                option("solo-safe", "true|false", false),
                option("gain-keys", "automation-key-array", false),
                option("pan-keys", "automation-key-array", false),
                option("low-pass-hz", "number-500-through-12000-or-0-to-bypass", false),
                option("echo", "echo-object-or-off", false),
                option("output", "master|none|bus:ID", false),
                option("sends", "send-array", false),
                option("inserts", "ordered-insert-array", false),
                option("sidechain", "sidechain-object-or-off", false),
            ],
            "TRACK [--gain-db DB] [--pan N] [--mute BOOL] [--solo BOOL] [--solo-safe BOOL] [--gain-keys JSON] [--pan-keys JSON] [--low-pass-hz HZ] [--echo JSON|off] [--output master|none|bus:ID] [--sends JSON] [--inserts JSON] [--sidechain JSON|off]",
            "song.json audio:audio-1 --gain-db -6 --pan -0.35 --echo '{\"delay_ms\":180,\"mix\":0.24}'".into(),
        )
    }
}

pub(crate) fn edit(args: &[String]) -> Result<Value> {
    let [track, flags @ ..] = args else {
        return Err("Provide a mixer track and one or more channel options".into());
    };
    if flags.is_empty() || !flags.len().is_multiple_of(2) {
        return Err("Provide a value for each mixer option".into());
    }
    let mut mix = serde_json::Map::new();
    for pair in flags.chunks_exact(2) {
        let flag = &pair[0];
        let raw = pair[1].as_str();
        let value = match flag.as_str() {
            "--gain-db" | "--pan" => json!(
                raw.parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .ok_or_else(|| format!("{flag} requires a finite number"))?
            ),
            "--mute" | "--solo" | "--solo-safe" => json!(
                raw.parse::<bool>()
                    .map_err(|_| format!("{flag} requires true or false"))?
            ),
            "--low-pass-hz" => json!(
                raw.parse::<u32>()
                    .map_err(|_| format!("{flag} requires an integer cutoff or 0 to bypass"))?
            ),
            "--echo" if raw == "off" => json!({"delay_ms":1,"mix":0}),
            "--sidechain" if raw == "off" => Value::Null,
            "--output" => json!(raw),
            "--gain-keys" | "--pan-keys" | "--echo" | "--sends" | "--inserts" | "--sidechain" => {
                serde_json::from_str(raw)
                    .map_err(|error| format!("Invalid {flag} JSON: {error}"))?
            }
            _ => return Err(format!("Unknown mixer option {flag}")),
        };
        if mix.insert(flag[2..].replace('-', "_"), value).is_some() {
            return Err(format!("Repeated mixer option {flag}"));
        }
    }
    Ok(json!({"track":track,"mix":mix}))
}

pub(crate) fn help() -> Value {
    json!({
        "read":"read-mixer PROJECT [--if-revision N] returns one revision, the sample rate, and channel routing and settings.",
        "tracks":"Audio uses stable saved track IDs (audio:ID). Each track routes its assigned clips. Editing an automatic audio track saves its current layout. Beats mixer IDs run from beats:1 through beats:16. Each lists its placement IDs and zero-based placement_track, so --track 2 routes to beats:3. Master processes the complete stereo sum.",
        "controls":"Gain is in dB. Mono clips pan with a quarter-wave taper, at -3 dB per side at center and full level on the retained side at hard pan. Stereo clips, Beats and master use balance, attenuating the opposite side and preserving both channels at center. Tracks with mixed mono and stereo clips apply each source law before summing into track effects. All Audio bounces are stereo. Manual mute always takes precedence. When a source is soloed, only soloed and Solo Safe sources remain audible. Solo Safe alone does not start solo filtering. Set --solo-safe on an Audio or Beats source track with --if-revision. Master accepts gain, balance, automation and effects.",
        "automation":"Use absolute zero-based project sample frames. Interpolate linearly in dB or balance from the manual value at sample 0, then hold after the final key. Keys must be in strictly increasing order. An empty list clears a lane.",
        "automation_keys": [{"frame":0,"value":-12},{"frame":48000,"value":0}],
        "low_pass":"A finite causal low-pass filter, expressed in Hz. 0 bypasses it.",
        "routing":"Add stereo aux returns with add-mix-bus. Set a track or bus output to master, bus:ID or none. Optional sends mix into additional buses. Pre-fader sends tap the ordered inserts before channel gain, balance and the legacy filter and echo. Mute silences a channel and its sends. Solo source channels to hear their returns. Routing cycles and removal of a bus with incoming routes are refused.",
        "sends":[{"bus":"room","gain_db":-6,"pre_fader":true,"mute":false}],
        "inserts":{"catalog":"liris audio read-mix-effects","example":[{"effect":{"kind":"gain","db":-6}},{"effect":{"kind":"invert"},"bypass":true}],"behavior":"Sends and inserts replace the whole array. Use an empty array to clear. Built-in inserts are ordered and bypassable. Additive stems require linear processors."},
        "sidechain":{"example":{"key":"audio:voice","threshold_db":-18,"ratio":4,"attack_ms":10,"release_ms":150},"behavior":"An Audio, Beats or bus key controls the target gain without being copied into its audio. The detector taps the key after fader and effects, before output and sends. A disconnected key can still duck the target. Ducking attenuates the target’s outputs and sends, including pre-fader sends. A muted key or a key excluded by solo filtering contributes silence. Use --sidechain off to clear. Threshold is -72 to 0 dB; ratio 1 to 20; attack 0.1 to 200 ms; release 5 to 2000 ms. A range bounce includes detector history. Active sidechain settings are incompatible with additive stems."},
        "echo":"A finite single repeat with integer delay_ms and wet mix from 0 to 1. Mix affects both the dry and the delayed signal. Use off or mix 0 to bypass.",
        "tails":"Default bounces and playback end at the arrangement endpoint, including muted material. Request a later explicit end to include effect tails. A range bounce warms up the effects from preceding samples.",
        "stems":"Post-mix stems include the same master gain, balance and linear effects as the whole mix. With an active mixer and saved audio tracks, track grouping exports each PCM track and each Beats track. Voice grouping keeps PCM clips separate.",
        "limits":{
            "gain_db":[liris::AUDIO_MIN_GAIN_DB,liris::AUDIO_MAX_GAIN_DB],
            "maximum_keys_per_lane":MIXER_MAX_KEYS,"maximum_frame_exclusive":AUDIO_MAX_END,
            "low_pass_hz":[MIXER_MIN_LOW_PASS_HZ,MIXER_MAX_LOW_PASS_HZ],
            "maximum_echo_ms":MIXER_MAX_ECHO_MS,"maximum_render_work":MIXER_MAX_RENDER_WORK
            ,"maximum_buses":liris::MAX_MIX_BUSES,"maximum_sends_per_channel":liris::MAX_MIX_SENDS
        },
        "batch_example":[{"op":"set_mix_track","track":"audio:audio-1","mix":{"gain_db":-6,"pan":-0.35,"echo":{"delay_ms":180,"mix":0.24}}}]
    })
}
