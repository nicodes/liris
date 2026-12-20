use serde::Serialize;

use super::{Document, WavDepth};

pub const MIX_AUDITION_MAX_SECONDS: u32 = 8;

#[derive(Clone, Copy, Debug, Serialize)]
pub struct MixAuditionRange {
    pub start: u32,
    pub end: u32,
    pub frames: u32,
    pub sample_rate: u32,
    pub channels: u16,
}

impl Document {
    /// Plan a bounded audition of the current saved mix in sample frames.
    pub fn mix_audition_range(&self, start: u32, end: u32) -> Result<MixAuditionRange, String> {
        let audio = self
            .audio
            .as_ref()
            .ok_or("There is no saved Audio mix to audition")?;
        let (_, extent) = audio.bounce_range(None, None)?;
        let frames = end
            .checked_sub(start)
            .filter(|&frames| frames > 0)
            .ok_or("The audition end must be after its first sample")?;
        if end > extent {
            return Err(format!(
                "Audition end must be within the saved mix, which ends at sample {extent}"
            ));
        }
        if frames > audio.sample_rate * MIX_AUDITION_MAX_SECONDS {
            return Err(format!(
                "A mixer audition may be at most {MIX_AUDITION_MAX_SECONDS} seconds"
            ));
        }
        Ok(MixAuditionRange {
            start,
            end,
            frames,
            sample_rate: audio.sample_rate,
            channels: 2,
        })
    }

    /// Render exact float32 mix samples. Stop during native pre-roll or output if cancelled.
    pub fn render_mix_audition(
        &self,
        start: u32,
        end: u32,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        if cancelled() {
            return Err("Mixer audition cancelled".into());
        }
        let range = self.mix_audition_range(start, end)?;
        self.bounce_wav_checked(
            Some(range.start),
            Some(range.end),
            WavDepth::Float32,
            || {
                if cancelled() {
                    Err("Mixer audition cancelled".into())
                } else {
                    Ok(())
                }
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::audio::tests::tone;

    #[test]
    fn audition_matches_the_full_mix_through_effect_history_and_cancels() {
        let mut doc = Document::from_wav(&tone(2, 48_000, 1600), "cue").unwrap();
        doc.edit(&[
            json!({"op":"save_audio_tracks"}),
            json!({"op":"set_mix_track","track":"audio:audio-1","mix":{
                "gain_keys":[{"frame":210,"value":-6},{"frame":890,"value":-2}],
                "low_pass_hz":1800,"echo":{"delay_ms":11,"mix":0.6},
                "inserts":[{"effect":{"kind":"time_shift","samples":37}}]
            }}),
        ])
        .unwrap();
        let before = doc.inspect();
        let start = 578;
        let end = 1307;
        let whole = doc
            .bounce_wav_with_depth(None, None, WavDepth::Float32)
            .unwrap();
        let window = doc.render_mix_audition(start, end, || false).unwrap();
        let header = WavDepth::Float32.header_bytes();
        assert_eq!(
            window[header..],
            whole[header + start as usize * 8..header + end as usize * 8]
        );
        assert_eq!(doc.inspect(), before);
        let plan = doc.mix_audition_range(start, end).unwrap();
        assert_eq!(
            (plan.frames, plan.channels, plan.sample_rate),
            (end - start, 2, 48_000)
        );
        assert!(doc.mix_audition_range(0, 1601).is_err());
        assert!(doc.mix_audition_range(20, 20).is_err());
        let mut checks = 0;
        assert!(
            doc.render_mix_audition(start, end, || {
                checks += 1;
                checks == 2
            })
            .unwrap_err()
            .contains("cancelled")
        );
        doc.edit(&[json!({"op":"move_clip","id":"cue","start":480000})])
            .unwrap();
        assert!(
            doc.mix_audition_range(0, 480000)
                .unwrap_err()
                .contains("8 seconds")
        );
    }
}
