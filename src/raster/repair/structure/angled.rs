use super::{
    Classified, Color, Line, Point, Region, Repair, Structure, Work, clean_transitions, error,
    fit_line, project, span,
};

const MIN_COMPONENT: usize = 6;
const MAX_LINE_ERROR: f64 = 0.85;
const CLASS_BAND: f64 = 1.0;
const MIN_SINE: f64 = 0.48;
const MAX_TIP_UNCERTAINTY: f64 = 2.0;

pub(super) fn fit(
    repair: &Repair<'_>,
    ring: Region,
    known: &[Classified],
    colors: [Color; 2],
    transitions: &[[f64; 2]],
    work: &mut Work<'_>,
) -> Result<Option<Structure>, String> {
    if transitions.len() < 2 * MIN_COMPONENT {
        return Ok(None);
    }
    let [width, height] = span(ring).map(|side| 2 * side);
    let cost = width * height + 120 * transitions.len() + known.len() * 8;
    if work.remaining() / 4 < cost {
        return Ok(None);
    }
    work.charge(cost)?;
    let coordinates: Vec<_> = transitions
        .iter()
        .map(|point| std::array::from_fn(|i| (2.0 * point[i]) as i32 - 2 * ring.min[i]))
        .collect();
    let components = components(width, height, &coordinates);
    let [first, second] = components.as_slice() else {
        return Ok(None);
    };
    let Some(first) = fit_arm(first, transitions) else {
        return Ok(None);
    };
    let Some(second) = fit_arm(second, transitions) else {
        return Ok(None);
    };
    let [a, b] = first.line.normal;
    let [c, d] = second.line.normal;
    let det = a * d - b * c;
    if det.abs() < MIN_SINE {
        return Ok(None);
    }
    let x = (first.line.offset * d - b * second.line.offset) / det;
    let y = (a * second.line.offset - first.line.offset * c) / det;
    let intersection = [x, y];
    // Extrapolating two short measurements can move their intersection by
    // several pixels. Estimate that uncertainty from the feasible line intervals.
    let uncertainty = first
        .uncertainty(intersection)
        .hypot(second.uncertainty(intersection));
    if uncertainty / det.abs() > MAX_TIP_UNCERTAINTY
        || repair.coverage(intersection.map(|coordinate| coordinate.round() as i32)) == 0.0
        || !first.on_one_ray(intersection)
        || !second.on_one_ray(intersection)
    {
        return Ok(None);
    }
    let mut result = None;
    for orientation in [[-1.0, -1.0], [1.0, -1.0], [-1.0, 1.0], [1.0, 1.0]] {
        let arms = std::array::from_fn(|i| {
            let line = [first.line, second.line][i];
            let sign = orientation[i];
            Line {
                normal: line.normal.map(|n| sign * n),
                offset: sign * line.offset,
            }
        });
        let mut evidence = [None; 2];
        for &(point, label) in known {
            let distance = arms
                .iter()
                .map(|arm| project(point, arm.normal) - arm.offset)
                .fold(f64::INFINITY, f64::min);
            if distance.abs() <= CLASS_BAND {
                continue;
            }
            let side = usize::from(distance > 0.0);
            if evidence[side].is_some_and(|prior| prior != label) {
                evidence = [None; 2];
                break;
            }
            evidence[side] = Some(label);
        }
        if let [Some(outside), Some(inside)] = evidence
            && inside != outside
        {
            if result.is_some() {
                return Ok(None);
            }
            result = Some((arms, orientation, [colors[outside], colors[inside]]));
        }
    }
    let Some((arms, orientation, colors)) = result else {
        return Ok(None);
    };
    let model = CornerFit {
        arms,
        orientation,
        tip: intersection,
        colors,
    };
    let arms = model
        .refine(repair, ring, [first, second], work)?
        .unwrap_or(arms);
    Ok(Some(Structure::AngledCorner { arms, colors }))
}

struct CornerFit {
    arms: [Line; 2],
    orientation: [f64; 2],
    tip: [f64; 2],
    colors: [Color; 2],
}

