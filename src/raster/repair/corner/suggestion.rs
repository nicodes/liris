//! Estimate two outward rays from repeated transitions on clean annuli.
use super::{
    Color, Guide, MAX_SIDE, Position, Region, Repair, Work, add, color_error, cross, dot, protect,
    ramp_position, sample, sub,
};

const RINGS: usize = 5;
const SAMPLES: usize = 192;
const MAX_ERROR: f64 = 0.6;
const NO_CONSENSUS: &str =
    "Could not verify two straight contrasting edges outside the marked repair area";

#[derive(serde::Serialize)]
pub(in crate::raster::repair) struct Evidence {
    pub(in crate::raster::repair) points: [Position; 3],
    pub(in crate::raster::repair) max_residual_pixels: f64,
    pub(in crate::raster::repair) rings: usize,
}

impl Repair<'_> {
    pub(in crate::raster::repair) fn propose_corner(
        &self,
        context: Region,
        center: Position,
        protected: &[protect::Rect],
        work: &mut Work<'_>,
    ) -> Result<Evidence, String> {
        let [_, _, width, height] = self.bounds.rect();
        if self.mask.dab_count != 1 || width.max(height) > MAX_SIDE {
            return Err(
                "Corner suggestion requires one marked dab at most 32 source pixels wide".into(),
            );
        }
        if self.coverage(center.map(|v| v.floor() as i32)) <= 0.0 {
            return Err("Choose a marked spot inside the source image".into());
        }
        let initial = f64::from(width.max(height)) * 0.5 + 3.0;
        work.charge(RINGS * SAMPLES * 8 * (1 + protected.len()))?;
        let mut samples = Vec::with_capacity(RINGS * SAMPLES);
        for ring in 0..RINGS {
            let radius = initial + 4.0 * ring as f64;
            for step in 0..SAMPLES {
                let (sin, cos) = phase(step as f64).sin_cos();
                let point = add(center, [cos, sin], radius);
                let tone=sample(self,context,point,protected).ok_or(
                    "Corner suggestion needs opaque, unprotected support around the full marked spot")?;
                samples.push(tone);
            }
        }
        let tones = estimate_tones(&samples)?;
        let contrast = color_error(tones[0], tones[1]);
        // Independently check the near perimeter for a third color, including
        // the inner fringe where a small legitimate detail can straddle the dab.
        let [_, _, width, height] = self.bounds.rect();
        let fringe = Region {
            min: std::array::from_fn(|i| (self.bounds.min[i] - 5).max(context.min[i])),
            max: std::array::from_fn(|i| (self.bounds.max[i] + 5).min(context.max[i])),
        };
        work.charge(((width + 10) * (height + 10)) as usize * (1 + protected.len()))?;
        for [x, y] in fringe.points() {
            if protect::contains(protected, x as usize, y as usize) {
                continue;
            }
            let [dx, dy] = sub([f64::from(x) + 0.5, f64::from(y) + 0.5], center);
            if !(initial - 4.5..=initial + 1.0).contains(&dx.hypot(dy)) {
                continue;
            }
            let observed = self.color([x, y]);
            if observed[3] != 255.0 || palette_error(observed, tones) > (contrast * 0.18).max(8.0) {
                return Err(
                    "Corner suggestion found additional color or transparency near the marked spot"
                        .into(),
                );
            }
        }
        let mut crossings = [[[0.0; 2]; RINGS]; 2];
        for (ring, colors) in samples.chunks_exact(SAMPLES).enumerate() {
            let mut transitions = [None; 2];
            let project = |color| ramp_position(color, tones);
            if colors
                .iter()
                .any(|&color| palette_error(color, tones) > (contrast * 0.22).max(6.0))
            {
                return Err(NO_CONSENSUS.into());
            }
            let plateau = [
                colors
                    .iter()
                    .filter(|&&color| project(color) <= 0.15)
                    .count(),
                colors
                    .iter()
                    .filter(|&&color| project(color) >= 0.85)
                    .count(),
            ];
            if plateau.into_iter().any(|count| count < 10) {
                return Err(NO_CONSENSUS.into());
            }
            for step in 0..SAMPLES {
                let a = project(colors[step]);
                let b = project(colors[(step + 1) % SAMPLES]);
                if (a >= 0.5) == (b >= 0.5) {
                    continue;
                }
                let polarity = usize::from(a >= 0.5);
                let angle = phase(step as f64 + (0.5 - a) / (b - a));
                let (sin, cos) = angle.sin_cos();
                let point = add(center, [cos, sin], initial + 4.0 * ring as f64);
                if transitions[polarity].replace(point).is_some() {
                    return Err(NO_CONSENSUS.into());
                }
            }
            for (arm, point) in transitions.into_iter().enumerate() {
                crossings[arm][ring] = point.ok_or(NO_CONSENSUS)?;
            }
        }
        let lines = crossings.map(Line::fit);
        let [a, b] = lines;
        let cross_product = cross(a.ray, b.ray);
        if cross_product.abs() < 35_f64.to_radians().sin() {
            return Err(NO_CONSENSUS.into());
        }
        let vertex = add(
            a.center,
            a.ray,
            cross(sub(b.center, a.center), b.ray) / cross_product,
        );
        if lines
            .iter()
            .any(|line| dot(sub(line.center, vertex), line.ray) < initial * 0.75)
        {
            return Err(NO_CONSENSUS.into());
        }
        let error = lines
            .into_iter()
            .zip(crossings)
            .flat_map(|(line, points)| {
                [points[1], points[3]].map(|point| cross(line.ray, sub(point, line.center)).abs())
            })
            .fold(0.0, f64::max);
        if error > MAX_ERROR {
            return Err("Visible edges bend or disagree with the held-out corner support".into());
        }
        // Both guides lie outside the damaged area and between independently
        // measured crossings. The existing manual repair performs the final
        // contrast, coherent-color and rim-detail checks before use.
        let guides =
            lines.map(|line| add(vertex, line.ray, dot(sub(line.center, vertex), line.ray)));
        let points = [vertex, guides[0], guides[1]];
        Guide::fit(self, context, points, protected, work)?;
        Ok(Evidence {
            points,
            max_residual_pixels: error,
            rings: RINGS,
        })
    }
}

