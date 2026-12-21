use liris::{ProjectError, ProjectFile, stereo_review};
use serde_json::{Value, json};

use crate::{Result, argument, option, write_binary_stdout};

pub(crate) const VERB: &str = "review-stereo-mix";

pub(crate) fn describe() -> Value {
    json!({
        "verb":VERB,
        "syntax":"liris audio review-stereo-mix PROJECT --from SAMPLE --to SAMPLE --if-revision N [--window-ms 50..1000] [--output json|mono]",
        "arguments":[argument("project","project-file",true)],
        "options":[option("from","inclusive-absolute-sample",true),option("to","exclusive-absolute-sample",true),
            option("if-revision","nonnegative-integer",true),option("window-ms","integer-50-to-1000-default-100",false),
            option("output","json|mono",false)],
        "examples":["liris audio review-stereo-mix session.json --from 2400 --to 12000 --if-revision 5",
            "liris audio review-stereo-mix session.json --from 2400 --to 12000 --if-revision 5 --output mono > folded.wav"],
        "method":"Analyze the rendered stereo Float32 master range with effect pre-roll. Fold samples with (L+R)/2. Report sample peaks and RMS in full-scale units, stereo RMS as the square root of mean channel power, mono RMS relative dB, and zero-lag normalized L/R dot product without DC removal.",
        "limits":"Up to 8 seconds and 160 windows. A final short window is included. Correlation is null if either side is digitally silent. Fold loss in dB is null if the stereo or mono RMS is zero. Anti-phase cancellation warns for correlation ≤ −0.5 and mono mean power ≤ one quarter of stereo reference power. Mono output is canonical single-channel Float32 WAV at the original rate."
    })
}

pub(crate) fn run(args: &[String]) -> Result<Option<Value>> {
    let [path, args @ ..] = args else {
        return Err("Provide the saved project and stereo review range".into());
    };
    let mut flags = super::plugin_bounce::flags(args)?;
    let mut number = |key| {
        flags
            .remove(key)
            .ok_or_else(|| format!("Specify {key}"))?
            .parse::<u32>()
            .map_err(|_| format!("Invalid integer for {key}"))
    };
    let start = number("--from")?;
    let end = number("--to")?;
    let window = flags
        .remove("--window-ms")
        .map(str::parse::<u32>)
        .transpose()
        .map_err(|_| "Invalid window length")?
        .unwrap_or(stereo_review::DEFAULT_WINDOW_MS);
    stereo_review::check_window_ms(window)?;
    let revision = flags
        .remove("--if-revision")
        .ok_or("Specify --if-revision")?
        .parse::<u64>()
        .map_err(|_| "Invalid project revision")?;
    let output = flags.remove("--output").unwrap_or("json");
    super::plugin_bounce::no_leftover(flags)?;
    let project = ProjectFile::new(path);
    let pinned = || {
        let snapshot = project.read().map_err(|error| error.to_string())?;
        if snapshot.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        Ok(snapshot)
    };
    let snapshot = pinned()?;
    match output {
        "json" => {
            let report = snapshot
                .document
                .review_stereo_mix(start, end, window, || false)?;
            pinned()?;
            Ok(Some(json!({"revision":revision,"review":report})))
        }
        "mono" => {
            let wav = snapshot.document.render_mono_review(start, end, || false)?;
            pinned()?;
            write_binary_stdout(&wav)
        }
        _ => Err("Choose --output json or mono".into()),
    }
}
