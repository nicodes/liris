use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    SEQUENCE_MAX_FRAMES, SEQUENCE_MIN_FRAMES, Sequence, deserialize_frames, serialize_frames,
};
use crate::timeline::LayerSpan;

const UNITS: u32 = 10_000;
const MAX_CONFORMED_FRAMES: usize = SEQUENCE_MAX_FRAMES;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum DurationPolicy {
    #[default]
    RoundUp,
    WholeFrames,
}

impl DurationPolicy {
    fn is_default(&self) -> bool {
        *self == Self::RoundUp
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Retime {
    /// Source endpoints in ten-thousandths of an original frame.
    pub(crate) source_in: u32,
    pub(crate) source_out: u32,
    rate: u32,
    pub(crate) reverse: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) preserve_pitch: bool,
    #[serde(default, skip_serializing_if = "DurationPolicy::is_default")]
    pub(crate) duration: DurationPolicy,
    #[serde(
        serialize_with = "serialize_frames",
        deserialize_with = "deserialize_frames"
    )]
    source: Arc<Vec<String>>,
}

impl Retime {
    pub(crate) fn rate(&self) -> f64 {
        f64::from(self.rate) / 100.0
    }

    pub(crate) fn playback_ratio(&self) -> f64 {
        f64::from(self.rate) / f64::from(UNITS)
    }

    pub(crate) fn source_range(&self) -> (f64, f64) {
        (
            f64::from(self.source_in) / f64::from(UNITS),
            f64::from(self.source_out) / f64::from(UNITS),
        )
    }

    pub(super) fn references(&self) -> impl Iterator<Item = &str> {
        self.source.iter().map(String::as_str)
    }

    pub(super) fn source_frames(&self) -> usize {
        self.source.len()
    }

    fn count(&self) -> u32 {
        let source = self.source_out - self.source_in;
        match self.duration {
            DurationPolicy::RoundUp => source.div_ceil(self.rate),
            DurationPolicy::WholeFrames => (source / self.rate).max(1),
        }
    }

    pub(crate) fn minimum_frame_adjusted(&self) -> bool {
        self.duration == DurationPolicy::WholeFrames && self.source_out - self.source_in < self.rate
    }

    pub(super) fn source_ordinal(&self, frame: u32) -> usize {
        let traveled = frame * self.rate;
        let position = if self.reverse {
            self.source_out - 1 - traveled
        } else {
            self.source_in + traveled
        };
        (position / UNITS) as usize
    }

    pub(super) fn original_frames(&self) -> &[String] {
        &self.source
    }

    fn frame_at(&self, frame: u32) -> &String {
        &self.source[self.source_ordinal(frame)]
    }

    pub(super) fn validate(&self, conformed: &[String]) -> Result<(), String> {
        if !(100..=100_000).contains(&self.rate)
            || (self.preserve_pitch && !(UNITS / 2..=UNITS * 2).contains(&self.rate))
            || !(SEQUENCE_MIN_FRAMES..=SEQUENCE_MAX_FRAMES).contains(&self.source.len())
            || self.source_in >= self.source_out
            || self.source_out > self.source.len() as u32 * UNITS
            || self.count() as usize != conformed.len()
            || conformed
                .iter()
                .enumerate()
                .any(|(index, asset)| self.frame_at(index as u32) != asset)
        {
            return Err("invalid stored clip speed or frame mapping".into());
        }
        Ok(())
    }

    pub(super) fn selected_range(
        &self,
        sequence: &Sequence,
        span: LayerSpan,
    ) -> Result<(u32, u32), String> {
        sequence.contains(span)?;
        let from = u32::try_from(i64::from(span.start) - sequence.start)
            .map_err(|_| "clip source position overflows")?;
        let to = u32::try_from(i64::from(span.end) - sequence.start)
            .map_err(|_| "clip source position overflows")?;
        let width = self.source_out - self.source_in;
        let a = (from * self.rate).min(width);
        let b = if to == self.count() {
            width
        } else {
            (to * self.rate).min(width)
        };
        Ok(if self.reverse {
            (self.source_out - b, self.source_out - a)
        } else {
            (self.source_in + a, self.source_in + b)
        })
    }
}

