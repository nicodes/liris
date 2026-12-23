//! Paths written as the points they pass through.
//!
//! An agent knows where a shape goes, not where its Bezier handles are. The
//! project keeps the written points. The path data is derived from them.

use kurbo::{BezPath, Point, Vec2};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(crate) const MAX_POINTS: usize = 4_096;
const MAX_COORDINATE: f64 = 1e7;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PathPoint {
    pub(crate) at: Point,
    pub(crate) corner: bool,
    /// Part of the stroke width at this point.
    pub(crate) width: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Contour {
    pub(crate) points: Vec<PathPoint>,
    pub(crate) closed: bool,
}

/// Contours in their written order: `x,y`, `*` for a corner, `@N` for a width,
/// `z` to close a contour and `;` to end an open one.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) struct PointPath {
    pub(crate) contours: Vec<Contour>,
}

impl TryFrom<String> for PointPath {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let mut contours = Vec::new();
        let mut current = Contour::default();
        let mut total = 0;
        // Allow the end markers to touch the last point.
        let text = text.replace(';', " ; ").replace(['z', 'Z'], " z ");
        for word in text.split_whitespace() {
            if matches!(word, "z" | ";") {
                current.closed = word == "z";
                if !current.points.is_empty() {
                    finish(&mut contours, std::mem::take(&mut current))?;
                } else if word == "z" {
                    return Err("points: z needs a contour before it".into());
                }
                continue;
            }
            total += 1;
            if total > MAX_POINTS {
                return Err(format!("points: a path takes at most {MAX_POINTS} points"));
            }
            current.points.push(parse_point(word, total)?);
        }
        if !current.points.is_empty() {
            finish(&mut contours, current)?;
        }
        if contours.is_empty() {
            return Err("points: write at least two points, for example \"0,0 40,20 80,0\"".into());
        }
        Ok(Self { contours })
    }
}

fn finish(contours: &mut Vec<Contour>, mut contour: Contour) -> Result<(), String> {
    // A closed contour that repeats its first point says the same thing twice.
    if contour.closed
        && contour.points.len() > 1
        && contour.points[0].at == contour.points[contour.points.len() - 1].at
    {
        contour.points.pop();
    }
    if contour.points.len() < 2 {
        return Err("points: each contour needs at least two different points".into());
    }
    if let Some(pair) = contour
        .points
        .windows(2)
        .find(|pair| pair[0].at == pair[1].at)
    {
        return Err(format!(
            "points: {},{} is written two times in a row; remove one",
            pair[0].at.x, pair[0].at.y
        ));
    }
    contours.push(contour);
    Ok(())
}

fn parse_point(word: &str, number: usize) -> Result<PathPoint, String> {
    let fail = || {
        format!(
            "points: point {number} is {word:?}; write x,y with an optional * for a corner and @N for a width, such as 40,20*@0.5"
        )
    };
    let mut body = word;
    let mut corner = false;
    let mut width = None;
    if let Some(rest) = body.strip_suffix('*') {
        corner = true;
        body = rest;
    }
    if let Some((point, text)) = body.split_once('@') {
        width = Some(text.parse::<f64>().map_err(|_| fail())?);
        body = point;
    }
    if let Some(rest) = body.strip_suffix('*') {
        if corner {
            return Err(fail());
        }
        corner = true;
        body = rest;
    }
    let (x, y) = body.split_once(',').ok_or_else(fail)?;
    let at = Point::new(
        x.parse::<f64>().map_err(|_| fail())?,
        y.parse::<f64>().map_err(|_| fail())?,
    );
    let point = PathPoint { at, corner, width };
    point
        .validate()
        .map_err(|error| format!("points: point {number}: {error}"))?;
    Ok(point)
}

