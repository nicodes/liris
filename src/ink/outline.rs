//! The filled shape of a line whose width changes.

use std::f64::consts::{PI, TAU};

use kurbo::{BezPath, CubicBez, ParamCurve, ParamCurveDeriv, PathEl, PathSeg, Point, Vec2};

/// Everything that decides the width of a line, apart from its path.
pub(crate) struct Nib<'a> {
    pub(crate) width: f64,
    /// Part of the width at a part of the length, from 0 to 1.
    pub(crate) profile: &'a dyn Fn(f64) -> f64,
    /// Size of a slow, irregular change of the width.
    pub(crate) pressure: f64,
    pub(crate) seed: u32,
    /// Direction towards the light, and how much thinner the lit side is.
    pub(crate) light: Option<(Vec2, f64)>,
    pub(crate) cap: kurbo::Cap,
    pub(crate) join: kurbo::Join,
    pub(crate) miter_limit: f64,
}

const LENGTH_STEPS: usize = 32;

/// One centerline segment with its length table.
struct Piece {
    curve: CubicBez,
    start: f64,
    lengths: [f64; LENGTH_STEPS + 1],
}

impl Piece {
    fn new(segment: PathSeg, start: f64) -> Self {
        let curve = match segment {
            PathSeg::Line(line) => {
                CubicBez::new(line.p0, line.eval(1.0 / 3.0), line.eval(2.0 / 3.0), line.p1)
            }
            other => other.to_cubic(),
        };
        let mut lengths = [0.0; LENGTH_STEPS + 1];
        for step in 0..LENGTH_STEPS {
            let from = step as f64 / LENGTH_STEPS as f64;
            let half = 0.5 / LENGTH_STEPS as f64;
            // Three-point Gauss-Legendre quadrature of the speed.
            let speed = |offset: f64| {
                curve
                    .deriv()
                    .eval(from + half * (1.0 + offset))
                    .to_vec2()
                    .hypot()
            };
            let node = 0.6_f64.sqrt();
            lengths[step + 1] = lengths[step]
                + half * (5.0 * speed(-node) + 8.0 * speed(0.0) + 5.0 * speed(node)) / 9.0;
        }
        Self {
            curve,
            start,
            lengths,
        }
    }

    fn length(&self) -> f64 {
        self.lengths[LENGTH_STEPS]
    }

    fn position(&self, t: f64) -> f64 {
        let scaled = t * LENGTH_STEPS as f64;
        let index = (scaled as usize).min(LENGTH_STEPS - 1);
        let (a, b) = (self.lengths[index], self.lengths[index + 1]);
        self.start + a + (b - a) * (scaled - index as f64)
    }

    /// Position, direction, speed and curvature at a parameter.
    fn frame(&self, t: f64) -> Frame {
        let at = self.curve.eval(t);
        let first = self.curve.deriv().eval(t).to_vec2();
        let second = self.curve.deriv().deriv().eval(t).to_vec2();
        let speed = first.hypot();
        if speed > 1e-9 * self.length() {
            return Frame {
                at,
                along: first / speed,
                speed,
                bend: first.cross(second) / speed.powi(3),
            };
        }
        // A handle on its own anchor has no speed there. Look a little further.
        let near = if t < 0.5 { t + 1e-3 } else { t - 1e-3 };
        let direction = self.curve.deriv().eval(near).to_vec2();
        Frame {
            at,
            along: direction / direction.hypot().max(f64::MIN_POSITIVE),
            speed,
            bend: 0.0,
        }
    }
}

#[derive(Clone, Copy)]
struct Frame {
    at: Point,
    along: Vec2,
    speed: f64,
    bend: f64,
}

fn left(vector: Vec2) -> Vec2 {
    Vec2::new(vector.y, -vector.x)
}

/// Half widths at even steps along one contour, joined smoothly.
struct Widths {
    values: Vec<f64>,
    length: f64,
}

impl Widths {
    fn index(&self, position: f64) -> (usize, f64) {
        let scaled = (position / self.length).clamp(0.0, 1.0) * (self.values.len() - 1) as f64;
        let index = (scaled as usize).min(self.values.len() - 2);
        (index, scaled - index as f64)
    }

