//! Continue a single interrupted edge using measurements outside the brush.
use super::{Color, Point, Region, Repair, RepairStroke, Work, corner::clip_pixel, protect};

type Position = [f64; 2];
const RINGS: usize = 5;
const STEPS: usize = 256;
const MIN_CONTRAST: f64 = 26.0;
const NO_EDGE: &str = "Could not verify two agreeing edge flanks around the mark";
const CLUTTER: &str = "The edge or its surroundings contain competing detail";
const NO_BREAK: &str = "Could not find a localized interruption across the edge";
const NO_SUPPORT: &str = "Edge repair needs opaque source pixels around the full mark";

fn decline(reason: &str) -> String {
    format!(
        "{reason}. Try a tighter mark, protect important detail, or use a guided or sampled repair."
    )
}

impl Repair<'_> {
    pub(super) fn fill_edge(
        &self,
        context: Region,
        stroke: &RepairStroke,
        output: &mut [u8],
        work: &mut Work<'_>,
    ) -> Result<bool, String> {
        let point = stroke.points[0];
        let [x, y, _] = point.coordinates();
        let center = [x, y];
        if stroke.settings.dab_radius(point) < 2.0 || !self.inside(center.map(|v| v.floor() as i32))
        {
            return Err("Place a dab at least 4 source pixels in diameter inside the image".into());
        }

        let protected = &stroke.protected_rects;
        let [_, _, width, height] = context.rect();
        work.charge((width * height) as usize * (48 + protected.len()))?;
        work.charge(RINGS * STEPS * 8 * (1 + protected.len()))?;
        let coverage = |point| self.coverage(point) > 0.0;
        let radius = self
            .bounds
            .points()
            .filter(|&point| coverage(point))
            .map(|p| length(local(p, center)))
            .fold(0.0, f64::max);
        let outside = Exterior {
            repair: self,
            protected,
            context,
            center,
        };
        let first_ring = radius + 2.6;
        let mut flanks = [[[0.0; 2]; RINGS]; 2];
        for ring in 0..RINGS {
            let (mut a, mut b) = outside.crossings(first_ring + 3.0 * ring as f64)?;
            if ring > 0
                && length(sub(a, flanks[0][ring - 1])) + length(sub(b, flanks[1][ring - 1]))
                    > length(sub(b, flanks[0][ring - 1])) + length(sub(a, flanks[1][ring - 1]))
            {
                std::mem::swap(&mut a, &mut b);
            }
            flanks[0][ring] = a;
            flanks[1][ring] = b;
        }
        let boundary = Boundary::fit(flanks, radius)?;
        let samples = outside.support(first_ring + 12.0)?;
        let model = Model::fit(boundary, &samples, radius, work)?;
        let interruption = self.interruption(protected, center, &model, work)?;

        let mut changed = false;
        for candidate in interruption {
            let position = local(candidate.point, center);
            let low = model.noise_at(position).max(3.5);
            let high = (low * 1.9).max(10.0);
            let weight = ((candidate.error - low) / (high - low)).clamp(0.0, 1.0);
            let color = model.reconstruct(position, &samples, work)?;
            changed |= self.blend(
                output,
                candidate.point,
                color,
                stroke.settings.opacity * weight,
            );
        }
        Ok(changed)
    }

    fn interruption(
        &self,
        protected: &[protect::Rect],
        center: Position,
        model: &Model,
        work: &mut Work<'_>,
    ) -> Result<Vec<Candidate>, String> {
        let [left, top, width, height] = self.bounds.rect();
        work.charge((width * height) as usize * (58 + protected.len()))?;
        let in_bounds =
            |[x, y]: Point| (left..left + width).contains(&x) && (top..top + height).contains(&y);
        let at = |[x, y]: Point| ((y - top) * width + x - left) as usize;
        let mut footprint = vec![None; (width * height) as usize];
        let mut core = vec![false; footprint.len()];
        let mut seed = None;
        let mut nearest = f64::INFINITY;
        for point in self.bounds.points() {
            if self.coverage(point) <= 0.0 || is_protected(protected, point) {
                continue;
            }
            let color = self.color(point);
            if color[3] != 255.0 {
                return Err(decline(NO_SUPPORT));
            }
            let position = local(point, center);
            let error = color_error(color, model.base(position));
            let low = model.noise_at(position).max(3.5);
            if error <= low {
                continue;
            }
            footprint[at(point)] = Some(Candidate { point, error });
            let distance = length(position);
            if error >= (low * 1.9).max(10.0) && distance < nearest {
                seed = Some(point);
                nearest = distance;
            }
        }
        let seed = seed
            .filter(|_| nearest <= 2.4)
            .ok_or_else(|| decline(NO_BREAK))?;
        let mut component = vec![footprint[at(seed)].take().unwrap()];
        let mut cursor = 0;
        let mut strong = [0; 2];
        let mut crosses = false;
        while cursor < component.len() {
            let Candidate {
                point: [x, y],
                error,
            } = component[cursor];
            cursor += 1;
            let position = local([x, y], center);
            let distance = model.boundary.distance(position) + model.shift;
            let threshold = (model.noise_at(position) * 1.9).max(10.0);
            if error >= threshold && self.coverage([x, y]) >= 0.15 {
                strong[usize::from(distance >= 0.0)] += 1;
                crosses |= distance.abs() <= 1.0;
                core[at([x, y])] = true;
            }
            for neighbor in neighbors([x, y]) {
                if in_bounds(neighbor)
                    && let Some(pixel) = footprint[at(neighbor)].take()
                {
                    component.push(pixel);
                }
            }
        }
        if !crosses || strong.into_iter().any(|n| n < 2) {
            return Err(decline(NO_BREAK));
        }
        let perimeter: usize = component
            .iter()
            .filter(|sample| core[at(sample.point)])
            .map(|sample| {
                neighbors(sample.point)
                    .into_iter()
                    .filter(|&point| !in_bounds(point) || !core[at(point)])
                    .count()
            })
            .sum();
        // A thin, branching or fragmented mark can be lettering or an intact
        // foreground detail. Treat it as unresolved even if the flanks agree.
        let has_solid_core = component.iter().any(|sample| {
            let [x, y] = sample.point;
            (-1..=1).all(|dy| {
                (-1..=1).all(|dx| {
                    let point = [x + dx, y + dy];
                    in_bounds(point) && core[at(point)]
                })
            })
        });
        let strong_pixels = strong.into_iter().sum::<usize>();
        if (!has_solid_core && perimeter * perimeter > strong_pixels * 26)
            || self.coherent_mark(&component, seed, strong_pixels, |point| core[at(point)])
        {
            return Err(decline(
                "The marked interruption has thin or competing detail",
            ));
        }
        let stain = self.color(seed);
        let mut competing = vec![None; core.len()];
        for candidate in &component {
            let point = candidate.point;
            let position = local(point, center);
            if !core[at(point)] || length(sub(position, local(seed, center))) < 2.4 {
                continue;
            }
            let observed = self.color(point);
            let expected = model.base(position);
            if mixture_error(observed, expected, stain) > (model.noise_at(position) * 3.0).max(18.0)
            {
                competing[at(point)] = Some(observed);
            }
        }
        // A second coherent pigment can touch the damage. Refuse it even
        // when both colors are part of the same spatial component.
        for candidate in &component {
            let [x, y] = candidate.point;
            if let Some(pigment) = competing[at([x, y])] {
                let peers = (-1..=1)
                    .flat_map(|dy| (-1..=1).map(move |dx| [x + dx, y + dy]))
                    .filter(|&point| {
                        in_bounds(point)
                            && competing[at(point)]
                                .is_some_and(|tone| color_error(tone, pigment) <= 7.0)
                    })
                    .count();
                if peers >= 4 {
                    return Err(decline("A separate color touches the marked interruption"));
                }
            }
        }
        Ok(component)
    }

    fn coherent_mark(
        &self,
        component: &[Candidate],
        seed: Point,
        strong_pixels: usize,
        in_core: impl Fn(Point) -> bool,
    ) -> bool {
        // A crisp, nearly uniform pigment in a concave shape can be paint or
        // lettering. Soft stains generally vary with the material underneath.
        let pigment = self.color(seed);
        let uniform: Vec<_> = component
            .iter()
            .map(|candidate| candidate.point)
            .filter(|&point| in_core(point) && color_error(self.color(point), pigment) <= 4.0)
            .collect();
        if uniform.len() * 4 < strong_pixels * 3 {
            return false;
        }
        let center = uniform.iter().fold([0.0; 2], |[x, y], point| {
            [x + f64::from(point[0]), y + f64::from(point[1])]
        });
        let center = center.map(|v| v / uniform.len() as f64);
        let [xx, yy, xy] = uniform.iter().fold([0.0; 3], |[xx, yy, xy], p| {
            let [x, y] = sub(p.map(f64::from), center);
            [xx + x * x, yy + y * y, xy + x * y]
        });
        let spread = (xx - yy).hypot(2.0 * xy);
        let major = (xx + yy + spread) / uniform.len() as f64 * 0.5;
        let minor = (xx + yy - spread) / uniform.len() as f64 * 0.5;
        if major > 5.5 * (minor + 0.25) {
            return true;
        }
        let corners = uniform
            .iter()
            .flat_map(|&[x, y]| [[x, y], [x + 1, y], [x, y + 1], [x + 1, y + 1]])
            .collect();
        (uniform.len() as f64) < hull_area(corners) * 0.83
    }
}

