//! Bounded integer-sample alignment of two saved PCM clips.
use std::f64::consts::TAU;

use serde::{Deserialize, Serialize};

use super::{AUDIO_MAX_END, Document, Wave};

pub(super) const MIN_MATCH: f64 = 0.8;
pub(super) const MIN_MARGIN: f64 = 0.06;
const MIN_RMS: f64 = 0.0001;
pub(super) const SAMPLE_TIE: f64 = 0.000_000_01;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SyncRequest {
    pub target: String,
    pub reference: String,
    pub from: u32,
    pub to: u32,
    #[serde(default)]
    pub anchor: u32,
    pub length: u32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SyncEdit {
    request: SyncRequest,
    at: u32,
}

#[derive(Debug, Serialize)]
pub struct MatchPeak {
    pub start: u32,
    pub correlation: f64,
}

#[derive(Debug, Serialize)]
pub struct SyncReport {
    pub target: String,
    pub reference: String,
    pub sample_rate: u32,
    pub current_start: u32,
    pub searched_from: u32,
    pub searched_to: u32,
    pub comparison_offset: u32,
    pub comparison_frames: u32,
    pub best: MatchPeak,
    pub second: Option<MatchPeak>,
    pub distinct_separation_frames: u32,
    pub delta_samples: i64,
    pub can_apply: bool,
    pub reason: Option<&'static str>,
}

impl Document {
    /// Estimates a move by correlating the dry, trimmed mono-folded sources.
    pub fn preview_waveform_sync(&self, request: &SyncRequest) -> Result<SyncReport, String> {
        let audio = self.audio.as_ref().ok_or("Document has no Audio clips")?;
        if request.target == request.reference {
            return Err("Choose two different Audio clips to synchronize".into());
        }
        let target = &audio.clips[audio.clip_index(&request.target)?];
        let reference = &audio.clips[audio.clip_index(&request.reference)?];
        // Read live saved lock state, including Video track locks.
        target.require_unlocked()?;
        target.require_unlinked()?;
        let route_locked = self
            .audio_mix_routes()?
            .iter()
            .any(|route| route.locked && route.members.contains(&target.id.as_str()));
        if route_locked {
            return Err("The target Audio track is locked".into());
        }
        if target.retime_source.is_some() {
            return Err(
                "The target is a retimed soundtrack; select an original recorder clip".into(),
            );
        }
        let rate = audio.sample_rate;
        request
            .to
            .checked_sub(request.from)
            .filter(|n| *n >= 2 && *n <= 4 * rate && request.to <= AUDIO_MAX_END)
            .ok_or("Specify an increasing target start range of 2 samples to 4 seconds")?;
        if !(rate / 8..=2 * rate).contains(&request.length) {
            return Err("Compare between one eighth of a second and two seconds of audio".into());
        }
        let until = request
            .anchor
            .checked_add(request.length)
            .filter(|end| *end <= target.length)
            .ok_or("The comparison window extends outside the target clip's trim")?;
        // Only consider complete comparisons contained in the reference trim, and
        // placements that can still hold the target's whole existing duration.
        let first = request
            .from
            .max(reference.start.saturating_sub(request.anchor));
        let stop = reference
            .end()
            .checked_sub(until)
            .map(|end| {
                (end + 1)
                    .min(request.to)
                    .min(AUDIO_MAX_END - target.length + 1)
            })
            .filter(|end| end.saturating_sub(first) >= 2)
            .ok_or(
                "The search contains fewer than two complete placements within the reference trim",
            )?;
        let distance = rate.div_ceil(500);
        if stop - first <= distance {
            return Err(
                "Widen the candidate range to more than 2 ms so a distinct match can be checked"
                    .into(),
            );
        }
        let wave = |id| {
            self.audio_assets
                .0
                .get(id)
                .ok_or("Missing embedded WAV source")
        };
        let needle = mono(
            wave(&target.asset)?,
            target.offset + request.anchor,
            request.length,
        );
        let haystack_start = reference.offset + (first + request.anchor - reference.start);
        let haystack = mono(
            wave(&reference.asset)?,
            haystack_start,
            request.length + stop - first - 1,
        );
        let scores = normalized_scores(needle, haystack)?;
        let (index, correlation) = strongest(scores.iter().copied().enumerate())
            .ok_or("The reference has no comparison window with enough audible variation")?;
        let distant = distance as usize;
        let second = strongest(
            scores
                .iter()
                .copied()
                .enumerate()
                .filter(|(i, _)| i.abs_diff(index) >= distant),
        );
        let tied = scores
            .iter()
            .enumerate()
            .any(|(other, value)| other != index && correlation - value <= SAMPLE_TIE);
        let start = first + index as u32;
        let reason = if correlation < MIN_MATCH {
            Some("Weak or polarity-inverted match. Choose another reference or comparison window.")
        } else if tied || second.is_some_and(|(_, competing)| correlation - competing < MIN_MARGIN)
        {
            Some(
                "Ambiguous or repeated match. Refine the search interval or choose a different comparison window.",
            )
        } else if second.is_none() {
            Some(
                "The reference has no distinct audible comparison outside the best peak. Widen the search.",
            )
        } else if start == target.start {
            Some("The target is already aligned at this sample.")
        } else {
            None
        };
        Ok(SyncReport {
            target: target.id.clone(),
            reference: reference.id.clone(),
            sample_rate: rate,
            current_start: target.start,
            searched_from: first,
            searched_to: stop,
            comparison_offset: request.anchor,
            comparison_frames: request.length,
            best: MatchPeak { start, correlation },
            second: second.map(|(i, correlation)| MatchPeak {
                start: first + i as u32,
                correlation,
            }),
            distinct_separation_frames: distance,
            delta_samples: i64::from(start) - i64::from(target.start),
            can_apply: reason.is_none(),
            reason,
        })
    }

    pub(crate) fn apply_waveform_sync(&mut self, edit: &SyncEdit) -> Result<(), String> {
        let plan = self.preview_waveform_sync(&edit.request)?;
        if let Some(reason) = plan.reason {
            return Err(reason.into());
        }
        if plan.best.start != edit.at {
            return Err(format!(
                "The reviewed start sample {} does not equal the computed start sample {}",
                edit.at, plan.best.start
            ));
        }
        self.move_clip(&plan.target, plan.best.start)
    }
}

fn mono(source: &Wave, offset: u32, frames: u32) -> Vec<f64> {
    let depth = source.format.depth;
    let size = depth.sample_bytes();
    let decode = depth.decoder();
    source
        .samples(offset, frames)
        .chunks_exact(source.format.stride())
        .map(|frame| {
            if source.format.channels == 1 {
                decode(frame)
            } else {
                (decode(frame) + decode(&frame[size..])) * 0.5
            }
        })
        .collect()
}

pub(super) fn strongest(iter: impl Iterator<Item = (usize, f64)>) -> Option<(usize, f64)> {
    // A scan with strict greater-than keeps the earliest exact tie.
    iter.filter(|(_, score)| score.is_finite())
        .fold(None, |best, entry| {
            if best.is_none_or(|(_, score)| entry.1 > score) {
                Some(entry)
            } else {
                best
            }
        })
}

pub(super) fn center(samples: &mut [f64]) {
    let mean = samples.iter().sum::<f64>() / samples.len() as f64;
    for sample in samples {
        *sample -= mean;
    }
}

pub(super) fn normalized_scores(
    mut needle: Vec<f64>,
    mut haystack: Vec<f64>,
) -> Result<Vec<f64>, String> {
    center(&mut needle);
    center(&mut haystack);
    let n = needle.len();
    let min_energy = n as f64 * MIN_RMS * MIN_RMS;
    let needle_energy = needle.iter().map(|sample| sample * sample).sum::<f64>();
    if needle_energy < min_energy {
        return Err("The target window is silent, nearly constant, or cancels when its channels are combined".into());
    }
    let count = haystack.len() - n + 1;
    let size = (haystack.len() + n - 1).next_power_of_two();
    // Input limits bound this to 524288 complex entries in each buffer.
    let mut left = vec![[0., 0.]; size];
    let mut right = vec![[0., 0.]; size];
    for (bin, value) in left.iter_mut().zip(needle.into_iter().rev()) {
        bin[0] = value;
    }
    let mut moments = Vec::with_capacity(haystack.len() + 1);
    let mut sum = 0.;
    let mut squares = 0.;
    moments.push((sum, squares));
    for (bin, value) in right.iter_mut().zip(haystack) {
        bin[0] = value;
        sum += value;
        squares += value * value;
        moments.push((sum, squares));
    }
    fft(&mut left, false);
    fft(&mut right, false);
    for (bin, pair) in left.iter_mut().zip(right) {
        *bin = multiply(*bin, pair);
    }
    fft(&mut left, true);
    Ok((0..count)
        .map(|i| {
            let sum = moments[i + n].0 - moments[i].0;
            let squares = moments[i + n].1 - moments[i].1;
            let energy = squares - sum * sum / n as f64;
            if energy < min_energy {
                return f64::NEG_INFINITY;
            }
            (left[i + n - 1][0] / (size as f64 * (needle_energy * energy).sqrt())).clamp(-1., 1.)
        })
        .collect())
}

fn multiply(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] * b[0] - a[1] * b[1], a[0] * b[1] + a[1] * b[0]]
}

