use std::{fmt::Write, panic::catch_unwind};

use kurbo::{Affine, BezPath, PathEl, Point, Rect, Shape as KurboShape};
use linesweeper::topology::{BinaryWindingNumber, Contours, Topology};

use super::{BooleanMode, Layer, Shape};
use crate::{FillRule, Matrix, PathData};
pub(crate) mod multipath;

const MAX_OPERAND_COMMANDS: usize = 128;
const MAX_OPERAND_BYTES: usize = 64 * 1024;
const MAX_TOPOLOGY_EDGES: usize = 16_384;
const MAX_RESULT_COMMANDS: usize = 4_096;
const MAX_RESULT_BYTES: usize = 512 * 1024;
// Distances in the sweep are relative to the larger joint control-box axis.
const PRECISION: f64 = 1e-8;

pub(crate) struct Geometry {
    pub(crate) data: String,
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
}

fn matrix(layer: &Layer) -> Result<Matrix, String> {
    let outer = layer.transform.unwrap_or(Matrix::IDENTITY);
    match layer.kind {
        Shape::Path => outer.compose(Matrix([
            layer.width / layer.view_width.expect("validated path view width"),
            0.0,
            0.0,
            layer.height / layer.view_height.expect("validated path view height"),
            layer.x,
            layer.y,
        ])),
        Shape::Rectangle | Shape::Ellipse | Shape::Raster => Ok(outer),
    }
}

pub(crate) fn baked_stroke_width(layer: &Layer) -> Result<f64, String> {
    if layer.stroke == "none" {
        return Ok(layer.stroke_width);
    }
    let [a, b, c, d, ..] = matrix(layer)?.0;
    let x = a.hypot(b);
    let y = c.hypot(d);
    let tolerance = 32.0 * f64::EPSILON;
    if !x.is_finite()
        || !y.is_finite()
        || x == 0.0
        || y == 0.0
        || (x - y).abs() > x.max(y) * tolerance
        || ((a / x).mul_add(c / y, (b / x) * (d / y))).abs() > tolerance
    {
        return Err("cannot bake a nonuniform or sheared stroke into a boolean result".into());
    }
    let width = layer.stroke_width * x;
    if !width.is_finite() || width == 0.0 {
        return Err("boolean result stroke width exceeds the numeric range".into());
    }
    Ok(width)
}

pub(super) fn boolean_path(
    back: &Layer,
    front: &Layer,
    mode: BooleanMode,
) -> Result<Geometry, String> {
    let mut a = outline(back).map_err(|error| format!("boolean operand {:?}: {error}", back.id))?;
    let mut b =
        outline(front).map_err(|error| format!("boolean operand {:?}: {error}", front.id))?;
    let a_bounds = control_bounds(&a)?;
    let b_bounds = control_bounds(&b)?;
    let bounds = a_bounds.union(b_bounds);
    let origin = bounds.origin();
    let span = bounds.width().max(bounds.height());
    if !span.is_finite() || span == 0.0 {
        return Err("boolean geometry exceeds the numeric range".into());
    }
    for bounds in [a_bounds, b_bounds] {
        if bounds.width().min(bounds.height()) / span < PRECISION * 4.0 {
            return Err(
                "boolean operand has no area or is too small at the shared precision".into(),
            );
        }
    }
    let normalize =
        |point: Point| Point::new((point.x - origin.x) / span, (point.y - origin.y) / span);
    for element in a.elements_mut().iter_mut().chain(b.elements_mut()) {
        *element = map_element(*element, normalize);
    }
    let contours = catch_unwind(|| solve(&a, &b, back.fill_rule, front.fill_rule, mode))
        .map_err(|_| "boolean geometry could not be resolved at the shared precision")??;
    geometry(contours, origin, span)
}

