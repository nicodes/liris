use std::fmt::Write;

use kurbo::{Affine, BezPath, PathEl, Point, Shape as _};

use crate::{Layer, Shape, groups::Matrix};

impl Layer {
    pub(crate) fn stroke_geometry_matrix(&self, parent: Matrix) -> Result<Matrix, String> {
        let world = parent.compose(self.transform.unwrap_or(Matrix::IDENTITY))?;
        if matches!(self.kind, Shape::Path) {
            world.compose(Matrix([
                self.width / self.view_width.expect("validated path width"),
                0.0,
                0.0,
                self.height / self.view_height.expect("validated path height"),
                self.x,
                self.y,
            ]))
        } else {
            Ok(world)
        }
    }

    pub(crate) fn fixed_stroke_path(&self, parent: Matrix) -> Result<BezPath, String> {
        let world = self.stroke_geometry_matrix(parent)?;
        let (matrix, mut path) = match self.kind {
            Shape::Rectangle => (
                world,
                kurbo::Rect::new(self.x, self.y, self.x + self.width, self.y + self.height)
                    .to_path(1e-8),
            ),
            Shape::Ellipse => (
                world.compose(Matrix([
                    self.width * 0.5,
                    0.0,
                    0.0,
                    self.height * 0.5,
                    self.x + self.width * 0.5,
                    self.y + self.height * 0.5,
                ]))?,
                kurbo::Ellipse::new(Point::ORIGIN, (1.0, 1.0), 0.0).to_path(1e-8),
            ),
            Shape::Path => {
                let mut path = BezPath::new();
                let mut start = Point::ORIGIN;
                let mut closed = false;
                for segment in self.d.as_ref().expect("validated path").segments() {
                    let p = |i: usize| {
                        Point::new(
                            segment.coordinates[i].value,
                            segment.coordinates[i + 1].value,
                        )
                    };
                    if closed && matches!(segment.command, b'L' | b'Q' | b'C') {
                        path.move_to(start);
                    }
                    closed = segment.command == b'Z';
                    match segment.command {
                        b'M' => {
                            start = p(0);
                            path.move_to(start);
                        }
                        b'L' => path.line_to(p(0)),
                        b'Q' => path.quad_to(p(0), p(2)),
                        b'C' => path.curve_to(p(0), p(2), p(4)),
                        b'Z' => path.close_path(),
                        _ => unreachable!("validated SVG path command"),
                    }
                }
                (world, path)
            }
            Shape::Raster => unreachable!("raster layers cannot have fixed vector strokes"),
        };
        path.apply_affine(Affine::new(matrix.0));
        if elements_points(&path).any(|p| !(p.x.is_finite() && p.y.is_finite())) {
            return Err(format!(
                "fixed stroke geometry exceeds numeric limits on layer {:?}",
                self.id
            ));
        }
        Ok(path)
    }

    pub(crate) fn write_fixed_stroke(
        &self,
        output: &mut String,
        parent: Matrix,
        separate_paint: bool,
    ) -> Result<(), String> {
        let path = self.fixed_stroke_path(parent)?;
        let stroke = self.resolved_stroke(parent)?;
        if !(stroke.width as f32 > 0.0 && (stroke.width as f32).is_finite()) {
            return Err(format!(
                "stroke width exceeds PNG precision on layer {:?}",
                self.id
            ));
        }
        if elements_points(&path).any(|p| !((p.x as f32).is_finite() && (p.y as f32).is_finite())) {
            return Err(format!(
                "fixed stroke geometry exceeds PNG precision on layer {:?}",
                self.id
            ));
        }
        let compensation = Matrix(Affine::new(parent.0).inverse().as_coeffs());
        // Resvg parses SVG transforms as f32. Reject a compensation that
        // becomes singular or materially distorts the flattened stroke there.
        let rounded = |matrix: Matrix| Matrix(matrix.0.map(|value| f64::from(value as f32)));
        let compensated = rounded(parent).compose(rounded(compensation));
        if !compensated.is_ok_and(|matrix| {
            matrix
                .0
                .into_iter()
                .zip(Matrix::IDENTITY.0)
                .enumerate()
                .all(|(index, (actual, expected))| {
                    (actual - expected).abs() <= if index < 4 { 1e-4 } else { 0.01 }
                })
        }) {
            return Err(format!(
                "cannot compensate ancestor transform for fixed stroke on layer {:?}",
                self.id
            ));
        }
        output.push_str("  <path d=\"");
        write_centerline(output, &path);
        write!(
            output,
            "\" fill=\"none\" stroke=\"{}\" stroke-width=\"{}\"",
            self.stroke, stroke.width
        )
        .expect("writing to a String is infallible");
        if compensation != Matrix::IDENTITY {
            output.push_str(" transform=\"");
            compensation.write_svg(output);
            output.push('"');
        }
        if separate_paint {
            let _ = write!(output, " opacity=\"{}\"", self.opacity);
            self.blend.write_layer(output);
        }
        stroke.write_svg_style(output, false);
        output.push_str("/>\n");
        Ok(())
    }
}

// Native SVG ultimately uses single-precision coordinates. Write their
// shortest round-trippable representation directly, avoiding a second path
// string and very long decimal tails from near-zero f64 inputs.
fn write_centerline(output: &mut String, path: &BezPath) {
    for &element in path.elements() {
        let (command, points) = match element {
            PathEl::MoveTo(a) => ('M', [Some(a), None, None]),
            PathEl::LineTo(a) => ('L', [Some(a), None, None]),
            PathEl::QuadTo(a, b) => ('Q', [Some(a), Some(b), None]),
            PathEl::CurveTo(a, b, c) => ('C', [Some(a), Some(b), Some(c)]),
            PathEl::ClosePath => ('Z', [None, None, None]),
        };
        output.push(command);
        for point in points.into_iter().flatten() {
            let _ = write!(output, "{:e} {:e} ", point.x as f32, point.y as f32);
        }
    }
}

pub(crate) fn elements_points(path: &BezPath) -> impl Iterator<Item = Point> + '_ {
    path.elements().iter().flat_map(|&el| {
        match el {
            PathEl::MoveTo(a) | PathEl::LineTo(a) => [Some(a), None, None],
            PathEl::QuadTo(a, b) => [Some(a), Some(b), None],
            PathEl::CurveTo(a, b, c) => [Some(a), Some(b), Some(c)],
            PathEl::ClosePath => [None, None, None],
        }
        .into_iter()
        .flatten()
    })
}