#[derive(Clone, Copy)]
struct Candidate {
    point: Point,
    error: f64,
}

struct Exterior<'a, 'b> {
    repair: &'a Repair<'b>,
    protected: &'a [protect::Rect],
    context: Region,
    center: Position,
}

impl Exterior<'_, '_> {
    fn clean_color(&self, point: Point) -> Result<Option<Color>, String> {
        if !self.repair.inside(point)
            || (0..2).any(|axis| {
                point[axis] < self.context.min[axis] || point[axis] >= self.context.max[axis]
            })
        {
            return Err(decline(NO_SUPPORT));
        }
        if self.repair.coverage(point) > 0.0 || is_protected(self.protected, point) {
            return Ok(None);
        }
        let color = self.repair.color(point);
        if color[3] != 255.0 {
            return Err(decline(NO_SUPPORT));
        }
        Ok(Some(color))
    }

    fn bilinear(&self, point: Position) -> Result<Option<Color>, String> {
        let at = std::array::from_fn::<_, 2, _>(|i| point[i] + self.center[i] - 0.5);
        let [x, y] = at.map(|v| v.floor() as i32);
        let [fx, fy] = sub(at, [f64::from(x), f64::from(y)]);
        let mut result = [0.0; 4];
        for (dy, wy) in [(0, 1.0 - fy), (1, fy)] {
            for (dx, wx) in [(0, 1.0 - fx), (1, fx)] {
                let Some(color) = self.clean_color([x + dx, y + dy])? else {
                    return Ok(None);
                };
                for (sum, value) in result.iter_mut().zip(color) {
                    *sum += value * wx * wy;
                }
            }
        }
        Ok(Some(result))
    }

