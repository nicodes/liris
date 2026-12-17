use super::{Color, Point, Region, Repair, Work};

const RADIUS: i32 = 64;
const DENSE_RADIUS: i32 = 24;
const CONTEXT: usize = 64;
const DIRECTIONS: [Point; 16] = [
    [1, 0],
    [0, 1],
    [1, 1],
    [1, -1],
    [2, 1],
    [2, -1],
    [1, 2],
    [1, -2],
    [3, 1],
    [3, -1],
    [1, 3],
    [1, -3],
    [2, 3],
    [2, -3],
    [3, 2],
    [3, -2],
];

#[derive(Clone, Copy)]
pub(super) struct Patch {
    shift: Point,
    bias: Color,
    pub(super) score: f64,
    context_variance: f64,
}

impl Patch {
    pub(super) fn is_texture_guide(self) -> bool {
        // A patch can preserve a strong edge even when its individual grain
        // differs. Require its mismatch to be small relative to the context's
        // variance, with an absolute ceiling on residual color error.
        self.score <= 24.0_f64.max((self.context_variance * 0.25).min(900.0))
    }

    pub(super) fn sample(self, repair: &Repair<'_>, point: Point) -> Option<Color> {
        let source = shift(point, self.shift);
        (repair.inside(source) && repair.coverage(source) == 0.0).then(|| repair.color(source))
    }

    pub(super) fn color(self, repair: &Repair<'_>, point: Point) -> Color {
        let original = repair.color(shift(point, self.shift));
        std::array::from_fn(|i| original[i] + self.bias[i])
    }
}

