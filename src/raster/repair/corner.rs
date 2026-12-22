//! Continue two user-placed rays through a small damaged two-color corner.
use super::{Color, Point, Region, Repair, Work, protect};
mod suggestion;
pub(super) use suggestion::Evidence;

const UNRESOLVED: &str =
    "Guided corner repair needs a vertex in the dab and two clean, contrasting straight edges";
const RIM_ERROR: &str =
    "Guided corner repair found detail, transparency or insufficient support around the dab";
const MAX_SIDE: i32 = 32;

type Position = [f64; 2];

struct Guide {
    vertex: Position,
    normals: [Position; 2],
    tones: [Color; 2],
}

impl Guide {
    fn fit(
        repair: &Repair<'_>,
        context: Region,
        [vertex, first, second]: [Position; 3],
        protected: &[protect::Rect],
        work: &mut Work<'_>,
    ) -> Result<Self, String> {
        let [x, y, width, height] = repair.bounds.rect();
        if repair.mask.dab_count != 1 || width.max(height) > MAX_SIDE {
            return Err("Guided corner repair takes one dab at most 32 source pixels wide".into());
        }
        let valid_position = |p: Position| {
            p.into_iter().enumerate().all(|(axis, value)| {
                value >= f64::from(context.min[axis]) && value < f64::from(context.max[axis])
            })
        };
        if ![vertex, first, second].into_iter().all(valid_position) {
            return Err(UNRESOLVED.into());
        }
        let center = [
            f64::from(x) + f64::from(width) * 0.5,
            f64::from(y) + f64::from(height) * 0.5,
        ];
        let [dx, dy] = sub(vertex, center);
        if repair.coverage(vertex.map(|value| value.floor() as i32)) <= 0.0
            || dx.hypot(dy) > 0.28 * f64::from(width.min(height))
        {
            return Err(
                "Place the intended corner vertex near the center of the repair dab".into(),
            );
        }
        let mut rays = [sub(first, vertex), sub(second, vertex)];
        let mut guides = [first, second];
        for ray in &mut rays {
            let length = ray[0].hypot(ray[1]);
            if !(8.0..=72.0).contains(&length) {
                return Err(UNRESOLVED.into());
            }
            *ray = ray.map(|v| v / length);
        }
        let orientation = cross(rays[0], rays[1]);
        // Allows angles of 35 through 145 degrees, with either guide order.
        if orientation.abs() < 35_f64.to_radians().sin() {
            return Err("Guided corner repair supports two distinct rays at 35–145 degrees".into());
        }
        if orientation < 0.0 {
            rays.swap(0, 1);
            guides.swap(0, 1);
        }
        let normals = [[-rays[0][1], rays[0][0]], [rays[1][1], -rays[1][0]]];
        let mut pairs = [[[0.0; 4]; 2]; 6];
        let mut midpoints = [[0.0; 4]; 6];
        work.charge(6 * 20 * (1 + protected.len()))?;
        for arm in 0..2 {
            for (index, shift) in [-1.8, 0.0, 1.8].into_iter().enumerate() {
                let center = add(guides[arm], rays[arm], shift);
                let k = arm * 3 + index;
                midpoints[k] = sample(repair, context, center, protected).ok_or(UNRESOLVED)?;
                for (side, sign) in [-1.0, 1.0].into_iter().enumerate() {
                    let a = sample(
                        repair,
                        context,
                        add(center, normals[arm], sign * 2.3),
                        protected,
                    )
                    .ok_or(UNRESOLVED)?;
                    let b = sample(
                        repair,
                        context,
                        add(center, normals[arm], sign * 4.0),
                        protected,
                    )
                    .ok_or(UNRESOLVED)?;
                    pairs[k][side] = std::array::from_fn(|channel| (a[channel] + b[channel]) * 0.5);
                }
            }
        }
        let tones = std::array::from_fn(|side| {
            std::array::from_fn(|channel| {
                let mut ordered = pairs.map(|pair| pair[side][channel]);
                ordered.sort_unstable_by(f64::total_cmp);
                (ordered[2] + ordered[3]) * 0.5
            })
        });
        let contrast = color_error(tones[0], tones[1]);
        if contrast < 26.0 {
            return Err(
                "Guided corner repair could not verify enough contrast across both edges".into(),
            );
        }
        if pairs.into_iter().any(|pair| {
            pair.into_iter()
                .zip(tones)
                .any(|(seen, expected)| color_error(seen, expected) > contrast * 0.26)
        }) || midpoints
            .chunks_exact(3)
            .any(|arm| arm.iter().filter(|&&mid| on_transition(mid, tones)).count() < 2)
        {
            return Err(UNRESOLVED.into());
        }
        let guide = Self {
            vertex,
            normals,
            tones,
        };
        guide.validate_rim(repair, context, protected, contrast, work)?;
        Ok(guide)
    }

    fn distances(&self, point: Position) -> [f64; 2] {
        self.normals
            .map(|normal| dot(normal, sub(point, self.vertex)))
    }