impl CornerFit {
    fn refine(
        &self,
        repair: &Repair<'_>,
        ring: Region,
        evidence: [Arm; 2],
        work: &mut Work<'_>,
    ) -> Result<Option<[Line; 2]>, String> {
        let area = repair.mask.width * repair.mask.height;
        let [width, height] = span(ring);
        let cost = width * height + area * 6;
        if work.remaining() / 4 < cost {
            return Ok(None);
        }
        work.charge(cost)?;
        let separation = error(self.colors[0], self.colors[1]);
        let mut surviving = Vec::new();
        let mut blemish = Vec::new();
        for point in repair.bounds.points().filter(|&p| repair.coverage(p) > 0.0) {
            let color = repair.color(point);
            let [a, b] = self.colors.map(|tone| error(color, tone));
            if a.min(b) <= separation / 5.0 {
                surviving.push((point, usize::from(b < a)));
            } else if a.min(b) >= separation * 0.48 {
                blemish.push(point);
            }
        }
        if blemish.len() < 6
            || blemish.len() > (surviving.len() + blemish.len()) / 6
            || blemish
                .iter()
                .any(|&[x, y]| (f64::from(x) - self.tip[0]).hypot(f64::from(y) - self.tip[1]) > 7.0)
        {
            return Ok(None);
        }
        // Observe only in-brush pixels that still match an exterior tone.
        // The localized third tone is excluded, as are ambiguous blends.
        let local = clean_transitions(ring, &surviving, work)?;
        let possible: [Vec<_>; 2] = std::array::from_fn(|i| {
            local
                .iter()
                .copied()
                .filter(|&p| {
                    let distance =
                        |arm: Line| p[0] * arm.normal[0] + p[1] * arm.normal[1] - arm.offset;
                    distance(self.arms[i]).abs() <= MAX_TIP_UNCERTAINTY
                        && distance(self.arms[1 - i]) >= 1.0
                })
                .collect()
        });
        if possible.iter().any(|points| points.len() < 4) {
            return Ok(None);
        }
        let evaluation_cost = 3
            * (possible[0].len() * evidence[0].bands.len()
                + possible[1].len() * evidence[1].bands.len());
        if work.remaining() / 4 < evaluation_cost {
            return Ok(None);
        }
        work.charge(evaluation_cost)?;
        let Some(first) = evidence[0].refined(&possible[0], self.orientation[0]) else {
            return Ok(None);
        };
        let Some(second) = evidence[1].refined(&possible[1], self.orientation[1]) else {
            return Ok(None);
        };
        let improved = [first, second];
        let [before, after] = [self.arms, improved].map(|model| {
            surviving
                .iter()
                .filter(|&&(point, label)| {
                    usize::from(
                        model
                            .iter()
                            .all(|arm| project(point, arm.normal) >= arm.offset),
                    ) != label
                })
                .count()
        });
        if before >= after + 2 {
            Ok(Some(improved))
        } else {
            Ok(None)
        }
    }
}

fn components(width: usize, height: usize, points: &[Point]) -> Vec<Vec<usize>> {
    let mut grid = vec![None; width * height];
    let index = |[x, y]: Point| y as usize * width + x as usize;
    for (i, &point) in points.iter().enumerate() {
        grid[index(point)] = Some(i);
    }
    let mut components = Vec::new();
    for &point in points {
        let Some(start) = grid[index(point)].take() else {
            continue;
        };
        let mut component = vec![start];
        let mut next = 0;
        while let Some(&i) = component.get(next) {
            next += 1;
            let [x, y] = points[i];
            // Opposite-label pixel neighbors produce half-pixel midpoints.
            // Join consecutive steps of one rasterized boundary on that grid.
            for dy in -2_i32..=2 {
                for dx in -2_i32..=2 {
                    let (px, py) = (x + dx, y + dy);
                    if dx * dx + dy * dy <= 5
                        && (0..width as i32).contains(&px)
                        && (0..height as i32).contains(&py)
                        && let Some(j) = grid[index([px, py])].take()
                    {
                        component.push(j);
                    }
                }
            }
        }
        if component.len() >= MIN_COMPONENT {
            component.sort_unstable();
            components.push(component);
        }
    }
    components
}

struct Arm {
    line: Line,
    endpoints: [[f64; 2]; 2],
    bands: Vec<Band>,
}

struct Band {
    normal: [f64; 2],
    lo: f64,
    hi: f64,
}

impl Arm {
    fn uncertainty(&self, [x, y]: [f64; 2]) -> f64 {
        self.bands
            .iter()
            .map(|band| {
                let [a, b] = band.normal;
                let point = a * x + b * y;
                (point - band.lo).abs().max((point - band.hi).abs())
            })
            .fold(0.0, f64::max)
    }