impl Repair<'_> {
    pub(super) fn find_proximity_patch(
        &self,
        tile: Region,
        work: &mut Work<'_>,
    ) -> Result<Option<Patch>, String> {
        let ring = Region {
            min: [(tile.min[0] - 4).max(0), (tile.min[1] - 4).max(0)],
            max: [
                (tile.max[0] + 4).min(self.size[0]),
                (tile.max[1] + 4).min(self.size[1]),
            ],
        };
        let context = self.context(ring, work)?;
        if context.len() < 4 {
            return Ok(None);
        }
        let mut best = None::<(f64, Patch)>;
        // Compare discrete nearby neighborhoods so the result is not
        // sensitive to single-pixel changes in the brush bounds.
        for y in -6..=6 {
            for x in -6..=6 {
                let delta = [x * 10, y * 10];
                let translated = ring.shifted(delta);
                if translated.min.into_iter().any(|v| v < 0)
                    || translated
                        .max
                        .into_iter()
                        .zip(self.size)
                        .any(|(v, limit)| v > limit)
                {
                    continue;
                }
                if let Some(patch) = self.match_patch(tile, delta, &context, work)? {
                    let distance = f64::from(x * x + y * y);
                    let score = patch.score + 2.0 * distance;
                    if best.is_none_or(|(old, _)| score < old) {
                        best = Some((score, patch));
                    }
                }
            }
        }
        Ok(best.map(|(_, patch)| patch))
    }

    pub(super) fn find_patch(
        &self,
        tile: Region,
        work: &mut Work<'_>,
    ) -> Result<Option<Patch>, String> {
        let margin = 5;
        let ring = Region {
            min: [(tile.min[0] - margin).max(0), (tile.min[1] - margin).max(0)],
            max: [
                (tile.max[0] + margin).min(self.size[0]),
                (tile.max[1] + margin).min(self.size[1]),
            ],
        };
        let context = self.context(ring, work)?;
        if context.len() < 4 {
            return Ok(None);
        }
        let min = [(-RADIUS).max(-tile.min[0]), (-RADIUS).max(-tile.min[1])];
        let max = [
            RADIUS.min(self.size[0] - tile.max[0]),
            RADIUS.min(self.size[1] - tile.max[1]),
        ];
        let mut best = None;
        let mut nearby = Vec::new();
        for dy in min[1]..=max[1] {
            for dx in min[0]..=max[0] {
                let dense = dx.abs() <= DENSE_RADIUS && dy.abs() <= DENSE_RADIUS;
                if !(dense || dx % 3 == 0 && dy % 3 == 0 || dx == 0 || dy == 0) {
                    continue;
                }
                let Some(patch) = self.match_patch(tile, [dx, dy], &context, work)? else {
                    continue;
                };
                if is_better(patch, best) {
                    best = Some(patch);
                }
                if !dense {
                    let index =
                        nearby.partition_point(|existing: &Patch| existing.score <= patch.score);
                    if index < 8 {
                        nearby.insert(index, patch);
                        nearby.truncate(8);
                    }
                }
            }
        }
        for patch in nearby {
            for dy in patch.shift[1] - 2..=patch.shift[1] + 2 {
                for dx in patch.shift[0] - 2..=patch.shift[0] + 2 {
                    if dx < min[0] || dy < min[1] || dx > max[0] || dy > max[1] {
                        continue;
                    }
                    if let Some(patch) = self.match_patch(tile, [dx, dy], &context, work)?
                        && is_better(patch, best)
                    {
                        best = Some(patch);
                    }
                }
            }
        }
        if let Some(ref mut patch) = best {
            work.charge(context.len())?;
            patch.context_variance = context_variance(&context);
        }
        Ok(best)
    }

    fn context(&self, ring: Region, work: &mut Work<'_>) -> Result<Vec<(Point, Color)>, String> {
        let known = ring
            .points()
            .filter(|&p| self.coverage(p) == 0.0)
            .collect::<Vec<_>>();
        let samples = known.len().min(CONTEXT);
        let picked = (0..samples)
            .map(|i| i * known.len() / samples)
            .collect::<Vec<_>>();
        let mut context = picked
            .iter()
            .map(|&index| {
                let p = known[index];
                (p, self.color(p))
            })
            .collect::<Vec<_>>();
        if known.len() <= samples {
            return Ok(context);
        }
        work.charge(known.len() * 5)?;
        // Keep spatial samples and add strong gradient samples so that a rare
        // thin line or band cannot disappear through uniform subsampling.
        let mut edges = Vec::new();
        for (index, &point) in known.iter().enumerate() {
            if picked.binary_search(&index).is_ok() {
                continue;
            }
            let color = self.color(point);
            let strength = [[-1, 0], [1, 0], [0, -1], [0, 1]]
                .into_iter()
                .map(|delta| shift(point, delta))
                .filter(|&p| self.inside(p) && self.coverage(p) == 0.0)
                .map(|p| difference(color, self.color(p)))
                .fold(0.0, f64::max);
            if strength > 64.0 {
                edges.push((strength, index));
            }
        }
        edges.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        context.extend(edges.into_iter().take(24).map(|(_, index)| {
            let p = known[index];
            (p, self.color(p))
        }));
        Ok(context)
    }

    fn match_patch(
        &self,
        tile: Region,
        delta: Point,
        context: &[(Point, Color)],
        work: &mut Work<'_>,
    ) -> Result<Option<Patch>, String> {
        work.charge(1)?;
        if self.occupied(tile.shifted(delta)) {
            return Ok(None);
        }
        work.charge(context.len())?;
        let (mut sum, mut squared) = ([0.0; 4], [0.0; 4]);
        let mut count = 0;
        for &(position, target) in context {
            let point = shift(position, delta);
            if !self.inside(point) || self.coverage(point) > 0.0 {
                continue;
            }
            let candidate = self.color(point);
            for i in 0..4 {
                let error = target[i] - candidate[i];
                sum[i] += error;
                squared[i] += error * error;
            }
            count += 1;
        }
        if count * 2 < context.len() {
            return Ok(None);
        }
        let denom = count as f64;
        let bias = sum.map(|v| v / denom);
        let variance = squared
            .into_iter()
            .zip(bias)
            .map(|(sq, mean)| (sq / denom - mean * mean).max(0.0))
            .sum::<f64>();
        let tone = bias.iter().map(|v| v * v).sum::<f64>();
        let distance = f64::from(delta[0] * delta[0] + delta[1] * delta[1]);
        let missing = (context.len() - count) as f64 / context.len() as f64;
        let score = variance + 0.000_2 * tone + 0.000_5 * distance + 4.0 * missing;
        Ok(Some(Patch {
            shift: delta,
            bias,
            score,
            context_variance: 0.0,
        }))
    }

    pub(super) fn directional(
        &self,
        point: Point,
        work: &mut Work<'_>,
    ) -> Result<Option<(f64, Color)>, String> {
        let mut best = None::<(f64, Color)>;
        let mut one_sided = None::<(i32, Color)>;
        for [dx, dy] in DIRECTIONS {
            let a = self.ray(point, [-dx, -dy], work)?;
            let b = self.ray(point, [dx, dy], work)?;
            let distance = dx * dx + dy * dy;
            if let (Some((first, ca)), Some((last, cb))) = (a, b) {
                let color = std::array::from_fn(|i| {
                    (ca[i] * f64::from(last) + cb[i] * f64::from(first)) / f64::from(first + last)
                });
                let variance = difference(ca, cb);
                let near = shift(point, [-dx * first, -dy * first]);
                let far = shift(point, [dx * last, dy * last]);
                let edge = self.edge_support([near, far], [dx, dy], [ca, cb], work)?;
                let score =
                    variance + 0.01 * f64::from(distance * (first + last) * (first + last)) - edge;
                if best.is_none_or(|(prior, _)| score < prior) {
                    best = Some((score, color));
                }
            }
            for (steps, color) in a.into_iter().chain(b) {
                let squared = steps * steps * distance;
                if one_sided.is_none_or(|(prior, _)| squared < prior) {
                    one_sided = Some((squared, color));
                }
            }
        }
        Ok(best
            .or_else(|| one_sided.map(|(distance, color)| (65535.0 + f64::from(distance), color))))
    }

    fn edge_support(
        &self,
        ends: [Point; 2],
        along: Point,
        colors: [Color; 2],
        work: &mut Work<'_>,
    ) -> Result<f64, String> {
        let [dx, dy] = along;
        let sideways = [-dy.signum(), dx.signum()];
        let mut evidence = 0.0_f64;
        for side in [-1, 1] {
            let mut cross = [None; 2];
            for (i, end) in ends.into_iter().enumerate() {
                let away = if i == 0 { -1 } else { 1 };
                for n in 0..3 {
                    let p = shift(
                        end,
                        [
                            side * sideways[0] + away * n * dx,
                            side * sideways[1] + away * n * dy,
                        ],
                    );
                    work.charge(1)?;
                    if !self.inside(p) {
                        break;
                    }
                    if self.coverage(p) == 0.0 {
                        cross[i] = Some(self.color(p));
                        break;
                    }
                }
            }
            if let [Some(a), Some(b)] = cross {
                let agreement = difference(a, b);
                let contrast = difference(a, colors[0]).min(difference(b, colors[1]));
                evidence = evidence.max((0.38 * contrast.min(16000.0) - agreement).max(0.0));
            }
        }
        Ok(evidence)
    }

    fn ray(
        &self,
        mut point: Point,
        delta: Point,
        work: &mut Work<'_>,
    ) -> Result<Option<(i32, Color)>, String> {
        for step in 1..=RADIUS {
            point = shift(point, delta);
            if !self.inside(point) {
                break;
            }
            work.charge(1)?;
            if self.coverage(point) == 0.0 {
                return Ok(Some((step, self.color(point))));
            }
        }
        Ok(None)
    }
}

fn shift([x, y]: Point, [dx, dy]: Point) -> Point {
    [x + dx, y + dy]
}

fn is_better(candidate: Patch, best: Option<Patch>) -> bool {
    best.is_none_or(|old| candidate.score < old.score)
}

fn difference(first: Color, second: Color) -> f64 {
    first.iter().zip(second).map(|(a, b)| (a - b).powi(2)).sum()
}

fn context_variance(context: &[(Point, Color)]) -> f64 {
    let mut sum = [0.0; 4];
    let mut squares = [0.0; 4];
    for &(_, color) in context {
        for (index, channel) in color.into_iter().enumerate() {
            sum[index] += channel;
            squares[index] += channel * channel;
        }
    }
    let count = context.len() as f64;
    sum.into_iter()
        .zip(squares)
        .map(|(sum, square)| (square / count - (sum / count).powi(2)).max(0.0))
        .sum()
}