    /// Half width and its slope along the line.
    fn at(&self, position: f64) -> (f64, f64) {
        let (index, t) = self.index(position);
        let last = self.values.len() - 1;
        let value = |i: usize| self.values[i];
        // Limited slopes keep the curve inside its values: no negative widths.
        let slope = |i: usize| {
            if i == 0 {
                return value(1) - value(0);
            }
            if i == last {
                return value(last) - value(last - 1);
            }
            let (before, after) = (value(i) - value(i - 1), value(i + 1) - value(i));
            if before * after <= 0.0 {
                return 0.0;
            }
            let mean = 0.5 * (before + after);
            mean.signum() * mean.abs().min(3.0 * before.abs()).min(3.0 * after.abs())
        };
        let (a, b, sa, sb) = (
            value(index),
            value(index + 1),
            slope(index),
            slope(index + 1),
        );
        let (t2, t3) = (t * t, t * t * t);
        let width = a * (2.0 * t3 - 3.0 * t2 + 1.0)
            + sa * (t3 - 2.0 * t2 + t)
            + b * (3.0 * t2 - 2.0 * t3)
            + sb * (t3 - t2);
        let change = (a - b) * (6.0 * t2 - 6.0 * t)
            + sa * (3.0 * t2 - 4.0 * t + 1.0)
            + sb * (3.0 * t2 - 2.0 * t);
        (width.max(0.0), change * last as f64 / self.length)
    }
}

/// The outline fills correctly with the nonzero rule. `points` holds the part
/// of the width at each anchor of the path, contour by contour, or is empty.
pub(crate) fn outline(path: &BezPath, anchors: &[Vec<Option<f64>>], nib: &Nib<'_>) -> BezPath {
    let contours = contours(path);
    let outward = outward(&contours);
    let mut output = BezPath::new();
    for (index, (segments, closed)) in contours.iter().enumerate() {
        let anchors = if anchors.len() == contours.len() {
            anchors[index].as_slice()
        } else {
            &[]
        };
        contour_outline(&mut output, segments, *closed, anchors, outward, nib);
    }
    output
}

/// Light needs to know which side is outside. The largest contour decides, so that a hole with the
/// opposite direction faces its own inside.
fn outward(contours: &[(Vec<PathSeg>, bool)]) -> f64 {
    let area = contours
        .iter()
        .map(|(segments, _)| chord_area(segments))
        .max_by(|a, b| a.abs().total_cmp(&b.abs()))
        .unwrap_or(0.0);
    if area < 0.0 { -1.0 } else { 1.0 }
}

fn contours(path: &BezPath) -> Vec<(Vec<PathSeg>, bool)> {
    let mut contours: Vec<(Vec<PathSeg>, bool)> = Vec::new();
    let (mut start, mut current) = (Point::ORIGIN, Point::ORIGIN);
    let mut segments = Vec::new();
    let mut push = |segments: &mut Vec<PathSeg>, closed| {
        if !segments.is_empty() {
            contours.push((std::mem::take(segments), closed));
        }
    };
    for element in path.elements() {
        let segment = match *element {
            PathEl::MoveTo(point) => {
                push(&mut segments, false);
                (start, current) = (point, point);
                continue;
            }
            PathEl::ClosePath => {
                if current.distance(start) > 1e-9 {
                    segments.push(PathSeg::Line(kurbo::Line::new(current, start)));
                }
                push(&mut segments, true);
                current = start;
                continue;
            }
            PathEl::LineTo(end) => PathSeg::Line(kurbo::Line::new(current, end)),
            PathEl::QuadTo(a, end) => PathSeg::Quad(kurbo::QuadBez::new(current, a, end)),
            PathEl::CurveTo(a, b, end) => PathSeg::Cubic(CubicBez::new(current, a, b, end)),
        };
        current = segment.end();
        segments.push(segment);
    }
    push(&mut segments, false);
    contours
}