    fn crossings(&self, radius: f64) -> Result<(Position, Position), String> {
        let phase = |index: f64| index * std::f64::consts::TAU / STEPS as f64;
        let location = |index| {
            let (sin, cos) = phase(index).sin_cos();
            [radius * cos, radius * sin]
        };
        let mut samples = [None; STEPS];
        for (index, sample) in samples.iter_mut().enumerate() {
            *sample = self.bilinear(location(index as f64))?;
        }
        let offset = (STEPS as f64 * 1.8 / (std::f64::consts::TAU * radius)).round() as usize;
        let contrast: [f64; STEPS] = std::array::from_fn(|i| {
            let a = samples[(i + STEPS - offset) % STEPS];
            let b = samples[(i + offset) % STEPS];
            match (a, b) {
                (Some(a), Some(b)) => color_error(a, b),
                _ => 0.0,
            }
        });
        let greatest = |allowed: &dyn Fn(usize) -> bool| {
            (0..STEPS)
                .filter(|&i| allowed(i))
                .max_by(|&a, &b| contrast[a].total_cmp(&contrast[b]))
                .unwrap_or(0)
        };
        let separation = 3 * offset;
        let far = |a: usize, b: usize| {
            let distance = a.abs_diff(b);
            distance.min(STEPS - distance) > separation
        };
        let first = greatest(&|_| true);
        let second = greatest(&|i| far(first, i));
        let third = greatest(&|i| far(first, i) && far(second, i));
        if !far(first, second)
            || contrast[second] < MIN_CONTRAST
            || contrast[second] < contrast[first] * 0.55
        {
            return Err(decline(NO_EDGE));
        }
        if far(first, third)
            && far(second, third)
            && contrast[third] > (contrast[second] * 0.57).max(16.0)
        {
            return Err(decline(CLUTTER));
        }

        let crossing = |i: usize| {
            let from = samples[(i + STEPS - offset) % STEPS]?;
            let to = samples[(i + offset) % STEPS]?;
            let axis = std::array::from_fn::<_, 4, _>(|k| to[k] - from[k]);
            let midpoint: Color = std::array::from_fn(|k| (to[k] + from[k]) * 0.5);
            let project = |sample: Color| {
                (0..3)
                    .map(|k| (sample[k] - midpoint[k]) * axis[k])
                    .sum::<f64>()
            };
            for step in (i + STEPS - offset)..(i + STEPS + offset) {
                let a = project(samples[step % STEPS]?);
                let b = project(samples[(step + 1) % STEPS]?);
                if a <= 0.0 && b > 0.0 {
                    return Some(location(step as f64 - a / (b - a)));
                }
            }
            None
        };
        crossing(first)
            .zip(crossing(second))
            .ok_or_else(|| decline(NO_EDGE))
    }

