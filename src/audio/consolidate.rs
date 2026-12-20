use std::collections::HashSet;

use serde::Deserialize;

use crate::timeline::saved_tracks::TrackKind;

use super::{
    AUDIO_MAX_CLIPS, AUDIO_MAX_END, Clip, Document, Format, WAV_IMPORT_MAX_BYTES, WavDepth,
    WavPlacement, Wave, header, validate_id,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConsolidateClips {
    track: String,
    id: String,
    start: u32,
    end: u32,
}

impl Document {
    pub(crate) fn consolidate_clips(&mut self, edit: ConsolidateClips) -> Result<(), String> {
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
            if clip.start < start {
                outside.push(retain(clip, clip.start, start)?);
            }
            if end < clip.end() {
                let mut right = retain(clip, end, clip.end())?;
                if clip.start < start {
                    right.id = (1..=AUDIO_MAX_CLIPS + 1)
                        .map(|ordinal| format!("consolidated-tail-{ordinal}"))
                        .find(|id| used.insert(id.clone()))
                        .ok_or("cannot assign an ID to the retained clip tail")?;
                    inherit.push((clip.id.clone(), right.id.clone()));
                }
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
        for (clip, start, end) in selected {
            let wave = self
                .audio_assets
                .0
                .get(&clip.asset)
                .ok_or("missing WAV source")?;
            let decode = wave.format.depth.decoder();
            let size = wave.format.depth.sample_bytes();
            let gain = 10_f64.powf(clip.effective_gain_db() / 20.0);
            let offset = clip.offset + start - clip.start;
            let index = data_start + (start - edit.start) as usize * format.stride();
            let destination = wav[index..].chunks_exact_mut(format.stride());
            let source = wave
                .samples(offset, end - start)
                .chunks_exact(wave.format.stride());
            for (n, (out, raw)) in destination.zip(source).enumerate() {
                let gain = gain * clip.envelope(start + n as u32);
                for (out, sample) in out.chunks_exact_mut(4).zip(raw.chunks_exact(size)) {
                    let value = (decode(sample) * gain) as f32;
                    if !value.is_finite() {
                        return Err(
                            "consolidated samples exceed the finite 32-bit float range".into()
                        );
                    }
                    out.copy_from_slice(&value.to_le_bytes());
                }
            }
        }
        let placement =
            WavPlacement::from_wave(Wave::from_normalized(wav)?, None, &edit.id, edit.start)?;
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

fn retain(clip: &Clip, start: u32, end: u32) -> Result<Clip, String> {
    let mut retained = clip.clone();
    retained.start = start;
    retained.length = end - start;
    retained.offset += start - clip.start;
    if let Some(fade) = clip.fade_in {
        let fade_end = clip.start + fade.length;
        if start >= fade_end {
            retained.fade_in = None;
        } else if start != clip.start || end < fade_end {
            return Err(format!(
                "selection would cut through a retained fade on clip {:?}",
                clip.id
            ));
        }
    }
    if let Some(fade) = clip.fade_out {
        let fade_start = clip.end() - fade.length;
        if end <= fade_start {
            retained.fade_out = None;
        } else if end != clip.end() || start > fade_start {
            return Err(format!(
                "selection would cut through a retained fade on clip {:?}",
                clip.id
            ));
        }
    }
    Ok(retained)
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
}