/// Twice the signed area of the contour, closed by a straight line.
fn chord_area(segments: &[PathSeg]) -> f64 {
    let points: Vec<Vec2> = segments
        .iter()
        .flat_map(|segment| [0.0, 0.25, 0.5, 0.75].map(|t| segment.eval(t).to_vec2()))
        .chain(segments.last().map(|segment| segment.end().to_vec2()))
        .collect();
    let mut area = 0.0;
    for (index, point) in points.iter().enumerate() {
        area += point.cross(points[(index + 1) % points.len()]);
    }
    area
}

fn contour_outline(
    output: &mut BezPath,
    segments: &[PathSeg],
    closed: bool,
    anchors: &[Option<f64>],
    outward: f64,
    nib: &Nib<'_>,
) {
    let mut pieces: Vec<Piece> = Vec::with_capacity(segments.len());
    let mut length = 0.0;
    let mut stops = vec![0.0];
    for &segment in segments {
        let piece = Piece::new(segment, length);
        length += piece.length();
        stops.push(length);
        if piece.length() > 1e-9 {
            pieces.push(piece);
        }
    }
    if pieces.is_empty() || !(length.is_finite() && length > 0.0) {
        return;
    }
    let widths = widths(&pieces, &stops, length, closed, anchors, outward, nib);
    // Errors below a five-hundredth of the width are not visible at any zoom
    // that still shows the whole width.
    let tolerance = nib.width * 0.002 + length * 1e-7;
    let mut sides = [Side::default(), Side::default()];
    let mut patches = Vec::new();
    let start = pieces[0].frame(0.0).at + left(pieces[0].frame(0.0).along) * widths.at(0.0).0;
    sides[0].path.move_to(start);
    let start = pieces[0].frame(0.0).at - left(pieces[0].frame(0.0).along) * widths.at(0.0).0;
    sides[1].path.move_to(start);
    for (index, piece) in pieces.iter().enumerate() {
        piece.trace(&widths, tolerance, &mut sides, &mut patches);
        let next = match pieces.get(index + 1) {
            Some(next) => next,
            None if closed => &pieces[0],
            None => break,
        };
        let (from, to) = (piece.frame(1.0), next.frame(0.0));
        let radius = widths
            .at(if index + 1 < pieces.len() {
                next.start
            } else {
                length
            })
            .0;
        join(&mut sides, from.along, to.along, to.at, radius, nib);
    }
    let [near, far] = sides.map(|side| side.path);
    if closed {
        output.extend(near.elements().iter().copied());
        output.close_path();
        output.extend(far.reverse_subpaths().elements().iter().copied());
        output.close_path();
    } else {
        output.extend(near.elements().iter().copied());
        let last = pieces.last().expect("the contour has a piece").frame(1.0);
        let end = widths.at(length).0;
        cap(output, last.at, last.along, end, nib);
        let back = far.reverse_subpaths();
        let mut elements = back.elements().iter().copied();
        if let Some(PathEl::MoveTo(point)) = elements.next() {
            line_to(output, point);
        }
        output.extend(elements);
        let first = pieces[0].frame(0.0);
        cap(output, first.at, -first.along, widths.at(0.0).0, nib);
        output.close_path();
    }
    for [a, b, c] in patches {
        // Where the inside of a tight bend folds over, the outline runs
        // backwards and would cut a hole. Two forward copies always fill it.
        for _ in 0..2 {
            output.move_to(a);
            output.line_to(b);
            output.line_to(c);
            output.close_path();
        }
    }
}

fn line_to(path: &mut BezPath, point: Point) {
    let current = path.elements().last().and_then(PathEl::end_point);
    if current.is_none_or(|current| current.distance(point) > 1e-9) {
        path.line_to(point);
    }
}

#[derive(Default)]
struct Side {
    path: BezPath,
}

impl Piece {
    /// Offset point and its derivative on one side of the line.
    fn offset(&self, widths: &Widths, t: f64, side: f64) -> (Point, Vec2) {
        let frame = self.frame(t);
        let (radius, slope) = widths.at(self.position(t));
        let normal = left(frame.along) * side;
        let along = 1.0 + frame.bend * radius * side;
        (
            frame.at + normal * radius,
            (frame.along * along + normal * slope) * frame.speed,
        )
    }

