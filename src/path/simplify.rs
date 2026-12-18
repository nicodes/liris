use std::fmt::Write;

use serde::{Deserialize, Serialize};

use crate::{
    Document, Shape,
    bounds::parent_transform,
    groups::{Hierarchy, Matrix},
};

use super::PathData;

pub const MAX_SIMPLIFY_PATH_COMMANDS: usize = 2048;
const MAX_COORDINATE: f64 = 1.0e12;
const DEFAULT_CORNER_ANGLE: f64 = 30.0;
type Point = [f64; 2];

/// Line simplification settings in document pixels and degrees of turning.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SimplifyPathOptions {
    pub tolerance: f64,
    #[serde(default = "default_corner_angle")]
    pub corner_angle: f64,
}

fn default_corner_angle() -> f64 {
    DEFAULT_CORNER_ANGLE
}

/// A measured proposal for one editable path.
#[derive(Debug, Serialize)]
pub struct PathSimplification {
    pub id: String,
    pub before: usize,
    pub after: usize,
    pub contours: usize,
    pub tolerance: f64,
    pub corner_angle: f64,
    pub maximum_error: f64,
    pub reason: Option<&'static str>,
    pub original: String,
    pub simplified: String,
    /// Maps the local overlay paths into a document-pixel space near the origin.
    pub transform: [f64; 6],
    pub bounds: [f64; 4],
}

#[derive(Default)]
struct Contour {
    local: Vec<Point>,
    metric: Vec<Point>,
    closed: bool,
}

impl Document {
    /// Previews conservative line simplification without editing the document.
    pub fn preview_simplify_path(
        &self,
        id: &str,
        options: SimplifyPathOptions,
    ) -> Result<PathSimplification, String> {
        let id = self.resolve_selection(id)?;
        let index = self.unlocked_index(id)?;
        let layer = &self.layers[index];
        if !matches!(layer.kind, Shape::Path) || layer.typography.is_some() {
            return Err(
                "Choose an editable path. Outline editable text before simplifying.".into(),
            );
        }
        if self.publication.is_some()
            || layer.guide
            || layer.keep_area
            || layer.span.is_some()
            || !layer.keyframes.is_empty()
            || self.expressions.contains_key(id)
            || layer.instance.is_some()
            || layer.envelope.is_some()
            || !layer.effects.is_empty()
        {
            return Err(
                "Choose a static path outside Publication, motion, guides and live effects.".into(),
            );
        }
        if !layer.stroke_style.dashes.is_empty()
            && (layer.stroke != "none" || layer.stroke_token.is_some())
        {
            return Err(
                "Set the stroke to solid before simplifying. Dashes depend on path length.".into(),
            );
        }
        let hierarchy = Hierarchy::new(self)?;
        let mut node = id;
        loop {
            if self.components.clipboard_member(node)
                || self.component_incompatible_compound_node(node)
            {
                return Err("Choose a path outside components and live compounds.".into());
            }
            let Some(&index) = hierarchy.parents.get(node) else {
                break;
            };
            let parent = &self.groups[index];
            if parent.clip.as_deref() == Some(node) || parent.frame.is_some() {
                return Err("Choose a path outside clipping masks and layout frames.".into());
            }
            node = &parent.id;
        }
        let world = parent_transform(self, &hierarchy, id)?
            .compose(layer.transform.unwrap_or(Matrix::IDENTITY))?;
        let x = layer.width / layer.view_width.expect("validated path width");
        let y = layer.height / layer.view_height.expect("validated path height");
        let [a, b, c, d, ..] = world.0;
        let matrix = Matrix([a * x, b * x, c * y, d * y, 0.0, 0.0]);
        matrix.validate()?;
        let path = layer.d.as_ref().expect("validated path");
        let filled = layer.fill != "none"
            || layer.gradient.is_some()
            || layer.pattern.is_some()
            || layer.fill_token.is_some();
        plan(id, path, filled, matrix, options)
    }

    pub(crate) fn simplify_path(
        &mut self,
        id: &str,
        options: SimplifyPathOptions,
    ) -> Result<(), String> {
        let result = self.preview_simplify_path(id, options)?;
        if let Some(reason) = result.reason {
            return Err(reason.into());
        }
        let index = self.unlocked_index(&result.id)?;
        self.layers[index].d = Some(PathData::try_from(result.simplified)?);
        Ok(())
    }
}