impl PathPoint {
    fn validate(&self) -> Result<(), String> {
        let bounded = |value: f64| value.is_finite() && value.abs() <= MAX_COORDINATE;
        if !bounded(self.at.x) || !bounded(self.at.y) {
            return Err(format!(
                "coordinates must be numbers up to {MAX_COORDINATE}"
            ));
        }
        if self
            .width
            .is_some_and(|width| !(0.0..=10_000.0).contains(&width))
        {
            return Err("the width after @ must be from 0 to 10000".into());
        }
        Ok(())
    }
}

impl From<PointPath> for String {
    fn from(path: PointPath) -> Self {
        path.to_string()
    }
}

impl std::fmt::Display for PointPath {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (index, contour) in self.contours.iter().enumerate() {
            if index > 0 {
                out.write_str(if self.contours[index - 1].closed {
                    " "
                } else {
                    " ; "
                })?;
            }
            for (index, point) in contour.points.iter().enumerate() {
                if index > 0 {
                    out.write_str(" ")?;
                }
                write!(out, "{},{}", point.at.x, point.at.y)?;
                if point.corner {
                    out.write_str("*")?;
                }
                if let Some(width) = point.width {
                    write!(out, "@{width}")?;
                }
            }
            if contour.closed {
                out.write_str(" z")?;
            }
        }
        Ok(())
    }
}

impl PointPath {
    pub(crate) fn has_widths(&self) -> bool {
        self.contours
            .iter()
            .flat_map(|contour| &contour.points)
            .any(|point| point.width.is_some())
    }

    /// Largest width at a point. A path without widths has the full width.
    pub(crate) fn peak(&self) -> f64 {
        self.contours
            .iter()
            .flat_map(|contour| &contour.points)
            .filter_map(|point| point.width)
            .reduce(f64::max)
            .unwrap_or(1.0)
    }

    /// Widths at the anchors of each contour of the path.
    pub(crate) fn widths(&self) -> Vec<Vec<Option<f64>>> {
        if !self.has_widths() {
            return Vec::new();
        }
        self.contours
            .iter()
            .map(|contour| contour.points.iter().map(|point| point.width).collect())
            .collect()
    }

    /// The widths as pairs of position and width along the only contour.
    pub(crate) fn profile_stops(&self) -> Option<Vec<[f64; 2]>> {
        let [contour] = self.contours.as_slice() else {
            return None;
        };
        let mut length = 0.0;
        let mut stops = Vec::new();
        for (index, segment) in std::iter::once(None)
            .chain(self.path().segments().map(Some))
            .enumerate()
        {
            length += segment.map_or(0.0, |segment| {
                kurbo::ParamCurveArclen::arclen(&segment, 1e-6)
            });
            let point = &contour.points[index % contour.points.len()];
            if let Some(width) = point.width {
                stops.push([length, width]);
            }
        }
        stops
            .iter_mut()
            .for_each(|stop| stop[0] = (stop[0] / length).min(1.0));
        (stops.len() >= 2
            && stops.len() <= super::MAX_PROFILE_STOPS
            && stops.iter().any(|stop| stop[1] > 0.0))
        .then_some(stops)
    }

    /// The written points, with the path command that ends at each one.
    pub(crate) fn describe(&self) -> Value {
        let mut points = Vec::new();
        let mut segment = 0;
        for (index, contour) in self.contours.iter().enumerate() {
            for point in &contour.points {
                points.push(json!({
                    "segment": segment, "contour": index, "x": point.at.x, "y": point.at.y,
                    "corner": point.corner, "width": point.width,
                }));
                segment += 1;
            }
            segment += if contour.closed { 2 } else { 0 };
        }
        Value::Array(points)
    }

    /// Moves the written point at the end of a path command.
    pub(crate) fn move_segment(&mut self, segment: usize, at: Point) -> Result<(), String> {
        let mut first = 0;
        for contour in &mut self.contours {
            let count = contour.points.len();
            let end = first + count + if contour.closed { 2 } else { 0 };
            if segment < end {
                let index = segment - first;
                if index > count {
                    return Err(format!(
                        "path point 0 is out of bounds for segment {segment}"
                    ));
                }
                // The closing curve ends at the first point.
                let point = &mut contour.points[index % count];
                point.at = at;
                point.validate()?;
                return Ok(());
            }
            first = end;
        }
        Err(format!("path segment {segment} is out of bounds"))
    }