    fn support(&self, radius: f64) -> Result<Vec<Sample>, String> {
        let mut pixels = Vec::new();
        for point in self.context.points() {
            let position = local(point, self.center);
            let distance = length(position);
            if distance > radius + 0.75 {
                continue;
            }
            if let Some(color) = self.clean_color(point)? {
                pixels.push(Sample { position, color });
            }
        }
        Ok(pixels)
    }
}

#[derive(Clone, Copy)]
struct Flank {
    origin: Position,
    direction: Position,
}

impl Flank {
    fn fit(points: [Position; RINGS]) -> Result<Self, String> {
        // Fit alternating rings and reserve the others for geometric validation.
        let origin = std::array::from_fn(|i| (points[0][i] + points[2][i] + points[4][i]) / 3.0);
        let (mut xx, mut yy, mut xy) = (0.0, 0.0, 0.0);
        for point in [points[0], points[2], points[4]] {
            let [x, y] = sub(point, origin);
            xx += x * x;
            yy += y * y;
            xy += x * y;
        }
        let (sin, cos) = (0.5 * (2.0 * xy).atan2(xx - yy)).sin_cos();
        let mut direction = [cos, sin];
        if dot(direction, sub(points[4], points[0])) < 0.0 {
            direction = direction.map(|v| -v);
        }
        if points
            .into_iter()
            .any(|p| cross(direction, sub(p, origin)).abs() > 0.7)
        {
            return Err(decline(NO_EDGE));
        }
        Ok(Self { origin, direction })
    }
}

struct Boundary {
    origin: Position,
    normals: Vec<Position>,
}

