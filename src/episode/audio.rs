//! Episode dialogue, music and effects processing on the approved sample clock.
use crate::audio::meter;
mod preview;
pub use preview::{EpisodeAudioPreview, preview_episode_audio};

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{EPISODE_SAMPLE_RATE, EpisodeResolution, ResolvedEpisodeClip};
use crate::{
    Document,
    audio::{
        episode_bed::{EpisodeBed, has_sound},
        fade::FadeShape,
        mixer::sidechain::Detector,
    },
};

pub const EPISODE_PCM_POLICY_VERSION: &str = "liris-episode-pcm-v2";
const MIN_GAIN_DB: f64 = -60.0;
const MAX_GAIN_DB: f64 = 18.0;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct EpisodeAudioSettings {
    pub dialogue: DialogueSettings,
    pub mix: MixSettings,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct DialogueSettings {
    pub noise: Option<NoiseReduction>,
    pub leveling: Option<SpeechLeveling>,
    pub fade_ms: Option<u32>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NoiseReduction {
    pub threshold_db: f64,
    pub reduction_db: f64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SpeechLeveling {
    pub dynamics: DynamicsSettings,
    pub makeup_db: f64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DynamicsSettings {
    pub threshold_db: f64,
    pub ratio: f64,
    pub attack_ms: f64,
    pub release_ms: f64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BedSettings {
    pub track: String,
    pub gain_db: f64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct MixSettings {
    pub dialogue_gain_db: f64,
    pub music: Option<BedSettings>,
    pub effects: Option<BedSettings>,
    pub ducking: Option<DynamicsSettings>,
    pub target_lufs: f64,
    pub target_true_peak_dbtp: f64,
}

impl Default for MixSettings {
    fn default() -> Self {
        Self {
            dialogue_gain_db: 0.0,
            music: None,
            effects: None,
            ducking: None,
            target_lufs: -14.0,
            target_true_peak_dbtp: -1.0,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct EpisodeBedTrack {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct EpisodeAudioReport {
    pub samples: u64,
    pub clipped_samples: u64,
    pub original_full_scale_samples: u64,
    pub integrated_lufs: Option<f64>,
    pub sample_peak_dbfs: Option<f64>,
    pub true_peak_dbtp: Option<f64>,
    pub target_lufs: f64,
    pub target_true_peak_dbtp: f64,
    pub loudness_delta_lu: Option<f64>,
    pub true_peak_above_target: bool,
}

impl EpisodeAudioSettings {
    pub(crate) fn validate(&self) -> Result<(), String> {
        let gain = |value: f64| (MIN_GAIN_DB..=MAX_GAIN_DB).contains(&value);
        if self.dialogue.noise.as_ref().is_some_and(|noise| {
            !(-84.0..=-12.0).contains(&noise.threshold_db)
                || !(0.0..=36.0).contains(&noise.reduction_db)
        }) {
            return Err(
                "Noise reduction needs a threshold of -84 to -12 dB and reduction of 0 to 36 dB"
                    .into(),
            );
        }
        if let Some(leveling) = &self.dialogue.leveling {
            leveling.dynamics.validate()?;
            if !gain(leveling.makeup_db) {
                return Err("Voice makeup gain must be -60 to 18 dB".into());
            }
        }
        if self.dialogue.fade_ms.is_some_and(|fade| fade > 100) {
            return Err("Dialogue fades must be 0 to 100 ms".into());
        }
        if !gain(self.mix.dialogue_gain_db)
            || [&self.mix.music, &self.mix.effects]
                .into_iter()
                .flatten()
                .any(|bed| {
                    !crate::valid_layer_id(&bed.track)
                        || bed.track.len() > 128
                        || !gain(bed.gain_db)
                })
        {
            return Err(
                "Select valid Audio tracks and keep episode mix levels between -60 and 18 dB"
                    .into(),
            );
        }
        if let (Some(music), Some(effects)) = (&self.mix.music, &self.mix.effects)
            && music.track == effects.track
        {
            return Err("Choose different Audio tracks for music and effects".into());
        }
        if let Some(ducking) = &self.mix.ducking {
            ducking.validate()?;
            if self.mix.music.is_none() {
                return Err("Choose a music track to enable dialogue ducking".into());
            }
        }
        if !(-36.0..=-5.0).contains(&self.mix.target_lufs)
            || !(-12.0..=0.0).contains(&self.mix.target_true_peak_dbtp)
        {
            return Err("Use a loudness target from -36 to -5 LUFS and a true-peak target from -12 to 0 dBTP".into());
        }
        Ok(())
    }
}

impl DynamicsSettings {
    fn validate(&self) -> Result<(), String> {
        for (field, value, least, most) in [
            ("threshold_db", self.threshold_db, -72.0, 0.0),
            ("ratio", self.ratio, 1.0, 20.0),
            ("attack_ms", self.attack_ms, 0.1, 200.0),
            ("release_ms", self.release_ms, 5.0, 2000.0),
        ] {
            if !(least..=most).contains(&value) {
                return Err(format!(
                    "{field} is {value}, the limits are {least} to {most}"
                ));
            }
        }
        Ok(())
    }

    fn detector(&self) -> Detector {
        Detector::with_parameters(
            self.threshold_db,
            self.ratio,
            self.attack_ms,
            self.release_ms,
            EPISODE_SAMPLE_RATE,
        )
    }
}

impl Document {
    pub fn episode_bed_tracks(&self) -> Result<Vec<EpisodeBedTrack>, String> {
        Ok(self
            .audio_mix_routes()?
            .into_iter()
            .map(|track| EpisodeBedTrack {
                id: track.id,
                name: track.name,
            })
            .collect())
    }

    pub fn episode_audio(&self) -> Option<&EpisodeAudioSettings> {
        self.episode.as_deref()?.audio.as_ref()
    }

    pub(crate) fn edit_episode_audio(
        &mut self,
        settings: Option<EpisodeAudioSettings>,
    ) -> Result<(), String> {
        if let Some(settings) = &settings {
            settings.validate()?;
            let music = settings.mix.music.as_ref();
            let effects = settings.mix.effects.as_ref();
            if music.is_some() || effects.is_some() {
                let routes = self.audio_mix_routes()?;
                for bed in [music, effects].into_iter().flatten() {
                    if !routes.iter().any(|route| route.id == bed.track) {
                        return Err(format!("Audio track {:?} is unavailable", bed.track));
                    }
                }
            }
        }
        let mut episode = self.episode.as_deref().cloned().unwrap_or_default();
        episode.audio = settings;
        self.episode = (!episode.is_empty()).then(|| Arc::new(episode));
        Ok(())
    }
}

/// Prepare a stateful mixer from a pinned project. The caller supplies the
/// rendered dry dialogue in contiguous 48 kHz stereo PCM blocks from sample zero.
///
/// The film has each sound that is on the timeline. Settings only change its level.
pub fn prepare_episode_pcm_mix<'a>(
    document: &'a Document,
    program: &EpisodeResolution,
) -> Result<Option<EpisodeAudioProcessor<'a>>, String> {
    let settings = document.episode_audio().cloned();
    if settings.is_none() && !has_sound(document) {
        return Ok(None);
    }
    EpisodeAudioProcessor::new(document, program, &settings.unwrap_or_default(), 0).map(Some)
}

pub struct EpisodeAudioProcessor<'a> {
    clips: Vec<ResolvedEpisodeClip>,
    current_clip: usize,
    sample_count: u64,
    next: u64,
    noise: Option<Gate>,
    leveling: Option<(Detector, f64)>,
    fade_samples: u64,
    dialogue_gain: f64,
    music: Option<(EpisodeBed<'a>, f64)>,
    effects: Option<(EpisodeBed<'a>, f64)>,
    /// Tracks without a role in the mix. They play at the level of the project.
    others: Vec<EpisodeBed<'a>>,
    ducking: Option<Detector>,
    meter: meter::Meter,
    original_full_scale_samples: u64,
    target_lufs: f64,
    target_true_peak_dbtp: f64,
}

impl<'a> EpisodeAudioProcessor<'a> {
    fn new(
        document: &'a Document,
        program: &EpisodeResolution,
        settings: &EpisodeAudioSettings,
        first_sample: u64,
    ) -> Result<Self, String> {
        settings.validate()?;
        let bed = |track: Option<&str>| {
            EpisodeBed::new(document, track, first_sample, program.sample_count)
        };
        let role = |settings: &BedSettings| {
            bed(Some(&settings.track)).map(|bed| (bed, amplitude(settings.gain_db)))
        };
        let music = settings.mix.music.as_ref().map(role).transpose()?;
        let effects = settings.mix.effects.as_ref().map(role).transpose()?;
        let others = if !has_sound(document) {
            Vec::new()
        } else if music.is_none() && effects.is_none() {
            vec![bed(None)?]
        } else {
            let roles = [&settings.mix.music, &settings.mix.effects];
            document
                .audio_mix_routes()?
                .iter()
                .filter(|route| {
                    !route.members.is_empty()
                        && !roles
                            .iter()
                            .any(|role| role.as_ref().is_some_and(|role| role.track == route.id))
                })
                .map(|route| bed(Some(&route.id)))
                .collect::<Result<_, _>>()?
        };
        Ok(Self {
            clips: program.clips.clone(),
            current_clip: program
                .clips
                .partition_point(|clip| clip.end_sample <= first_sample),
            sample_count: program.sample_count,
            next: first_sample,
            noise: settings.dialogue.noise.as_ref().map(Gate::new),
            leveling: settings
                .dialogue
                .leveling
                .as_ref()
                .map(|profile| (profile.dynamics.detector(), amplitude(profile.makeup_db))),
            fade_samples: u64::from(settings.dialogue.fade_ms.unwrap_or_default())
                * u64::from(EPISODE_SAMPLE_RATE / 1_000),
            dialogue_gain: amplitude(settings.mix.dialogue_gain_db),
            music,
            effects,
            others,
            ducking: settings
                .mix
                .ducking
                .as_ref()
                .map(DynamicsSettings::detector),
            meter: meter::Meter::default(),
            original_full_scale_samples: 0,
            target_lufs: settings.mix.target_lufs,
            target_true_peak_dbtp: settings.mix.target_true_peak_dbtp,
        })
    }

    pub fn mix(&mut self, first_sample: u64, frames: &mut [[i16; 2]]) -> Result<(), String> {
        let end = first_sample
            .checked_add(frames.len() as u64)
            .filter(|end| *end <= self.sample_count)
            .ok_or("Episode PCM block exceeds the approved sample range")?;
        if first_sample != self.next {
            return Err("Episode PCM blocks must be contiguous".into());
        }
        for (position, pcm) in (first_sample..end).zip(frames) {
            self.original_full_scale_samples += pcm
                .iter()
                .filter(|&&sample| matches!(sample, i16::MIN | i16::MAX))
                .count() as u64;
            let input = pcm.map(|sample| f64::from(sample) / 32768.0);
            let mut peak = input[0].abs().max(input[1].abs());
            let noise = self.noise.as_mut().map_or(1.0, |gate| gate.gain(peak));
            peak *= noise;
            let level = self
                .leveling
                .as_mut()
                .map_or(1.0, |(detector, makeup)| detector.gain(peak) * *makeup);
            let fade = self.fade(position);
            let voice_gain = noise * level * fade * self.dialogue_gain;
            let voice_peak = input[0].abs().max(input[1].abs()) * voice_gain;
            let duck = self
                .ducking
                .as_mut()
                .map_or(1.0, |detector| detector.gain(voice_peak));
            let music = self.music.as_mut().map_or([0.0; 2], |(bed, gain)| {
                bed.sample(position).map(|sample| sample * *gain * duck)
            });
            let effects = self.effects.as_mut().map_or([0.0; 2], |(bed, gain)| {
                bed.sample(position).map(|sample| sample * *gain)
            });
            let mut out = [
                input[0] * voice_gain + music[0] + effects[0],
                input[1] * voice_gain + music[1] + effects[1],
            ];
            for bed in &mut self.others {
                let sample = bed.sample(position);
                out[0] += sample[0];
                out[1] += sample[1];
            }
            let scaled = out.map(|sample| (sample * 32768.0).round());
            let clipped = scaled
                .iter()
                .filter(|&&sample| sample < f64::from(i16::MIN) || sample > f64::from(i16::MAX))
                .count();
            *pcm = scaled.map(|sample| sample as i16);
            self.meter.frame(
                pcm.map(|sample| f64::from(sample) / 32768.0),
                clipped as u64,
            );
        }
        self.next = end;
        Ok(())
    }

    pub fn report(&self) -> EpisodeAudioReport {
        let mut report = self
            .meter
            .report(self.target_lufs, self.target_true_peak_dbtp);
        report.original_full_scale_samples = self.original_full_scale_samples;
        report
    }

    fn fade(&mut self, sample: u64) -> f64 {
        if self.fade_samples == 0 {
            return 1.0;
        }
        if self
            .clips
            .get(self.current_clip)
            .is_some_and(|clip| sample >= clip.end_sample)
        {
            self.current_clip += 1;
        }
        let Some(clip) = self.clips.get(self.current_clip) else {
            return 1.0;
        };
        let length = self
            .fade_samples
            .min((clip.end_sample - clip.start_sample) / 2);
        if length == 0 {
            return 1.0;
        }
        let from = sample.saturating_sub(clip.start_sample);
        let to = clip.end_sample.saturating_sub(sample + 1);
        let relative = from.min(to).min(length);
        FadeShape::EqualPower.gain_at(relative as f64 / length as f64)
    }
}

struct Gate {
    threshold: f64,
    minimum: f64,
    envelope: f64,
    gain: f64,
}

impl Gate {
    fn new(settings: &NoiseReduction) -> Self {
        let minimum = amplitude(-settings.reduction_db);
        Self {
            threshold: amplitude(settings.threshold_db),
            minimum,
            envelope: 0.0,
            gain: minimum,
        }
    }

    fn gain(&mut self, peak: f64) -> f64 {
        // Detector attack 5 ms and release 100 ms at 48 kHz. The gain
        // transitions separately to avoid abrupt changes at the threshold.
        let detector = if peak > self.envelope {
            0.004_158
        } else {
            0.000_208_31
        };
        self.envelope += (peak - self.envelope) * detector;
        // Apply the full requested attenuation up to half the threshold
        // amplitude. Ease out over the remaining 6 dB to leave speech intact.
        let x = (2.0 * self.envelope / self.threshold - 1.0).clamp(0.0, 1.0);
        let knee = x * x * (3.0 - 2.0 * x);
        let target = self.minimum + (1.0 - self.minimum) * knee;
        let smoothing = if target > self.gain {
            0.010_362
        } else {
            0.000_260_38
        };
        self.gain += (target - self.gain) * smoothing;
        self.gain
    }
}

fn amplitude(db: f64) -> f64 {
    10.0_f64.powf(db / 20.0)
}

#[cfg(test)]
mod tests;