    /// A smooth path through every point, straight between two corners.
    pub(crate) fn path(&self) -> BezPath {
        let mut path = BezPath::new();
        for contour in &self.contours {
            contour.write(&mut path);
        }
        path
    }

    /// Path data with enough decimals for its size, and no more.
    pub(crate) fn data(&self) -> String {
        path_data(&self.path())
    }
}

pub(crate) fn path_data(path: &BezPath) -> String {
    use kurbo::PathEl;
    use std::fmt::Write;
    let bounds = path.control_box();
    let extent = bounds.width().max(bounds.height()).max(1e-6);
    let unit = 10_f64.powi((6 - extent.log10().ceil() as i32).clamp(2, 12));
    let mut data = String::new();
    for element in path.elements() {
        let (command, points): (char, &[Point]) = match element {
            PathEl::MoveTo(a) => ('M', &[*a]),
            PathEl::LineTo(a) => ('L', &[*a]),
            PathEl::QuadTo(a, b) => ('Q', &[*a, *b]),
            PathEl::CurveTo(a, b, c) => ('C', &[*a, *b, *c]),
            PathEl::ClosePath => ('Z', &[]),
        };
        if !data.is_empty() {
            data.push(' ');
        }
        data.push(command);
        for (index, point) in points.iter().enumerate() {
            // Adding zero turns a negative zero into a plain one.
            let round = |value: f64| (value * unit).round() / unit + 0.0;
            if index > 0 {
                data.push(' ');
            }
            let _ = write!(data, "{} {}", round(point.x), round(point.y));
        }
    }
    data
}

impl Contour {
    fn write(&self, path: &mut BezPath) {
        let count = self.points.len();
        let at = |index: usize| self.points[index % count].at;
        path.move_to(at(0));
        // Curves run from corner to corner. Without a corner, a closed contour
        // is one curve that has no ends.
        let corners: Vec<usize> = (0..count).filter(|&i| self.points[i].corner).collect();
        if self.closed && corners.is_empty() && count > 2 {
            let points: Vec<Point> = (0..count).map(at).collect();
            write_curve(path, &points, true);
        } else if self.closed {
            // Rewrite the run that crosses the first point in two parts, so that
            // commands keep the order of the written points.
            let start = corners.first().copied().unwrap_or(0);
            let mut pieces = Vec::with_capacity(count);
            let mut from = start;
            while from < start + count {
                let mut to = from + 1;
                while to < start + count && !self.points[to % count].corner {
                    to += 1;
                }
                let run: Vec<Point> = (from..=to).map(at).collect();
                let mut curve = BezPath::from_vec(vec![kurbo::PathEl::MoveTo(run[0])]);
                write_curve(&mut curve, &run, false);
                pieces.extend(curve.elements().iter().copied().skip(1));
                from = to;
            }
            pieces.rotate_right(start % count);
            pieces.into_iter().for_each(|piece| path.push(piece));
        } else {
            let mut from = 0;
            while from + 1 < count {
                let mut to = from + 1;
                while to + 1 < count && !self.points[to].corner {
                    to += 1;
                }
                let run: Vec<Point> = (from..=to).map(at).collect();
                write_curve(path, &run, false);
                from = to;
            }
        }
        if self.closed {
            path.close_path();
        }
    }
}