impl Boundary {
    fn fit(points: [[Position; RINGS]; 2], radius: f64) -> Result<Self, String> {
        let a = Flank::fit(points[0])?;
        let b = Flank::fit(points[1])?;
        let angle = dot(a.direction, b.direction);
        if angle <= -0.98 {
            let axis = sub(b.origin, a.origin);
            let normal = [-axis[1] / length(axis), axis[0] / length(axis)];
            let origin = std::array::from_fn(|i| (a.origin[i] + b.origin[i]) * 0.5);
            if dot(origin, normal).abs() > (radius * 0.58).max(1.0)
                || points
                    .into_iter()
                    .flatten()
                    .any(|p| dot(sub(p, origin), normal).abs() > 0.9)
                || [a, b]
                    .into_iter()
                    .any(|arm| dot(arm.direction, normal).abs() > 0.08)
            {
                return Err(decline(NO_EDGE));
            }
            return Ok(Self {
                origin,
                normals: vec![normal],
            });
        }
        let sine = cross(a.direction, b.direction);
        if sine.abs() < 35_f64.to_radians().sin() {
            return Err(decline(NO_EDGE));
        }
        let t = cross(sub(b.origin, a.origin), b.direction) / sine;
        let origin = std::array::from_fn(|i| a.origin[i] + a.direction[i] * t);
        if length(origin) > (radius * 0.65).max(1.0)
            || [a, b]
                .into_iter()
                .any(|arm| dot(sub(arm.origin, origin), arm.direction) < radius)
        {
            return Err(decline(NO_EDGE));
        }
        let [ax, ay] = a.direction;
        let [bx, by] = b.direction;
        Ok(Self {
            origin,
            normals: vec![
                [-ay * sine.signum(), ax * sine.signum()],
                [by * sine.signum(), -bx * sine.signum()],
            ],
        })
    }

    fn distance(&self, point: Position) -> f64 {
        let p = sub(point, self.origin);
        self.normals
            .iter()
            .map(|&n| dot(p, n))
            .fold(f64::INFINITY, f64::min)
    }

    fn coverage(&self, center: Position, shift: f64, blur: f64) -> f64 {
        let distance = self.distance(center) + shift;
        if distance.abs() >= 0.71 + blur {
            return f64::from(distance > 0.0);
        }
        let p = sub(center.map(|v| v - 0.5), self.origin);
        let hard = |offset| {
            let mut polygon = [
                [0.0, 0.0],
                [1.0, 0.0],
                [1.0, 1.0],
                [0.0, 1.0],
                [0.0; 2],
                [0.0; 2],
            ];
            let mut count = 4;
            for &normal in &self.normals {
                (polygon, count) = clip_pixel(&polygon[..count], normal, dot(p, normal) + offset);
            }
            let vertices = &polygon[..count];
            let signed_area = vertices
                .iter()
                .zip(vertices.iter().cycle().skip(1))
                .map(|(&a, &b)| cross(a, b))
                .sum::<f64>();
            (signed_area * 0.5).clamp(0.0, 1.0)
        };
        if blur == 0.0 {
            hard(shift)
        } else {
            (hard(shift - blur) + 2.0 * hard(shift) + hard(shift + blur)) * 0.25
        }
    }
}

struct Sample {
    position: Position,
    color: Color,
}

#[derive(Clone, Copy)]
struct Plane {
    coefficients: [Color; 3],
    scale: f64,
}

impl Plane {
    fn fit(samples: &[&Sample], scale: f64) -> Option<Self> {
        if samples.len() < 16 {
            return None;
        }
        let mut equations = [[0.0; 7]; 3];
        for sample in samples {
            let [x, y] = sample.position.map(|v| v / scale);
            let terms = [1.0, x, y];
            for (row, &a) in equations.iter_mut().zip(&terms) {
                for (sum, b) in row.iter_mut().zip(terms.into_iter().chain(sample.color)) {
                    *sum += a * b;
                }
            }
        }
        for col in 0..3 {
            let pivot = (col..3)
                .max_by(|&a, &b| equations[a][col].abs().total_cmp(&equations[b][col].abs()))
                .unwrap();
            equations.swap(col, pivot);
            let divisor = equations[col][col];
            if divisor.abs() < 0.01 {
                return None;
            }
            let row = equations[col].map(|value| value / divisor);
            for (i, other) in equations.iter_mut().enumerate() {
                if i != col {
                    let factor = other[col];
                    for (entry, term) in other.iter_mut().zip(row) {
                        *entry -= factor * term;
                    }
                }
            }
            equations[col] = row;
        }
        Some(Self {
            coefficients: equations.map(|row| [row[3], row[4], row[5], 255.0]),
            scale,
        })
    }

    fn color(self, [x, y]: Position) -> Color {
        let [mean, dx, dy] = self.coefficients;
        std::array::from_fn(|i| {
            if i == 3 {
                255.0
            } else {
                (mean[i] + (dx[i] * x + dy[i] * y) / self.scale).clamp(0.0, 255.0)
            }
        })
    }
}