    fn validate_rim(
        &self,
        repair: &Repair<'_>,
        context: Region,
        protected: &[protect::Rect],
        contrast: f64,
        work: &mut Work<'_>,
    ) -> Result<(), String> {
        let rim = Region {
            min: std::array::from_fn(|i| (repair.bounds.min[i] - 4).max(context.min[i])),
            max: std::array::from_fn(|i| (repair.bounds.max[i] + 4).min(context.max[i])),
        };
        let [_, _, width, height] = rim.rect();
        work.charge((width * height) as usize * (1 + protected.len()))?;
        let mut supported = [0; 2];
        let (mut reject, mut severe) = (0, 0);
        for [x, y] in rim.points() {
            if protect::contains(protected, x as usize, y as usize) {
                continue;
            }
            let color = repair.color([x, y]);
            if repair.coverage([x, y]) > 0.0 {
                if color[3] != 255.0 {
                    return Err(RIM_ERROR.into());
                }
                continue;
            }
            let [a, b] = self.distances([f64::from(x) + 0.5, f64::from(y) + 0.5]);
            // The smaller signed distance identifies the intersection. Skip
            // antialiased boundary pixels before scoring the held-out colors.
            let signed = a.min(b);
            if signed.abs() < 1.6 {
                let weight = ramp_position(color, self.tones).clamp(0.0, 1.0);
                let [outside, inside] = self.tones;
                let expected =
                    std::array::from_fn(|i| outside[i] + weight * (inside[i] - outside[i]));
                if color[3] != 255.0 || color_error(color, expected) > (contrast * 0.48).max(13.0) {
                    severe += 1;
                }
                continue;
            }
            let side = usize::from(signed > 0.0);
            let error = color_error(color, self.tones[side]);
            if color[3] != 255.0 || error > (contrast * 0.36).max(10.0) {
                reject += 1;
                if color[3] != 255.0 || error > (contrast * 0.55).max(16.0) {
                    severe += 1;
                }
            } else {
                supported[side] += 1;
            }
        }
        if supported.into_iter().any(|n| n < 10)
            || reject * 12 > supported.into_iter().sum::<usize>()
            || severe > 0
        {
            return Err(RIM_ERROR.into());
        }
        Ok(())
    }

    fn color(&self, point: Point) -> Color {
        let corner = point.map(f64::from);
        let [a, b] = self.distances(corner.map(|v| v + 0.5));
        let weight = if a >= 0.71 && b >= 0.71 {
            1.0
        } else if a <= -0.71 || b <= -0.71 {
            0.0
        } else {
            let mut polygon = [
                [0.0, 0.0],
                [1.0, 0.0],
                [1.0, 1.0],
                [0.0, 1.0],
                [0.0, 0.0],
                [0.0, 0.0],
            ];
            let mut count = 4;
            for normal in self.normals {
                (polygon, count) = clip_pixel(
                    &polygon[..count],
                    normal,
                    dot(normal, sub(corner, self.vertex)),
                );
            }
            let area: f64 = polygon[..count]
                .iter()
                .zip(polygon[..count].iter().cycle().skip(1))
                .map(|(&a, &b)| cross(a, b))
                .sum();
            (area * 0.5).clamp(0.0, 1.0)
        };
        std::array::from_fn(|i| self.tones[0][i] + weight * (self.tones[1][i] - self.tones[0][i]))
    }
}

impl Repair<'_> {
    pub(super) fn fill_guided_corner(
        &self,
        context: Region,
        points: [Position; 3],
        protected: &[protect::Rect],
        output: &mut [u8],
        opacity: f64,
        work: &mut Work<'_>,
    ) -> Result<bool, String> {
        let guide = Guide::fit(self, context, points, protected, work)?;
        work.charge(self.mask.cover.len() * (24 + protected.len()))?;
        let mut changed = false;
        for [x, y] in self
            .bounds
            .points()
            .filter(|&point| self.coverage(point) > 0.0)
        {
            if !protect::contains(protected, x as usize, y as usize) {
                changed |= self.blend(output, [x, y], guide.color([x, y]), opacity);
            }
        }
        Ok(changed)
    }
}

pub(super) fn clip_pixel(
    polygon: &[Position],
    normal: Position,
    intercept: f64,
) -> ([Position; 6], usize) {
    let mut output = [[0.0; 2]; 6];
    let mut count = 0;
    for (&a, &b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
        let from = dot(a, normal) + intercept;
        let to = dot(b, normal) + intercept;
        if (from < 0.0 && to > 0.0) || (from > 0.0 && to < 0.0) {
            output[count] = add(a, sub(b, a), from / (from - to));
            count += 1;
        }
        if to >= 0.0 {
            output[count] = b;
            count += 1;
        }
    }
    (output, count)
}

fn sample(
    repair: &Repair<'_>,
    context: Region,
    position: Position,
    protected: &[protect::Rect],
) -> Option<Color> {
    let [x, y] = position.map(|value| value - 0.5);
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
    for (dy, wy) in [(0, 1.0 - fy), (1, fy)] {
        for (dx, wx) in [(0, 1.0 - fx), (1, fx)] {
            let [a, b] = [left + dx, top + dy];
            let color = repair.color([a, b]);
            if color[3] != 255.0
                || repair.coverage([a, b]) > 0.0
                || protect::contains(protected, a as usize, b as usize)
            {
                return None;
            }
            for (sum, value) in result.iter_mut().zip(color) {
                *sum += value * wx * wy;
            }
        }
    }
    Some(result)
}

fn on_transition(color: Color, tones: [Color; 2]) -> bool {
    (0.14..=0.86).contains(&ramp_position(color, tones))
}

fn ramp_position(color: Color, [outer, inner]: [Color; 2]) -> f64 {
    let range: Color = std::array::from_fn(|i| inner[i] - outer[i]);
    (0..3)
        .map(|i| (color[i] - outer[i]) * range[i])
        .sum::<f64>()
        / range.into_iter().map(|value| value * value).sum::<f64>()
}

fn color_error(a: Color, b: Color) -> f64 {
    a.into_iter()
        .zip(b)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f64::max)
}
fn add(a: Position, b: Position, scale: f64) -> Position {
    [a[0] + b[0] * scale, a[1] + b[1] * scale]
}
fn sub(a: Position, b: Position) -> Position {
    [a[0] - b[0], a[1] - b[1]]
}
fn dot(a: Position, b: Position) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: Position, b: Position) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
