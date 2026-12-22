//! Bounded navigation of probable attacks in saved PCM, before mixing.
use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use super::Document;

pub const MAX_SECONDS: u32 = 8;
pub const DEFAULT_SENSITIVITY: f64 = 0.5;
const BASELINE_MS: u32 = 12;
const GAP_MS: u32 = 25;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SeekDirection {
    Next,
    Previous,
    Exact,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Seek {
    pub at: u32,
    pub direction: SeekDirection,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransientRequest {
    pub clip: String,
    pub from: u32,
    pub to: u32,
    pub sensitivity: f64,
    pub seek: Option<Seek>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Transient {
    pub timeline_sample: u32,
    pub source_sample: u32,
    pub channel: usize,
    pub magnitude: f64,
    pub rise: f64,
}

#[derive(Debug, Serialize)]
pub struct Navigation {
    pub at: u32,
    pub direction: SeekDirection,
    pub found: Option<Transient>,
}

#[derive(Debug, Serialize)]
pub struct TransientReport {
    pub clip: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub clip_timeline: [u32; 2],
    pub clip_source: [u32; 2],
    pub from: u32,
    pub to: u32,
    pub sensitivity: f64,
    pub floor_dbfs: f64,
    pub minimum_peak_ratio: f64,
    pub baseline_frames: u32,
    pub minimum_gap_frames: u32,
    pub transients: Vec<Transient>,
    pub navigation: Option<Navigation>,
}

impl Document {
    /// Reports attacks in an absolute sample range inside one saved PCM clip.
    pub fn find_transients(&self, request: &TransientRequest) -> Result<TransientReport, String> {
        if !(0.0..=1.0).contains(&request.sensitivity) {
            return Err("Transient sensitivity must be a number from 0 to 1".into());
        }
        let audio = self
            .audio
            .as_ref()
            .ok_or("Document has no saved PCM clips")?;
        let clip = &audio.clips[audio.clip_index(&request.clip)?];
        let rate = audio.sample_rate;
        let len = request
            .to
            .checked_sub(request.from)
            .filter(|&count| count > 0 && count <= rate * MAX_SECONDS)
            .ok_or("Choose a nonempty transient window of at most eight seconds")?;
        if request.from < clip.start || request.to > clip.end() {
            return Err(format!(
                "Transient window must stay within the clip's saved trim [{}..{})",
                clip.start,
                clip.end()
            ));
        }
        if request
            .seek
            .as_ref()
            .is_some_and(|seek| !(request.from..=request.to).contains(&seek.at))
        {
            return Err(
                "Transient navigation anchor must be within the reviewed window or at its end"
                    .into(),
            );
        }
        let wave = self
            .audio_assets
            .0
            .get(&clip.asset)
            .ok_or("Missing embedded PCM source")?;
        let source_start = clip.offset + (request.from - clip.start);
        let source_end = source_start + len;
        let baseline_frames = (rate * BASELINE_MS).div_ceil(1000);
        let gap_frames = (rate * GAP_MS).div_ceil(1000);
        let scan_start = source_start.saturating_sub(baseline_frames + gap_frames);
        let floor_dbfs = -30.0 - request.sensitivity * 30.0;
        let floor = 10.0_f64.powf(floor_dbfs / 20.0);
        let ratio = 2.75 - request.sensitivity * 1.5;
        let mut peaks = VecDeque::<(u32, f64)>::new();
        let mut last_candidate = None;
        let mut transients = Vec::new();
        let depth = wave.format.depth;
        let bytes = wave.samples(scan_start, source_end - scan_start);
        let decode = depth.decoder();
        for (index, frame) in bytes.chunks_exact(wave.format.stride()).enumerate() {
            let position = scan_start + index as u32;
            let mut peak = 0.0;
            let mut channel = 0;
            for (index, sample) in frame.chunks_exact(depth.sample_bytes()).enumerate() {
                let magnitude = decode(sample).abs();
                if magnitude > peak {
                    peak = magnitude;
                    channel = index;
                }
            }
            while peaks
                .front()
                .is_some_and(|&(sample, _)| position - sample > baseline_frames)
            {
                peaks.pop_front();
            }
            let baseline = peaks.front().map_or(0.0, |&(_, value)| value);
            let rise = peak - baseline;
            if peak >= floor && rise >= floor * 0.5 && peak >= baseline * ratio {
                let separated = last_candidate.is_none_or(|last| position - last >= gap_frames);
                if position >= source_start && separated {
                    transients.push(Transient {
                        timeline_sample: request.from + (position - source_start),
                        source_sample: position,
                        channel,
                        magnitude: peak,
                        rise,
                    });
                }
                // Successive candidates inside a single attack move the refractory
                // cursor even when a result is suppressed. This bounds the
                // context independently of where the review started.
                last_candidate = Some(position);
            }
            while peaks.back().is_some_and(|&(_, value)| value <= peak) {
                peaks.pop_back();
            }
            peaks.push_back((position, peak));
        }

        let navigation = request.seek.as_ref().map(|seek| {
            let found = match seek.direction {
                SeekDirection::Next => transients.iter().find(|hit| hit.timeline_sample > seek.at),
                SeekDirection::Previous => {
                    transients.iter().rfind(|hit| hit.timeline_sample < seek.at)
                }
                SeekDirection::Exact => {
                    transients.iter().find(|hit| hit.timeline_sample == seek.at)
                }
            }
            .copied();
            Navigation {
                at: seek.at,
                direction: seek.direction,
                found,
            }
        });
        Ok(TransientReport {
            clip: clip.id.clone(),
            sample_rate: rate,
            channels: clip.channels,
            clip_timeline: [clip.start, clip.end()],
            clip_source: [clip.offset, clip.offset + clip.length],
            from: request.from,
            to: request.to,
            sensitivity: request.sensitivity,
            floor_dbfs,
            minimum_peak_ratio: ratio,
            baseline_frames,
            minimum_gap_frames: gap_frames,
            transients,
            navigation,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{
        WavDepth, WavPlacement,
        wav::{Format, header},
    };
    use serde_json::json;

    fn project(
        rate: u32,
        channels: u16,
        frames: u32,
        signal: impl Fn(u32, u16) -> f32,
    ) -> Document {
        let mut wav = header(Format {
            sample_rate: rate,
            channels,
            frames,
            depth: WavDepth::Float32,
        });
        for frame in 0..frames {
            for channel in 0..channels {
                wav.extend(signal(frame, channel).to_le_bytes());
            }
        }
        let mut doc = Document::new(24, 24).unwrap();
        doc.apply_wav(WavPlacement::new(&wav, "recording", 0).unwrap())
            .unwrap();
        doc
    }

    fn request(from: u32, to: u32) -> TransientRequest {
        TransientRequest {
            clip: "recording".into(),
            from,
            to,
            sensitivity: DEFAULT_SENSITIVITY,
            seek: None,
        }
    }

    #[test]
    fn finds_independent_stereo_attacks_and_seeks_strictly() {
        let doc = project(48000, 2, 9600, |frame, channel| match (frame, channel) {
            (300, 0) => 0.3,
            (2200, 1) => -0.5,
            (4600, 0) => 0.25,
            (4600, 1) => -0.25,
            (8000, 0) => 0.004,
            _ => 0.0002,
        });
        let before = doc.inspect();
        let mut options = request(0, 9600);
        let hits = doc.find_transients(&options).unwrap().transients;
        assert_eq!(
            hits.iter()
                .map(|hit| (hit.timeline_sample, hit.channel))
                .collect::<Vec<_>>(),
            [(300, 0), (2200, 1), (4600, 0)]
        );
        for (direction, expected) in [
            (SeekDirection::Next, 4600),
            (SeekDirection::Previous, 300),
            (SeekDirection::Exact, 2200),
        ] {
            options.seek = Some(Seek {
                at: 2200,
                direction,
            });
            let hit = doc
                .find_transients(&options)
                .unwrap()
                .navigation
                .unwrap()
                .found
                .unwrap();
            assert_eq!(hit.timeline_sample, expected);
            assert_eq!(hit.source_sample, expected);
        }
        options.seek = Some(Seek {
            at: 9600,
            direction: SeekDirection::Next,
        });
        assert!(
            doc.find_transients(&options)
                .unwrap()
                .navigation
                .unwrap()
                .found
                .is_none()
        );
        options.sensitivity = 1.0;
        assert_eq!(
            doc.find_transients(&options)
                .unwrap()
                .transients
                .last()
                .unwrap()
                .source_sample,
            8000
        );
        assert_eq!(doc.inspect(), before);
    }

    #[test]
    fn preserves_trimmed_source_mapping_and_does_not_invent_attacks_at_window_edges() {
        let mut doc = project(44100, 1, 9600, |frame, _| {
            if [300, 2200, 4600].contains(&frame) {
                0.5
            } else {
                0.0
            }
        });
        doc.edit(&[
            json!({"op":"move_clip","id":"recording","start":500}),
            json!({"op":"trim_clip","id":"recording","start":1500,"end":9500}),
            json!({"op":"move_clip","id":"recording","start":100}),
        ])
        .unwrap();
        let report = doc.find_transients(&request(100, 8100)).unwrap();
        assert_eq!(report.clip_source, [1000, 9000]);
        assert_eq!(report.clip_timeline, [100, 8100]);
        let samples = report
            .transients
            .iter()
            .map(|hit| (hit.source_sample, hit.timeline_sample))
            .collect::<Vec<_>>();
        assert_eq!(samples, [(2200, 1300), (4600, 3700)]);
        let smaller = doc.find_transients(&request(1301, 3701)).unwrap();
        assert_eq!(smaller.transients, report.transients[1..]);
        assert!(doc.find_transients(&request(99, 1300)).is_err());

        let sustained = project(
            44100,
            1,
            4800,
            |frame, _| if frame >= 300 { 0.4 } else { 0.0 },
        );
        assert!(
            sustained
                .find_transients(&request(600, 4600))
                .unwrap()
                .transients
                .is_empty()
        );
        let silence = project(48000, 2, 9600, |_, _| 0.0);
        assert!(
            silence
                .find_transients(&request(0, 9600))
                .unwrap()
                .transients
                .is_empty()
        );
    }
}
