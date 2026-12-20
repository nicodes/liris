use super::{Color, Point, Region, Repair, Work};

mod angled;

const CONTEXT_MARGIN: i32 = 5;
const MAX_STRUCTURE_SIDE: usize = 128;
const SPATIAL_TOLERANCE: f64 = 2.0;
const MIN_EDGE_CONTRAST: f64 = 32.0;

pub(super) enum Structure {
    Separable {
        start: Point,
        axes: [Vec<Color>; 2],
        pivot: Color,
    },
    Corner {
        corner: Point,
        orientation: Point,
        colors: [Color; 2],
    },
    AngledCorner {
        arms: [Line; 2],
        colors: [Color; 2],
    },
    Edge {
        normal: [f64; 2],
        offset: f64,
        colors: [Color; 2],
    },
}

impl Structure {
    pub(super) fn color(&self, point: Point) -> Color {
        match self {
            Self::Separable { start, axes, pivot } => {
                let [x, y] = std::array::from_fn(|i| (point[i] - start[i]) as usize);
                combined(axes[0][x], axes[1][y], *pivot)
            }
            Self::Corner { colors, .. }
            | Self::AngledCorner { colors, .. }
            | Self::Edge { colors, .. } => colors[self.side(point)],
        }
    }
    pub(super) fn side(&self, point: Point) -> usize {
        match self {
            Self::Corner {
                corner,
                orientation,
                ..
            } => usize::from(in_corner(point, *corner, *orientation)),
            Self::Edge { normal, offset, .. } => usize::from(project(point, *normal) >= *offset),
            Self::AngledCorner { arms, .. } => usize::from(
                arms.iter()
                    .all(|arm| project(point, arm.normal) >= arm.offset),
            ),
            Self::Separable { .. } => 0,
        }
    }

    pub(super) fn accepts_tone(&self, point: Point, color: Color) -> bool {
        match self {
            Self::Corner { colors, .. }
            | Self::AngledCorner { colors, .. }
            | Self::Edge { colors, .. } => {
                error(color, self.color(point)) <= error(colors[0], colors[1]) / 3.0
            }
            Self::Separable { .. } => true,
        }
    }
}