struct Model {
    boundary: Boundary,
    tones: [Plane; 2],
    noise: [f64; 2],
    shift: f64,
    blur: f64,
}

impl Model {
    fn fit(
        boundary: Boundary,
        samples: &[Sample],
        radius: f64,
        work: &mut Work<'_>,
    ) -> Result<Self, String> {
        let side = |position, i| boundary.distance(position) * (2.0 * i as f64 - 1.0);
        let mut tones = Vec::with_capacity(2);
        let mut noise = [0.0; 2];
        for (i, deviation) in noise.iter_mut().enumerate() {
            let training: Vec<_> = samples
                .iter()
                .filter(|sample| {
                    side(sample.position, i) > 3.2 && length(sample.position) > radius + 2.0
                })
                .collect();
            let initial = Plane::fit(&training, radius + 12.0).ok_or_else(|| decline(NO_EDGE))?;
            let mut errors: Vec<_> = training
                .iter()
                .map(|sample| color_error(sample.color, initial.color(sample.position)))
                .collect();
            errors.sort_unstable_by(f64::total_cmp);
            let threshold = (errors[errors.len() * 3 / 4] * 1.8).max(4.0);
            let consensus: Vec<_> = training
                .iter()
                .copied()
                .filter(|sample| {
                    color_error(sample.color, initial.color(sample.position)) <= threshold
                })
                .collect();
            let plane = Plane::fit(&consensus, radius + 12.0).ok_or_else(|| decline(NO_EDGE))?;
            errors = training
                .iter()
                .map(|sample| color_error(sample.color, plane.color(sample.position)))
                .collect();
            errors.sort_unstable_by(f64::total_cmp);
            *deviation = errors[errors.len() * 9 / 10];
            tones.push(plane);
        }
        let tones = [tones[0], tones[1]];
        let contrast = color_error(
            tones[0].color(boundary.origin),
            tones[1].color(boundary.origin),
        );
        if contrast < MIN_CONTRAST
            || noise
                .into_iter()
                .any(|value| value > (contrast * 0.16).min(17.0))
        {
            return Err(decline(CLUTTER));
        }
        let edge: Vec<_> = samples
            .iter()
            .filter(|sample| boundary.distance(sample.position).abs() < 2.4)
            .collect();
        if edge.len() < 16 {
            return Err(decline(NO_EDGE));
        }
        let mut model = Self {
            boundary,
            tones,
            noise,
            shift: 0.0,
            blur: 0.0,
        };
        let mut best = f64::INFINITY;
        // Calibrate the antialiasing and subpixel intercept on observed edge pixels.
        work.charge(edge.len() * 35 * 17)?;
        for shift in [0.0, -0.2, 0.2, -0.4, 0.4, -0.6, 0.6] {
            for blur in [0.0, 0.4, 0.8, 1.2, 1.6] {
                let error = edge
                    .iter()
                    .map(|sample| {
                        color_error(sample.color, model.predict(sample.position, shift, blur))
                            .powi(2)
                    })
                    .sum::<f64>();
                if error < best {
                    best = error;
                    model.shift = shift;
                    model.blur = blur;
                }
            }
        }
        // Check every clean rim pixel, including the space between the rings.
        // A severe isolated deviation can be a legitimate detail crossing the mark.
        for sample in samples {
            let p = sample.position;
            let distance = model.boundary.distance(p) + model.shift;
            let allowance = if distance.abs() < 2.1 {
                contrast * 0.15
            } else {
                0.0
            };
            let tolerance = (model.noise_at(p) * 2.55 + 3.0 + allowance).max(13.0);
            if color_error(sample.color, model.base(p)) > tolerance {
                return Err(decline(CLUTTER));
            }
        }
        Ok(model)
    }

    fn predict(&self, position: Position, shift: f64, blur: f64) -> Color {
        let weight = self.boundary.coverage(position, shift, blur);
        let [a, b] = self.tones.map(|plane| plane.color(position));
        std::array::from_fn(|i| (b[i] - a[i]).mul_add(weight, a[i]))
    }

