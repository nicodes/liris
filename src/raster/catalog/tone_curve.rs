//! Bounded master curve on rendered sRGB code-value luma.

use serde::{Deserialize, Deserializer, Serialize};

use super::bounded_list;

pub const PHOTO_MAX_TONE_POINTS: usize = 12;
const STEPS: usize = 4096;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct PhotoToneCurve(Vec<[f64; 2]>);

impl<'de> Deserialize<'de> for PhotoToneCurve {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let curve = Self(bounded_list::<D, [f64; 2], PHOTO_MAX_TONE_POINTS>(
            deserializer,
        )?);
        curve.validate().map_err(serde::de::Error::custom)?;
        Ok(curve)
    }
}

impl PhotoToneCurve {
    fn validate(&self) -> Result<(), String> {
        let points = &self.0;
        if points.is_empty() {
            return Ok(());
        }
        if points.len() < 2
            || points.first() != Some(&[0.0, 0.0])
            || points.last() != Some(&[1.0, 1.0])
        {
            return Err("Master tone curve needs fixed endpoints [0,0] and [1,1]".into());
        }
        if points
            .iter()
            .flatten()
            .any(|value| !(0.0..=1.0).contains(value))
            || points
                .windows(2)
                .any(|pair| pair[1][0] - pair[0][0] < 1.0 / 1024.0 || pair[1][1] < pair[0][1])
        {
            return Err("Master tone curve outputs must be nondecreasing in 0 to 1, with input points at least 1/1024 apart".into());
        }
        Ok(())
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.len() <= 2
    }

    pub(super) fn is_identity(&self) -> bool {
        self.0.iter().all(|point| point[0] == point[1])
    }

    pub(super) fn prepare(&self) -> ToneLut {
        let points = &self.0;
        let h: Vec<_> = points.windows(2).map(|p| p[1][0] - p[0][0]).collect();
        let secant: Vec<_> = points
            .windows(2)
            .zip(&h)
            .map(|(p, h)| (p[1][1] - p[0][1]) / h)
            .collect();
        let end = |h0: f64, h1: f64, d0: f64, d1: f64| {
            (((2.0 * h0 + h1) * d0 - h0 * d1) / (h0 + h1)).clamp(0.0, 3.0 * d0)
        };
        let last = points.len() - 1;
        let slopes: Vec<_> = (0..=last)
            .map(|i| match i {
                0 => end(h[0], h[1], secant[0], secant[1]),
                i if i == last => end(h[i - 1], h[i - 2], secant[i - 1], secant[i - 2]),
                _ if secant[i - 1] == 0.0 || secant[i] == 0.0 => 0.0,
                _ => {
                    let a = 2.0 * h[i] + h[i - 1];
                    let b = h[i] + 2.0 * h[i - 1];
                    (a + b) / (a / secant[i - 1] + b / secant[i])
                }
            })
            .collect();
        let mut segment = 0;
        let values = (0..=STEPS)
            .map(|step| {
                let x = step as f64 / STEPS as f64;
                while x > points[segment + 1][0] {
                    segment += 1;
                }
                let start = points[segment][1];
                let end = points[segment + 1][1];
                let t = (x - points[segment][0]) / h[segment];
                let u = 1.0 - t;
                let result = u * u * ((1.0 + 2.0 * t) * start + t * h[segment] * slopes[segment])
                    + t * t * ((3.0 - 2.0 * t) * end - u * h[segment] * slopes[segment + 1]);
                result.clamp(start, end)
            })
            .collect();
        ToneLut(values)
    }
}

pub(crate) struct ToneLut(Vec<f64>);

impl ToneLut {
    pub(crate) fn apply(&self, luma: f64) -> f64 {
        let index = luma.clamp(0.0, 1.0) * STEPS as f64;
        let i = index as usize;
        let a = self.0[i];
        let b = self.0[(i + 1).min(STEPS)];
        (b - a).mul_add(index - i as f64, a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn master_curve_is_monotone_with_fixed_black_white_and_bounded_knots() {
        let points = json!([[0, 0], [0.19, 0.30], [0.48, 0.44], [0.77, 0.67], [1, 1]]);
        let curve: PhotoToneCurve = serde_json::from_value(points.clone()).unwrap();
        assert_eq!(
            serde_json::to_value(&curve).unwrap(),
            json!([[0., 0.], [0.19, 0.30], [0.48, 0.44], [0.77, 0.67], [1., 1.]])
        );
        let table = curve.prepare();
        let mut last = 0.0;
        for i in 0..=4096 {
            let next = table.apply(f64::from(i) / 4096.0);
            assert!(next >= last);
            last = next;
        }
        assert_eq!(table.apply(0.0), 0.0);
        assert_eq!(table.apply(1.0), 1.0);
        assert!(table.apply(34.0 / 255.0) > 34.0 / 255.0);
        assert!(table.apply(195.0 / 255.0) < 195.0 / 255.0);
        for bad in [
            json!([[0, 0], [0.5, 0.7], [0.5, 0.8], [1, 1]]),
            json!([[0, 0], [0.5, 0.7], [0.5001, 0.8], [1, 1]]),
            json!([[0, 0], [0.5, 0.7], [0.6, 0.5], [1, 1]]),
            json!([[0.1, 0], [1, 1]]),
            json!([[0, 0], [0.5, 1.1], [1, 1]]),
            Value::Array(
                (0..=12)
                    .map(|n| json!([f64::from(n) / 12.0, f64::from(n) / 12.0]))
                    .collect(),
            ),
        ] {
            assert!(serde_json::from_value::<PhotoToneCurve>(bad).is_err());
        }
    }
}