/// John Hobby's curve ("Smooth, easily computed interpolating splines"): each
/// point gets the direction that keeps the curvature continuous. Four points
/// give a round circle, and uneven spacing does not make bumps.
fn write_curve(path: &mut BezPath, points: &[Point], cyclic: bool) {
    let count = points.len();
    let chords = if cyclic { count } else { count - 1 };
    if chords == 1 {
        path.line_to(points[1]);
        return;
    }
    let chord = |k: usize| points[(k + 1) % count] - points[k % count];
    let lengths: Vec<f64> = (0..chords).map(|k| chord(k).hypot()).collect();
    // The turn at each point from the chord before it to the chord after it.
    let turns: Vec<f64> = (0..count)
        .map(|k| {
            if !cyclic && (k == 0 || k == count - 1) {
                return 0.0;
            }
            let (a, b) = (chord((k + chords - 1) % chords), chord(k));
            a.cross(b).atan2(a.dot(b))
        })
        .collect();
    // Angle from each chord to the curve that leaves its start. The equations
    // are diagonally dominant, so a few sweeps solve them to full precision.
    let mut leave = vec![0.0; count];
    for _ in 0..64 {
        let mut change: f64 = 0.0;
        for k in 0..count {
            let next = if !cyclic && k == 0 {
                -turns[1] - leave[1]
            } else if !cyclic && k == count - 1 {
                -leave[k - 1]
            } else {
                let (before, after) = (lengths[(k + chords - 1) % chords], lengths[k]);
                let previous = leave[(k + count - 1) % count];
                let following = (k + 1) % count;
                (-(previous + 2.0 * turns[k]) / before
                    - (turns[following] + leave[following]) / after)
                    / (2.0 / before + 2.0 / after)
            };
            change = change.max((next - leave[k]).abs());
            leave[k] = next;
        }
        if change < 1e-13 {
            break;
        }
    }
    for k in 0..chords {
        let (start, end) = (points[k], points[(k + 1) % count]);
        let along = chord(k);
        // A direction beyond this range would make a loop between two points.
        let limit = |angle: f64| angle.clamp(-2.0, 2.0);
        let mut out = limit(leave[k]);
        let mut into = limit(-turns[(k + 1) % count] - leave[(k + 1) % count]);
        // A free end has no neighbor to turn towards, so it does not turn far.
        if !cyclic && k == 0 {
            let limit = ROUND * tighten(turns[1]);
            out = out.clamp(-limit, limit);
        }
        if !cyclic && k == chords - 1 {
            let limit = ROUND * tighten(turns[k]);
            into = into.clamp(-limit, limit);
        }
        if out.abs() < 1e-6 && into.abs() < 1e-6 {
            path.line_to(end);
            continue;
        }
        path.curve_to(
            start + turn(along, out) * reach(out, into) * tighten(turns[k]),
            end - turn(along, -into) * reach(into, out) * tighten(turns[(k + 1) % count]),
            end,
        );
    }
}

/// The angle between chord and curve on a circle through three even points.
const ROUND: f64 = std::f64::consts::FRAC_PI_3 + 0.01;

/// Shorter handles where a line turns back on itself. The exact curve is a
/// large round loop there, but a hand draws a narrow bend.
fn tighten(turn: f64) -> f64 {
    let t = ((turn.abs() - 2.2) / 0.6).clamp(0.0, 1.0);
    1.0 - 0.6 * t * t * (3.0 - 2.0 * t)
}

fn turn(vector: Vec2, angle: f64) -> Vec2 {
    let (sin, cos) = angle.sin_cos();
    Vec2::new(
        vector.x * cos - vector.y * sin,
        vector.x * sin + vector.y * cos,
    )
}

/// Handle length as a part of the chord, from the same paper.
fn reach(near: f64, far: f64) -> f64 {
    let ((sn, cn), (sf, cf)) = (near.sin_cos(), far.sin_cos());
    let root = 5_f64.sqrt();
    let top = 2.0 + 2_f64.sqrt() * (sn - sf / 16.0) * (sf - sn / 16.0) * (cn - cf);
    let bottom = 3.0 * (1.0 + 0.5 * (root - 1.0) * cn + 0.5 * (3.0 - root) * cf);
    (top / bottom).clamp(0.0, 1.5)
}