    fn trace(
        &self,
        widths: &Widths,
        tolerance: f64,
        sides: &mut [Side; 2],
        patches: &mut Vec<[Point; 3]>,
    ) {
        for (index, sign) in [(0, 1.0), (1, -1.0)] {
            let mut pending = vec![(0.0, 1.0, 0)];
            while let Some((from, to, depth)) = pending.pop() {
                let (a, da) = self.offset(widths, from, sign);
                let (b, db) = self.offset(widths, to, sign);
                let span = (to - from) / 3.0;
                let curve = CubicBez::new(a, a + da * span, b - db * span, b);
                let (first, last) = (self.frame(from).along, self.frame(to).along);
                let fits = depth >= 9
                    || first.dot(last) > 0.8
                        && [0.25, 0.5, 0.75].into_iter().all(|t| {
                            let exact = self.offset(widths, from + (to - from) * t, sign).0;
                            curve.eval(t).distance(exact) <= tolerance
                        });
                // Follow a side that folds over in small steps.
                let folds = da.dot(first) < 0.0 || db.dot(last) < 0.0;
                if !fits || folds && depth < 7 && first.dot(last) < 0.995 {
                    let middle = 0.5 * (from + to);
                    pending.push((middle, to, depth + 1));
                    pending.push((from, middle, depth + 1));
                    continue;
                }
                sides[index].path.curve_to(curve.p1, curve.p2, curve.p3);
                self.patch(from, to, [a, b], patches);
            }
        }
    }

    /// Adds the part of a strip that runs backwards.
    fn patch(&self, from: f64, to: f64, side: [Point; 2], patches: &mut Vec<[Point; 3]>) {
        let [a, b] = side;
        let (p, q) = (self.curve.eval(from), self.curve.eval(to));
        if (b - a).dot(q - p) >= 0.0 {
            return;
        }
        // The two radii cross before they reach the side.
        let (u, v) = (a - p, b - q);
        let cross = u.cross(v);
        let tip = if cross.abs() > 1e-12 {
            let t = (q - p).cross(v) / cross;
            if (0.0..=1.0).contains(&t) {
                p + u * t
            } else {
                p.midpoint(q)
            }
        } else {
            p.midpoint(q)
        };
        patches.push(if (a - tip).cross(b - tip) > 0.0 {
            [tip, a, b]
        } else {
            [tip, b, a]
        });
    }
}

fn join(sides: &mut [Side; 2], from: Vec2, to: Vec2, at: Point, radius: f64, nib: &Nib<'_>) {
    let (cross, dot) = (from.cross(to), from.dot(to));
    for (side, sign) in sides.iter_mut().zip([1.0, -1.0]) {
        let target = at + left(to) * sign * radius;
        if cross.abs() < 1e-4 && dot > 0.0 || radius <= 0.0 {
            line_to(&mut side.path, target);
            continue;
        }
        // The side away from the turn is the outside of the corner.
        if cross * sign < 0.0 {
            line_to(&mut side.path, at);
            line_to(&mut side.path, target);
            continue;
        }
        match nib.join {
            kurbo::Join::Round => {
                let start = left(from) * sign;
                let angle = cross.atan2(dot);
                arc(&mut side.path, at, start, angle, radius);
            }
            kurbo::Join::Miter => {
                // The miter ratio is 1 / sin(half the inner angle).
                let ratio = (2.0 / (1.0 + dot).max(1e-12)).sqrt();
                if ratio <= nib.miter_limit {
                    let middle = left(from) * sign + left(to) * sign;
                    let tip = at + middle / middle.hypot() * radius * ratio;
                    line_to(&mut side.path, tip);
                }
                line_to(&mut side.path, target);
            }
            kurbo::Join::Bevel => line_to(&mut side.path, target),
        }
    }
}