    fn base(&self, position: Position) -> Color {
        self.predict(position, self.shift, self.blur)
    }

    fn noise_at(&self, position: Position) -> f64 {
        let weight = self.boundary.coverage(position, self.shift, self.blur);
        (self.noise[1] - self.noise[0]).mul_add(weight, self.noise[0])
    }

    fn reconstruct(
        &self,
        position: Position,
        samples: &[Sample],
        work: &mut Work<'_>,
    ) -> Result<Color, String> {
        let mut base = self.base(position);
        let distance = self.boundary.distance(position) + self.shift;
        let side = usize::from(distance >= 0.0);
        let texture = self.noise[side];
        if distance.abs() < 1.3 || texture < 1.0 {
            return Ok(base);
        }
        // Transport a clean same-side residual with the local illumination removed.
        // Prefer a translated source point over averaging neighboring grain.
        let normal = self.boundary.normals[0];
        let tangent = [-normal[1], normal[0]];
        let sign = if dot(position, tangent) >= 0.0 {
            1.0
        } else {
            -1.0
        };
        let extent = self.tones[side].scale;
        let target = std::array::from_fn(|i| position[i] + tangent[i] * extent * 0.8 * sign);
        work.charge(samples.len())?;
        let donor = samples
            .iter()
            .filter(|sample| {
                let d = self.boundary.distance(sample.position) + self.shift;
                usize::from(d >= 0.0) == side && d.abs() >= 2.65
            })
            .min_by(|a, b| {
                length(sub(a.position, target)).total_cmp(&length(sub(b.position, target)))
            });
        if let Some(donor) = donor {
            let tone = self.tones[side].color(donor.position);
            for i in 0..3 {
                let grain = (donor.color[i] - tone[i]).clamp(-texture * 1.45, texture * 1.45);
                base[i] = (base[i] + grain).clamp(0.0, 255.0);
            }
        }
        Ok(base)
    }
}

fn is_protected(rects: &[protect::Rect], [x, y]: Point) -> bool {
    protect::contains(rects, x as usize, y as usize)
}

fn neighbors([x, y]: Point) -> [Point; 4] {
    [[x - 1, y], [x + 1, y], [x, y - 1], [x, y + 1]]
}

fn hull_area(mut points: Vec<Point>) -> f64 {
    points.sort_unstable();
    points.dedup();
    let mut outline: Vec<Position> = Vec::new();
    for reverse in [false, true] {
        let start = outline.len();
        let sequence = (0..points.len()).map(|i| if reverse { points.len() - 1 - i } else { i });
        for i in sequence {
            let next = points[i].map(f64::from);
            while outline.len() >= start + 2 {
                let end = outline.len();
                let [a, b] = [outline[end - 2], outline[end - 1]];
                if cross(sub(b, a), sub(next, b)) > 0.0 {
                    break;
                }
                outline.pop();
            }
            outline.push(next);
        }
        outline.pop();
    }
    outline
        .iter()
        .zip(outline.iter().cycle().skip(1))
        .map(|(&a, &b)| cross(a, b))
        .sum::<f64>()
        * 0.5
}

fn local(point: Point, center: Position) -> Position {
    sub(point.map(|v| f64::from(v) + 0.5), center)
}

fn color_error(a: Color, b: Color) -> f64 {
    a.into_iter()
        .zip(b)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f64::max)
}

fn mixture_error(observed: Color, background: Color, pigment: Color) -> f64 {
    let axis: Color = std::array::from_fn(|i| pigment[i] - background[i]);
    let denominator = axis.into_iter().map(|value| value * value).sum::<f64>();
    if denominator < 1.0 {
        return color_error(observed, background);
    }
    let projection = (0..3)
        .map(|i| axis[i] * (observed[i] - background[i]))
        .sum::<f64>();
    let weight = (projection / denominator).clamp(0.0, 1.0);
    let mixture = std::array::from_fn(|i| axis[i] * weight + background[i]);
    color_error(observed, mixture)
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

fn length([x, y]: Position) -> f64 {
    x.hypot(y)
}
