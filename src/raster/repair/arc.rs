use super::{Color, Point, Region, Repair, Work};

const MAX_DAB_SIDE: i32 = 32;
const MIN_GUIDE_CONTRAST: f64 = 26.0;
const UNRESOLVED: &str = "Guided arc repair needs three visible points on one smooth, opaque circular edge around a small dab";

#[derive(Clone, Copy)]
pub(super) struct Guide {
    center: [f64; 2],
    radius: f64,
    tones: [Color; 2],
}

impl Guide {
    pub(super) fn fit(
        repair: &Repair<'_>,
        context: Region,
        points: [[f64; 2]; 3],
        work: &mut Work<'_>,
    ) -> Result<Self, String> {
        let [left, top, width, height] = repair.bounds.rect();
        if repair.mask.dab_count != 1 || width.max(height) > MAX_DAB_SIDE {
            return Err("Guided arc repair takes one dab at most 32 source pixels wide".into());
        }
        let (center, radius) = circle(points).ok_or(UNRESOLVED)?;
        let target = [
            f64::from(left) + f64::from(width) / 2.0,
            f64::from(top) + f64::from(height) / 2.0,
        ];
        let to_target = subtract(target, center);
        let target_radius = to_target[0].hypot(to_target[1]);
        if (target_radius - radius).abs() > f64::from(width.min(height)) * 0.34 {
            return Err(UNRESOLVED.into());
        }
        let mut min = 0.0_f64;
        let mut max = 0.0_f64;
        let mut pairs = [[[0.0; 4]; 2]; 3];
        let mut midpoints = [[0.0; 4]; 3];
        work.charge(96)?;
        for (index, point) in points.into_iter().enumerate() {
            let vector = subtract(point, center);
            let angle = cross(to_target, vector).atan2(dot(to_target, vector));
            if angle.abs() > 1.45 {
                return Err(UNRESOLVED.into());
            }
            min = min.min(angle);
            max = max.max(angle);
            let axis = vector.map(|value| value / radius);
            let along = |offset| std::array::from_fn(|i| point[i] + axis[i] * offset);
            midpoints[index] = sample(repair, context, point).ok_or(UNRESOLVED)?;
            for (side, sign) in [-1.0, 1.0].into_iter().enumerate() {
                let a = sample(repair, context, along(sign * 2.5)).ok_or(UNRESOLVED)?;
                let b = sample(repair, context, along(sign * 4.0)).ok_or(UNRESOLVED)?;
                pairs[index][side] = std::array::from_fn(|i| (a[i] + b[i]) * 0.5);
            }
        }
        if min > -0.18 || max < 0.18 {
            return Err(UNRESOLVED.into());
        }
        let tones = std::array::from_fn(|side| {
            std::array::from_fn(|channel| {
                let mut values = pairs.map(|pair| pair[side][channel]);
                values.sort_unstable_by(f64::total_cmp);
                values[1]
            })
        });
        let contrast = color_error(tones[0], tones[1]);
        if contrast < MIN_GUIDE_CONTRAST {
            return Err(UNRESOLVED.into());
        }
        for (pair, midpoint) in pairs.into_iter().zip(midpoints) {
            if pair
                .into_iter()
                .zip(tones)
                .any(|(observed, tone)| color_error(observed, tone) > contrast * 0.33)
                || !has_transition(midpoint, tones)
            {
                return Err(UNRESOLVED.into());
            }
        }
        let guide = Self {
            center,
            radius,
            tones,
        };
        guide.validate_boundary(repair, context, work)?;
        Ok(guide)
    }

    pub(super) fn color(&self, point: Point) -> Color {
        let mix = (0.5 + self.distance(point) / 1.25).clamp(0.0, 1.0);
        std::array::from_fn(|i| self.tones[0][i] + mix * (self.tones[1][i] - self.tones[0][i]))
    }

    fn distance(&self, point: Point) -> f64 {
        let [x, y] = point.map(|coordinate| f64::from(coordinate) + 0.5);
        (x - self.center[0]).hypot(y - self.center[1]) - self.radius
    }