fn arc(path: &mut BezPath, center: Point, start: Vec2, angle: f64, radius: f64) {
    let steps = (angle.abs() / (PI / 2.0)).ceil().max(1.0) as usize;
    let step = angle / steps as f64;
    let handle = 4.0 / 3.0 * (step / 4.0).tan() * radius;
    let mut from = start;
    for _ in 0..steps {
        let (sin, cos) = step.sin_cos();
        let to = Vec2::new(from.x * cos - from.y * sin, from.x * sin + from.y * cos);
        let ahead = |v: Vec2| Vec2::new(-v.y, v.x);
        path.curve_to(
            center + from * radius + ahead(from) * handle,
            center + to * radius - ahead(to) * handle,
            center + to * radius,
        );
        from = to;
    }
}

/// Ends a line at the left side of its end, and continues to the right side.
fn cap(path: &mut BezPath, at: Point, along: Vec2, radius: f64, nib: &Nib<'_>) {
    if radius <= nib.width * 1e-4 {
        return;
    }
    let side = left(along);
    match nib.cap {
        kurbo::Cap::Butt => {}
        kurbo::Cap::Round => arc(path, at, side, PI, radius),
        kurbo::Cap::Square => {
            line_to(path, at + side * radius + along * radius);
            line_to(path, at - side * radius + along * radius);
        }
    }
    line_to(path, at - side * radius);
}

fn widths(
    pieces: &[Piece],
    stops: &[f64],
    length: f64,
    closed: bool,
    anchors: &[Option<f64>],
    outward: f64,
    nib: &Nib<'_>,
) -> Widths {
    let peak = anchors.iter().flatten().copied().fold(0.0, f64::max);
    let widest = nib.width * if peak > 0.0 { peak } else { 1.0 };
    let steps = ((length / (widest * 0.75).max(1e-9)) as usize).clamp(96, 2_048);
    let knots = point_widths(stops, length, closed, anchors);
    let mut values: Vec<f64> = (0..=steps)
        .map(|step| {
            let part = step as f64 / steps as f64;
            let point = if knots.is_empty() {
                1.0
            } else {
                interpolate(&knots, part * length)
            };
            let wave = if nib.pressure > 0.0 {
                1.0 + nib.pressure * waves(part, length / widest, closed, nib.seed, length)
            } else {
                1.0
            };
            0.5 * nib.width * (nib.profile)(part).max(0.0) * point * wave
        })
        .collect();
    if let Some((towards, amount)) = nib.light {
        let mut lit: Vec<f64> = Vec::with_capacity(steps + 1);
        let mut index = 0;
        for step in 0..=steps {
            let position = length * step as f64 / steps as f64;
            while index + 1 < pieces.len() && pieces[index + 1].start <= position {
                index += 1;
            }
            let piece = &pieces[index];
            let t = piece.parameter(position);
            lit.push(left(piece.frame(t).along).dot(towards) * outward);
        }
        // A corner turns at once. The line around it must not jump in width.
        let reach = ((widest * 4.0 / length * steps as f64) as usize).clamp(1, steps / 6);
        smooth(&mut lit, reach, closed);
        for (value, lit) in values.iter_mut().zip(lit) {
            *value *= (1.0 - amount * lit).max(0.0);
        }
    }
    if closed {
        // Both ends are the same place.
        let last = values.len() - 1;
        let seam = 0.5 * (values[0] + values[last]);
        (values[0], values[last]) = (seam, seam);
    }
    Widths { values, length }
}

impl Piece {
    fn parameter(&self, position: f64) -> f64 {
        let local = (position - self.start).clamp(0.0, self.length());
        let index = self
            .lengths
            .partition_point(|&length| length <= local)
            .clamp(1, LENGTH_STEPS);
        let (a, b) = (self.lengths[index - 1], self.lengths[index]);
        ((index - 1) as f64 + if b > a { (local - a) / (b - a) } else { 0.0 }) / LENGTH_STEPS as f64
    }
}

/// Mixes each value with its neighbors along the line, two times.
fn smooth<T>(values: &mut [T], reach: usize, closed: bool)
where
    T: Copy + std::iter::Sum + std::ops::Div<f64, Output = T>,
{
    let count = values.len() as isize - 1;
    for pass in 0..2 {
        let source = values.to_vec();
        let span = (reach >> pass).max(1) as isize;
        for (step, value) in values.iter_mut().enumerate() {
            let sum: T = (-span..=span)
                .map(|offset| {
                    let near = step as isize + offset;
                    source[if closed {
                        near.rem_euclid(count)
                    } else {
                        near.clamp(0, count)
                    } as usize]
                })
                .sum();
            *value = sum / (2 * span + 1) as f64;
        }
    }
}

