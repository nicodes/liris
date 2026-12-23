//! A single musical clock for stepped song tempo automation.
use serde::{Deserialize, Serialize};

use super::SEQUENCE_TICKS_PER_QUARTER;

pub const TEMPO_MAX_POINTS: usize = 256;
const MAX_TICK: u32 = 1_000_000;
const TICKS: f64 = SEQUENCE_TICKS_PER_QUARTER as f64;

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TempoPoint {
    pub(crate) tick: u32,
    pub(crate) bpm: f64,
}

#[derive(Clone, Debug)]
pub(in crate::audio) struct Clock(Vec<Section>);

#[derive(Clone, Copy, Debug)]
struct Section {
    tick: u32,
    seconds: f64,
    bpm: f64,
}

impl Clock {
    pub(in crate::audio) fn new(base: f64, points: &[TempoPoint]) -> Result<Self, String> {
        if points.len() > TEMPO_MAX_POINTS {
            return Err(format!(
                "tempo map supports up to {TEMPO_MAX_POINTS} points"
            ));
        }
        let mut sections = Vec::with_capacity(points.len() + 1);
        let mut correction = 0.0;
        let mut previous = Section {
            tick: 0,
            seconds: 0.0,
            bpm: base,
        };
        sections.push(previous);
        for point in points {
            if point.tick <= previous.tick || point.tick > MAX_TICK {
                return Err(format!(
                    "tempo points require unique ascending ticks from 1 to {MAX_TICK}"
                ));
            }
            if !(10.0..=522.0).contains(&point.bpm) {
                return Err("tempo point BPM must be between 10 and 522".into());
            }
            // Carry the rounding error forward through long tempo maps.
            let span = seconds(point.tick - previous.tick, previous.bpm) - correction;
            let end = previous.seconds + span;
            correction = (end - previous.seconds) - span;
            previous = Section {
                tick: point.tick,
                seconds: end,
                bpm: point.bpm,
            };
            sections.push(previous);
        }
        Ok(Self(sections))
    }

    pub(super) fn sections(&self, rate: u32) -> serde_json::Value {
        serde_json::json!(
            self.0
                .iter()
                .map(|section| serde_json::json!({
                    "tick":section.tick,
                    "frame":section.seconds * f64::from(rate),
                    "frames_per_tick":60.0 * f64::from(rate) / (section.bpm * TICKS),
                }))
                .collect::<Vec<_>>()
        )
    }

    pub(in crate::audio) fn sample(&self, tick: u32, rate: u32) -> u32 {
        let section = self.0[self.0.partition_point(|section| section.tick <= tick) - 1];
        let elapsed =
            f64::from(tick - section.tick) * f64::from(rate) * 60.0 / (section.bpm * TICKS);
        round_position(section.seconds * f64::from(rate) + elapsed)
    }

    pub(in crate::audio) fn tick(&self, frame: u32, rate: u32) -> u32 {
        let elapsed = f64::from(frame) / f64::from(rate);
        let section = self.0[self.0.partition_point(|section| section.seconds <= elapsed) - 1];
        let tick =
            f64::from(section.tick) + (elapsed - section.seconds) * section.bpm * TICKS / 60.0;
        round_position(tick)
    }
}

// Round half frames and ticks up even when clock conversion loses a few low bits.
// At the Audio frame limit this adjustment is less than 1e-8 of one sample.
fn round_position(value: f64) -> u32 {
    (value + value * (4.0 * f64::EPSILON)).round() as u32
}

fn seconds(ticks: u32, bpm: f64) -> f64 {
    f64::from(ticks) * 60.0 / (bpm * TICKS)
}
