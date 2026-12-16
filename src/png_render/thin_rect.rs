use std::fmt::Write;

use kurbo::{Affine, Point};

use crate::{Layer, Shape, groups::Matrix};

/// The output pixel grid before any integer translation of isolated surfaces.
#[derive(Clone, Copy)]
pub(crate) struct RasterGrid {
    document_to_pixel: Affine,
    width: f64,
    height: f64,
}

impl RasterGrid {
    pub(crate) fn new(x: f64, y: f64, scale: u32, width: u32, height: u32) -> Self {
        let scale = f64::from(scale);
        Self {
            document_to_pixel: Affine::new([scale, 0.0, 0.0, scale, -x * scale, -y * scale]),
            width: f64::from(width),
            height: f64::from(height),
        }
    }

    pub(crate) fn thin_rectangle(self, layer: &Layer, parent: Matrix) -> Option<ThinRectangle> {
        if !matches!(layer.kind, Shape::Rectangle)
            || layer.fill == "none"
            || layer.gradient.is_some()
            || layer.pattern.is_some()
            || !layer.effects.is_empty()
            || layer.opacity == 0.0
        {
            return None;
        }
        let parent = Affine::new(parent.0);
        let local = Affine::new(layer.transform.unwrap_or(Matrix::IDENTITY).0);
        let pixel_from_parent = self.document_to_pixel * parent;
        let pixel_from_local = pixel_from_parent * local;
        let [a, b, c, d, ..] = pixel_from_local.as_coeffs();
        let (delta_x, delta_y) = if b == 0.0 && c == 0.0 {
            (a * layer.width, d * layer.height)
        } else if a == 0.0 && d == 0.0 {
            (c * layer.height, b * layer.width)
        } else {
            return None;
        };
        let (width, height) = (delta_x.abs(), delta_y.abs());
        if !(width > 0.0 && height > 0.0 && (width < 1.0 || height < 1.0)) {
            return None;
        }
        let origin = pixel_from_local * Point::new(layer.x, layer.y);
        let x = axis_spans(origin.x, delta_x, self.width)?;
        let y = axis_spans(origin.y, delta_y, self.height)?;
        let parent_from_pixel = pixel_from_parent.inverse();
        // The generated SVG is parsed in single precision. Avoid replacing
        // the fill if the inverse cannot preserve the output grid there.
        let rounded =
            |affine: Affine| Affine::new(affine.as_coeffs().map(|value| f64::from(value as f32)));
        let round_trip =
            rounded(self.document_to_pixel) * rounded(parent) * rounded(parent_from_pixel);
        for position in [
            Point::ORIGIN,
            Point::new(self.width, 0.0),
            Point::new(0.0, self.height),
            Point::new(self.width, self.height),
        ] {
            let error = (round_trip * position - position).hypot();
            if !error.is_finite() || error >= 0.25 {
                return None;
            }
        }
        Some(ThinRectangle {
            parent_from_pixel: Matrix(parent_from_pixel.as_coeffs()),
            x,
            y,
        })
    }
}

pub(crate) struct ThinRectangle {
    parent_from_pixel: Matrix,
    x: [AxisSpan; 3],
    y: [AxisSpan; 3],
}

impl ThinRectangle {
    pub(crate) fn write_svg(&self, output: &mut String, fill: &str) {
        // Resvg's path AA can miss a narrow rect between sample positions.
        // Each emitted rect covers disjoint whole pixels. Its opacity supplies
        // the exact overlap, and crisp edges prevent a second AA pass.
        let _ = write!(
            output,
            "  <g fill=\"{fill}\" shape-rendering=\"crispEdges\" transform=\""
        );
        self.parent_from_pixel.write_svg(output);
        output.push_str("\">\n");
        for y in self.y.iter().filter(|span| span.active()) {
            for x in self.x.iter().filter(|span| span.active()) {
                let opacity = x.coverage * y.coverage;
                let _ = writeln!(
                    output,
                    "  <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill-opacity=\"{opacity:e}\"/>",
                    x.start, y.start, x.length, y.length
                );
            }
        }
        output.push_str("  </g>\n");
    }
}

struct AxisSpan {
    start: f64,
    length: f64,
    coverage: f64,
}

impl AxisSpan {
    fn new(start: f64, end: f64, coverage: f64) -> Self {
        Self {
            start,
            length: end - start,
            coverage,
        }
    }

    fn active(&self) -> bool {
        self.length > 0.0 && self.coverage > 0.0
    }
}

fn axis_spans(origin: f64, length: f64, limit: f64) -> Option<[AxisSpan; 3]> {
    let end = origin + length;
    if !origin.is_finite() || !end.is_finite() {
        return None;
    }
    let lo = origin.min(end).clamp(0.0, limit);
    let hi = origin.max(end).clamp(0.0, limit);
    if lo >= hi {
        return None;
    }
    let inner_start = lo.ceil();
    let inner_end = hi.floor();
    let last = inner_start.max(inner_end);
    // Up to one partial pixel at either end and one fully covered interval.
    // When both edges are in one cell, the leading span covers it alone.
    Some([
        AxisSpan::new(lo.floor(), inner_start, hi.min(inner_start) - lo),
        AxisSpan::new(inner_start, inner_end, 1.0),
        AxisSpan::new(last, hi.ceil(), hi - last),
    ])
}