fn solve(
    a: &BezPath,
    b: &BezPath,
    a_rule: FillRule,
    b_rule: FillRule,
    mode: BooleanMode,
) -> Result<Contours, String> {
    let inside = |winding, rule| match rule {
        FillRule::Nonzero => winding != 0,
        FillRule::Evenodd => winding % 2 != 0,
    };
    let membership = |winding: &BinaryWindingNumber| {
        (
            inside(winding.shape_a, a_rule),
            inside(winding.shape_b, b_rule),
        )
    };
    let topology = Topology::from_paths_binary(a, b, PRECISION)
        .map_err(|error| format!("invalid boolean contours: {error:?}"))?;
    let mut operands_have_boundary = [false; 2];
    for (index, edge) in topology.segment_indices().enumerate() {
        if index >= MAX_TOPOLOGY_EDGES {
            return Err("boolean intersections exceed the geometry complexity limit".into());
        }
        let half = edge.first_half();
        let left = membership(topology.winding_clockwise(half));
        let right = membership(topology.winding_counter_clockwise(half));
        operands_have_boundary[0] |= left.0 != right.0;
        operands_have_boundary[1] |= left.1 != right.1;
    }
    if operands_have_boundary != [true; 2] {
        return Err("both boolean operands must enclose a region".into());
    }
    let contours = topology.contours(|winding| {
        let (back, front) = membership(winding);
        mode.contains(back, front)
    });
    if contours.is_empty() {
        return Err("boolean result is empty".into());
    }
    Ok(contours)
}

fn map_element(element: PathEl, transform: impl Fn(Point) -> Point) -> PathEl {
    match element {
        PathEl::MoveTo(point) => PathEl::MoveTo(transform(point)),
        PathEl::LineTo(point) => PathEl::LineTo(transform(point)),
        PathEl::QuadTo(control, anchor) => PathEl::QuadTo(transform(control), transform(anchor)),
        PathEl::CurveTo(first, second, anchor) => {
            PathEl::CurveTo(transform(first), transform(second), transform(anchor))
        }
        PathEl::ClosePath => PathEl::ClosePath,
    }
}

fn outline(layer: &Layer) -> Result<BezPath, String> {
    if layer.envelope.is_some() {
        return Err(
            "expand the Draw envelope before using it in a vector Boolean operation".into(),
        );
    }
    let path = match layer.kind {
        Shape::Rectangle => Rect::new(
            layer.x,
            layer.y,
            layer.x + layer.width,
            layer.y + layer.height,
        )
        .to_path(0.0),
        Shape::Ellipse => ellipse(layer),
        Shape::Raster => return Err("raster layers have no vector outline".into()),
        Shape::Path => {
            let path = layer.d.as_ref().expect("validated path data");
            editable_outline(path, layer.fill != "none")?
        }
    };
    Ok(Affine::new(matrix(layer)?.0) * path)
}

fn ellipse(layer: &Layer) -> BezPath {
    let (rx, ry) = (layer.width / 2.0, layer.height / 2.0);
    let (x, y) = (layer.x + rx, layer.y + ry);
    let kappa = 4.0 * (2.0_f64.sqrt() - 1.0) / 3.0;
    let (kx, ky) = (kappa * rx, kappa * ry);
    let mut path = BezPath::new();
    path.move_to((x + rx, y));
    path.curve_to((x + rx, y + ky), (x + kx, y + ry), (x, y + ry));
    path.curve_to((x - kx, y + ry), (x - rx, y + ky), (x - rx, y));
    path.curve_to((x - rx, y - ky), (x - kx, y - ry), (x, y - ry));
    path.curve_to((x + kx, y - ry), (x + rx, y - ky), (x + rx, y));
    path.close_path();
    path
}

fn editable_outline(path: &PathData, fill_closes: bool) -> Result<BezPath, String> {
    let data = path.as_str();
    if data.len() > MAX_OPERAND_BYTES
        || data
            .bytes()
            .filter(|command| matches!(command, b'M' | b'L' | b'Q' | b'C' | b'Z'))
            .count()
            > MAX_OPERAND_COMMANDS
    {
        return Err("geometry exceeds the per-operand boolean complexity limit".into());
    }
    let mut outline = BezPath::new();
    let mut start = Point::ORIGIN;
    let mut end = start;
    let mut open = false;
    let close = |outline: &mut BezPath, open: bool, start, end| {
        if open {
            if !fill_closes && start != end {
                return Err("an unfilled boolean operand requires closed contours".to_string());
            }
            outline.close_path();
        }
        Ok(())
    };
    for segment in path.segments() {
        let point = |index: usize| {
            let pair = &segment.coordinates[index..index + 2];
            Point::new(pair[0].value, pair[1].value)
        };
        match segment.command {
            b'M' => {
                close(&mut outline, open, start, end)?;
                start = point(0);
                open = false;
            }
            b'Z' => {
                if open {
                    outline.close_path();
                    open = false;
                }
            }
            _ => {
                if !open {
                    outline.move_to(start);
                    open = true;
                }
                match segment.command {
                    b'L' => outline.line_to(point(0)),
                    b'Q' => outline.quad_to(point(0), point(2)),
                    b'C' => outline.curve_to(point(0), point(2), point(4)),
                    _ => unreachable!("path was validated"),
                }
                end = point(segment.coordinates.len() - 2);
            }
        }
    }
    close(&mut outline, open, start, end)?;
    Ok(outline)
}

