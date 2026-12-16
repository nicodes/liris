use crate::{
    Layer, Matrix, Shape,
    bounds::path_extent,
    gradient::{Gradient, Spread, Units},
};
use std::fmt::Write;

use super::{Writer, decimal, io, rgb, write_values};

pub(super) fn write(
    writer: &mut Writer,
    layer: &Layer,
    gradient: &Gradient,
    world: Matrix,
) -> Result<String, String> {
    let (kind, coords, units, spread, transform) = match gradient {
        Gradient::Linear {
            x1,
            y1,
            x2,
            y2,
            units,
            spread,
            transform,
            ..
        } => {
            if x1 == x2 && y1 == y2 {
                return Err(
                    "degenerate linear gradient cannot be exported as an editable PDF shading"
                        .into(),
                );
            }
            (2, vec![*x1, *y1, *x2, *y2], *units, *spread, *transform)
        }
        Gradient::Radial {
            cx,
            cy,
            r,
            fx,
            fy,
            units,
            spread,
            transform,
            ..
        } => {
            let x = fx.unwrap_or(*cx);
            let y = fy.unwrap_or(*cy);
            if (x - *cx).hypot(y - *cy) >= *r {
                return Err("PDF radial gradient requires a focus inside its outer circle".into());
            }
            (
                3,
                vec![x, y, 0.0, *cx, *cy, *r],
                *units,
                *spread,
                *transform,
            )
        }
    };
    if spread != Spread::Pad {
        return Err("repeating and reflecting gradients are outside editable PDF export".into());
    }
    let mut stops = gradient.displayed_stops();
    if gradient.stops().iter().any(|stop| stop.midpoint.is_some()) {
        writer.warn("Gradient midpoints become ordinary editable color stops.");
    }
    if stops.len() > crate::MAX_GRADIENT_STOPS || stops.iter().any(|stop| stop.opacity != 1.0) {
        return Err("editable PDF gradients require at most 64 opaque displayed stops".into());
    }
    if stops.first().is_some_and(|stop| stop.offset > 0.0) {
        let mut first = stops[0].clone();
        first.offset = 0.0;
        stops.insert(0, first);
    }
    if let Some(stop) = stops.last().filter(|stop| stop.offset < 1.0) {
        let mut last = stop.clone();
        last.offset = 1.0;
        stops.push(last);
    }
    if stops.len() > crate::MAX_GRADIENT_STOPS
        || stops
            .windows(2)
            .any(|pair| pair[0].offset >= pair[1].offset)
    {
        return Err(
            "editable PDF gradient requires distinct stop positions after endpoint padding".into(),
        );
    }
    let mut functions = Vec::new();
    for pair in stops.windows(2) {
        let first = rgb(&pair[0].color)?;
        let last = rgb(&pair[1].color)?;
        let id = writer.file.reserve();
        let mut body = String::from("<< /FunctionType 2 /Domain [0 1] /N 1 /C0 [");
        write_values(&mut body, first, "] /C1 [")?;
        write_values(&mut body, last, "] >>")?;
        writer.file.object(id, body).map_err(io)?;
        functions.push(id);
    }
    let function = if functions.len() == 1 {
        functions[0]
    } else {
        let id = writer.file.reserve();
        let mut body = String::from("<< /FunctionType 3 /Domain [0 1] /Functions [");
        for function in &functions {
            write!(body, "{function} 0 R ").unwrap();
        }
        body.push_str("] /Bounds [");
        write_values(
            &mut body,
            stops[1..stops.len() - 1].iter().map(|stop| stop.offset),
            "] /Encode [",
        )?;
        for _ in &functions {
            body.push_str("0 1 ");
        }
        body.push_str("] >>");
        writer.file.object(id, body).map_err(io)?;
        id
    };
    let shading = writer.file.reserve();
    let mut body = format!(
        "<< /ShadingType {kind} /ColorSpace /DeviceRGB /Function {function} 0 R /Extend [true true] /Coords ["
    );
    write_values(&mut body, coords, "] >>")?;
    writer.file.object(shading, body).map_err(io)?;
    let bbox = if units == Units::ObjectBoundingBox {
        let [x, y, w, h] = if matches!(layer.kind, Shape::Path) {
            let bounds = path_extent(layer, Matrix::IDENTITY)?;
            [
                bounds.min[0],
                bounds.min[1],
                bounds.max[0] - bounds.min[0],
                bounds.max[1] - bounds.min[1],
            ]
        } else {
            [layer.x, layer.y, layer.width, layer.height]
        };
        Matrix([w, 0.0, 0.0, h, x, y])
    } else {
        Matrix::IDENTITY
    };
    let matrix = world
        .compose(bbox)?
        .compose(transform.unwrap_or(Matrix::IDENTITY))?;
    let id = writer.file.reserve();
    let mut body = format!("<< /Type /Pattern /PatternType 2 /Shading {shading} 0 R /Matrix [");
    for item in matrix.0 {
        write!(body, "{} ", decimal(item)?).unwrap();
    }
    body.push_str("] >>");
    writer.file.object(id, body).map_err(io)?;
    let name = format!("p{id}");
    writer.patterns.insert(name.clone(), id);
    Ok(name)
}