fn plan(
    id: &str,
    path: &PathData,
    filled: bool,
    matrix: Matrix,
    options: SimplifyPathOptions,
) -> Result<PathSimplification, String> {
    let SimplifyPathOptions {
        tolerance,
        corner_angle,
    } = options;
    if !tolerance.is_finite() || tolerance <= 0.0 || tolerance > MAX_COORDINATE {
        return Err(format!(
            "Tolerance must be greater than 0 and at most {MAX_COORDINATE} document pixels."
        ));
    }
    if !corner_angle.is_finite() || corner_angle <= 0.0 || corner_angle > 180.0 {
        return Err("Corner angle must be greater than 0 and at most 180 degrees.".into());
    }
    let (mut contours, before) = contours(path)?;
    let [a, b, c, d, ..] = matrix.0;
    let origin = contours[0].local[0];
    let tx = -(a * origin[0] + c * origin[1]);
    let ty = -(b * origin[0] + d * origin[1]);
    let transform = [a, b, c, d, tx, ty];
    if !transform.into_iter().all(f64::is_finite) {
        return Err("The path transform exceeds the numeric range for simplification.".into());
    }
    let mut extent = crate::bounds::Extent::empty();
    for contour in &mut contours {
        for &point in &contour.local {
            let [x, y] = difference(point, origin);
            let metric = [a * x + c * y, b * x + d * y];
            if point
                .into_iter()
                .chain(metric)
                .any(|v| !v.is_finite() || v.abs() > MAX_COORDINATE)
            {
                return Err("Path coordinates exceed the numeric range for simplification.".into());
            }
            extent.include(metric)?;
            contour.metric.push(metric);
        }
        if contour.metric.windows(2).any(|pair| pair[0] == pair[1])
            || contour.closed
                && contour.metric.len() > 1
                && contour.metric.first() == contour.metric.last()
        {
            return Err(
                "The path transform is too small to measure distinct anchors reliably.".into(),
            );
        }
    }
    let bounds = [
        extent.min[0],
        extent.min[1],
        extent.max[0] - extent.min[0],
        extent.max[1] - extent.min[1],
    ];
    let mut result = PathSimplification {
        id: id.into(),
        before,
        after: before,
        contours: contours.len(),
        tolerance,
        corner_angle,
        maximum_error: 0.0,
        original: path.as_str().into(),
        simplified: path.as_str().into(),
        transform,
        bounds,
        reason: None,
    };
    let contours_are_closed: Vec<_> = contours
        .iter()
        .map(|contour| contour.closed || filled && contour.local.len() > 2)
        .collect();
    let original: Vec<_> = contours
        .iter()
        .map(|contour| contour.local.clone())
        .collect();
    if !valid_topology(&original, &contours_are_closed) {
        result.reason = Some(
            "This path has intersecting, touching or degenerate contours. Separate or repair them before simplifying.",
        );
        return Ok(result);
    }
    let mut error: f64 = 0.0;
    let simplified: Vec<_> = contours
        .iter()
        .map(|contour| {
            let (indices, deviation) = reduce(contour, tolerance, corner_angle);
            error = error.max(deviation);
            indices
                .into_iter()
                .map(|index| contour.local[index])
                .collect::<Vec<_>>()
        })
        .collect();
    let after = simplified.iter().map(Vec::len).sum();
    if after == before {
        result.reason = Some("No anchors can be removed with these settings.");
    } else if !valid_topology(&simplified, &contours_are_closed)
        || !same_nesting(&original, &simplified, &contours_are_closed)
    {
        result.reason = Some(
            "These settings would change contour topology. Lower the tolerance or preserve more corners.",
        );
    } else {
        result.after = after;
        result.maximum_error = error;
        result.simplified.clear();
        for (contour, points) in contours.iter().zip(simplified) {
            for (index, [x, y]) in points.into_iter().enumerate() {
                let command = if index == 0 { 'M' } else { 'L' };
                write!(result.simplified, "{command} {x} {y} ").expect("writing to String");
            }
            if contour.closed {
                result.simplified.push_str("Z ");
            }
        }
        result.simplified.truncate(result.simplified.len() - 1);
    }
    Ok(result)
}