impl Repair<'_> {
    pub(super) fn continued_structure(
        &self,
        work: &mut Work<'_>,
    ) -> Result<Option<Structure>, String> {
        if self.mask.width.max(self.mask.height) > MAX_STRUCTURE_SIDE {
            return Ok(None);
        }
        let ring = Region {
            min: std::array::from_fn(|i| (self.bounds.min[i] - CONTEXT_MARGIN).max(0)),
            max: std::array::from_fn(|i| (self.bounds.max[i] + CONTEXT_MARGIN).min(self.size[i])),
        };
        let [width, height] = span(ring);
        work.charge(width * height)?;
        let known = ring
            .points()
            .filter(|&p| self.coverage(p) == 0.0)
            .map(|p| (p, self.color(p)))
            .collect::<Vec<_>>();
        if known.len() < 12 {
            return Ok(None);
        }
        if let Some(model) = self.separable(ring, &known, work)? {
            return Ok(Some(model));
        }
        let Some((mut clusters, colors)) = two_colors(&known, work)? else {
            return Ok(None);
        };
        if let Some(model) = corner(ring, &clusters, colors, work)? {
            return Ok(Some(model));
        }
        // A stroke can hide a whole transition at the image boundary. If
        // the pixels under the stroke include a distinct third tone, use the
        // surviving pixels which match the two known tones as extra evidence.
        // The model still needs both observed transitions and must explain
        // all of the clean exterior.
        let count = clusters.len();
        let mut outlier = false;
        for point in self.bounds.points().filter(|&p| self.coverage(p) > 0.0) {
            work.charge(1)?;
            let color = self.color(point);
            if let Some(id) = colors
                .iter()
                .position(|&known| error(known, color) <= SPATIAL_TOLERANCE)
            {
                clusters.push((point, id));
            } else {
                outlier = true;
            }
        }
        if outlier && clusters.len() >= count + 4 {
            corner(ring, &clusters, colors, work)
        } else {
            Ok(None)
        }
    }

    pub(super) fn textured_boundary(
        &self,
        bounds: Region,
        work: &mut Work<'_>,
    ) -> Result<Option<Structure>, String> {
        if self.mask.width.max(self.mask.height) > MAX_STRUCTURE_SIDE {
            return Ok(None);
        }
        let ring = Region {
            min: std::array::from_fn(|i| (bounds.min[i] - CONTEXT_MARGIN).max(0)),
            max: std::array::from_fn(|i| (bounds.max[i] + CONTEXT_MARGIN).min(self.size[i])),
        };
        let [width, height] = span(ring);
        work.charge(width * height)?;
        let known: Vec<_> = ring
            .points()
            .filter(|&point| self.coverage(point) == 0.0)
            .map(|point| (point, self.color(point)))
            .collect();
        let Some((classified, colors)) = separated_tones(&known, work)? else {
            return Ok(None);
        };
        if let Some(model) = corner(ring, &classified, colors, work)? {
            return Ok(Some(model));
        }
        let transitions = clean_transitions(ring, &classified, work)?;
        if let Some(model) = fitted_edge(&classified, colors, &transitions) {
            return Ok(Some(model));
        }
        angled::fit(self, ring, &classified, colors, &transitions, work)
    }

    fn separable(
        &self,
        ring: Region,
        known: &[(Point, Color)],
        work: &mut Work<'_>,
    ) -> Result<Option<Structure>, String> {
        // An unmasked row and column give independent samples of the two
        // profiles. Use both sides when available and verify the entire ring.
        let anchors: [Vec<i32>; 2] = std::array::from_fn(|axis| {
            [self.bounds.min[axis] - 1, self.bounds.max[axis]]
                .into_iter()
                .filter(|a| (ring.min[axis]..ring.max[axis]).contains(a))
                .collect()
        });
        if anchors.iter().any(Vec::is_empty) {
            return Ok(None);
        }
        let [width, height] = span(ring);
        work.charge((width + height) * 2 + 4)?;
        let sample = |axis: usize, coordinate: i32| {
            let mut sum = [0.0; 4];
            for &anchor in &anchors[1 - axis] {
                let mut point = [coordinate; 2];
                point[1 - axis] = anchor;
                accumulate(&mut sum, self.color(point));
            }
            sum.map(|value| value / anchors[1 - axis].len() as f64)
        };
        let axes: [Vec<Color>; 2] = std::array::from_fn(|axis| {
            (ring.min[axis]..ring.max[axis])
                .map(|coordinate| sample(axis, coordinate))
                .collect()
        });
        if !axes.iter().any(|axis| curved(axis)) {
            return Ok(None);
        }
        let mut pivot = [0.0; 4];
        for &x in &anchors[0] {
            accumulate(&mut pivot, sample(0, x));
        }
        pivot = pivot.map(|value| value / anchors[0].len() as f64);
        let model = Structure::Separable {
            start: ring.min,
            axes,
            pivot,
        };
        for &(point, color) in known {
            work.charge(1)?;
            if error(model.color(point), color) > SPATIAL_TOLERANCE {
                return Ok(None);
            }
        }
        Ok(Some(model))
    }
}

type Classified = (Point, usize);
type Palette = (Vec<Classified>, [Color; 2]);

fn two_colors(known: &[(Point, Color)], work: &mut Work<'_>) -> Result<Option<Palette>, String> {
    let first = known[0].1;
    work.charge(known.len())?;
    let Some(second) = known
        .iter()
        .map(|&(_, c)| c)
        .find(|&color| error(first, color) >= MIN_EDGE_CONTRAST)
    else {
        return Ok(None);
    };
    let mut positions = Vec::with_capacity(known.len());
    let mut totals = [[0.0; 4]; 2];
    let mut counts = [0; 2];
    for &(point, color) in known {
        work.charge(1)?;
        let id = usize::from(error(second, color) < error(first, color));
        if error(color, [first, second][id]) > SPATIAL_TOLERANCE {
            return Ok(None);
        }
        positions.push((point, id));
        accumulate(&mut totals[id], color);
        counts[id] += 1;
    }
    if counts.into_iter().any(|n| n < 4) {
        return Ok(None);
    }
    Ok(Some((
        positions,
        std::array::from_fn(|i| totals[i].map(|v| v / f64::from(counts[i]))),
    )))
}

