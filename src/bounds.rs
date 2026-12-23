use serde::Serialize;

use super::{
    Document, Layer, Shape,
    groups::{Hierarchy, Matrix, Node},
};

pub(crate) mod fit;
pub use fit::ViewBounds;

/// Axis-aligned geometry bounds in document coordinates.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Bounds {
    pub id: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Document {
    /// Measures a layer or group, including hidden and locked geometry, without strokes.
    ///
    /// A clipped group uses its mask geometry. Querying a child directly returns the
    /// child's own geometry before clipping. The ID may be `@selection`.
    pub fn bounds(&self, id: &str) -> Result<Bounds, String> {
        let id = self.resolve_selection(id)?;
        if let Some(bent) = self.with_bent_groups()? {
            return bent.bounds(id);
        }
        let hierarchy = Hierarchy::new(self)?;
        let node = hierarchy
            .nodes
            .get(id)
            .ok_or_else(|| format!("unknown layer or group {id:?}"))?;
        if matches!(node, Node::Layer(index) if self.layers[*index].adjustment.is_some()) {
            return Err(format!(
                "Video adjustment {id:?} applies to the artboard without its own geometry"
            ));
        }
        let parent = parent_transform(self, &hierarchy, id)?;
        let extent = node_extent(self, &hierarchy, *node, parent)
            .map_err(|error| format!("bounds for {id:?}: {error}"))?;
        let [x, y] = extent.min;
        let [right, bottom] = extent.max;
        let (width, height) = (right - x, bottom - y);
        if ![width, height].into_iter().all(f64::is_finite) {
            return Err(format!("bounds for {id:?} exceed the numeric range"));
        }
        Ok(Bounds {
            id: id.into(),
            x,
            y,
            width,
            height,
        })
    }
}

impl Document {
    /// Measures the members of a group in the group's own coordinates, before its transform.
    pub(crate) fn group_content_extent(&self, index: usize) -> Result<Extent, String> {
        let bent = self.with_bent_groups()?;
        let document = bent.as_ref().unwrap_or(self);
        let hierarchy = Hierarchy::new(document)?;
        let group = &self.groups[index];
        let undo = group.transform.inverse()?;
        node_extent(document, &hierarchy, Node::Group(index), undo)
            .map_err(|error| format!("bounds for {:?}: {error}", group.id))
    }
}

pub(super) fn parent_transform(
    document: &Document,
    hierarchy: &Hierarchy<'_>,
    id: &str,
) -> Result<Matrix, String> {
    let mut ancestors = Vec::new();
    let mut child = id;
    while let Some(&parent) = hierarchy.parents.get(child) {
        let group = &document.groups[parent];
        ancestors.push(group.transform);
        child = &group.id;
    }
    ancestors
        .into_iter()
        .rev()
        .try_fold(Matrix::IDENTITY, Matrix::compose)
}

pub(super) fn node_extent(
    document: &Document,
    hierarchy: &Hierarchy<'_>,
    node: Node,
    parent: Matrix,
) -> Result<Extent, String> {
    match node {
        Node::Layer(index) => layer_extent(&document.layers[index], parent),
        Node::Group(index) => {
            let group = &document.groups[index];
            let world = parent.compose(group.transform)?;
            if let Some(result) = document.compound_result(&group.id)
                && let Node::Layer(index) = hierarchy.nodes[result]
                && document.layers[index].visible
            {
                return layer_extent(&document.layers[index], world);
            }
            if let Some(frame) = &group.frame {
                return frame.extent(world);
            }
            if let Some(mask) = &group.clip {
                return node_extent(document, hierarchy, hierarchy.nodes[mask.as_str()], world);
            }
            let mut bounds = Extent::empty();
            for member in &group.members {
                let child =
                    node_extent(document, hierarchy, hierarchy.nodes[member.as_str()], world)?;
                bounds.include(child.min)?;
                bounds.include(child.max)?;
            }
            Ok(bounds)
        }
    }
}

type Point = [f64; 2];

#[derive(Clone, Copy)]
pub(super) struct Extent {
    pub(super) min: Point,
    pub(super) max: Point,
}

impl Extent {
    pub(super) fn empty() -> Self {
        Self {
            min: [f64::INFINITY; 2],
            max: [f64::NEG_INFINITY; 2],
        }
    }

    pub(super) fn include(&mut self, point: Point) -> Result<(), String> {
        if !point.into_iter().all(f64::is_finite) {
            return Err("transformed geometry exceeds the numeric range".into());
        }
        for (axis, value) in point.into_iter().enumerate() {
            self.min[axis] = self.min[axis].min(value);
            self.max[axis] = self.max[axis].max(value);
        }
        Ok(())
    }

    fn include_segment(&mut self, points: &[Point]) -> Result<(), String> {
        if !points.iter().flatten().copied().all(f64::is_finite) {
            return Err("transformed geometry exceeds the numeric range".into());
        }
        self.include(points[0])?;
        self.include(points[points.len() - 1])?;
        for axis in 0..2 {
            for t in extrema(points, axis).into_iter().flatten() {
                if t > 0.0 && t < 1.0 {
                    let value = bezier(points, axis, t);
                    self.min[axis] = self.min[axis].min(value);
                    self.max[axis] = self.max[axis].max(value);
                }
            }
        }
        Ok(())
    }
}

fn point(matrix: Matrix, [x, y]: Point) -> Point {
    let [a, b, c, d, e, f] = matrix.0;
    [affine_axis(a, x, c, y, e), affine_axis(b, x, d, y, f)]
}

