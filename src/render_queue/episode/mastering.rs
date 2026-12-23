//! Opt-in full-program mastering of the private postmix PCM file.

use std::{
    fs::File,
    io::{BufReader, BufWriter, Read, Write},
    path::Path,
};

use serde::{Deserialize, Serialize};

use super::{check_cancel, io_error};
use crate::{audio::meter::Meter, episode::audio::EpisodeAudioReport};

const POLICY: &str = "liris-episode-mastering-v1";
const DEFAULT_MAKEUP_DB: f64 = 24.0;
const MAX_MAKEUP_DB: f64 = 30.0;
const DEFAULT_AAC_HEADROOM_DB: f64 = 0.5;
const MAX_AAC_HEADROOM_DB: f64 = 6.0;

fn default_aac_headroom() -> f64 {
    DEFAULT_AAC_HEADROOM_DB
}

fn uses_default_aac_headroom(value: &f64) -> bool {
    *value == DEFAULT_AAC_HEADROOM_DB
}
const QUANTIZATION_GUARD_DB: f64 = 0.02;
const TARGET_TOLERANCE_LU: f64 = 1.0;
const MIN_RECOVERY_DB: f64 = 0.05;
const SAMPLE_RATE: f64 = 48_000.0;
pub(super) const MAX_SAMPLES: u64 = 12 * 60 * 60 * 48_000;
const BLOCK_FRAMES: usize = 240;
const BLOCK_BYTES: usize = BLOCK_FRAMES * 4;
const RELEASE_SECONDS: f64 = 0.080;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct EpisodeMasteringOptions {
    pub max_makeup_db: f64,
    #[serde(
        default = "default_aac_headroom",
        skip_serializing_if = "uses_default_aac_headroom"
    )]
    pub aac_headroom_db: f64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub recover_limiter_loss: bool,
}

impl Default for EpisodeMasteringOptions {
    fn default() -> Self {
        Self {
            max_makeup_db: DEFAULT_MAKEUP_DB,
            aac_headroom_db: DEFAULT_AAC_HEADROOM_DB,
            recover_limiter_loss: false,
        }
    }
}

impl EpisodeMasteringOptions {
    pub(super) fn validate(self) -> Result<(), String> {
        if !(0.0..=MAX_MAKEUP_DB).contains(&self.max_makeup_db) {
            return Err("Episode mastering makeup limit must be between 0 and 30 dB".into());
        }
        if !(DEFAULT_AAC_HEADROOM_DB..=MAX_AAC_HEADROOM_DB).contains(&self.aac_headroom_db) {
            return Err("Episode mastering AAC headroom must be between 0.5 and 6 dB".into());
        }
        Ok(())
    }