/// Iterative radix-two transform. The inverse is unscaled.
fn fft(values: &mut [[f64; 2]], inverse: bool) {
    let n = values.len();
    let bits = n.trailing_zeros();
    for i in 0..n {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if j > i {
            values.swap(i, j);
        }
    }
    let sign = if inverse { 1. } else { -1. };
    for stage in 1..=bits {
        let width = 1 << stage;
        let (sin, cos) = (sign * TAU / width as f64).sin_cos();
        let step = [cos, sin];
        for segment in values.chunks_exact_mut(width) {
            let (low, high) = segment.split_at_mut(width / 2);
            let mut angle = [1., 0.];
            for (a, b) in low.iter_mut().zip(high) {
                let rotated = multiply(*b, angle);
                *b = [a[0] - rotated[0], a[1] - rotated[1]];
                *a = [a[0] + rotated[0], a[1] + rotated[1]];
                angle = multiply(angle, step);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::audio::{Format, WavDepth, WavPlacement, header};

    fn random_samples(length: usize) -> Vec<i16> {
        let mut state = 195_u32;
        (0..length)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((state >> 16) as i16) / 3
            })
            .collect()
    }

    fn place(doc: &mut Document, id: &str, rate: u32, start: u32, samples: &[i16], stereo: bool) {
        let mut source = header(Format {
            sample_rate: rate,
            channels: if stereo { 2 } else { 1 },
            frames: samples.len() as u32,
            depth: WavDepth::Pcm16,
        });
        for sample in samples {
            source.extend(sample.to_le_bytes());
            if stereo {
                source.extend((sample / 2).to_le_bytes());
            }
        }
        doc.apply_wav(WavPlacement::new(&source, id, start).unwrap())
            .unwrap();
    }

    fn request(reference: &str) -> SyncRequest {
        SyncRequest {
            target: "take".into(),
            reference: reference.into(),
            from: 1500,
            to: 22000,
            anchor: 211,
            length: 9600,
        }
    }

    #[test]
    fn fft_matches_independent_direct_correlation() {
        let values = random_samples(183)
            .into_iter()
            .map(f64::from)
            .collect::<Vec<_>>();
        let mut needle = values[76..117].to_vec();
        let scores = normalized_scores(needle.clone(), values.clone()).unwrap();
        center(&mut needle);
        let power = |data: &[f64]| data.iter().map(|sample| sample * sample).sum::<f64>();
        let p = power(&needle);
        for (i, score) in scores.iter().enumerate() {
            let mut direct = values[i..i + needle.len()].to_vec();
            center(&mut direct);
            let product = needle.iter().zip(&direct).map(|(a, b)| a * b).sum::<f64>();
            let expected = product / (p * power(&direct)).sqrt();
            assert!(
                (score - expected).abs() < 1e-12,
                "{i}: {score} vs {expected}"
            );
        }
    }

    #[test]
    fn trim_anchor_and_mixed_channels_recover_exact_lag_at_both_rates() {
        for rate in [44100, 48000] {
            let mut doc = Document::new(64, 64).unwrap();
            let raw = random_samples(42000);
            place(&mut doc, "guide", rate, 721, &raw, true);
            place(&mut doc, "take", rate, 20000, &raw[7321..25000], false);
            doc.trim_clip("guide", 743, 40000).unwrap();
            doc.trim_clip("take", 20309, 33631).unwrap();
            doc.edit(&[json!({"op":"set_clip","id":"take","gain_db":-3.0})])
                .unwrap();
            let baseline = doc.inspect();
            let saved_clip = &baseline["audio"]["clips"][1];
            let edit = request("guide");
            let matched = doc.preview_waveform_sync(&edit).unwrap();
            let expected = 721 + 7321 + 309;
            assert!(matched.can_apply, "{matched:?}");
            assert_eq!(matched.best.start, expected);
            assert!(matched.best.correlation > 0.999_999);
            assert_eq!(doc.inspect(), baseline);
            let mut wrong = SyncEdit {
                request: edit,
                at: expected + 1,
            };
            assert!(
                doc.apply_waveform_sync(&wrong)
                    .unwrap_err()
                    .contains("reviewed start")
            );
            assert_eq!(doc.inspect(), baseline);
            wrong.at = expected;
            doc.apply_waveform_sync(&wrong).unwrap();
            let mut observed = doc.inspect()["audio"]["clips"][1].clone();
            assert_eq!(observed["start"], expected);
            observed["start"] = saved_clip["start"].clone();
            assert_eq!(&observed, saved_clip);
            assert_eq!(
                doc.inspect()["audio"]["clips"][0],
                baseline["audio"]["clips"][0]
            );
        }
    }

    #[test]
    fn silence_periodicity_and_linked_or_locked_target_are_refused() {
        let mut doc = Document::new(64, 64).unwrap();
        let raw = random_samples(12000);
        let repeated = raw.repeat(3);
        place(&mut doc, "repeat", 48000, 0, &repeated, false);
        place(&mut doc, "take", 48000, 10, &raw, false);
        place(&mut doc, "silent", 48000, 0, &vec![150; 36000], false);
        let wide = SyncRequest {
            to: 30000,
            ..request("repeat")
        };
        let plan = doc.preview_waveform_sync(&wide).unwrap();
        assert!(!plan.can_apply);
        assert!(plan.reason.unwrap().contains("Ambiguous"));
        assert!((plan.best.correlation - plan.second.unwrap().correlation).abs() < 1e-8);
        assert!(
            doc.preview_waveform_sync(&request("silent"))
                .unwrap_err()
                .contains("reference")
        );
        let silent_target = SyncRequest {
            target: "silent".into(),
            ..request("repeat")
        };
        assert!(
            doc.preview_waveform_sync(&silent_target)
                .unwrap_err()
                .contains("target window is silent")
        );
        let take = &mut doc.audio.as_mut().unwrap().clips[1];
        take.locked = true;
        assert!(
            doc.preview_waveform_sync(&request("repeat"))
                .unwrap_err()
                .contains("locked")
        );
        let take = &mut doc.audio.as_mut().unwrap().clips[1];
        take.locked = false;
        take.linked_layer = Some("picture".into());
        assert!(
            doc.preview_waveform_sync(&request("repeat"))
                .unwrap_err()
                .contains("linked")
        );
    }
}
