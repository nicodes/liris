use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    AUDIO_MAX_GAIN_DB, AUDIO_MIN_GAIN_DB, Clip, Document, WAV_IMPORT_MAX_BYTES, WavDepth, Wave,
    digest, header,
};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ClipGainEdit {
    Set { id: String, db: f64 },
    Adjust { id: String, delta_db: f64 },
    Bypass { id: String, bypassed: bool },
}

impl Clip {
    pub(super) fn effective_gain_db(&self) -> f64 {
        if self.gain_bypassed {
            0.0
        } else {
            self.gain_db
        }
    }
}

struct GainRenderPlan {
    index: usize,
    report: Value,
    wave: Option<Wave>,
}

impl Document {
    /// Reviews clip gain, including its independent bypass and retained original source.
    pub fn read_clip_gain(&self, id: &str) -> Result<Value, String> {
        let audio = self.audio.as_ref().ok_or("Document has no audio session")?;
        let clip = &audio.clips[audio.clip_index(id)?];
        Ok(json!({
            "id":id,"gain_db":clip.gain_db,"bypassed":clip.gain_bypassed,
            "effective_gain_db":clip.effective_gain_db(),"asset":clip.asset,
            "original_asset":clip.gain_original_source,"source_frames":clip.source_frames,
            "start":clip.start,"length":clip.length,"offset":clip.offset,
            "linked_layer":clip.linked_layer,"locked":clip.locked||clip.track_locked,
        }))
    }

    pub(crate) fn edit_clip_gain(&mut self, edit: ClipGainEdit) -> Result<(), String> {
        let id = match &edit {
            ClipGainEdit::Set { id, .. }
            | ClipGainEdit::Adjust { id, .. }
            | ClipGainEdit::Bypass { id, .. } => id,
        };
        let audio = self.audio_mut()?;
        let index = audio.clip_index(id)?;
        let clip = &mut audio.clips[index];
        clip.require_unlocked()?;
        let (gain, bypass) = match edit {
            ClipGainEdit::Set { db, .. } => (db, clip.gain_bypassed),
            ClipGainEdit::Adjust { delta_db, .. } => (clip.gain_db + delta_db, clip.gain_bypassed),
            ClipGainEdit::Bypass { bypassed, .. } => (clip.gain_db, bypassed),
        };
        if !(AUDIO_MIN_GAIN_DB..=AUDIO_MAX_GAIN_DB).contains(&gain) {
            return Err(format!(
                "Clip gain must remain within {AUDIO_MIN_GAIN_DB} to {AUDIO_MAX_GAIN_DB} dB"
            ));
        }
        if gain == clip.gain_db && bypass == clip.gain_bypassed {
            return Err("The clip already has the requested gain state".into());
        }
        clip.gain_db = gain;
        clip.gain_bypassed = bypass;
        Ok(())
    }