fn contours(path: &PathData) -> Result<(Vec<Contour>, usize), String> {
    let mut contours: Vec<Contour> = Vec::new();
    let mut count = 0;
    for segment in path.bounded_segments(MAX_SIMPLIFY_PATH_COMMANDS)? {
        match segment.command {
            b'M' => contours.push(Contour::default()),
            b'L' => {}
            b'Z' => {
                let contour = contours.last_mut().expect("validated path starts with M");
                if contour.closed {
                    return Err("Start a new contour with M after closing a contour.".into());
                }
                contour.closed = true;
                if contour.local.len() > 1 && contour.local.first() == contour.local.last() {
                    contour.local.pop();
                }
                continue;
            }
            _ => {
                return Err(
                    "Curve simplification is unavailable. Choose a path made of straight segments."
                        .into(),
                );
            }
        }
        let contour = contours.last_mut().expect("validated path starts with M");
        if contour.closed {
            return Err("Start a new contour with M after closing a contour.".into());
        }
        count += 1;
        let point = [segment.coordinates[0].value, segment.coordinates[1].value];
        if contour.local.last() != Some(&point) {
            contour.local.push(point);
        }
    }
    Ok((contours, count))
}

fn reduce(contour: &Contour, tolerance: f64, angle: f64) -> (Vec<usize>, f64) {
    let count = contour.metric.len();
    let mut points = contour.metric.clone();
    let mut keep = vec![false; count + usize::from(contour.closed)];
    keep[0] = true;
    if contour.closed {
        points.push(points[0]);
        // A second fixed anchor gives the closed path two independent chains.
        let mut farthest = 1;
        for (index, &point) in points[..count].iter().enumerate().skip(2) {
            if distance(point, points[0]) > distance(points[farthest], points[0]) {
                farthest = index;
            }
        }
        keep[farthest] = true;
    }
    let end = points.len() - 1;
    keep[end] = true;
    for (index, neighbors) in points.windows(3).enumerate() {
        let incoming = difference(neighbors[1], neighbors[0]);
        let outgoing = difference(neighbors[2], neighbors[1]);
        let first = unit(incoming);
        let second = unit(outgoing);
        if cross(first, second)
            .abs()
            .atan2(dot(first, second))
            .to_degrees()
            >= angle
        {
            keep[index + 1] = true;
        }
    }
    let pins: Vec<_> = keep
        .iter()
        .enumerate()
        .filter_map(|(i, keep)| keep.then_some(i))
        .collect();
    let mut pending: Vec<_> = pins.windows(2).map(|pair| (pair[0], pair[1])).collect();
    let mut max_error: f64 = 0.0;
    while let Some((first, last)) = pending.pop() {
        let mut farthest = (first, 0.0);
        for (offset, &point) in points[(first + 1)..last].iter().enumerate() {
            let error = distance_to_segment(point, points[first], points[last]);
            if error > farthest.1 {
                farthest = (first + 1 + offset, error);
            }
        }
        if farthest.1 > tolerance {
            keep[farthest.0] = true;
            pending.push((first, farthest.0));
            pending.push((farthest.0, last));
        } else {
            // Distance to a segment is convex along each source edge, so the
            // largest vertex deviation bounds the whole corresponding chain.
            max_error = max_error.max(farthest.1);
        }
    }
    (
        keep[..count]
            .iter()
            .enumerate()
            .filter_map(|(i, keep)| keep.then_some(i))
            .collect(),
        max_error,
    )
}