// Demand color clusters whose separation exceeds the detail inside either
// cluster. Smooth ramps cannot satisfy the same test.
fn separated_tones(
    known: &[(Point, Color)],
    work: &mut Work<'_>,
) -> Result<Option<Palette>, String> {
    let Some(&(_, first)) = known.first() else {
        return Ok(None);
    };
    let farthest = |reference| {
        known
            .iter()
            .map(|&(_, color)| color)
            .max_by(|&a, &b| error(a, reference).total_cmp(&error(b, reference)))
            .unwrap_or(first)
    };
    work.charge(known.len() * 6)?;
    let one = farthest(first);
    let mut means = [one, farthest(one)];
    let class = |color, [a, b]: [Color; 2]| usize::from(error(color, b) < error(color, a));
    for _ in 0..3 {
        let mut counts = [0; 2];
        let mut sums = [[0.0; 4]; 2];
        for &(_, color) in known {
            let side = class(color, means);
            counts[side] += 1;
            accumulate(&mut sums[side], color);
        }
        if counts.into_iter().any(|count| count < 8) {
            return Ok(None);
        }
        means = std::array::from_fn(|i| sums[i].map(|v| v / f64::from(counts[i])));
    }
    let separation = error(means[0], means[1]);
    if separation < MIN_EDGE_CONTRAST {
        return Ok(None);
    }
    let mut labels = Vec::with_capacity(known.len());
    for &(point, color) in known {
        let side = class(color, means);
        if error(color, means[side]) > separation / 3.0 {
            return Ok(None);
        }
        labels.push((point, side));
    }
    Ok(Some((labels, means)))
}

fn clean_transitions(
    ring: Region,
    known: &[Classified],
    work: &mut Work<'_>,
) -> Result<Vec<[f64; 2]>, String> {
    let [width, height] = span(ring);
    work.charge(width * height + known.len() * 6)?;
    let mut labels = vec![None; width * height];
    let index = |[x, y]: Point| (y - ring.min[1]) as usize * width + (x - ring.min[0]) as usize;
    for &(point, side) in known {
        labels[index(point)] = Some(side);
    }
    // Only adjacent clean pixels on opposite sides supply a boundary sample.
    let mut transitions = Vec::new();
    for &(point, side) in known {
        for axis in 0..2 {
            let mut next = point;
            next[axis] += 1;
            if next[axis] < ring.max[axis] && labels[index(next)].is_some_and(|other| other != side)
            {
                let mut midpoint = point.map(f64::from);
                midpoint[axis] += 0.5;
                transitions.push(midpoint);
            }
        }
    }
    Ok(transitions)
}

#[derive(Clone, Copy)]
pub(super) struct Line {
    normal: [f64; 2],
    offset: f64,
}

fn fit_line(transitions: &[[f64; 2]]) -> Option<Line> {
    let count = transitions.len() as f64;
    let center: [f64; 2] =
        std::array::from_fn(|i| transitions.iter().map(|p| p[i]).sum::<f64>() / count);
    let [xx, yy, xy] = transitions.iter().fold([0.0; 3], |[xx, yy, xy], &[x, y]| {
        let [dx, dy] = [x - center[0], y - center[1]];
        [xx + dx * dx, yy + dy * dy, xy + dx * dy]
    });
    if xx + yy == 0.0 || (xx - yy).hypot(2.0 * xy) < 0.75 * (xx + yy) {
        return None;
    }
    let angle = 0.5 * (2.0 * xy).atan2(xx - yy);
    let (sin, cos) = angle.sin_cos();
    let normal = [-sin, cos];
    let offset = center[0] * normal[0] + center[1] * normal[1];
    Some(Line { normal, offset })
}