/// How much of the edge a place shows. It starts where the outline turns away from the light by
/// 75 degrees, and is complete at 50 degrees.
fn shown(lit: f64) -> f64 {
    let part = ((lit - 0.26) / 0.38).clamp(0.0, 1.0);
    part * part * (3.0 - 2.0 * part)
}

/// A second line on the parts of an outline that face the light. Each part ends in points.
/// `offset` moves it to the outside.
pub(crate) fn edge(path: &BezPath, towards: Vec2, width: f64, offset: f64) -> BezPath {
    let contours = contours(path);
    let outward = outward(&contours);
    let mut output = BezPath::new();
    for (segments, closed) in &contours {
        let mut pieces: Vec<Piece> = Vec::with_capacity(segments.len());
        let mut length = 0.0;
        for &segment in segments {
            let piece = Piece::new(segment, length);
            if piece.length() > 1e-9 {
                length += piece.length();
                pieces.push(piece);
            }
        }
        if pieces.is_empty() || !(length.is_finite() && length > width) {
            continue;
        }
        let steps = ((length / width) as usize).clamp(32, 1_024);
        let step = length / steps as f64;
        let mut index = 0;
        let mut places = Vec::with_capacity(steps + 1);
        let mut normals = Vec::with_capacity(steps + 1);
        for number in 0..=steps {
            let position = step * number as f64;
            while index + 1 < pieces.len() && pieces[index + 1].start <= position {
                index += 1;
            }
            let frame = pieces[index].frame(pieces[index].parameter(position));
            places.push(frame.at);
            normals.push(left(frame.along) * outward);
        }
        // A corner turns at once, so the line around it takes a mean direction.
        let mut lit: Vec<f64> = normals.iter().map(|normal| normal.dot(towards)).collect();
        let reach = ((width * 3.0 / step) as usize).clamp(1, steps / 6);
        smooth(&mut lit, reach, *closed);
        smooth(
            &mut normals,
            ((offset.abs() / step) as usize).max(1),
            *closed,
        );
        let parts: Vec<f64> = lit
            .iter()
            .enumerate()
            .map(|(number, &lit)| {
                // An open line ends in a point too.
                let end = if *closed {
                    1.0
                } else {
                    (number.min(steps - number) as f64 * step / (4.0 * width)).min(1.0)
                };
                shown(lit) * end
            })
            .collect();
        let point = |number: usize| {
            let normal = normals[number];
            places[number] + normal / normal.hypot().max(1e-9) * offset
        };
        for part in lit_parts(&parts, *closed) {
            if part.len() < 3 || (part.len() - 1) as f64 * step < 2.0 * width {
                continue;
            }
            let widths: Vec<_> = part.iter().map(|&number| Some(parts[number])).collect();
            let places: Vec<_> = part.iter().map(|&number| point(number)).collect();
            let nib = Nib {
                width,
                profile: &|_| 1.0,
                pressure: 0.0,
                seed: 0,
                light: None,
                cap: kurbo::Cap::Round,
                join: kurbo::Join::Round,
                miter_limit: 4.0,
            };
            output.extend(outline(&curve_through(&places), &[widths], &nib));
        }
    }
    output
}

/// The runs of places with a width, each with the place before it and the place after it.
fn lit_parts(parts: &[f64], closed: bool) -> Vec<Vec<usize>> {
    let count = if closed { parts.len() - 1 } else { parts.len() };
    // A closed line starts at a dark place, so that no run goes over the seam.
    let first = if closed {
        parts[..count].iter().position(|&part| part == 0.0)
    } else {
        Some(0)
    };
    let Some(first) = first else {
        return Vec::new();
    };
    let mut runs = Vec::new();
    let mut run: Vec<usize> = Vec::new();
    let mut previous = None;
    let order = (0..count).map(|number| (first + number) % count);
    for number in order.chain(closed.then_some(first)) {
        if parts[number] > 0.0 {
            if run.is_empty() {
                run.extend(previous);
            }
            run.push(number);
        } else if !run.is_empty() {
            run.push(number);
            runs.push(std::mem::take(&mut run));
        }
        previous = Some(number);
    }
    if !run.is_empty() {
        runs.push(run);
    }
    runs
}