fn for_points(element: PathEl, mut visit: impl FnMut(Point)) {
    match element {
        PathEl::MoveTo(point) | PathEl::LineTo(point) => visit(point),
        PathEl::QuadTo(control, anchor) => {
            visit(control);
            visit(anchor);
        }
        PathEl::CurveTo(first, second, anchor) => {
            visit(first);
            visit(second);
            visit(anchor);
        }
        PathEl::ClosePath => {}
    }
}

fn enclosing_bounds(elements: impl IntoIterator<Item = PathEl>) -> Result<Rect, String> {
    let mut min = Point::new(f64::INFINITY, f64::INFINITY);
    let mut max = Point::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut finite = true;
    for element in elements {
        for_points(element, |point| {
            finite &= point.is_finite();
            min.x = min.x.min(point.x);
            min.y = min.y.min(point.y);
            max.x = max.x.max(point.x);
            max.y = max.y.max(point.y);
        });
    }
    if !finite || !min.is_finite() || !max.is_finite() {
        return Err("boolean geometry is empty or exceeds the numeric range".into());
    }
    Ok(Rect::from_points(min, max))
}

fn control_bounds(path: &BezPath) -> Result<Rect, String> {
    enclosing_bounds(path.elements().iter().copied())
}

fn geometry(contours: Contours, origin: Point, span: f64) -> Result<Geometry, String> {
    let contours = contours.into_contours().collect::<Vec<_>>();
    let elements = contours
        .iter()
        .flat_map(|contour| contour.path.elements().iter().copied());
    geometry_elements(elements, origin, span)
}

fn geometry_elements(
    paths: impl IntoIterator<Item = PathEl>,
    origin: Point,
    span: f64,
) -> Result<Geometry, String> {
    let elements = paths
        .into_iter()
        .take(MAX_RESULT_COMMANDS + 1)
        .collect::<Vec<_>>();
    if elements.len() > MAX_RESULT_COMMANDS {
        return Err("boolean result exceeds the geometry complexity limit".into());
    }
    enclosing_bounds(elements.iter().copied())?;
    let path = BezPath::from_vec(elements);
    let bounds = path.bounding_box();
    if bounds.width().min(bounds.height()) < PRECISION {
        return Err("boolean result has no area at the shared precision".into());
    }
    let width = bounds.width() * span;
    let height = bounds.height() * span;
    let x = bounds.x0.mul_add(span, origin.x);
    let y = bounds.y0.mul_add(span, origin.y);
    if ![x, y, width, height, x + width, y + height]
        .into_iter()
        .all(f64::is_finite)
        || x + width <= x
        || y + height <= y
    {
        return Err("boolean result exceeds the numeric range".into());
    }
    let mut data = String::new();
    for &element in path.elements() {
        let command = match element {
            PathEl::MoveTo(_) => 'M',
            PathEl::LineTo(_) => 'L',
            PathEl::QuadTo(..) => 'Q',
            PathEl::CurveTo(..) => 'C',
            PathEl::ClosePath => 'Z',
        };
        if !data.is_empty() {
            data.push(' ');
        }
        data.push(command);
        let mut finite = true;
        for_points(element, |point| {
            let local_x = (point.x - bounds.x0) * span;
            let local_y = (point.y - bounds.y0) * span;
            finite &= local_x.is_finite() && local_y.is_finite();
            write!(data, " {local_x:e} {local_y:e}").expect("writing to a String is infallible");
        });
        if !finite {
            return Err("boolean result curve controls exceed the numeric range".into());
        }
        if data.len() > MAX_RESULT_BYTES {
            return Err("boolean result exceeds the path data size limit".into());
        }
    }
    Ok(Geometry {
        data,
        x,
        y,
        width,
        height,
    })
}