    fn plan_render_clip_gain(&self, id: &str, render: bool) -> Result<GainRenderPlan, String> {
        let audio = self.audio.as_ref().ok_or("Document has no audio session")?;
        let index = audio.clip_index(id)?;
        let clip = &audio.clips[index];
        clip.require_unlocked()?;
        clip.require_unlinked()?;
        if clip.retime_source.is_some() || clip.external_bounce.is_some() {
            return Err("Printing gain cannot replace a retimed or approved bounce source".into());
        }
        if clip.gain_bypassed {
            return Err("Re-enable clip gain before rendering it into the source".into());
        }
        if clip.gain_db == 0.0 {
            return Err("The clip has no nonzero gain to render".into());
        }
        let source = self
            .audio_assets
            .0
            .get(&clip.asset)
            .ok_or("Missing clip WAV source")?;
        let format = super::Format {
            depth: WavDepth::Float32,
            ..source.format
        };
        let sample_bytes = format.frames as usize * format.stride();
        let total = format.depth.header_bytes() + sample_bytes;
        if total > WAV_IMPORT_MAX_BYTES {
            return Err(
                "The full float32 clip source would exceed the 16 MiB native WAV limit".into(),
            );
        }
        let mut wav = if render {
            let mut wav = header(format);
            wav.try_reserve_exact(sample_bytes)
                .map_err(|_| "Could not allocate the new clip source")?;
            Some(wav)
        } else {
            None
        };
        let gain = 10_f64.powf(clip.gain_db / 20.0);
        let decode = source.format.depth.decoder();
        let mut input_peak = 0.0_f64;
        let mut output_peak = 0.0_f64;
        let mut maximum_rounding = 0.0_f64;
        let mut active_peak = 0.0_f64;
        let first_sample = clip.offset as usize * usize::from(clip.channels);
        let end_sample = (clip.offset + clip.length) as usize * usize::from(clip.channels);
        for (sample, bytes) in source
            .samples(0, format.frames)
            .chunks_exact(source.format.depth.sample_bytes())
            .enumerate()
        {
            let input = decode(bytes);
            let output = input * gain;
            let stored = output as f32;
            if !stored.is_finite() {
                return Err("Rendered clip gain exceeds finite float32 sample range".into());
            }
            let rounded = f64::from(stored);
            input_peak = input_peak.max(input.abs());
            output_peak = output_peak.max(rounded.abs());
            maximum_rounding = maximum_rounding.max((output - rounded).abs());
            if (first_sample..end_sample).contains(&sample) {
                active_peak = active_peak.max(rounded.abs());
            }
            if let Some(wav) = &mut wav {
                wav.extend_from_slice(&stored.to_le_bytes());
            }
        }
        let report = json!({
            "id":id,"gain_db":clip.gain_db,"resulting_gain_db":0.0,
            "asset":clip.asset,"original_asset":clip.gain_original_source.as_ref().unwrap_or(&clip.asset),
            "format":"32f","sample_rate":format.sample_rate,"channels":format.channels,
            "source_frames":format.frames,"bytes":total,
            "start":clip.start,"offset":clip.offset,"length":clip.length,
            "source_peak":input_peak,"rendered_peak":output_peak,"rendered_trim_peak":active_peak,
            "maximum_source_rounding":maximum_rounding,
            "fade_in":clip.fade_in,"fade_out":clip.fade_out,
        });
        Ok(GainRenderPlan {
            index,
            report,
            wave: wav.map(Wave::from_normalized).transpose()?,
        })
    }

    /// Computes exact full-source float32 peak and rounding evidence without saving.
    pub fn preview_render_clip_gain(&self, id: &str) -> Result<Value, String> {
        self.plan_render_clip_gain(id, false)
            .map(|plan| plan.report)
    }