fn affine_axis(a: f64, x: f64, c: f64, y: f64, translation: f64) -> f64 {
    let result = a.mul_add(x, c.mul_add(y, translation));
    if result.is_finite() {
        return result;
    }
    // Try the other association if one partial sum overflowed before cancellation.
    let alternate = c.mul_add(y, a.mul_add(x, translation));
    if alternate.is_finite() {
        return alternate;
    }
    (a.mul_add(x * 0.5, c.mul_add(y * 0.5, translation * 0.5))) * 2.0
}

pub(super) fn rectangle_extent(
    matrix: Matrix,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Result<Extent, String> {
    let mut extent = Extent::empty();
    for corner in [
        [x, y],
        [x + width, y],
        [x, y + height],
        [x + width, y + height],
    ] {
        extent.include(point(matrix, corner))?;
    }
    Ok(extent)
}

pub(super) fn layer_extent(layer: &Layer, parent: Matrix) -> Result<Extent, String> {
    if layer.adjustment.is_some() {
        return Ok(Extent::empty());
    }
    if let Some(layer) = layer.projected_envelope_layer()? {
        return layer_extent(&layer, parent);
    }
    let world = parent.compose(layer.transform.unwrap_or(Matrix::IDENTITY))?;
    let Layer {
        x,
        y,
        width,
        height,
        ..
    } = *layer;
    let mut extent = Extent::empty();
    match layer.kind {
        Shape::Rectangle | Shape::Raster => return rectangle_extent(world, x, y, width, height),
        Shape::Ellipse => {
            let [a, b, c, d, ..] = world.0;
            let (rx, ry) = (width / 2.0, height / 2.0);
            let [cx, cy] = point(world, [x + rx, y + ry]);
            let (dx, dy) = ((a * rx).hypot(c * ry), (b * rx).hypot(d * ry));
            extent.include([cx - dx, cy - dy])?;
            extent.include([cx + dx, cy + dy])?;
        }
        Shape::Path => {
            let sx = width / layer.view_width.expect("validated path width");
            let sy = height / layer.view_height.expect("validated path height");
            let geometry = world.compose(Matrix([sx, 0.0, 0.0, sy, x, y]))?;
            return path_extent(layer, geometry);
        }
    }
    Ok(extent)
}

// Measure raw SVG path geometry in the supplied coordinate space, before
// strokes and style effects.
pub(super) fn path_extent(layer: &Layer, geometry: Matrix) -> Result<Extent, String> {
    let mut extent = Extent::empty();
    let path = layer.d.as_ref().expect("validated path");
    let (mut current, mut start) = ([0.0; 2], [0.0; 2]);
    for segment in path.segments() {
        if segment.command == b'Z' {
            // The closing line connects anchors already included by drawing segments.
            current = start;
            continue;
        }
        let mut points = [[0.0; 2]; 4];
        let count = segment.coordinates.len() / 2 + 1;
        for (index, pair) in segment.coordinates.chunks_exact(2).enumerate() {
            points[index + 1] = [pair[0].value, pair[1].value];
        }
        if segment.command == b'M' {
            start = points[1];
            current = start;
            continue;
        }
        points[0] = current;
        current = points[count - 1];
        for coordinate in &mut points[..count] {
            *coordinate = point(geometry, *coordinate);
        }
        extent.include_segment(&points[..count])?;
    }
    Ok(extent)
}

fn extrema(points: &[Point], axis: usize) -> [Option<f64>; 2] {
    if points.len() == 2 {
        return [None, None];
    }

    // Work with adjacent differences to keep the derivative independent of translation.
    let mut differences = [0.0_f64; 3];
    for (index, pair) in points.windows(2).enumerate() {
        differences[index] = pair[1][axis] - pair[0][axis];
    }
    if !differences.into_iter().all(f64::is_finite) {
        let scale = points.iter().map(|p| p[axis].abs()).fold(0.0, f64::max);
        for (index, pair) in points.windows(2).enumerate() {
            differences[index] = pair[1][axis] / scale - pair[0][axis] / scale;
        }
    }
    let scale = differences.into_iter().map(f64::abs).fold(0.0, f64::max);
    if scale == 0.0 {
        return [None, None];
    }
    let [d0, d1, d2] = differences.map(|value| value / scale);
    if points.len() == 3 {
        return linear_root(d1 - d0, d0);
    }
    let a = (d2 - d1) - (d1 - d0);
    let b = 2.0 * (d1 - d0);
    if a == 0.0 {
        return linear_root(b, d0);
    }
    let discriminant = b.mul_add(b, -4.0 * a * d0);
    if discriminant < 0.0 {
        return [None, None];
    }
    let q = -0.5 * (b + discriminant.sqrt().copysign(b));
    if q == 0.0 {
        return [Some(-b / (2.0 * a)), None];
    }
    [Some(q / a), Some(d0 / q)]
}

fn linear_root(slope: f64, offset: f64) -> [Option<f64>; 2] {
    [
        if slope == 0.0 {
            None
        } else {
            Some(-offset / slope)
        },
        None,
    ]
}

fn bezier(points: &[Point], axis: usize, t: f64) -> f64 {
    // De Casteljau interpolation keeps each value within its control interval.
    let mut values = [0.0; 4];
    for (value, point) in values.iter_mut().zip(points) {
        *value = point[axis];
    }
    for count in (1..points.len()).rev() {
        for i in 0..count {
            let (a, b) = (values[i], values[i + 1]);
            values[i] = if a.is_sign_negative() == b.is_sign_negative() {
                (b - a).mul_add(t, a)
            } else {
                a.mul_add(1.0 - t, b * t)
            };
        }
    }
    values[0]
}
