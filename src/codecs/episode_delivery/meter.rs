use std::io::{ErrorKind, Read};

use serde::Serialize;

use crate::{audio::meter::Meter, episode::audio::MixSettings};

#[derive(Debug, Serialize)]
pub struct DeliveryAudioWarning {
    pub id: &'static str,
    pub detail: String,
}

#[derive(Debug, Serialize)]
pub struct DeliveryAudioMeter {
    pub status: &'static str,
    pub measured_samples: Option<u64>,
    pub excluded_padding_samples: Option<u64>,
    pub integrated_lufs: Option<f64>,
    pub sample_peak_dbfs: Option<f64>,
    pub true_peak_dbtp: Option<f64>,
    pub target_lufs: Option<f64>,
    pub target_true_peak_dbtp: Option<f64>,
    pub loudness_delta_lu: Option<f64>,
    pub warnings: Vec<DeliveryAudioWarning>,
}

impl DeliveryAudioMeter {
    fn new(targets: Option<&MixSettings>) -> Self {
        Self {
            status: "unavailable",
            measured_samples: None,
            excluded_padding_samples: None,
            integrated_lufs: None,
            sample_peak_dbfs: None,
            true_peak_dbtp: None,
            target_lufs: targets.map(|target| target.target_lufs),
            target_true_peak_dbtp: targets.map(|target| target.target_true_peak_dbtp),
            loudness_delta_lu: None,
            warnings: Vec::new(),
        }
    }

    pub(crate) fn unavailable(targets: Option<&MixSettings>, reason: impl Into<String>) -> Self {
        let mut report = Self::new(targets);
        report.warn("audio_meter_unavailable", reason);
        report
    }

    fn warn(&mut self, id: &'static str, detail: impl Into<String>) {
        self.warnings.push(DeliveryAudioWarning {
            id,
            detail: detail.into(),
        });
    }
}