    fn validate_boundary(
        &self,
        repair: &Repair<'_>,
        context: Region,
        work: &mut Work<'_>,
    ) -> Result<(), String> {
        let rim = Region {
            min: std::array::from_fn(|axis| (repair.bounds.min[axis] - 4).max(context.min[axis])),
            max: std::array::from_fn(|axis| (repair.bounds.max[axis] + 4).min(context.max[axis])),
        };
        let [_, _, width, height] = rim.rect();
        work.charge((width * height) as usize)?;
        let mut supported = [0; 2];
        let mut contradictions = 0;
        let contrast = color_error(self.tones[0], self.tones[1]);
        for point in rim.points() {
            let color = repair.color(point);
            if repair.coverage(point) > 0.0 {
                if color[3] != 255.0 {
                    return Err(UNRESOLVED.into());
                }
                continue;
            }
            let distance = self.distance(point);
            if !(2.0..=6.0).contains(&distance.abs()) {
                continue;
            }
            let side = usize::from(distance > 0.0);
            if color[3] != 255.0 || color_error(color, self.tones[side]) > contrast * 0.4 {
                contradictions += 1;
            } else {
                supported[side] += 1;
            }
        }
        if supported.into_iter().any(|count| count < 8)
            || contradictions * 7 > supported.into_iter().sum::<usize>()
        {
            return Err(UNRESOLVED.into());
        }
        Ok(())
    }
}

fn circle([a, b, c]: [[f64; 2]; 3]) -> Option<([f64; 2], f64)> {
    let u = subtract(b, a);
    let v = subtract(c, a);
    let scale = dot(u, u)
        .max(dot(v, v))
        .max(dot(subtract(v, u), subtract(v, u)));
    let determinant = cross(u, v);
    if scale < 4.0 || determinant.abs() < scale * 0.035 {
        return None;
    }
    let u2 = dot(u, u);
    let v2 = dot(v, v);
    let shifted = [
        (u2 * v[1] - v2 * u[1]) / (2.0 * determinant),
        (v2 * u[0] - u2 * v[0]) / (2.0 * determinant),
    ];
    let radius = shifted[0].hypot(shifted[1]);
    (6.0..=256.0)
        .contains(&radius)
        .then_some(([a[0] + shifted[0], a[1] + shifted[1]], radius))
}

fn sample(repair: &Repair<'_>, context: Region, [x, y]: [f64; 2]) -> Option<Color> {
    let [x, y] = [x - 0.5, y - 0.5];
    let [left, top] = [x.floor() as i32, y.floor() as i32];
    if left < context.min[0]
        || top < context.min[1]
        || left >= context.max[0] - 1
        || top >= context.max[1] - 1
    {
        return None;
    }
    let [fx, fy] = [x - f64::from(left), y - f64::from(top)];
    let mut result = [0.0; 4];
    for (oy, wy) in [(0, 1.0 - fy), (1, fy)] {
        for (ox, wx) in [(0, 1.0 - fx), (1, fx)] {
            let point = [left + ox, top + oy];
            let color = repair.color(point);
            if repair.coverage(point) > 0.0 || color[3] != 255.0 {
                return None;
            }
            for (sum, value) in result.iter_mut().zip(color) {
                *sum += value * wx * wy;
            }
        }
    }
    Some(result)
}

fn has_transition(center: Color, [a, b]: [Color; 2]) -> bool {
    let delta: Color = std::array::from_fn(|i| b[i] - a[i]);
    let length = delta.into_iter().map(|x| x * x).sum::<f64>();
    let position = (0..3).map(|i| (center[i] - a[i]) * delta[i]).sum::<f64>() / length;
    (0.16..=0.84).contains(&position)
}

fn subtract([a, b]: [f64; 2], [c, d]: [f64; 2]) -> [f64; 2] {
    [a - c, b - d]
}

fn dot([a, b]: [f64; 2], [c, d]: [f64; 2]) -> f64 {
    a * c + b * d
}

fn cross([a, b]: [f64; 2], [c, d]: [f64; 2]) -> f64 {
    a * d - b * c
}

fn color_error(a: Color, b: Color) -> f64 {
    a.into_iter()
        .zip(b)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supplied_points_define_a_circle_and_nearly_straight_guides_are_refused() {
        let (center, radius) = circle([[26.0, 15.0], [32.0, 17.0], [32.0, 33.0]]).unwrap();
        assert!((center[0] - 26.0).abs() < 1e-9);
        assert!((center[1] - 25.0).abs() < 1e-9);
        assert!((radius - 10.0).abs() < 1e-9);
        assert!(circle([[5.0, 6.0], [15.0, 6.02], [40.0, 6.0]]).is_none());
        assert!(circle([[5.0, 6.0], [5.0, 6.0], [40.0, 6.0]]).is_none());
    }
}
