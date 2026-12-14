use serde_json::{Value, json};

use crate::timeline::frame_sample;

#[derive(Clone, Copy)]
pub(super) struct Clock {
    pub(super) fps: f64,
    pub(super) num: u32,
    pub(super) den: u32,
    pub(super) samples: u32,
}

#[derive(Clone, Copy)]
pub(super) enum Moment {
    Frame(u32),
    Sample(u32),
}

impl Clock {
    pub(super) fn frame_boundary(self, frame: u32) -> u64 {
        frame_sample(i64::from(frame), self.samples, self.fps).floor() as u64
    }

    pub(super) fn exact_frame(self, sample: u32) -> Option<u32> {
        let frame = (f64::from(sample) * self.fps / f64::from(self.samples)).floor() as u32;
        [frame, frame + 1]
            .into_iter()
            .find(|&candidate| self.frame_boundary(candidate) == u64::from(sample))
    }

    pub(super) fn ticks(self, moment: Moment) -> u64 {
        match moment {
            Moment::Frame(frame) => {
                u64::from(frame) * u64::from(self.den) * u64::from(self.samples)
            }
            Moment::Sample(sample) => u64::from(sample) * u64::from(self.num),
        }
    }

    pub(super) fn range(self, start: Moment, length: Moment) -> Value {
        json!({"OTIO_SCHEMA":"TimeRange.1","start_time":self.rational(start),"duration":self.rational(length)})
    }

    pub(super) fn rational(self, moment: Moment) -> Value {
        match moment {
            Moment::Frame(value) => rational(u64::from(value), self.fps),
            Moment::Sample(value) => rational(u64::from(value), f64::from(self.samples)),
        }
    }

    pub(super) fn gap(self, from: Moment, to: Moment) -> Result<Option<Value>, String> {
        let ticks = self
            .ticks(to)
            .checked_sub(self.ticks(from))
            .ok_or("overlapping clips in an OTIO track")?;
        if ticks == 0 {
            return Ok(None);
        }
        let range = match (from, to) {
            (Moment::Frame(from), Moment::Frame(to)) => {
                self.range(Moment::Frame(0), Moment::Frame(to - from))
            }
            (Moment::Sample(from), Moment::Sample(to)) => {
                self.range(Moment::Sample(0), Moment::Sample(to - from))
            }
            _ => {
                let rate = u64::from(self.samples) * u64::from(self.num);
                let factor = gcd(ticks, rate);
                if ticks / factor > 1 << f64::MANTISSA_DIGITS {
                    return Err(
                        "mixed frame and sample gap exceeds exact OTIO time precision".into(),
                    );
                }
                json!({"OTIO_SCHEMA":"TimeRange.1",
                    "start_time":rational(0,(rate/factor) as f64),
                    "duration":rational(ticks/factor,(rate/factor) as f64)})
            }
        };
        Ok(Some(json!({"OTIO_SCHEMA":"Gap.1","name":"","metadata":{},
            "effects":[],"markers":[],"source_range":range})))
    }
}

fn rational(value: u64, rate: f64) -> Value {
    json!({"OTIO_SCHEMA":"RationalTime.1","value":value,"rate":rate})
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation_export::frame_rate;

    #[test]
    fn otio_clock_distinguishes_decimal_rates_and_preserves_fractional_boundaries() {
        assert_eq!(frame_rate(29.97), (2997, 100));
        assert_eq!(frame_rate(30_000.0 / 1001.0), (30_000, 1001));
        let clock = Clock {
            fps: 24_000.0 / 1001.0,
            num: 24_000,
            den: 1001,
            samples: 48_000,
        };
        assert_eq!(clock.exact_frame(2002), Some(1));
        assert_eq!(clock.exact_frame(2001), None);
        let large = Clock {
            fps: 239_999_759.0 / 999_999.0,
            num: 239_999_759,
            den: 999_999,
            samples: 48_000,
        };
        assert_eq!(
            large.ticks(Moment::Frame(1_000_000)),
            47_999_952_000_000_000
        );
        assert!(
            large
                .gap(Moment::Frame(0), Moment::Frame(1_000_000))
                .is_ok()
        );
        assert!(
            large
                .gap(Moment::Sample(1), Moment::Frame(1_000_000))
                .is_err()
        );
    }
}