pub(super) fn measure_pcm(
    mut input: impl Read,
    approved: u64,
    decoded: Option<u64>,
    targets: Option<&MixSettings>,
) -> Result<DeliveryAudioMeter, String> {
    let mut frames = 0;
    let mut meter = Meter::default();
    let mut buffer = [0u8; 32 * 1024];
    let mut tail = 0;
    loop {
        let amount = match input.read(&mut buffer[tail..]) {
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            other => other.map_err(super::io_error)?,
        };
        if amount == 0 {
            break;
        }
        let size = amount + tail;
        let mut chunks = buffer[..size].chunks_exact(8);
        for sample in &mut chunks {
            if frames >= approved + 1023 {
                return Err(
                    "Decoded audio exceeds the approved length and one AAC packet of padding"
                        .into(),
                );
            }
            if frames < approved {
                let left = f32::from_le_bytes(sample[..4].try_into().expect("left f32 sample"));
                let right = f32::from_le_bytes(sample[4..].try_into().expect("right f32 sample"));
                if !left.is_finite() || !right.is_finite() {
                    return Err("Decoded audio contains a non-finite sample".into());
                }
                meter.frame([f64::from(left), f64::from(right)], 0);
            }
            frames += 1;
        }
        tail = chunks.remainder().len();
        buffer.copy_within(size - tail..size, 0);
    }
    if tail != 0 || frames < approved || decoded.is_some_and(|expected| expected != frames) {
        return Err("Decoded audio length does not match the checked AAC clock".into());
    }

    let mut report = DeliveryAudioMeter::new(targets);
    let measured = meter.report(
        report.target_lufs.unwrap_or(0.0),
        report.target_true_peak_dbtp.unwrap_or(0.0),
    );
    report.status = if measured.sample_peak_dbfs.is_none() {
        "silent"
    } else {
        "measured"
    };
    report.measured_samples = Some(approved);
    report.excluded_padding_samples = Some(frames - approved);
    report.integrated_lufs = measured.integrated_lufs;
    report.sample_peak_dbfs = measured.sample_peak_dbfs;
    report.true_peak_dbtp = measured.true_peak_dbtp;
    if report.status == "silent" {
        report.warn("audio_silent", "The encoded master is digitally silent.");
    } else if report.integrated_lufs.is_none() {
        report.warn("integrated_loudness_unavailable", "The encoded master has a signal but no integrated reading above the loudness gate, or is shorter than 400 ms.");
    }
    if let Some((actual, target)) = report.integrated_lufs.zip(report.target_lufs) {
        let delta = actual - target;
        report.loudness_delta_lu = Some(delta);
        if delta.abs() > 1.0 {
            report.warn("loudness_outside_reference",
                format!("The encoded master measures {actual:.1} LUFS, {delta:+.1} LU from the {target:.1} LUFS reference."));
        }
    }
    if let Some((actual, target)) = report.true_peak_dbtp.zip(report.target_true_peak_dbtp)
        && actual > target
    {
        report.warn("true_peak_above_reference",
            format!("The encoded master peaks at {actual:.1} dBTP, above the {target:.1} dBTP reference. To retry, queue a new MP4 filename with mastering enabled and more AAC headroom (--aac-headroom-db 0.5 to 6), then verify the new output. If the limit is already selected, lower the mix true-peak target and review the new revision."));
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stereo(samples: impl IntoIterator<Item = f32>) -> Vec<u8> {
        samples
            .into_iter()
            .flat_map(|sample| {
                let bytes = sample.to_le_bytes();
                bytes.into_iter().chain(bytes)
            })
            .collect()
    }

    #[test]
    fn encoded_meter_excludes_padding_and_distinguishes_silence_from_below_gate() {
        let frames = 24_000;
        let padded = stereo((0..frames).map(|_| 0.).chain([0.99; 19]));
        let report = measure_pcm(padded.as_slice(), frames, Some(frames + 19), None).unwrap();
        assert_eq!(report.status, "silent");
        assert_eq!(report.measured_samples, Some(frames));
        assert_eq!(report.excluded_padding_samples, Some(19));
        assert_eq!(report.true_peak_dbtp, None);
        assert_eq!(report.warnings[0].id, "audio_silent");
        let faint = stereo((0..frames).map(|i| 1e-7 * (i as f32 * 0.15).sin()));
        let report = measure_pcm(faint.as_slice(), frames, None, None).unwrap();
        assert_eq!(report.status, "measured");
        assert!(report.true_peak_dbtp.is_some());
        assert_eq!(report.integrated_lufs, None);
        assert_eq!(report.warnings[0].id, "integrated_loudness_unavailable");
    }

    #[test]
    fn encoded_meter_rejects_incomplete_and_excess_streams_and_nonfinite_samples() {
        assert!(measure_pcm(stereo([0.; 3]).as_slice(), 4, None, None).is_err());
        assert!(measure_pcm(&[0u8; 9][..], 1, None, None).is_err());
        assert!(measure_pcm(stereo([0.; 1025]).as_slice(), 1, None, None).is_err());
        assert!(measure_pcm(stereo([0.; 3]).as_slice(), 1, Some(2), None).is_err());
        assert!(measure_pcm(stereo([f32::NAN]).as_slice(), 1, None, None).is_err());
    }

    #[test]
    fn encoded_meter_reports_signed_delta_and_peak_warnings_independently() {
        let signal =
            stereo((0..48_000).map(|i| 0.91 * (i as f32 * std::f32::consts::TAU / 48.).sin()));
        let targets = MixSettings {
            target_lufs: -18.,
            target_true_peak_dbtp: -1.,
            ..MixSettings::default()
        };
        let report = measure_pcm(signal.as_slice(), 48_000, None, Some(&targets)).unwrap();
        assert!(report.loudness_delta_lu.unwrap() > 1.);
        assert!(report.true_peak_dbtp.unwrap() > -1.);
        assert!(
            report
                .warnings
                .iter()
                .any(|row| row.id == "loudness_outside_reference")
        );
        assert!(
            report
                .warnings
                .iter()
                .any(|row| row.id == "true_peak_above_reference")
        );
        let no_targets = measure_pcm(signal.as_slice(), 48_000, None, None).unwrap();
        assert_eq!(no_targets.loudness_delta_lu, None);
        assert!(no_targets.warnings.is_empty());
        assert_eq!(no_targets.integrated_lufs, report.integrated_lufs);
    }
}