    fn refined(&self, crossings: &[[f64; 2]], sign: f64) -> Option<Line> {
        let [x, y] = self.line.normal;
        let tangent = |[u, v]: [f64; 2]| x * v - y * u;
        let (min, max) = crossings
            .iter()
            .map(|&p| tangent(p))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), v| {
                (min.min(v), max.max(v))
            });
        if max - min < 3.0 {
            return None;
        }

        // Narrow previously feasible intervals. The interleaved crossings
        // must corroborate the first fit before they enter the refit.
        let fit = |all: bool| {
            self.bands
                .iter()
                .filter_map(|band| {
                    let (lo, hi) = crossings.iter().step_by(if all { 1 } else { 2 }).fold(
                        (band.lo, band.hi),
                        |(lo, hi), &point| {
                            let (a, b) = projection_interval(point, band.normal);
                            (lo.max(a), hi.min(b))
                        },
                    );
                    (hi >= lo).then_some((
                        hi - lo,
                        Line {
                            normal: band.normal,
                            offset: (lo + hi) / 2.0,
                        },
                    ))
                })
                .max_by(|(a, _), (b, _)| a.total_cmp(b))
                .map(|(_, line)| line)
        };
        let sample = fit(false)?;
        if crossings.iter().skip(1).step_by(2).any(|&p| {
            let (lo, hi) = projection_interval(p, sample.normal);
            sample.offset < lo - 0.25 || sample.offset > hi + 0.25
        }) {
            return None;
        }
        let line = fit(true)?;
        Some(Line {
            normal: line.normal.map(|component| sign * component),
            offset: sign * line.offset,
        })
    }

    fn on_one_ray(&self, intersection: [f64; 2]) -> bool {
        let [nx, ny] = self.line.normal;
        let [a, b] = self
            .endpoints
            .map(|[x, y]| -ny * (x - intersection[0]) + nx * (y - intersection[1]));
        a.signum() == b.signum()
    }
}

fn fit_arm(indices: &[usize], transitions: &[[f64; 2]]) -> Option<Arm> {
    let training: Vec<_> = indices.iter().step_by(2).map(|&i| transitions[i]).collect();
    let initial = fit_line(&training)?;
    let [nx, ny] = initial.normal;
    // Each midpoint represents a pair of adjacent pixels of opposite class.
    // Fit a line that passes between those pixels instead of fitting their
    // quantized midpoints as if they were exact boundary observations.
    let mut best: Option<(f64, Line)> = None;
    let mut bands = Vec::new();
    for step in -24..=24 {
        let (sin, cos) = (f64::from(step) * 0.0025).sin_cos();
        let normal = [nx * cos - ny * sin, nx * sin + ny * cos];
        let (lo, hi) = training
            .iter()
            .fold((f64::NEG_INFINITY, f64::INFINITY), |(lo, hi), &p| {
                let (left, right) = projection_interval(p, normal);
                (lo.max(left), hi.min(right))
            });
        let span = hi - lo;
        if span >= 0.0 {
            bands.push(Band { normal, lo, hi });
            if best.is_none_or(|(prior, _)| span > prior) {
                best = Some((
                    span,
                    Line {
                        normal,
                        offset: (lo + hi) / 2.0,
                    },
                ));
            }
        }
    }
    let (_, line) = best?;
    // Hold back alternating crossings. They cannot influence the fitted
    // angle or intercept and must still agree within a raster tolerance.
    for &i in indices.iter().skip(1).step_by(2) {
        let (lo, hi) = projection_interval(transitions[i], line.normal);
        let tolerance = 0.25;
        if line.offset < lo - tolerance || line.offset > hi + tolerance {
            return None;
        }
    }
    // Once the held-out comparison has accepted this arm, use its clean
    // crossings to narrow the range of feasible boundary positions.
    let mut constrained = Vec::new();
    let mut best = None;
    for mut band in bands {
        for &i in indices.iter().skip(1).step_by(2) {
            let (lo, hi) = projection_interval(transitions[i], band.normal);
            band.lo = band.lo.max(lo);
            band.hi = band.hi.min(hi);
        }
        let span = band.hi - band.lo;
        if span >= 0.0 {
            if best.is_none_or(|(prior, _)| span > prior) {
                best = Some((
                    span,
                    Line {
                        normal: band.normal,
                        offset: (band.lo + band.hi) / 2.0,
                    },
                ));
            }
            constrained.push(band);
        }
    }
    let (_, line) = best?;
    let signed = |[x, y]: [f64; 2]| x * line.normal[0] + y * line.normal[1] - line.offset;
    if indices
        .iter()
        .any(|&i| signed(transitions[i]).abs() > MAX_LINE_ERROR)
    {
        return None;
    }
    let tangent = |[x, y]: [f64; 2]| -x * line.normal[1] + y * line.normal[0];
    let first = transitions[*indices.first()?];
    let (min, max) =
        indices
            .iter()
            .map(|&i| transitions[i])
            .fold((first, first), |(min, max), p| {
                (
                    if tangent(p) < tangent(min) { p } else { min },
                    if tangent(p) > tangent(max) { p } else { max },
                )
            });
    if tangent(max) - tangent(min) < 3.0 {
        return None;
    }
    Some(Arm {
        line,
        endpoints: [min, max],
        bands: constrained,
    })
}

fn projection_interval([x, y]: [f64; 2], [a, b]: [f64; 2]) -> (f64, f64) {
    let center = x * a + y * b;
    let extent = if x.fract() == 0.0 { b.abs() } else { a.abs() } / 2.0;
    (center - extent, center + extent)
}