fn curve_through(points: &[Point]) -> BezPath {
    let mut path = BezPath::new();
    path.move_to(points[0]);
    for index in 0..points.len() - 1 {
        let (from, to) = (points[index], points[index + 1]);
        let before = points[index.saturating_sub(1)];
        let after = points[(index + 2).min(points.len() - 1)];
        path.curve_to(from + (to - before) / 6.0, to - (after - from) / 6.0, to);
    }
    path
}

/// Slow changes like those of a hand. A closed line gets whole waves.
fn waves(part: f64, slenderness: f64, closed: bool, seed: u32, length: f64) -> f64 {
    let mut sum = 0.0;
    for (index, (spacing, size)) in [(60.0, 0.6), (27.0, 0.4)].into_iter().enumerate() {
        let mut count = slenderness / spacing;
        if closed {
            count = count.round().max(1.0);
        }
        // The same seed gives lines of different lengths different phases.
        let phase = f64::from(
            seed.wrapping_add(1)
                .wrapping_mul(0x9E37_79B9)
                .rotate_left(index as u32 * 9),
        ) / f64::from(u32::MAX)
            + length * 0.0137;
        sum += size * (TAU * (part * count + phase)).sin();
    }
    sum
}

/// Known widths as pairs of position and width. A closed line continues over
/// its seam.
fn point_widths(
    stops: &[f64],
    length: f64,
    closed: bool,
    anchors: &[Option<f64>],
) -> Vec<[f64; 2]> {
    let mut known: Vec<[f64; 2]> = stops
        .iter()
        .zip(anchors.iter().chain(anchors.first()))
        .filter_map(|(&stop, width)| width.map(|width| [stop, width]))
        .collect();
    if closed && !known.is_empty() {
        known.retain(|[stop, _]| *stop < length);
        let (first, last) = (known[0], known[known.len() - 1]);
        let (second, before) = (
            known.get(1).copied().unwrap_or(first),
            known[known.len().saturating_sub(2)],
        );
        known.insert(0, [last[0] - length, last[1]]);
        if before[0] - length < known[0][0] {
            known.insert(0, [before[0] - length, before[1]]);
        }
        known.push([first[0] + length, first[1]]);
        if second[0] > first[0] {
            known.push([second[0] + length, second[1]]);
        }
    }
    known
}

/// Smooth values through known pairs that never pass their neighbors.
pub(crate) fn interpolate(known: &[[f64; 2]], position: f64) -> f64 {
    let after = known.partition_point(|pair| pair[0] <= position);
    if after == 0 {
        return known[0][1];
    }
    if after == known.len() {
        return known[known.len() - 1][1];
    }
    let secant = |i: usize| (known[i + 1][1] - known[i][1]) / (known[i + 1][0] - known[i][0]);
    // Fritsch-Carlson slopes. The first and last pairs keep a straight start,
    // so a line that ends at zero ends in a point.
    let slope = |i: usize| {
        if i == 0 {
            return secant(0);
        }
        if i == known.len() - 1 {
            return secant(i - 1);
        }
        let (a, b) = (secant(i - 1), secant(i));
        if a * b <= 0.0 {
            0.0
        } else {
            2.0 * a * b / (a + b)
        }
    };
    let i = after - 1;
    let step = known[after][0] - known[i][0];
    let t = (position - known[i][0]) / step;
    let (t2, t3) = (t * t, t * t * t);
    known[i][1] * (2.0 * t3 - 3.0 * t2 + 1.0)
        + slope(i) * step * (t3 - 2.0 * t2 + t)
        + known[after][1] * (3.0 * t2 - 2.0 * t3)
        + slope(after) * step * (t3 - t2)
}