fn phase(index: f64) -> f64 {
    index * std::f64::consts::TAU / SAMPLES as f64
}

fn palette_error(color: Color, tones: [Color; 2]) -> f64 {
    let mix = ramp_position(color, tones).clamp(0.0, 1.0);
    let expected = std::array::from_fn(|i| tones[0][i] + mix * (tones[1][i] - tones[0][i]));
    color_error(color, expected)
}

fn estimate_tones(samples: &[Color]) -> Result<[Color; 2], String> {
    let tail = samples.len() / 16;
    let mut rank: Vec<usize> = (0..samples.len()).collect();
    let (mut channel, mut contrast) = (0, 0.0);
    for index in [0, 1, 2] {
        rank.sort_unstable_by(|&a, &b| samples[a][index].total_cmp(&samples[b][index]));
        let span = samples[rank[rank.len() - 1 - tail]][index] - samples[rank[tail]][index];
        if span > contrast {
            (channel, contrast) = (index, span);
        }
    }
    if contrast < 26.0 {
        return Err(
            "Corner suggestion needs stronger separation between the two surrounding tones".into(),
        );
    }
    rank.sort_unstable_by(|&a, &b| samples[a][channel].total_cmp(&samples[b][channel]));
    let quantiles = [
        &rank[tail / 2..tail + tail / 2],
        &rank[rank.len() - tail - tail / 2..rank.len() - tail / 2],
    ];
    Ok(quantiles.map(|indices| {
        std::array::from_fn(|i| {
            indices.iter().map(|&at| samples[at][i]).sum::<f64>() / indices.len() as f64
        })
    }))
}

#[derive(Clone, Copy)]
struct Line {
    center: Position,
    ray: Position,
}

impl Line {
    fn fit(points: [Position; RINGS]) -> Self {
        let fit = [points[0], points[2], points[4]];
        let center = std::array::from_fn(|i| {
            fit.iter().map(|point| point[i]).sum::<f64>() / fit.len() as f64
        });
        let (mut xx, mut yy, mut xy) = (0.0, 0.0, 0.0);
        for point in fit {
            let [x, y] = sub(point, center);
            xx += x * x;
            yy += y * y;
            xy += x * y;
        }
        let (sin, cos) = (0.5 * (2.0 * xy).atan2(xx - yy)).sin_cos();
        let mut ray = [cos, sin];
        if dot(ray, sub(points[4], points[0])) < 0.0 {
            ray = ray.map(|value| -value);
        }
        Self { center, ray }
    }
}