impl Sequence {
    pub(crate) fn playback_info(&self, span: LayerSpan) -> Result<Option<Value>, String> {
        self.retime
            .as_ref()
            .map(|retime| {
                let (source_in, source_out) = retime.selected_range(self, span)?;
                let mut info = json!({"rate":retime.rate(),"reverse":retime.reverse,
                    "source_in": f64::from(source_in)/f64::from(UNITS),
                    "source_out": f64::from(source_out)/f64::from(UNITS)});
                if retime.preserve_pitch {
                    info["preserve_pitch"] = json!(true);
                }
                if retime.duration == DurationPolicy::WholeFrames {
                    let width = f64::from(source_out - source_in);
                    let output_frames = span.end - span.start;
                    info["duration"] = json!(retime.duration);
                    info["timing"] = json!({
                        "requested_rate": retime.rate(),
                        "requested_frames": width / f64::from(retime.rate),
                        "output_frames": output_frames,
                        "source_in": info["source_in"],
                        "source_out": info["source_out"],
                        "minimum_frame_adjusted": retime.minimum_frame_adjusted(),
                        "applied_rate": if retime.minimum_frame_adjusted() {
                            width / f64::from(UNITS) / f64::from(output_frames) * 100.0
                        } else {
                            retime.rate()
                        },
                    });
                }
                Ok(info)
            })
            .transpose()
    }

    pub(crate) fn retimed(
        &self,
        span: LayerSpan,
        rate: f64,
        reverse: bool,
        preserve_pitch: bool,
        duration: DurationPolicy,
    ) -> Result<Self, String> {
        if !rate.is_finite()
            || !(1.0..=1000.0).contains(&rate)
            || (rate * 100.0 - (rate * 100.0).round()).abs() > 1e-7
        {
            return Err("clip speed must be 1–1000 percent with at most two decimal places".into());
        }
        if preserve_pitch && !(50.0..=200.0).contains(&rate) {
            return Err("preserving pitch requires a clip speed of 50–200 percent".into());
        }
        let (source_in, source_out, source) = if let Some(prior) = &self.retime {
            let (source_in, source_out) = prior.selected_range(self, span)?;
            (source_in, source_out, Arc::clone(&prior.source))
        } else {
            self.contains(span)?;
            (
                ((i64::from(span.start) - self.start) as u32) * UNITS,
                ((i64::from(span.end) - self.start) as u32) * UNITS,
                Arc::clone(&self.frames),
            )
        };
        let retime = Retime {
            source_in,
            source_out,
            source,
            reverse,
            preserve_pitch,
            duration,
            rate: (rate * 100.0).round() as u32,
        };
        let count = retime.count();
        if count as usize > MAX_CONFORMED_FRAMES {
            return Err(format!(
                "retimed clip would exceed {MAX_CONFORMED_FRAMES} timeline frames"
            ));
        }
        Ok(Self {
            start: i64::from(span.start),
            frames: Arc::new(
                (0..count)
                    .map(|index| retime.frame_at(index).clone())
                    .collect(),
            ),
            retime: Some(retime),
            frame_hold: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clips_sample_fractional_rates_and_keep_source_offsets_after_a_trim() {
        let source = Sequence {
            start: -1,
            frames: Arc::new((0..24).map(|index| index.to_string()).collect()),
            retime: None,
            frame_hold: None,
        };
        let span = LayerSpan { start: 3, end: 15 };
        let fast = source
            .retimed(span, 125.0, false, false, DurationPolicy::RoundUp)
            .unwrap();
        assert_eq!(
            &*fast.frames,
            &["4", "5", "6", "7", "9", "10", "11", "12", "14", "15"]
        );
        fast.validate_map().unwrap();
        let reduced = LayerSpan { start: 4, end: 12 };
        let back = fast
            .retimed(reduced, 100.0, true, false, DurationPolicy::RoundUp)
            .unwrap();
        assert_eq!(
            &*back.frames,
            &["15", "14", "13", "12", "11", "10", "9", "8", "7", "6"]
        );
        assert_eq!(
            back.playback_info(LayerSpan { start: 4, end: 14 })
                .unwrap()
                .unwrap(),
            json!({"rate":100.0,"reverse":true,"source_in":5.25,"source_out":15.25})
        );
        assert!(
            source
                .retimed(span, 1.0, false, false, DurationPolicy::RoundUp)
                .is_err()
        );
        assert!(
            source
                .retimed(span, 125.001, false, false, DurationPolicy::RoundUp)
                .is_err()
        );
    }
}