fn difference(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn distance(a: Point, b: Point) -> f64 {
    let [x, y] = difference(a, b);
    x.hypot(y)
}

fn unit([x, y]: Point) -> Point {
    let length = x.hypot(y);
    [x / length, y / length]
}

fn distance_to_segment(point: Point, a: Point, b: Point) -> f64 {
    let to_point = difference(point, a);
    let axis = difference(b, a);
    let length = axis[0].hypot(axis[1]);
    if length == 0.0 {
        return to_point[0].hypot(to_point[1]);
    }
    let unit = [axis[0] / length, axis[1] / length];
    let along = dot(to_point, unit).clamp(0.0, length);
    (to_point[0] - along * unit[0]).hypot(to_point[1] - along * unit[1])
}

#[derive(Clone, Copy)]
struct Edge {
    a: Point,
    b: Point,
    contour: usize,
    start: usize,
    end: usize,
}

fn valid_topology(contours: &[Vec<Point>], closed: &[bool]) -> bool {
    let mut edges = Vec::new();
    for (index, (points, &closed)) in contours.iter().zip(closed).enumerate() {
        if points.len() < 2 || closed && area_sign(points) == 0 {
            return false;
        }
        for start in 0..(points.len() - usize::from(!closed)) {
            let end = (start + 1) % points.len();
            edges.push(Edge {
                a: points[start],
                b: points[end],
                contour: index,
                start,
                end,
            });
        }
    }
    for (index, edge) in edges.iter().enumerate() {
        for other in &edges[index + 1..] {
            if edges_conflict(*edge, *other) {
                return false;
            }
        }
    }
    true
}

fn edges_conflict(first: Edge, second: Edge) -> bool {
    if first.contour == second.contour {
        if first.end == second.start {
            return doubles_back(first.a, first.b, second.b);
        }
        if second.end == first.start {
            return doubles_back(second.a, second.b, first.b);
        }
    }
    for axis in 0..2 {
        if first.a[axis].min(first.b[axis]) > second.a[axis].max(second.b[axis])
            || second.a[axis].min(second.b[axis]) > first.a[axis].max(first.b[axis])
        {
            return false;
        }
    }
    turn(first.a, first.b, second.a) * turn(first.a, first.b, second.b) <= 0
        && turn(second.a, second.b, first.a) * turn(second.a, second.b, first.b) <= 0
}

fn doubles_back(a: Point, b: Point, c: Point) -> bool {
    turn(a, b, c) == 0 && dot(difference(a, b), difference(c, b)) > 0.0
}

fn turn(a: Point, b: Point, c: Point) -> i8 {
    let u = difference(b, a);
    let v = difference(c, a);
    let error = (u[0] * v[1]).abs() + (u[1] * v[0]).abs();
    sign(cross(u, v), error)
}

fn area_sign(points: &[Point]) -> i8 {
    let origin = points[0];
    let mut area = 0.0;
    let mut error = 0.0;
    for edge in points[1..].windows(2) {
        let u = difference(edge[0], origin);
        let v = difference(edge[1], origin);
        area += cross(u, v);
        error += (u[0] * v[1]).abs() + (u[1] * v[0]).abs();
    }
    sign(area, error * points.len() as f64)
}

fn sign(value: f64, scale: f64) -> i8 {
    let error = scale * 8.0 * f64::EPSILON;
    if value > error {
        1
    } else if value < -error {
        -1
    } else {
        0
    }
}

fn same_nesting(original: &[Vec<Point>], simplified: &[Vec<Point>], closed: &[bool]) -> bool {
    for (index, &closed) in closed.iter().enumerate() {
        if !closed {
            continue;
        }
        if area_sign(&original[index]) != area_sign(&simplified[index]) {
            return false;
        }
        for (other, points) in original.iter().enumerate() {
            if other != index
                && contains(&original[index], points[0]) != contains(&simplified[index], points[0])
            {
                return false;
            }
        }
    }
    true
}

fn contains(polygon: &[Point], [x, y]: Point) -> bool {
    let mut inside = false;
    let mut previous = polygon[polygon.len() - 1];
    for &current in polygon {
        let [ax, ay] = previous;
        let [bx, by] = current;
        if (ay > y) != (by > y) && x < (bx - ax) * ((y - ay) / (by - ay)) + ax {
            inside = !inside;
        }
        previous = current;
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;

    fn measure(d: &str, tolerance: f64, corner_angle: f64, matrix: Matrix) -> PathSimplification {
        plan(
            "ink",
            &PathData::try_from(d.to_owned()).unwrap(),
            false,
            matrix,
            SimplifyPathOptions {
                tolerance,
                corner_angle,
            },
        )
        .unwrap()
    }

    #[test]
    fn path_simplification_preserves_anchors_and_compound_contours() {
        let input = "M 10 20 L 10 20 L 25 20.1 L 40 19.9 L 55 20 L 55 36 L 55.1 54 L 55 70 M 100 30 L 125 30.1 L 150 30 L 150 60 L 150 90 L 100 90 L 100 60 Z M 115 50 L 115 70 L 135 70 L 135 60 L 135 50 L 115 50 Z";
        let result = measure(input, 0.5, 30.0, Matrix::IDENTITY);
        assert_eq!((result.before, result.after, result.contours), (21, 11, 3));
        assert_eq!(result.reason, None);
        assert_eq!(result.original, input);
        assert_eq!(
            result.simplified,
            "M 10 20 L 55 20 L 55 70 M 100 30 L 150 30 L 150 90 L 100 90 Z M 115 50 L 115 70 L 135 70 L 135 50 Z"
        );
        assert!((result.maximum_error - 0.1).abs() < 1.0e-12);
        assert_eq!(
            result.simplified,
            measure(input, 0.5, 30.0, Matrix::IDENTITY).simplified
        );
    }

    #[test]
    fn path_simplification_measures_nonuniform_document_space() {
        let input = "M 0 0 L 10 0.2 L 20 0";
        let scale = Matrix([2.0, 0.0, 0.0, 4.0, 0.0, 0.0]);
        let local = measure(input, 0.5, 30.0, Matrix::IDENTITY);
        let too_tight = measure(input, 0.5, 30.0, scale);
        let world = measure(input, 0.9, 30.0, scale);
        assert_eq!((local.after, too_tight.after, world.after), (2, 3, 2));
        assert!(too_tight.reason.is_some());
        assert!((world.maximum_error - 0.8).abs() < 1.0e-12);
        assert_eq!(world.bounds, [0.0, 0.0, 40.0, 0.8]);
    }

    #[test]
    fn path_simplification_blocks_existing_and_introduced_intersections() {
        let original = "M 0 0 L 10 10 L 0 10 L 10 0";
        assert!(
            measure(original, 1.0, 30.0, Matrix::IDENTITY)
                .reason
                .unwrap()
                .contains("intersecting")
        );
        let near = "M 0 0 L 5 2 L 10 0 M 4 -0.5 L 6 0.5";
        let result = measure(near, 2.5, 180.0, Matrix::IDENTITY);
        assert_eq!(result.simplified, near);
        assert!(result.reason.unwrap().contains("change contour topology"));
        let touches = "M 0 0 L 6 0 M 6 0 L 6 6";
        assert!(
            measure(touches, 0.5, 30.0, Matrix::IDENTITY)
                .reason
                .unwrap()
                .contains("touching")
        );
        // No crossings in either result, but the open contour changes from
        // outside a concave closed contour to inside a filled area.
        let polygon = vec![
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [6.0, 10.0],
            [5.0, 8.0],
            [4.0, 10.0],
            [0.0, 10.0],
        ];
        let rectangle = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let notch = vec![[4.8, 9.5], [5.2, 9.5]];
        let original = [polygon, notch.clone()];
        let simplified = [rectangle, notch];
        assert!(valid_topology(&original, &[true, false]));
        assert!(valid_topology(&simplified, &[true, false]));
        assert!(!same_nesting(&original, &simplified, &[true, false]));
    }

    #[test]
    fn path_simplification_rejects_curves_and_limits_work() {
        let curve = PathData::try_from("M 0 0 C 1 2 3 4 5 6".to_owned()).unwrap();
        let options = SimplifyPathOptions {
            tolerance: 1.0,
            corner_angle: 30.0,
        };
        assert!(
            plan("curve", &curve, false, Matrix::IDENTITY, options)
                .unwrap_err()
                .contains("Curve")
        );
        let big = PathData::try_from(format!(
            "M 0 0{}",
            " L 1 1".repeat(MAX_SIMPLIFY_PATH_COMMANDS)
        ))
        .unwrap();
        assert!(
            plan("big", &big, false, Matrix::IDENTITY, options)
                .unwrap_err()
                .contains("2048-command")
        );
    }
}