    pub(crate) fn render_clip_gain(&mut self, id: &str) -> Result<(), String> {
        let plan = self.plan_render_clip_gain(id, true)?;
        let wave = plan.wave.expect("requested gain render");
        let asset = digest(&wave.bytes);
        self.audio_assets.0.entry(asset.clone()).or_insert(wave);
        let clip = &mut self.audio_mut()?.clips[plan.index];
        if clip.gain_original_source.is_none() {
            clip.gain_original_source = Some(clip.asset.clone());
        }
        clip.asset = asset;
        clip.bit_depth = WavDepth::Float32;
        clip.gain_db = 0.0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::Format;
    use super::*;

    fn wav(channels: u16, depth: WavDepth, value: f64) -> Vec<u8> {
        let format = Format {
            sample_rate: 48_000,
            channels,
            frames: 512,
            depth,
        };
        let mut bytes = header(format);
        for i in 0..usize::from(channels) * 512 {
            let sample = if i % 3 == 0 { -value } else { value };
            depth
                .encode(sample, &mut bytes, "authored gain fixture")
                .unwrap();
        }
        bytes
    }

    fn floats(doc: &Document) -> Vec<f64> {
        let output = doc
            .bounce_wav_with_depth(Some(0), Some(600), WavDepth::Float32)
            .unwrap();
        output[WavDepth::Float32.header_bytes()..]
            .chunks_exact(4)
            .map(WavDepth::Float32.decoder())
            .collect()
    }

    #[test]
    fn clip_gain_bypass_survives_edits_and_applies_in_fast_and_mixer_rendering() {
        for mixer in [false, true] {
            let source = wav(2, WavDepth::Pcm16, 0.25);
            let mut doc = Document::from_wav(&source, "voice").unwrap();
            if mixer {
                doc.edit(&[json!({"op":"set_mix_track","track":"master","mix":{"pan":0.2}})])
                    .unwrap();
            }
            let original = floats(&doc);
            doc.edit(&[
                json!({"op":"set_clip","id":"voice","gain_db":-6}),
                json!({"op":"edit_clip_gain","edit":{"action":"bypass","id":"voice","bypassed":true}}),
                json!({"op":"edit_clip_gain","edit":{"action":"adjust","id":"voice","delta_db":1}}),
            ]).unwrap();
            assert_eq!(doc.read_clip_gain("voice").unwrap()["gain_db"], -5.0);
            assert_eq!(
                doc.read_clip_gain("voice").unwrap()["effective_gain_db"],
                0.0
            );
            assert_eq!(floats(&doc), original);
            assert!(doc.preview_render_clip_gain("voice").is_err());
            doc.edit(&[json!({"op":"edit_clip_gain","edit":{"action":"bypass","id":"voice","bypassed":false}})]).unwrap();
            assert_ne!(floats(&doc), original);
            assert_eq!(
                doc.read_clip_gain("voice").unwrap()["effective_gain_db"],
                -5.0
            );
        }
    }

    #[test]
    fn clip_gain_print_keeps_source_handles_offset_fades_and_raw_original() {
        for channels in [1, 2] {
            let source = wav(channels, WavDepth::Pcm16, 0.25);
            let mut doc = Document::from_wav(&source, "cue").unwrap();
            doc.edit(&[
                json!({"op":"trim_clip","id":"cue","start":80,"end":420}),
                json!({"op":"fade_clip","id":"cue","side":"in","length":51,"shape":"linear"}),
                json!({"op":"fade_clip","id":"cue","side":"out","length":28,"shape":"exponential"}),
                json!({"op":"set_clip","id":"cue","gain_db":-6}),
            ])
            .unwrap();
            let initial = doc.inspect()["audio"]["clips"][0].clone();
            let original = initial["asset"].as_str().unwrap().to_owned();
            let before = floats(&doc);
            let plan = doc.preview_render_clip_gain("cue").unwrap();
            assert_eq!(plan["source_frames"], 512);
            assert_eq!(plan["offset"], 80);
            assert_eq!(plan["start"], 80);
            assert_eq!(plan["resulting_gain_db"], 0.0);
            assert!(plan["maximum_source_rounding"].as_f64().unwrap() < 1e-7);
            assert_eq!(doc.inspect()["audio"]["clips"][0], initial);
            doc.edit(&[json!({"op":"render_clip_gain","id":"cue"})])
                .unwrap();
            let saved = doc.inspect()["audio"]["clips"][0].clone();
            assert_eq!(saved["gain_db"], 0.0);
            assert_eq!(saved["gain_original_source"], original);
            assert_eq!(saved["source_frames"], 512);
            for field in [
                "start", "offset", "length", "fade_in", "fade_out", "channels",
            ] {
                assert_eq!(saved[field], initial[field]);
            }
            assert_eq!(doc.asset_wav(&original).unwrap(), source);
            assert_ne!(saved["asset"], initial["asset"]);
            assert!(
                floats(&doc)
                    .iter()
                    .zip(&before)
                    .all(|(a, b)| (a - b).abs() < 3e-8)
            );
            let reopened: Document =
                serde_json::from_slice(&serde_json::to_vec(&doc).unwrap()).unwrap();
            assert_eq!(reopened.asset_wav(&original), Some(source.as_slice()));
            assert_eq!(floats(&reopened), floats(&doc));
        }
    }

    #[test]
    fn clip_gain_render_refuses_unrepresentable_output_without_saving() {
        let bytes = wav(1, WavDepth::Float32, f32::MAX.into());
        let mut doc = Document::from_wav(&bytes, "clip").unwrap();
        doc.edit(&[json!({"op":"set_clip","id":"clip","gain_db":36})])
            .unwrap();
        let before = doc.inspect();
        assert!(doc.preview_render_clip_gain("clip").is_err());
        assert!(
            doc.edit(&[json!({"op":"render_clip_gain","id":"clip"})])
                .is_err()
        );
        assert_eq!(doc.inspect(), before);
    }
}
