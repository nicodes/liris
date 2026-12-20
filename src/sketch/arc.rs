use serde::Serialize;

use super::{coordinate, positive};

type Point = [f64; 2];

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub(in crate::sketch) struct CircularArc {
    pub(in crate::sketch) center: Point,
    pub(in crate::sketch) radius: f64,
    pub(in crate::sketch) start_angle: f64,
    pub(in crate::sketch) sweep_angle: f64,
}

impl CircularArc {
    pub(in crate::sketch) fn new(
        center: Point,
        radius: f64,
        start_angle: f64,
        sweep_angle: f64,
    ) -> Result<Self, String> {
        if !start_angle.is_finite() || !(1e-9..360.0).contains(&sweep_angle) {
            return Err("Arc requires a finite start angle and counterclockwise sweep from 0 to 360 degrees".into());
        }
        let arc = Self {
            center: [coordinate(center[0])?, coordinate(center[1])?],
            radius: positive(radius)?,
            start_angle: start_angle.rem_euclid(360.0),
            sweep_angle,
        };
        for value in arc.bounds().into_iter().flatten() {
            coordinate(value)?;
        }
        Ok(arc)
    }

    pub(in crate::sketch) fn point(self, angle: f64) -> Point {
        let angle = angle.rem_euclid(360.0);
        let [cos, sin] = match angle {
            0.0 => [1.0, 0.0],
            90.0 => [0.0, 1.0],
            180.0 => [-1.0, 0.0],
            270.0 => [0.0, -1.0],
            _ => {
                let (sin, cos) = angle.to_radians().sin_cos();
                [cos, sin]
            }
        };
        [
            self.center[0] + self.radius * cos,
            self.center[1] + self.radius * sin,
        ]
    }

    pub(in crate::sketch) fn end_angle(self) -> f64 {
        (self.start_angle + self.sweep_angle).rem_euclid(360.0)
    }

    pub(in crate::sketch) fn endpoints(self) -> [Point; 2] {
        [self.point(self.start_angle), self.point(self.end_angle())]
    }

    pub(in crate::sketch) fn bounds(self) -> [Point; 2] {
        let [a, b] = self.endpoints();
        let mut min = [a[0].min(b[0]), a[1].min(b[1])];
        let mut max = [a[0].max(b[0]), a[1].max(b[1])];
        for angle in [0.0_f64, 90.0, 180.0, 270.0] {
            if (angle - self.start_angle).rem_euclid(360.0) <= self.sweep_angle {
                let [x, y] = self.point(angle);
                min = [min[0].min(x), min[1].min(y)];
                max = [max[0].max(x), max[1].max(y)];
            }
        }
        [min, max]
    }

    pub(in crate::sketch) fn pdf_curves(self) -> impl Iterator<Item = [Point; 3]> {
        let count = (self.sweep_angle / 90.0).ceil() as u32;
        let step = self.sweep_angle / f64::from(count);
        let control_length = (step.to_radians() / 4.0).tan() * (4.0 / 3.0) * self.radius;
        (0..count).map(move |i| {
            let a = self.start_angle + step * f64::from(i);
            let b = a + step;
            let [x, y] = self.point(a);
            let [u, v] = self.point(b);
            let (sin_a, cos_a) = a.to_radians().sin_cos();
            let (sin_b, cos_b) = b.to_radians().sin_cos();
            [
                [x - control_length * sin_a, y + control_length * cos_a],
                [u + control_length * sin_b, v - control_length * cos_b],
                [u, v],
            ]
        })
    }
}
