use liris::{
    ProjectEdit, ProjectError, ProjectFile,
    roundtrip::{MAX_WAV_BYTES, ReturnTestSettings, SETTINGS_MAX_BYTES},
    take_timing::CorrectionOptions,
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-take-timing", "correct-take-timing"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    VERBS.contains(&verb).then(|| {
        let apply = verb == "correct-take-timing";
        let guard = if apply { " --review DIGEST" } else { "" };
        let mut options = vec![
            option("if-revision","nonnegative-integer",true),option("same-origin","true",true),
            option("same-path","true",true),option("return-channel","zero-based-channel",false),
        ];
        if apply {
            options.push(option("review","preview-review-digest",true));
        }
        json!({
            "verb":verb,
            "syntax":format!("liris audio {verb} PROJECT TAKE SETTINGS.json RETURN.wav --if-revision N --same-origin true --same-path true [--return-channel N]{guard}"),
            "arguments":[argument("project","project-file",true),argument("take","recorded-pcm-clip-id",true),
                argument("settings","prepared-return-test-json-file",true),argument("return","local-wav-file",true)],
            "options":options,
            "examples":[format!("liris audio {verb} session.json voice settings.json returned.wav --if-revision 4 --same-origin true --same-path true{}",
                if apply {" --review \"$review\""} else {""})],
            "behavior":"Recreates the exact prepared test reference, measures three separated windows and previews shifting one intact recorded Audio take earlier by their common positive delay in project samples. Apply uses the review digest and expected revision. One Undo restores placement and correction eligibility.",
            "limits":"The operator confirms the calibration return and reference share sample zero, and the take used the same signal path. This is relative file delay. Only marked, same-rate 44.1 or 48 kHz PCM takes are eligible. Locked, linked, resampled, altered and already corrected takes are refused, as are overlaps on the take's track and moves before sample zero."
        })
    })
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, clip, settings, returned, flags @ ..] = args else {
        return Err(
            "Provide a project, recorded take ID, return test settings and calibration return WAV"
                .into(),
        );
    };
    let mut flags = super::plugin_bounce::flags(flags)?;
    let revision = super::plugin_bounce::required(&mut flags, "--if-revision")?
        .parse::<u64>()
        .map_err(|_| "Invalid project revision")?;
    let review = (verb == "correct-take-timing")
        .then(|| super::plugin_bounce::required(&mut flags, "--review"))
        .transpose()?;
    let same_origin = flags.remove("--same-origin") == Some("true");
    let same_path = flags.remove("--same-path") == Some("true");
    let return_channel = flags
        .remove("--return-channel")
        .unwrap_or("0")
        .parse::<u16>()
        .map_err(|_| "Use a zero-based return channel number")?;
    super::plugin_bounce::no_leftover(flags)?;
    if !same_origin || !same_path {
        return Err("Confirm --same-origin true and --same-path true".into());
    }
    let project = ProjectFile::new(file);
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let settings = ReturnTestSettings::read(&super::roundtrip::read_local(
        settings,
        SETTINGS_MAX_BYTES,
        "Return test settings exceed 4 KiB",
    )?)?;
    let returned =
        super::roundtrip::read_local(returned, MAX_WAV_BYTES, "Calibration WAV exceeds 4 MiB")?;
    let options = CorrectionOptions {
        clip: clip.to_owned(),
        settings,
        return_channel,
        same_origin,
        same_path,
    };
    let prepared =
        snapshot
            .document
            .prepare_take_correction(revision, &options, &returned, || false)?;
    let mut report = prepared.report().clone();
    if let Some(review) = review {
        let edit = ProjectEdit::CorrectTakeTiming(Box::new(prepared.approve(review)?));
        let saved = project
            .update(Some(revision), edit)
            .map_err(|error| error.to_string())?;
        report["saved_revision"] = json!(saved.revision);
    }
    Ok(Some(report))
}
