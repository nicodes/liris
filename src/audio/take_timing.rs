//! Reviewed placement correction from a separately authored calibration return.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Clip, Document, PCM_CAPTURE_MAX_RATE, PCM_CAPTURE_MIN_RATE, digest,
    roundtrip::{ReturnTestSettings, measure, prepare_return_test},
    valid_digest, validate_id,
};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RecordedTake {
    id: String,
    asset: String,
    input_rate: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    corrected_by: Option<u32>,
}

impl RecordedTake {
    pub(super) fn new(id: &str, asset: &str, input_rate: u32) -> Self {
        Self {
            id: id.into(),
            asset: asset.into(),
            input_rate,
            corrected_by: None,
        }
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        validate_id(&self.id)?;
        if !valid_digest(&self.asset)
            || !(PCM_CAPTURE_MIN_RATE..=PCM_CAPTURE_MAX_RATE).contains(&self.input_rate)
            || self
                .corrected_by
                .is_some_and(|frames| frames == 0 || frames > 24_000)
        {
            return Err("Invalid recorded PCM timing provenance".into());
        }
        Ok(())
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CorrectionOptions {
    pub clip: String,
    pub settings: ReturnTestSettings,
    pub return_channel: u16,
    pub same_origin: bool,
    pub same_path: bool,
}

pub struct PreparedCorrection {
    clip: String,
    asset: String,
    rate: u32,
    frames: u32,
    revision: u64,
    correction: u32,
    token: String,
    before: u32,
    after: u32,
    report: Value,
}

pub struct ApprovedCorrection(PreparedCorrection);

impl PreparedCorrection {
    pub fn report(&self) -> &Value {
        &self.report
    }

    pub fn approve(self, token: &str) -> Result<ApprovedCorrection, String> {
        if self.token != token {
            return Err("Review the unchanged take and calibration return before applying".into());
        }
        Ok(ApprovedCorrection(self))
    }
}

impl ApprovedCorrection {
    pub(crate) fn apply(self, document: &mut Document, revision: u64) -> Result<(), String> {
        let plan = self.0;
        if plan.revision != revision {
            return Err("The project changed after the take timing review".into());
        }
        let take = document.timing_take(&plan.clip, plan.correction)?;
        if take.start != plan.before {
            return Err("The take placement changed after the timing review".into());
        }
        if take.asset != plan.asset
            || take.length != plan.frames
            || document.current_audio_rate() != Some(plan.rate)
        {
            return Err("The recorded audio changed after the timing review".into());
        }
        document.move_clip(&plan.clip, plan.after)?;
        let clip = document.clip_mut(&plan.clip)?;
        clip.recorded_take
            .as_mut()
            .expect("reviewed recorded take")
            .corrected_by = Some(plan.correction);
        Ok(())
    }
}

impl Document {
    fn timing_take(&self, id: &str, correction: u32) -> Result<&Clip, String> {
        if self.timeline.is_some() {
            return Err("Take timing correction requires an Audio project".into());
        }
        let audio = self
            .audio
            .as_ref()
            .ok_or("The project has no recorded takes")?;
        let take = &audio.clips[audio.clip_index(id)?];
        take.require_unlocked()?;
        take.require_unlinked()?;
        let capture = take
            .recorded_take
            .as_ref()
            .ok_or("Choose a take recorded through the PCM capture workflow")?;
        if capture.id != take.id
            || capture.asset != take.asset
            || take.offset != 0
            || take.length != take.source_frames
            || take.external_bounce.is_some()
            || take.retime_source.is_some()
            || take.window_link.is_some()
        {
            return Err("Choose the intact original PCM take before trims, splits, gain rendering or source replacement".into());
        }
        if capture.input_rate != audio.sample_rate {
            return Err("Take timing correction requires a take recorded at the project rate without resampling".into());
        }
        if capture.corrected_by.is_some() {
            return Err("This take already has a timing correction. Undo the correction before applying another".into());
        }
        let moved = take
            .start
            .checked_sub(correction)
            .ok_or("The correction would move the take before sample zero")?;
        let routes = self.audio_mix_routes()?;
        let owner = routes
            .iter()
            .find(|route| route.members.contains(&id))
            .ok_or("The recorded take has no Audio track")?;
        if let Some(other) = audio.clips.iter().find(|other| {
            other.id != id
                && owner.members.contains(&other.id.as_str())
                && other.start < take.end()
                && moved < other.end()
        }) {
            return Err(format!(
                "The correction would cross another clip on the same Audio track ({})",
                other.id
            ));
        }
        Ok(take)
    }

    pub fn prepare_take_correction(
        &self,
        revision: u64,
        options: &CorrectionOptions,
        returned: &[u8],
        cancelled: impl Fn() -> bool,
    ) -> Result<PreparedCorrection, String> {
        if !options.same_origin || !options.same_path {
            return Err("Confirm the calibration files share sample zero and the recorded take used the same signal path".into());
        }
        let take = self.timing_take(&options.clip, 0)?;
        let rate = self
            .audio
            .as_ref()
            .expect("reviewed Audio project")
            .sample_rate;
        if options.settings.sample_rate != rate {
            return Err("The calibration return must use the project's exact sample rate".into());
        }
        let reference = prepare_return_test(rate, options.settings.max_delay_ms)?;
        let analysis =
            options
                .settings
                .measurement_options(&reference.wav, options.return_channel, true)?;
        let measurement = measure(&reference.wav, returned, &analysis, &cancelled)?;
        if measurement.status != "matched"
            || measurement.windows.len() != 3
            || measurement.spread_frames != Some(0)
        {
            return Err(
                "A timing correction needs three unambiguous windows with exactly the same delay"
                    .into(),
            );
        }
        if measurement
            .windows
            .iter()
            .any(|window| window.polarity != measurement.windows[0].polarity)
        {
            return Err(
                "The windows disagree on polarity. Review the calibration signal path".into(),
            );
        }
        let correction = measurement
            .delay_frames
            .filter(|&delay| delay > 0)
            .ok_or("The measured delay is zero. No timing edit is needed")?;
        if correction == measurement.maximum_delay_frames {
            return Err(
                "The match is at the search limit. Prepare a test with a wider delay search".into(),
            );
        }
        self.timing_take(&options.clip, correction)?;
        if cancelled() {
            return Err("Take timing review cancelled".into());
        }
        let after = take.start - correction;
        let return_digest = digest(returned);
        let token = digest(
            &serde_json::to_vec(&(
                "take-timing-v1",
                revision,
                options,
                &return_digest,
                &take.asset,
                take.start,
                take.length,
                correction,
            ))
            .map_err(|error| error.to_string())?,
        );
        let report = json!({
            "revision":revision,"clip":options.clip,"sample_rate":rate,"delay_frames":correction,
            "before":{"start":take.start,"end":take.end()},
            "after":{"start":after,"end":after+take.length},"frames":take.length,"offset":take.offset,
            "calibration_return_sha256":return_digest,"measurement":measurement,"review":token,
            "basis":"Relative signal delay. The operator confirms the calibration shares sample-zero timing and the take used the same signal path.",
        });
        Ok(PreparedCorrection {
            clip: options.clip.clone(),
            asset: take.asset.clone(),
            rate,
            frames: take.length,
            revision,
            correction,
            token,
            before: take.start,
            after,
            report,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{
        PcmCapture, WavPlacement,
        wav::{Format, WavDepth, header},
    };

    fn calibration(rate: u32, delays: [u32; 3]) -> (CorrectionOptions, Vec<u8>) {
        let test = prepare_return_test(rate, 12).unwrap();
        let reference = &test.wav[44..];
        let frames = test.settings.reference_frames;
        let cuts = [0, rate / 2, rate * 5 / 4, frames];
        let mut returned = vec![0; (frames as usize + 600) * 2];
        for (region, delay) in delays.into_iter().enumerate() {
            let from = cuts[region] as usize * 2;
            let to = cuts[region + 1] as usize * 2;
            let delay = delay as usize * 2;
            returned[from + delay..to + delay].copy_from_slice(&reference[from..to]);
        }
        let mut wav = header(Format {
            sample_rate: rate,
            channels: 1,
            frames: (returned.len() / 2) as u32,
            depth: WavDepth::Pcm16,
        });
        wav.extend(returned);
        let options = CorrectionOptions {
            clip: "take".into(),
            settings: test.settings,
            return_channel: 0,
            same_origin: true,
            same_path: true,
        };
        (options, wav)
    }

    fn recorded(rate: u32, start: u32) -> Document {
        let mut doc = Document::new(8, 8).unwrap();
        doc.apply_wav(
            PcmCapture::new(rate, 2, "s16le")
                .unwrap()
                .placement(&doc, &[0, 16, 0, 240].repeat(80), "take", start)
                .unwrap(),
        )
        .unwrap();
        doc
    }

    #[test]
    fn correction_moves_exact_pcm_and_survives_normal_track_history() {
        for rate in [44_100, 48_000] {
            let (options, wav) = calibration(rate, [73; 3]);
            let mut doc = recorded(rate, 250);
            let before = doc
                .bounce_wav_with_depth(Some(250), Some(330), WavDepth::Float32)
                .unwrap();
            let plan = doc
                .prepare_take_correction(1, &options, &wav, || false)
                .unwrap();
            assert_eq!(plan.report()["delay_frames"], 73);
            assert_eq!(plan.report()["after"], json!({"start":177,"end":257}));
            let review = plan.report()["review"].as_str().unwrap().to_owned();
            let edit = plan.approve(&review).unwrap();
            edit.apply(&mut doc, 1).unwrap();
            assert_eq!(
                doc.bounce_wav_with_depth(Some(177), Some(257), WavDepth::Float32)
                    .unwrap(),
                before
            );
            let clip = &doc.audio.as_ref().unwrap().clips[0];
            assert_eq!(clip.recorded_take.as_ref().unwrap().corrected_by, Some(73));
            assert_eq!(
                doc.prepare_take_correction(2, &options, &wav, || false)
                    .err()
                    .unwrap(),
                "This take already has a timing correction. Undo the correction before applying another"
            );
        }
    }

    #[test]
    fn timing_review_does_not_authorize_a_different_take_at_the_same_revision() {
        let (options, wav) = calibration(48_000, [73; 3]);
        let source = recorded(48_000, 250);
        let plan = source
            .prepare_take_correction(1, &options, &wav, || false)
            .unwrap();
        let token = plan.report()["review"].as_str().unwrap().to_owned();
        let mut other = Document::new(8, 8).unwrap();
        other
            .apply_wav(
                PcmCapture::new(48_000, 2, "s16le")
                    .unwrap()
                    .placement(&other, &[13, 6, 0, 10].repeat(80), "take", 250)
                    .unwrap(),
            )
            .unwrap();
        let before = other.inspect();
        let approved = plan.approve(&token).unwrap();
        assert!(
            approved
                .apply(&mut other, 1)
                .unwrap_err()
                .contains("recorded audio changed")
        );
        assert_eq!(other.inspect(), before);
    }

    #[test]
    fn correction_refuses_unknown_clock_and_crossing_boundaries() {
        let (options, wav) = calibration(48_000, [73; 3]);
        let early = recorded(48_000, 70);
        assert!(
            early
                .prepare_take_correction(0, &options, &wav, || false)
                .err()
                .unwrap()
                .contains("sample zero")
        );
        let (drifting, different) = calibration(48_000, [71, 73, 76]);
        let mut doc = recorded(48_000, 250);
        assert!(
            doc.prepare_take_correction(0, &drifting, &different, || false)
                .err()
                .unwrap()
                .contains("same delay")
        );
        let (wrong, wave) = calibration(44_100, [73; 3]);
        assert!(
            doc.prepare_take_correction(0, &wrong, &wave, || false)
                .err()
                .unwrap()
                .contains("project's exact sample rate")
        );
        let snapshot = doc.inspect();
        assert!(
            doc.prepare_take_correction(0, &options, &wav, || true)
                .is_err()
        );
        assert_eq!(snapshot, doc.inspect());
        let mut sibling = header(Format {
            sample_rate: 48_000,
            channels: 2,
            frames: 25,
            depth: WavDepth::Pcm16,
        });
        sibling.extend([0; 100]);
        doc.apply_wav(WavPlacement::new(&sibling, "neighbor", 190).unwrap())
            .unwrap();
        doc.edit(&[
            json!({"op":"save_audio_tracks"}),
            json!({"op":"move_to_track","id":"neighbor","track":"audio-1"}),
        ])
        .unwrap();
        assert!(
            doc.prepare_take_correction(0, &options, &wav, || false)
                .err()
                .unwrap()
                .contains("cross another clip")
        );
    }
}
