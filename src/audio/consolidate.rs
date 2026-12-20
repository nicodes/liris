use std::collections::HashSet;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::timeline::saved_tracks::TrackKind;

use super::{
    AUDIO_MAX_CLIPS, AUDIO_MAX_END, Clip, Document, Format, WAV_IMPORT_MAX_BYTES, WavDepth,
    WavPlacement, Wave, header, validate_id,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConsolidateClips {
    track: String,
    id: String,
    start: u32,
    end: u32,
    #[serde(default)]
    allow_float32_rounding: bool,
}

impl ConsolidateClips {
    pub fn new(
        track: String,
        id: String,
        start: u32,
        end: u32,
        allow_float32_rounding: bool,
    ) -> Self {
        Self {
            track,
            id,
            start,
            end,
            allow_float32_rounding,
        }
    }
}

// Greater discrepancies indicate a source outside the defined opt-in
// tolerance (e.g. unusually large float inputs), even if its WAV is finite.
const MAX_MIXER_INPUT_ERROR: f64 = 0.000_001;

struct Plan {
    anchor: String,
    outside: Vec<Clip>,
    inherit: Vec<(String, String)>,
    placement: WavPlacement,
    report: Value,
}

impl Document {
    /// Checks the requested consolidation without changing the project.
    pub fn preview_consolidate_clips(&self, edit: &ConsolidateClips) -> Result<Value, String> {
        Ok(self.plan_consolidation(edit)?.report)
    }

    fn plan_consolidation(&self, edit: &ConsolidateClips) -> Result<Plan, String> {
        if self.timeline.is_some() {
            return Err(
                "consolidate clips requires an Audio session without a video timeline".into(),
            );
        }
        let frames = edit
            .end
            .checked_sub(edit.start)
            .filter(|frames| *frames > 0 && edit.end <= AUDIO_MAX_END)
            .ok_or("consolidate clips requires an increasing sample range within session limits")?;
        validate_id(&edit.id)?;
        let audio = self.audio.as_ref().ok_or("document has no audio session")?;
        let mut used: HashSet<String> = audio.clips.iter().map(|clip| clip.id.clone()).collect();
        if !used.insert(edit.id.clone()) {
            return Err(format!("duplicate audio clip ID {:?}", edit.id));
        }
        let route = self
            .audio_mix_routes()?
            .into_iter()
            .find(|route| route.id == edit.track)
            .ok_or_else(|| format!("unknown audio track {:?}", edit.track))?;
        if route.locked {
            return Err(format!("audio track {:?} is locked", edit.track));
        }

        let mut selected = Vec::new();
        let mut outside = Vec::new();
        let mut inherit = Vec::new();
        let mut remnants = Vec::new();
        let mut fragment_guard = false;
        for clip in &audio.clips {
            let start = clip.start.max(edit.start);
            let end = clip.end().min(edit.end);
            if start >= end || !route.members.contains(&clip.id.as_str()) {
                outside.push(clip.clone());
                continue;
            }
            clip.require_unlocked()?;
            clip.require_unlinked()?;
            if clip.muted
                || clip.retime_source.is_some()
                || clip.bwf.is_some()
                || clip.external_bounce.is_some()
            {
                return Err(format!(
                    "clip {:?} is muted or carries source metadata that consolidation cannot preserve",
                    clip.id
                ));
            }
            selected.push((clip, start, end));
            fragment_guard |= clip.has_fade_fragments();
            if clip.start < start {
                let left = retain(clip, clip.start, start);
                fragment_guard |= left.has_fade_fragments();
                remnants.push(remnant_report(&left, &clip.id));
                outside.push(left);
            }
            if end < clip.end() {
                let mut right = retain(clip, end, clip.end());
                fragment_guard |= right.has_fade_fragments();
                if clip.start < start {
                    right.id = (1..=AUDIO_MAX_CLIPS + 1)
                        .map(|ordinal| format!("consolidated-tail-{ordinal}"))
                        .find(|id| used.insert(id.clone()))
                        .ok_or("cannot assign an ID to the retained clip tail")?;
                    inherit.push((clip.id.clone(), right.id.clone()));
                }
                remnants.push(remnant_report(&right, &clip.id));
                outside.push(right);
            }
        }
        if outside.len() >= AUDIO_MAX_CLIPS {
            return Err(format!(
                "consolidation exceeds the {AUDIO_MAX_CLIPS} clip limit"
            ));
        }
        let first = selected
            .first()
            .ok_or("the selected range contains no clips on this track")?
            .0;
        let anchor = first.id.clone();
        let channels = first.channels;
        if selected
            .iter()
            .any(|(clip, _, _)| clip.channels != channels)
        {
            return Err(
                "consolidation requires all selected clips to have the same channel count".into(),
            );
        }
        selected.sort_unstable_by_key(|(_, start, _)| *start);
        if selected.windows(2).any(|clips| clips[0].2 > clips[1].1) {
            return Err("overlapping clips on the selected track cannot be consolidated".into());
        }

        if fragment_guard {
            // Changing clip order can change the direct sum of three or more sources.
            let mut active_end = edit.start;
            let mut others: Vec<_> = outside
                .iter()
                .filter(|clip| !clip.muted && clip.start < edit.end && clip.end() > edit.start)
                .collect();
            others.sort_unstable_by_key(|clip| clip.start);
            for clip in others {
                if clip.start.max(edit.start) < active_end {
                    return Err("Cannot verify sample-exact consolidation of retained fades with multiple overlapping clips on other tracks".into());
                }
                active_end = clip.end();
            }
        }
        let source_ids: Vec<_> = selected
            .iter()
            .map(|(clip, _, _)| clip.id.clone())
            .collect();
        let format = Format {
            sample_rate: audio.sample_rate,
            channels,
            frames,
            depth: WavDepth::Float32,
        };
        let bytes = frames as usize * format.stride();
        let mut wav = header(format);
        if wav.len() + bytes > WAV_IMPORT_MAX_BYTES {
            return Err("consolidated WAV exceeds the 16 MiB source limit".into());
        }
        let data_start = wav.len();
        wav.try_reserve_exact(bytes)
            .map_err(|error| format!("cannot allocate consolidated WAV: {error}"))?;
        wav.resize(data_start + bytes, 0);
        let mut peak_mixer_input_error = 0.0_f64;
        let error_limit = if edit.allow_float32_rounding {
            MAX_MIXER_INPUT_ERROR
        } else {
            0.0
        };
        for (clip, start, end) in selected {
            let wave = self
                .audio_assets
                .0
                .get(&clip.asset)
                .ok_or("missing WAV source")?;
            let decode = wave.format.depth.decoder();
            let size = wave.format.depth.sample_bytes();
            let clip_db = clip.effective_gain_db();
            let gain = 10_f64.powf(clip_db / 20.0);
            let pan_db = if channels == 1 { -3.0 } else { 0.0 };
            let source_mix_gain = 10_f64.powf((clip_db + pan_db) / 20.0);
            let target_mix_gain = 10_f64.powf(pan_db / 20.0);
            let offset = clip.offset + start - clip.start;
            let index = data_start + (start - edit.start) as usize * format.stride();
            let destination = wav[index..].chunks_exact_mut(format.stride());
            let source = wave
                .samples(offset, end - start)
                .chunks_exact(wave.format.stride());
            for (n, (out, raw)) in destination.zip(source).enumerate() {
                let envelope = clip.envelope(start + n as u32);
                let gain = gain * envelope;
                for (out, sample) in out.chunks_exact_mut(4).zip(raw.chunks_exact(size)) {
                    let source = decode(sample);
                    let value = (source * gain) as f32;
                    if !value.is_finite() {
                        return Err(
                            "consolidated samples exceed the finite 32-bit float range".into()
                        );
                    }
                    let error = (f64::from(value) * target_mix_gain
                        - source * (source_mix_gain * envelope))
                        .abs();
                    peak_mixer_input_error = peak_mixer_input_error.max(error);
                    if fragment_guard && error > error_limit {
                        if edit.allow_float32_rounding {
                            return Err(format!(
                                "Clip {:?} at sample {} exceeds the retained fade float32 rounding limit of {MAX_MIXER_INPUT_ERROR} full scale",
                                clip.id,
                                start + n as u32
                            ));
                        }
                        return Err(format!(
                            "Cannot preserve exact mixer samples through retained fades: clip {:?} at sample {} requires more precision than the new float32 source. Explicitly allow float32 rounding to review a bounded difference.",
                            clip.id,
                            start + n as u32
                        ));
                    }
                    out.copy_from_slice(&value.to_le_bytes());
                }
            }
        }
        let placement =
            WavPlacement::from_wave(Wave::from_normalized(wav)?, None, &edit.id, edit.start)?;
        let report = json!({
            "id":edit.id, "track":edit.track, "start":edit.start, "end":edit.end,
            "new_frames":frames, "channels":channels, "source_clips":source_ids,
            "retained_clips":remnants,
            "exact_mixer_input_required":fragment_guard && !edit.allow_float32_rounding,
            "allow_float32_rounding":edit.allow_float32_rounding,
            "peak_mixer_input_error_full_scale":peak_mixer_input_error,
            "fragment_rounding_limit_full_scale":MAX_MIXER_INPUT_ERROR
        });
        Ok(Plan {
            anchor,
            outside,
            inherit,
            placement,
            report,
        })
    }

    pub(crate) fn consolidate_clips(&mut self, edit: ConsolidateClips) -> Result<(), String> {
        let Plan {
            anchor,
            outside,
            inherit,
            placement,
            ..
        } = self.plan_consolidation(&edit)?;
        if self.tracks.is_none() {
            self.save_audio_tracks()?;
        }
        self.inherit_saved_track(TrackKind::Audio, &anchor, &edit.id);
        for (prior, next) in inherit {
            self.inherit_saved_track(TrackKind::Audio, &prior, &next);
        }
        self.audio_mut()?.clips = outside;
        self.apply_wav(placement)
    }
}

fn retain(clip: &Clip, start: u32, end: u32) -> Clip {
    let mut retained = clip.clone();
    retained.start = start;
    retained.length = end - start;
    retained.offset += start - clip.start;
    retained.fade_in = clip
        .fade_in
        .and_then(|fade| fade.retain(start - clip.start, retained.length, 0));
    // A fade-out's last sample is distance 1 from the exclusive end.
    retained.fade_out = clip
        .fade_out
        .and_then(|fade| fade.retain(clip.end() - end, retained.length, 1));
    retained
}

fn remnant_report(clip: &Clip, original: &str) -> Value {
    json!({
        "id":clip.id, "original":original, "start":clip.start, "end":clip.end(),
        "source_offset":clip.offset, "fade_in":clip.fade_in, "fade_out":clip.fade_out
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::audio::tests::tone;

    #[test]
    fn mono_consolidation_preserves_clip_gain_and_nonlinear_fade_to_float_precision() {
        let mut doc = Document::new(64, 64).unwrap();
        let source = tone(1, 48_000, 32);
        for (id, start) in [("early", 0), ("late", 50)] {
            doc.apply_wav(WavPlacement::new(&source, id, start).unwrap())
                .unwrap();
        }
        doc.save_audio_tracks().unwrap();
        doc.edit(&[
            json!({"op":"move_to_track","id":"late","track":"audio-1"}),
            json!({"op":"set_clip","id":"early","gain_db":-4.25}),
            json!({"op":"fade_clip","id":"early","side":"in","length":11,"shape":"equal-power"}),
            json!({"op":"fade_clip","id":"late","side":"out","length":9,"shape":"s-curve"}),
            json!({"op":"set_mix_track","track":"audio:audio-1","mix":{"pan":-0.65}}),
        ])
        .unwrap();
        let before = doc
            .bounce_wav_with_depth(Some(0), Some(85), WavDepth::Float32)
            .unwrap();
        doc.edit(&[
            json!({"op":"consolidate_clips","track":"audio-1","id":"joined","start":0,"end":85}),
        ])
        .unwrap();
        let after = doc
            .bounce_wav_with_depth(Some(0), Some(85), WavDepth::Float32)
            .unwrap();
        let decode = WavDepth::Float32.decoder();
        let samples = WavDepth::Float32.header_bytes();
        for (i, (expected, observed)) in before[samples..]
            .chunks_exact(4)
            .zip(after[samples..].chunks_exact(4))
            .enumerate()
        {
            let (expected, observed) = (decode(expected), decode(observed));
            if (32..50).contains(&(i / 2)) || i / 2 >= 82 {
                assert_eq!((expected, observed), (0.0, 0.0), "sample {i}");
            }
            assert!(
                (expected - observed).abs() <= 2e-8,
                "sample {i}: {expected} versus {observed}"
            );
        }
        assert_eq!(doc.inspect()["audio"]["clips"][0]["channels"], 1);
        assert_eq!(doc.inspect()["audio"]["clips"][0]["length"], 85);
    }
    fn phase_fixture(shape: &str, mixer: bool) -> Document {
        let mut doc = Document::new(64, 64).unwrap();
        let mut source = tone(2, 48_000, 32);
        let start = WavDepth::Pcm16.header_bytes();
        // Cross the nonlinear parts over silence; their audible remnants keep
        // exact phase and are independently checked at several bounce origins.
        for frame in [6, 7, 25] {
            source[start + frame * 4..start + (frame + 1) * 4].fill(0);
        }
        doc.apply_wav(WavPlacement::new(&source, "clip", 41).unwrap())
            .unwrap();
        doc.edit(&[
            json!({"op":"fade_clip","id":"clip","side":"in","length":8,"shape":shape}),
            json!({"op":"fade_clip","id":"clip","side":"out","length":8,"shape":shape}),
        ])
        .unwrap();
        if mixer {
            doc.edit(&[json!({"op":"set_mix_track","track":"audio:audio-1","mix":{"pan":-0.29,"gain_db":-2.0}})]).unwrap();
        }
        doc
    }

    #[test]
    fn every_curve_retains_both_phases_and_section_bounces_match() {
        for shape in [
            "linear",
            "equal-power",
            "s-curve",
            "exponential",
            "logarithmic",
        ] {
            for mixer in [false, true] {
                let mut doc = phase_fixture(shape, mixer);
                let options = ConsolidateClips::new("audio-1".into(), "new".into(), 47, 67, false);
                let plan = doc.preview_consolidate_clips(&options).unwrap();
                assert_eq!(
                    plan["retained_clips"][0]["fade_in"],
                    json!({"length":8,"shape":shape,"phase":0})
                );
                assert_eq!(
                    plan["retained_clips"][1]["fade_out"],
                    json!({"length":8,"shape":shape,"phase":0})
                );
                let before = doc.clone();
                doc.consolidate_clips(options).unwrap();
                for depth in [WavDepth::Pcm16, WavDepth::Pcm24, WavDepth::Float32] {
                    for (first, last) in [(0, 80), (45, 49), (64, 69), (46, 47), (72, 73)] {
                        assert_eq!(
                            before
                                .bounce_wav_with_depth(Some(first), Some(last), depth)
                                .unwrap(),
                            doc.bounce_wav_with_depth(Some(first), Some(last), depth)
                                .unwrap(),
                            "{shape}, mixer={mixer}, {first}..{last}"
                        );
                    }
                }
                let remnant = doc
                    .audio
                    .as_ref()
                    .unwrap()
                    .clips
                    .iter()
                    .find(|clip| clip.id == "clip")
                    .unwrap();
                assert_eq!(remnant.asset, before.audio.as_ref().unwrap().clips[0].asset);
                assert!(
                    doc.read_aaf_export(crate::aaf::AafDestination::Audio, false)
                        .unwrap_err()
                        .contains("AAF cannot preserve retained fade phase")
                );
            }
        }
    }

    #[test]
    fn single_frame_and_nonzero_phase_survive_while_legacy_edges_stay_plain() {
        let mut doc = phase_fixture("s-curve", false);
        let before = doc.clone();
        doc.consolidate_clips(ConsolidateClips::new(
            "audio-1".into(),
            "new".into(),
            41,
            42,
            false,
        ))
        .unwrap();
        let clip = &doc.audio.as_ref().unwrap().clips[0];
        assert_eq!(clip.fade_in.unwrap().phase, Some(1));
        assert_eq!(clip.fade_out.unwrap().phase, None);
        assert_eq!(clip.offset, 1);
        let bounce = |d: &Document| {
            d.bounce_wav_with_depth(Some(41), Some(73), WavDepth::Float32)
                .unwrap()
        };
        assert_eq!(bounce(&doc), bounce(&before));
        doc.move_clip("clip", 43).unwrap();
        assert_eq!(
            doc.audio.as_ref().unwrap().clips[0].fade_in.unwrap().phase,
            Some(1)
        );
        for error in [
            doc.trim_clip("clip", 44, 54).unwrap_err(),
            doc.split_clip("clip", "other".into(), 45).unwrap_err(),
        ] {
            assert!(error.contains("retained fade fragment"));
        }
        doc.fade_clip(
            "clip",
            crate::audio::fade::FadeSide::In,
            2,
            crate::audio::fade::FadeShape::Linear,
        )
        .unwrap();
        doc.trim_clip("clip", 44, 54).unwrap();
        assert!(!doc.audio.as_ref().unwrap().clips[0].has_fade_fragments());

        let endpoint = retain(&before.audio.as_ref().unwrap().clips[0], 49, 65);
        assert!(endpoint.fade_in.is_none() && endpoint.fade_out.is_none());
        let last = retain(&before.audio.as_ref().unwrap().clips[0], 72, 73);
        assert_eq!(last.fade_out.unwrap().phase, Some(0));
        assert_eq!(
            last.envelope(72),
            before.audio.as_ref().unwrap().clips[0].envelope(72)
        );
    }

    #[test]
    fn retained_fades_refuse_when_the_new_float_source_cannot_preserve_mixer_input() {
        let mut doc = phase_fixture("equal-power", false);
        let edit = ConsolidateClips::new("audio-1".into(), "new".into(), 43, 54, false);
        let error = doc.preview_consolidate_clips(&edit).unwrap_err();
        assert!(error.contains("more precision"), "{error}");
        let before = doc.inspect();
        assert_eq!(doc.consolidate_clips(edit).unwrap_err(), error);
        assert_eq!(doc.inspect(), before);
    }
    #[test]
    fn audible_nonlinear_cut_rounding_is_opt_in_measured_and_confined_to_new_clip() {
        let mut exact = phase_fixture("equal-power", false);
        let before = exact
            .bounce_wav_with_depth(Some(41), Some(73), WavDepth::Float32)
            .unwrap();
        let edit = ConsolidateClips::new("audio-1".into(), "new".into(), 43, 69, true);
        let report = exact.preview_consolidate_clips(&edit).unwrap();
        let peak = report["peak_mixer_input_error_full_scale"]
            .as_f64()
            .unwrap();
        assert!(peak > 0.0 && peak < 1e-8);
        exact.consolidate_clips(edit).unwrap();
        let after = exact
            .bounce_wav_with_depth(Some(41), Some(73), WavDepth::Float32)
            .unwrap();
        // A direct stereo bounce applies the same float rounding as the new clip.
        assert_eq!(before, after);

        let mut wet = phase_fixture("s-curve", true);
        let bounce = |d: &Document, first, end| {
            d.bounce_wav_with_depth(Some(first), Some(end), WavDepth::Float32)
                .unwrap()
        };
        let old = wet.clone();
        let edit = ConsolidateClips::new("audio-1".into(), "new".into(), 43, 69, true);
        let report = wet.preview_consolidate_clips(&edit).unwrap();
        assert!(
            report["peak_mixer_input_error_full_scale"]
                .as_f64()
                .unwrap()
                > 0.0
        );
        wet.consolidate_clips(edit).unwrap();
        assert_eq!(bounce(&old, 41, 43), bounce(&wet, 41, 43));
        assert_eq!(bounce(&old, 69, 73), bounce(&wet, 69, 73));
        let decode = WavDepth::Float32.decoder();
        let first = WavDepth::Float32.header_bytes();
        let before = bounce(&old, 41, 73);
        let after = bounce(&wet, 41, 73);
        assert!(
            before[first..]
                .chunks_exact(4)
                .zip(after[first..].chunks_exact(4))
                .all(|(a, b)| (decode(a) - decode(b)).abs() < 1e-7)
        );
    }
}