fn fitted_edge(
    known: &[Classified],
    mut colors: [Color; 2],
    transitions: &[[f64; 2]],
) -> Option<Structure> {
    if transitions.len() < 6 {
        return None;
    }
    let Line { normal, offset } = fit_line(transitions)?;
    let support = known.iter().fold([0.0_f64; 2], |mut total, &(p, side)| {
        total[side] += project(p, normal) - offset;
        total
    });
    let reverse = support[0] > support[1];
    if reverse {
        colors.swap(0, 1);
    }
    // A diagonal raster boundary is quantized by a pixel. The clean ring
    // must agree everywhere beyond that band.
    for &(point, side) in known {
        let distance = project(point, normal) - offset;
        if distance.abs() > 1.0 && (distance >= 0.0) != ((side == 1) ^ reverse) {
            return None;
        }
    }
    Some(Structure::Edge {
        normal,
        offset,
        colors,
    })
}

fn project(point: Point, normal: [f64; 2]) -> f64 {
    f64::from(point[0]) * normal[0] + f64::from(point[1]) * normal[1]
}

fn corner(
    ring: Region,
    known: &[Classified],
    colors: [Color; 2],
    work: &mut Work<'_>,
) -> Result<Option<Structure>, String> {
    let [width, height] = span(ring);
    let mut labels = vec![None; width * height];
    let index = |point: Point| {
        (point[1] - ring.min[1]) as usize * width + (point[0] - ring.min[0]) as usize
    };
    work.charge(known.len())?;
    for &(point, id) in known {
        labels[index(point)] = Some(id);
    }
    for inside in 0..2 {
        for orientation in [[-1, -1], [-1, 1], [1, -1], [1, 1]] {
            work.charge(known.len())?;
            let mut corner = orientation.map(|v| v * i32::MAX);
            for &(point, id) in known {
                if id == inside {
                    for axis in 0..2 {
                        if orientation[axis] * point[axis] < orientation[axis] * corner[axis] {
                            corner[axis] = point[axis];
                        }
                    }
                }
            }
            let mut edges = [false; 2];
            let mut consistent = true;
            for &(point, id) in known {
                work.charge(1)?;
                if (id == inside) != in_corner(point, corner, orientation) {
                    consistent = false;
                    break;
                }
                if id != inside {
                    continue;
                }
                for axis in 0..2 {
                    if point[axis] != corner[axis] {
                        continue;
                    }
                    let mut adjacent = point;
                    adjacent[axis] -= orientation[axis];
                    edges[axis] |= (ring.min[axis]..ring.max[axis]).contains(&adjacent[axis])
                        && labels[index(adjacent)] == Some(1 - inside);
                }
            }
            // Two independently observed transitions are needed to distinguish a corner
            // from a straight edge which reaches the clipped image boundary.
            if consistent && edges == [true; 2] {
                return Ok(Some(Structure::Corner {
                    corner,
                    orientation,
                    colors: [colors[1 - inside], colors[inside]],
                }));
            }
        }
    }
    Ok(None)
}

fn in_corner(point: Point, corner: Point, orientation: Point) -> bool {
    (0..2).all(|i| (point[i] - corner[i]) * orientation[i] >= 0)
}

fn curved(values: &[Color]) -> bool {
    let last = values.len() - 1;
    values.iter().enumerate().any(|(index, &color)| {
        let progress = index as f64 / last.max(1) as f64;
        let linear =
            std::array::from_fn(|i| values[0][i] + progress * (values[last][i] - values[0][i]));
        error(linear, color) > SPATIAL_TOLERANCE
    })
}

fn combined(first: Color, second: Color, pivot: Color) -> Color {
    std::array::from_fn(|i| first[i] + second[i] - pivot[i])
}

fn span(region: Region) -> [usize; 2] {
    std::array::from_fn(|i| (region.max[i] - region.min[i]) as usize)
}

fn accumulate(sum: &mut Color, color: Color) {
    for (total, value) in sum.iter_mut().zip(color) {
        *total += value;
    }
}

fn error(a: Color, b: Color) -> f64 {
    a.into_iter()
        .zip(b)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f64::max)
}