    pub(super) fn policy(self, postmix: &str) -> String {
        let base = format!("{postmix}+{POLICY}:{:016x}", self.max_makeup_db.to_bits());
        let base = if uses_default_aac_headroom(&self.aac_headroom_db) {
            base
        } else {
            format!(
                "{base}:aac-headroom:{:016x}",
                self.aac_headroom_db.to_bits()
            )
        };
        if self.recover_limiter_loss {
            format!("{base}:recover-limiter-loss-v1")
        } else {
            base
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryStatus {
    Unmeasurable,
    TargetMet,
    MakeupLimit,
    TargetUnmet,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LimiterRecoveryReport {
    pub baseline_lufs_estimate: Option<f64>,
    pub additional_gain_db: f64,
    pub dry_measurements: u8,
    pub status: RecoveryStatus,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EpisodeMasteringReport {
    pub samples: u64,
    pub target_lufs: f64,
    pub target_true_peak_dbtp: f64,
    pub pcm_ceiling_dbtp: f64,
    pub max_makeup_db: f64,
    #[serde(
        default = "default_aac_headroom",
        skip_serializing_if = "uses_default_aac_headroom"
    )]
    pub aac_headroom_db: f64,
    pub before_lufs: Option<f64>,
    pub after_lufs: Option<f64>,
    pub before_true_peak_dbtp: Option<f64>,
    pub after_true_peak_dbtp: Option<f64>,
    pub requested_gain_db: Option<f64>,
    pub applied_gain_db: f64,
    pub gain_capped: bool,
    pub input_full_scale_samples: u64,
    pub limiter_samples: u64,
    pub maximum_limiter_reduction_db: f64,
    pub ceiling_trim_db: f64,
    pub loudness_target_met: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limiter_recovery: Option<LimiterRecoveryReport>,
}

impl EpisodeMasteringReport {
    pub(super) fn matches(
        &self,
        samples: u64,
        options: EpisodeMasteringOptions,
        target_lufs: f64,
        target_peak: f64,
    ) -> bool {
        self.samples == samples
            && self.target_lufs == target_lufs
            && self.target_true_peak_dbtp == target_peak
            && self.pcm_ceiling_dbtp == target_peak - options.aac_headroom_db
            && self.aac_headroom_db == options.aac_headroom_db
            && self.max_makeup_db == options.max_makeup_db
            && self
                .after_true_peak_dbtp
                .is_none_or(|value| value <= self.pcm_ceiling_dbtp)
            && self.input_full_scale_samples <= samples.saturating_mul(2)
            && self.limiter_samples <= samples
            && self.applied_gain_db <= options.max_makeup_db
            && self.limiter_recovery.is_some() == options.recover_limiter_loss
            && self.limiter_recovery.as_ref().is_none_or(|recovery| {
                recovery.dry_measurements <= 3
                    && recovery.additional_gain_db >= 0.0
                    && (self.requested_gain_db.is_some() || recovery.additional_gain_db == 0.0)
            })
    }
}

#[derive(Default)]
pub(super) struct Analysis {
    meter: Meter,
    full_scale: u64,
}

impl Analysis {
    pub(super) fn measure(&mut self, frames: &[[i16; 2]]) {
        for &frame in frames {
            self.full_scale += frame
                .iter()
                .filter(|&&sample| matches!(sample, i16::MIN | i16::MAX))
                .count() as u64;
            self.meter
                .frame(frame.map(|sample| f64::from(sample) / 32768.0), 0);
        }
    }
}

fn amp(db: f64) -> f64 {
    10.0_f64.powf(db / 20.0)
}

fn read_block(
    input: &mut impl Read,
    bytes: &mut [u8; BLOCK_BYTES],
    remaining: &mut u64,
) -> Result<usize, String> {
    let count = (*remaining).min(BLOCK_BYTES as u64) as usize;
    input.read_exact(&mut bytes[..count]).map_err(io_error)?;
    *remaining -= count as u64;
    Ok(count)
}

fn peak(bytes: &[u8]) -> f64 {
    bytes
        .chunks_exact(2)
        .map(|sample| {
            f64::from(i16::from_le_bytes([sample[0], sample[1]]).unsigned_abs()) / 32768.0
        })
        .fold(0.0, f64::max)
}

#[derive(Debug, Default)]
struct Reduction {
    samples: u64,
    max_db: f64,
}

enum PassOutput {
    Measure,
    Write,
}

fn passes(
    pcm: &Path,
    bytes: u64,
    gain: f64,
    sample_ceiling: Option<f64>,
    output: PassOutput,
    targets: (f64, f64),
    cancelled: &mut impl FnMut() -> bool,
) -> Result<(EpisodeAudioReport, Reduction), String> {
    check_cancel(cancelled)?;
    let mut input = BufReader::new(File::open(pcm).map_err(io_error)?);
    if input.get_ref().metadata().map_err(io_error)?.len() != bytes || !bytes.is_multiple_of(4) {
        return Err("Episode mastering PCM does not match the pinned sample count".into());
    }
    let mut output = matches!(output, PassOutput::Write)
        .then(|| File::options().write(true).open(pcm).map(BufWriter::new))
        .transpose()
        .map_err(io_error)?;
    let mut current = [0; BLOCK_BYTES];
    let mut next = [0; BLOCK_BYTES];
    let mut remaining = bytes;
    let mut count = read_block(&mut input, &mut current, &mut remaining)?;
    let cap = |bytes: &[u8]| {
        sample_ceiling.map_or(1.0, |ceiling| (ceiling / (peak(bytes) * gain)).min(1.0))
    };
    let mut current_cap = cap(&current[..count]);
    let mut envelope = current_cap;
    let mut meter = Meter::default();
    let mut reduction = Reduction::default();
    let mut minimum_gain = 1.0_f64;
    let release = 1.0 - (-1.0 / (RELEASE_SECONDS * SAMPLE_RATE)).exp();
    while count > 0 {
        check_cancel(cancelled)?;
        // Always read the following block before overwriting current bytes.
        // The preceding block can therefore ramp down ahead of a transient.
        let next_count = read_block(&mut input, &mut next, &mut remaining)?;
        let next_cap = cap(&next[..next_count]);
        let destination = current_cap.min(next_cap);
        let attack = (destination - envelope).min(0.0) / (count / 4) as f64;
        for frame in current[..count].chunks_exact_mut(4) {
            envelope = if attack < 0.0 {
                (envelope + attack).max(destination)
            } else {
                envelope + (destination - envelope) * release
            };
            envelope = envelope.min(current_cap);
            reduction.samples += u64::from(envelope < 1.0 - 1e-9);
            minimum_gain = minimum_gain.min(envelope);
            let scale = envelope * gain;
            let mut samples = [0.0; 2];
            for (index, channel) in frame.chunks_exact_mut(2).enumerate() {
                let value = f64::from(i16::from_le_bytes([channel[0], channel[1]]));
                let encoded = (value * scale).round().clamp(-32768.0, 32767.0) as i16;
                channel.copy_from_slice(&encoded.to_le_bytes());
                samples[index] = f64::from(encoded) / 32768.0;
            }
            meter.frame(samples, 0);
        }
        if let Some(output) = &mut output {
            output.write_all(&current[..count]).map_err(io_error)?;
        }
        std::mem::swap(&mut current, &mut next);
        count = next_count;
        current_cap = next_cap;
    }
    check_cancel(cancelled)?;
    if let Some(mut output) = output {
        output.flush().map_err(io_error)?;
        output.get_ref().sync_all().map_err(io_error)?;
    }
    check_cancel(cancelled)?;
    reduction.max_db = -20.0 * minimum_gain.log10();
    Ok((meter.report(targets.0, targets.1), reduction))
}

fn select_recovery_gain(
    original_gain_db: f64,
    max_makeup_db: f64,
    target_lufs: f64,
    measure: &mut impl FnMut(f64) -> Result<(Option<f64>, bool), String>,
) -> Result<(f64, Option<f64>, u8), String> {
    if max_makeup_db - original_gain_db < MIN_RECOVERY_DB {
        return Ok((original_gain_db, None, 0));
    }
    let (baseline, limited) = measure(original_gain_db)?;
    let Some(level) =
        baseline.filter(|level| limited && *level < target_lufs - TARGET_TOLERANCE_LU)
    else {
        return Ok((original_gain_db, baseline, 1));
    };
    let (capped, _) = measure(max_makeup_db)?;
    let Some(capped) = capped else {
        return Ok((original_gain_db, baseline, 2));
    };
    let distance = |lufs: f64| (target_lufs - lufs).abs();
    let mut selected = (original_gain_db, level);
    if distance(capped) + MIN_RECOVERY_DB < distance(level) {
        selected = (max_makeup_db, capped);
    }
    let mut trials = 2;
    if capped > target_lufs && capped - level > MIN_RECOVERY_DB {
        let smaller = original_gain_db
            + (max_makeup_db - original_gain_db) * (target_lufs - level) / (capped - level);
        if smaller - original_gain_db >= MIN_RECOVERY_DB
            && max_makeup_db - smaller >= MIN_RECOVERY_DB
        {
            let (lufs, _) = measure(smaller)?;
            trials += 1;
            if lufs.is_some_and(|candidate| {
                distance(candidate) + MIN_RECOVERY_DB < distance(selected.1)
            }) {
                selected.0 = smaller;
            }
        }
    }
    Ok((selected.0, baseline, trials))
}

pub(super) fn master(
    pcm: &Path,
    samples: u64,
    analysis: Analysis,
    options: EpisodeMasteringOptions,
    target_lufs: f64,
    target_peak: f64,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<EpisodeMasteringReport, String> {
    options.validate()?;
    check_cancel(cancelled)?;
    let before = analysis.meter.report(target_lufs, target_peak);
    let input_full_scale_samples = analysis.full_scale;
    drop(analysis);
    let bytes = samples
        .checked_mul(4)
        .ok_or("Episode mastering audio size overflow")?;
    if before.samples != samples || std::fs::metadata(pcm).map_err(io_error)?.len() != bytes {
        return Err("Episode mastering PCM does not match the pinned sample count".into());
    }
    let ceiling = target_peak - options.aac_headroom_db;
    let requested_gain = before.integrated_lufs.map(|level| target_lufs - level);
    let original_gain = requested_gain.map_or(0.0, |gain| gain.min(options.max_makeup_db));
    // Use the measured intersample crest when setting the linked sample ceiling.
    let crest =
        before
            .true_peak_dbtp
            .zip(before.sample_peak_dbfs)
            .map_or(
                1.0,
                |(true_peak, sample)| amp((true_peak - sample).max(0.0)),
            );
    let sample_ceiling = Some(amp(ceiling) / crest);
    let (applied_gain, baseline, dry_measurements) = if options.recover_limiter_loss
        && requested_gain.is_some()
        && (before.sample_peak_dbfs.unwrap_or(f64::NEG_INFINITY) + original_gain
            > ceiling - 20.0 * crest.log10())
    {
        select_recovery_gain(
            original_gain,
            options.max_makeup_db,
            target_lufs,
            &mut |gain| {
                let (estimated, reduction) = passes(
                    pcm,
                    bytes,
                    amp(gain),
                    sample_ceiling,
                    PassOutput::Measure,
                    (target_lufs, target_peak),
                    cancelled,
                )?;
                let required_trim = estimated
                    .true_peak_dbtp
                    .filter(|peak| *peak > ceiling)
                    .map_or(0.0, |peak| ceiling - peak - QUANTIZATION_GUARD_DB);
                // An additive trim estimates broad-band loudness. The actual PCM
                // meter below still accounts for quantization and gate crossings.
                Ok((
                    estimated.integrated_lufs.map(|lufs| lufs + required_trim),
                    reduction.samples > 0,
                ))
            },
        )?
    } else {
        (original_gain, None, 0)
    };
    let (mut after, reduction) =
        if applied_gain.abs() < 1e-9 && before.true_peak_dbtp.is_none_or(|peak| peak <= ceiling) {
            (before.clone(), Reduction::default())
        } else {
            passes(
                pcm,
                bytes,
                amp(applied_gain),
                sample_ceiling,
                PassOutput::Write,
                (target_lufs, target_peak),
                cancelled,
            )?
        };
    let mut trim = 0.0;
    if let Some(output_peak) = after.true_peak_dbtp.filter(|peak| *peak > ceiling) {
        trim = ceiling - output_peak - QUANTIZATION_GUARD_DB;
        (after, _) = passes(
            pcm,
            bytes,
            amp(trim),
            None,
            PassOutput::Write,
            (target_lufs, target_peak),
            cancelled,
        )?;
        if after.true_peak_dbtp.is_some_and(|peak| peak > ceiling) {
            return Err("Mastered PCM still exceeds its true-peak ceiling".into());
        }
    }
    check_cancel(cancelled)?;
    let loudness_target_met = after
        .integrated_lufs
        .map(|value| (value - target_lufs).abs() <= TARGET_TOLERANCE_LU);
    let limiter_recovery = options.recover_limiter_loss.then(|| LimiterRecoveryReport {
        baseline_lufs_estimate: baseline,
        additional_gain_db: applied_gain - original_gain,
        dry_measurements,
        status: match loudness_target_met {
            None => RecoveryStatus::Unmeasurable,
            Some(true) => RecoveryStatus::TargetMet,
            Some(false)
                if after
                    .integrated_lufs
                    .is_some_and(|level| level < target_lufs)
                    && options.max_makeup_db - applied_gain < MIN_RECOVERY_DB =>
            {
                RecoveryStatus::MakeupLimit
            }
            Some(false) => RecoveryStatus::TargetUnmet,
        },
    });
    Ok(EpisodeMasteringReport {
        samples,
        target_lufs,
        target_true_peak_dbtp: target_peak,
        pcm_ceiling_dbtp: ceiling,
        max_makeup_db: options.max_makeup_db,
        aac_headroom_db: options.aac_headroom_db,
        before_lufs: before.integrated_lufs,
        after_lufs: after.integrated_lufs,
        before_true_peak_dbtp: before.true_peak_dbtp,
        after_true_peak_dbtp: after.true_peak_dbtp,
        requested_gain_db: requested_gain,
        applied_gain_db: applied_gain,
        gain_capped: requested_gain.is_some_and(|gain| gain > options.max_makeup_db),
        input_full_scale_samples,
        limiter_samples: reduction.samples,
        maximum_limiter_reduction_db: reduction.max_db,
        ceiling_trim_db: trim,
        loudness_target_met,
        limiter_recovery,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(std::path::PathBuf);
    impl Scratch {
        fn file() -> Self {
            Self(
                std::env::temp_dir()
                    .join(format!("liris-mastering-test-{}.pcm", uuid::Uuid::new_v4())),
            )
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn recovery_attempts_are_bounded_keep_the_cap_and_select_the_closest_measurement() {
        let mut gains = Vec::new();
        let selection = select_recovery_gain(20.0, 30.0, -18.0, &mut |gain| {
            gains.push(gain);
            Ok((Some(-22.0 + 0.8 * (gain - 20.0)), true))
        })
        .unwrap();
        assert_eq!(gains, vec![20.0, 30.0, 25.0]);
        assert_eq!(selection, (25.0, Some(-22.0), 3));

        let selection = select_recovery_gain(24.0, 30.0, -18.0, &mut |gain| {
            Ok((Some(-30.0 + 0.5 * (gain - 24.0)), true))
        })
        .unwrap();
        assert_eq!(selection, (30.0, Some(-30.0), 2));
        assert_eq!(
            select_recovery_gain(30.0, 30.0, -18.0, &mut |_| {
                unreachable!("a gain already at the cap needs no assessment");
            })
            .unwrap(),
            (30.0, None, 0)
        );
        assert_eq!(
            select_recovery_gain(24.0, 30.0, -18.0, &mut |_| { Ok((Some(-22.0), false)) }).unwrap(),
            (24.0, Some(-22.0), 1)
        );
    }

    #[test]
    fn recovery_dry_measurement_is_read_only_including_on_cancellation() {
        let pcm = Scratch::file();
        let frames = tone(24_000, 12_000.0);
        let original = encode(&frames);
        std::fs::write(&pcm.0, &original).unwrap();
        let bytes = original.len() as u64;
        let (dry, _) = passes(
            &pcm.0,
            bytes,
            3.0,
            Some(0.6),
            PassOutput::Measure,
            (-18.0, -1.0),
            &mut || false,
        )
        .unwrap();
        assert_eq!(std::fs::read(&pcm.0).unwrap(), original);
        let mut checks = 0;
        assert!(
            passes(
                &pcm.0,
                bytes,
                3.0,
                Some(0.6),
                PassOutput::Measure,
                (-18.0, -1.0),
                &mut || {
                    checks += 1;
                    checks > 4
                }
            )
            .unwrap_err()
            .contains("cancelled")
        );
        assert_eq!(std::fs::read(&pcm.0).unwrap(), original);
        let (written, _) = passes(
            &pcm.0,
            bytes,
            3.0,
            Some(0.6),
            PassOutput::Write,
            (-18.0, -1.0),
            &mut || false,
        )
        .unwrap();
        assert_eq!(written.integrated_lufs, dry.integrated_lufs);
        assert_eq!(written.true_peak_dbtp, dry.true_peak_dbtp);
        assert_ne!(std::fs::read(&pcm.0).unwrap(), original);
    }

    #[test]
    fn aac_headroom_defaults_keep_the_legacy_policy_and_nondefaults_do_not() {
        let legacy = r#"{"max_makeup_db":24.0}"#;
        let options: EpisodeMasteringOptions = serde_json::from_str(legacy).unwrap();
        assert_eq!(options.aac_headroom_db, 0.5);
        assert_eq!(serde_json::to_string(&options).unwrap(), legacy);
        assert_eq!(
            options.policy("postmix"),
            "postmix+liris-episode-mastering-v1:4038000000000000"
        );
        for value in [0.0, 0.49, 6.01, f64::NAN, f64::INFINITY] {
            assert!(
                EpisodeMasteringOptions {
                    aac_headroom_db: value,
                    ..options
                }
                .validate()
                .is_err()
            );
        }
        let raised = EpisodeMasteringOptions {
            aac_headroom_db: 2.5,
            ..options
        };
        raised.validate().unwrap();
        assert_ne!(raised.policy("postmix"), options.policy("postmix"));
        let pcm = Scratch::file();
        let frames = tone(12_000, 32_000.0);
        std::fs::write(&pcm.0, encode(&frames)).unwrap();
        let mut analysis = Analysis::default();
        analysis.measure(&frames);
        let report = master(&pcm.0, 12_000, analysis, raised, -18.0, -1.0, &mut || false).unwrap();
        assert_eq!(report.aac_headroom_db, 2.5);
        assert_eq!(report.pcm_ceiling_dbtp, -3.5);
        assert!(report.after_true_peak_dbtp.unwrap() <= -3.5);
        assert!(report.matches(12_000, raised, -18.0, -1.0));
        assert!(!report.matches(12_000, options, -18.0, -1.0));
    }

    fn encode(frames: &[[i16; 2]]) -> Vec<u8> {
        frames
            .iter()
            .flat_map(|frame| frame.iter().flat_map(|sample| sample.to_le_bytes()))
            .collect()
    }

    fn run(path: &Path, frames: &[[i16; 2]], max_makeup_db: f64) -> EpisodeMasteringReport {
        std::fs::write(path, encode(frames)).unwrap();
        let mut analysis = Analysis::default();
        analysis.measure(frames);
        master(
            path,
            frames.len() as u64,
            analysis,
            EpisodeMasteringOptions {
                max_makeup_db,
                ..Default::default()
            },
            -18.0,
            -1.0,
            &mut || false,
        )
        .unwrap()
    }

    fn tone(samples: usize, level: f64) -> Vec<[i16; 2]> {
        (0..samples)
            .map(|i| {
                let radians = std::f64::consts::TAU * (i % 48) as f64 / 48.0;
                let value = (radians.sin() * level).round() as i16;
                [value, value / 2]
            })
            .collect()
    }

    #[test]
    fn quiet_full_program_uses_only_the_reviewed_makeup_gain() {
        let frames = tone(48_000 * 2, 175.0);
        let path = Scratch::file();
        let bounded = run(&path.0, &frames, 14.0);
        assert!(bounded.before_lufs.unwrap() < -42.0);
        assert_eq!(bounded.applied_gain_db, 14.0);
        assert!(bounded.gain_capped);
        assert_eq!(bounded.loudness_target_met, Some(false));
        assert!(bounded.after_lufs.unwrap() > bounded.before_lufs.unwrap() + 13.9);
        let sufficient = run(&path.0, &frames, 30.0);
        assert_eq!(sufficient.loudness_target_met, Some(true));
        assert!((sufficient.after_lufs.unwrap() + 18.0).abs() < 0.1);
        assert_eq!(sufficient.ceiling_trim_db, 0.0);
        assert!(sufficient.matches(
            frames.len() as u64,
            EpisodeMasteringOptions {
                max_makeup_db: 30.0,
                ..Default::default()
            },
            -18.0,
            -1.0
        ));
        assert_eq!(
            std::fs::metadata(&path.0).unwrap().len(),
            frames.len() as u64 * 4
        );
    }

    #[test]
    fn limiter_keeps_channels_linked_and_guards_intersample_peaks() {
        let mut frames = tone(48_000, 900.0);
        let transient = 12000;
        for (index, value) in [32767, 32767, -32768, -32768, 32767, 32767]
            .into_iter()
            .enumerate()
        {
            frames[transient + index] = [value, value / 2];
        }
        let path = Scratch::file();
        let report = run(&path.0, &frames, 30.0);
        assert!(report.input_full_scale_samples >= 6);
        assert!(report.limiter_samples > 0);
        assert!(report.maximum_limiter_reduction_db > 0.0);
        assert!(report.after_true_peak_dbtp.unwrap() <= report.pcm_ceiling_dbtp);
        let output = std::fs::read(&path.0).unwrap();
        for frame in output.chunks_exact(4).skip(transient).take(6) {
            let a = i32::from(i16::from_le_bytes([frame[0], frame[1]]));
            let b = i32::from(i16::from_le_bytes([frame[2], frame[3]]));
            assert!((a - 2 * b).abs() <= 2);
        }
    }

    #[test]
    fn silence_and_short_audio_do_not_guess_a_loudness_gain() {
        let path = Scratch::file();
        let silent = vec![[0, 0]; 48_000];
        let report = run(&path.0, &silent, 30.0);
        assert_eq!(std::fs::read(&path.0).unwrap(), encode(&silent));
        assert_eq!(report.loudness_target_met, None);
        assert_eq!(report.requested_gain_db, None);
        assert_eq!(report.applied_gain_db, 0.0);

        let short = tone(9600, 32767.0);
        let report = run(&path.0, &short, 30.0);
        assert_eq!(report.before_lufs, None);
        assert_eq!(report.applied_gain_db, 0.0);
        assert!(report.after_true_peak_dbtp.unwrap() <= report.pcm_ceiling_dbtp);
    }

    #[test]
    fn bad_pcm_length_does_not_write_and_cancelled_trim_can_restart() {
        let path = Scratch::file();
        let frames = tone(24_000, 32767.0);
        let original = encode(&frames);
        std::fs::write(&path.0, &original).unwrap();
        let mut analysis = Analysis::default();
        analysis.measure(&frames);
        assert!(
            master(
                &path.0,
                100,
                analysis,
                EpisodeMasteringOptions::default(),
                -18.,
                -1.,
                &mut || false
            )
            .is_err()
        );
        assert_eq!(std::fs::read(&path.0).unwrap(), original);
        let mut calls = 0;
        assert!(
            passes(
                &path.0,
                original.len() as u64,
                0.8,
                None,
                PassOutput::Write,
                (-18., -1.),
                &mut || {
                    calls += 1;
                    calls >= 12
                }
            )
            .unwrap_err()
            .contains("cancelled")
        );
        assert_eq!(
            std::fs::metadata(&path.0).unwrap().len(),
            original.len() as u64
        );
        let expected = run(&path.0, &frames, 24.0);
        assert_eq!(run(&path.0, &frames, 24.0), expected);
    }
}
