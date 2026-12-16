use std::ops::Range;

use serde_json::{Value, json};

use crate::{
    Layer, Shape,
    bounds::path_extent,
    gradient::{Gradient, Spread, Units},
    groups::Matrix,
};

use super::super::{check, property};
use super::{color, fixed, require_numbers, unsupported};

pub(super) fn fill(
    layer: &Layer,
    gradient: &Gradient,
    rule: u8,
    frames: Range<u32>,
    origin: u32,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<Value, String> {
    let (kind, geometry) = match gradient {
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
            let matrix = mapping(layer, *units, *spread, *transform)?;
            (1, linear(matrix, [*x1, *y1], [*x2, *y2]))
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
            let matrix = mapping(layer, *units, *spread, *transform)?;
            let center = [*cx, *cy];
            let focus = [fx.unwrap_or(*cx), fy.unwrap_or(*cy)];
            (2, radial(matrix, center, focus, *r))
        }
    };
    let Geometry {
        start,
        end,
        focus_distance,
        focus_angle,
    } = geometry.map_err(|error| unsupported(layer, error))?;
    require_numbers(start.into_iter().chain(end))
        .map_err(|_| unsupported(layer, "extreme gradient coordinates"))?;
    if start == end {
        return Err(unsupported(layer, "degenerate gradient coordinates"));
    }

    let stops = &gradient.displayed_stops();
    let has_opacity = stops.iter().any(|stop| stop.opacity != 1.0);
    let mut values = Vec::with_capacity(stops.len() * if has_opacity { 6 } else { 4 });
    for stop in stops {
        let [r, g, b, _] = color(&stop.color)?;
        values.extend([stop.offset, r, g, b]);
    }
    if has_opacity {
        for stop in stops {
            values.extend([stop.offset, stop.opacity]);
        }
    }
    // Primitive x/y moves through a fixed user-space paint field in SVG.
    // Offset the local gradient to cancel the Lottie layer translation.
    let fixed_user_space = gradient.uses_user_space()
        && !matches!(layer.kind, Shape::Path)
        && layer
            .keyframes
            .iter()
            .any(|key| key.x.is_some() || key.y.is_some() || key.motion_path.is_some());
    let (start, end) = if fixed_user_space {
        let offset = frames.start - origin;
        let mut starts = Vec::with_capacity(frames.len());
        let mut ends = Vec::with_capacity(frames.len());
        for frame in frames {
            check(cancelled)?;
            let sample = layer.animation_sample(frame);
            let delta = [layer.x - sample.x, layer.y - sample.y];
            let from = [start[0] + delta[0], start[1] + delta[1]];
            let to = [end[0] + delta[0], end[1] + delta[1]];
            require_numbers(from.into_iter().chain(to))
                .map_err(|_| unsupported(layer, "extreme animated gradient coordinates"))?;
            if from == to {
                return Err(unsupported(
                    layer,
                    "degenerate animated gradient coordinates",
                ));
            }
            starts.push(from);
            ends.push(to);
        }
        (property(&starts, offset), property(&ends, offset))
    } else {
        (fixed(start), fixed(end))
    };
    Ok(json!({
        "ty":"gf","nm":"Gradient fill","o":fixed(100),"r":rule,"bm":0,"t":kind,
        "s":start,"e":end,"h":fixed(focus_distance),"a":fixed(focus_angle),
        "g":{"p":stops.len(),"k":fixed(values)},
    }))
}

fn mapping(
    layer: &Layer,
    units: Units,
    spread: Spread,
    transform: Option<Matrix>,
) -> Result<Matrix, String> {
    if spread != Spread::Pad {
        return Err(unsupported(layer, "repeat or reflect gradient spread"));
    }
    let basis = match units {
        Units::ObjectBoundingBox => {
            let ([x, y], [right, bottom]) = if matches!(layer.kind, Shape::Path) {
                let extent = path_extent(layer, Matrix::IDENTITY)
                    .map_err(|_| unsupported(layer, "gradient path bounds"))?;
                (extent.min, extent.max)
            } else {
                ([0.0; 2], [layer.width, layer.height])
            };
            Matrix([right - x, 0.0, 0.0, bottom - y, x, y])
        }
        Units::UserSpaceOnUse if matches!(layer.kind, Shape::Path) => Matrix::IDENTITY,
        Units::UserSpaceOnUse => Matrix([1.0, 0.0, 0.0, 1.0, -layer.x, -layer.y]),
    };
    let matrix = basis
        .compose(transform.unwrap_or(Matrix::IDENTITY))
        .map_err(|_| unsupported(layer, "degenerate gradient bounds or transform"))?;
    require_numbers(matrix.0).map_err(|_| unsupported(layer, "extreme gradient transform"))?;
    Ok(matrix)
}

struct Geometry {
    start: [f64; 2],
    end: [f64; 2],
    focus_distance: f64,
    focus_angle: f64,
}

fn vector(matrix: Matrix, [x, y]: [f64; 2]) -> [f64; 2] {
    let [a, b, c, d, ..] = matrix.0;
    [a.mul_add(x, c * y), b.mul_add(x, d * y)]
}

fn point(matrix: Matrix, position: [f64; 2]) -> [f64; 2] {
    let [x, y] = vector(matrix, position);
    [x + matrix.0[4], y + matrix.0[5]]
}

fn linear(matrix: Matrix, start: [f64; 2], end: [f64; 2]) -> Result<Geometry, &'static str> {
    let [a, b, c, d, ..] = matrix.0;
    let size = a.abs().max(b.abs()).max(c.abs()).max(d.abs());
    let [a, b, c, d] = [a, b, c, d].map(|value| value / size);
    let determinant = a * d - b * c;
    let [dx, dy] = [end[0] - start[0], end[1] - start[1]];
    let length = dx.hypot(dy);
    if length == 0.0 || !length.is_finite() {
        return Err("degenerate linear gradient");
    }
    let (x, y) = (dx / length, dy / length);
    // The gradient's projection is a covector. Applying the forward matrix
    // to the endpoints alone would tilt the isocolor lines under shear or
    // non-uniform scale. Transform the direction by the inverse transpose.
    let [gx, gy] = [d * x - b * y, a * y - c * x];
    let magnitude = gx.hypot(gy);
    let extent = size * length * determinant / magnitude;
    let [x, y] = point(matrix, start);
    Ok(Geometry {
        start: [x, y],
        end: [x + gx / magnitude * extent, y + gy / magnitude * extent],
        focus_distance: 0.0,
        focus_angle: 0.0,
    })
}

fn radial(
    matrix: Matrix,
    center: [f64; 2],
    focus: [f64; 2],
    radius: f64,
) -> Result<Geometry, &'static str> {
    let [a, b, c, d, ..] = matrix.0;
    let (width, height) = (a.hypot(b), c.hypot(d));
    if (width - height).abs() > 1e-10 * width.max(height)
        || ((a / width) * (c / height) + (b / width) * (d / height)).abs() > 1e-10
    {
        return Err("elliptical radial gradients in the shape coordinate space");
    }
    let radius = radius * width;
    let [dx, dy] = vector(matrix, [focus[0] - center[0], focus[1] - center[1]]);
    let focus_distance = dx.hypot(dy) / radius;
    if !(0.0..=0.99).contains(&focus_distance) {
        return Err("radial gradient focus beyond 99% of the radius");
    }
    let [x, y] = point(matrix, center);
    Ok(Geometry {
        start: [x, y],
        end: [x + radius, y],
        focus_distance: focus_distance * 100.0,
        focus_angle: dy.atan2(dx).to_degrees(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Document;

    fn paint_fixture(geometry: Value, gradient: Value) -> Document {
        let mut document = Document::new(200, 140).unwrap();
        let mut geometry = geometry;
        geometry["op"] = json!("create");
        geometry["id"] = json!("shape");
        geometry["gradient"] = gradient;
        document.edit(&[geometry]).unwrap();
        document
    }

    fn gradient_item(document: &Document) -> Value {
        let items = super::super::layer_items(&document.layers[0], 0..1, 0, &mut || false).unwrap();
        items[0]["it"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["ty"] == "gf")
            .unwrap()
            .clone()
    }

    fn linear_paint() -> Value {
        json!({"kind":"linear","x1":0,"y1":0,"x2":1,"y2":1,
            "stops":[{"offset":0,"color":"#f00","opacity":0.75},
                     {"offset":0.4,"color":"#00ff00"},
                     {"offset":1,"color":"#0000ff","opacity":0.25}]})
    }

    fn assert_point(value: &Value, expected: [f64; 2]) {
        for (coordinate, expected) in value.as_array().unwrap().iter().zip(expected) {
            assert!(
                (coordinate.as_f64().unwrap() - expected).abs() < 1e-9,
                "{value}"
            );
        }
    }

    #[test]
    fn inverse_transpose_retains_linear_projection_under_affine_transforms() {
        let matrix = Matrix([70.0, 18.0, 28.0, 23.0, 11.0, 31.0]);
        let from = [-0.3, 0.2];
        let to = [1.1, 0.8];
        let gradient = linear(matrix, from, to).unwrap();
        let projection = |point: [f64; 2], start: [f64; 2], end: [f64; 2]| {
            let [dx, dy] = [end[0] - start[0], end[1] - start[1]];
            ((point[0] - start[0]) * dx + (point[1] - start[1]) * dy) / (dx * dx + dy * dy)
        };
        for source in [[0.0, 0.0], [1.0, 1.0], [2.0, -1.0], [-1.5, 2.2]] {
            let expected = projection(source, from, to);
            let result = projection(point(matrix, source), gradient.start, gradient.end);
            assert!((result - expected).abs() < 1e-12);
        }
    }

    #[test]
    fn object_bounds_follow_bezier_extrema_and_use_native_path_coordinates() {
        let mut document = paint_fixture(
            json!({
                "kind":"path","d":"M10 10 Q30 -10 50 10 L50 30 L10 30 Z",
                "x":20,"y":13,"width":80,"height":25,
                "stroke":"#111111","stroke_width":12,"fill_rule":"evenodd"
            }),
            linear_paint(),
        );
        document
            .edit(&[json!({"op":"set","id":"shape","width":160,"height":100})])
            .unwrap();
        let shapes =
            super::super::layer_items(&document.layers[0], 0..1, 0, &mut || false).unwrap();
        let items = shapes[0]["it"].as_array().unwrap();
        assert_eq!(items[1]["ty"], "st");
        let fill = &items[2];
        assert_eq!(fill["ty"], "gf");
        assert_eq!(fill["r"], 2);
        assert_eq!(fill["t"], 1);
        assert_eq!(fill["g"]["p"], 3);
        assert_eq!(
            fill["g"]["k"]["k"],
            json!([
                0.0, 1.0, 0.0, 0.0, 0.4, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.75, 0.4, 1.0,
                1.0, 0.25
            ])
        );
        assert_point(&fill["s"]["k"], [10.0, 0.0]);
        assert_point(&fill["e"]["k"], [38.8, 38.4]);
        assert_point(&items[3]["s"]["k"], [200.0, 400.0]);
    }

    #[test]
    fn static_primitive_and_moving_path_use_distinct_user_spaces() {
        let mut gradient = linear_paint();
        gradient["units"] = json!("userSpaceOnUse");
        gradient["transform"] = json!([1, 0, 0, 1, 35, 45]);
        let mut rectangle = paint_fixture(
            json!({
                "kind":"rectangle","x":20,"y":30,"width":160,"height":100
            }),
            gradient.clone(),
        );
        assert_point(&gradient_item(&rectangle)["s"]["k"], [15.0, 15.0]);
        rectangle
            .edit(&[
                json!({"op":"set_timeline","fps":12,"frames":4}),
                json!({"op":"set_key","id":"shape","frame":2,"x":30}),
            ])
            .unwrap();
        assert_point(&gradient_item(&rectangle)["s"]["k"], [5.0, 15.0]);

        let mut path = paint_fixture(
            json!({
                "kind":"path","d":"M10 10 L30 10 L30 30 Z","x":20,"y":30,
                "width":160,"height":100
            }),
            gradient,
        );
        path.edit(&[
            json!({"op":"set_timeline","fps":12,"frames":4}),
            json!({"op":"set_key","id":"shape","frame":2,"x":30}),
        ])
        .unwrap();
        assert_point(&gradient_item(&path)["s"]["k"], [35.0, 45.0]);
    }

    #[test]
    fn lottie_moving_user_space_gradient_keyframes_cancel_primitive_position() {
        let mut gradient = linear_paint();
        gradient["units"] = json!("userSpaceOnUse");
        gradient["transform"] = json!([1, 0, 0, 1, 35, 45]);
        let mut document = paint_fixture(
            json!({
                "kind":"rectangle","x":20,"y":30,"width":90,"height":40
            }),
            gradient,
        );
        document
            .edit(&[
                json!({"op":"set_timeline","fps":12,"frames":4}),
                json!({"op":"set_key","id":"shape","frame":0,"x":20,"y":30}),
                json!({"op":"set_key","id":"shape","frame":3,"x":35,"y":36}),
            ])
            .unwrap();
        let options = crate::AnimationOptions {
            from: Some(1),
            to: Some(3),
            ..Default::default()
        };
        let encoded = document
            .render_lottie(options, crate::LottieMode::Vector)
            .unwrap();
        let lottie: Value = serde_json::from_slice(&encoded).unwrap();
        let layer = lottie["layers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|layer| layer["nm"] == "shape")
            .unwrap();
        let fill = &layer["shapes"][0]["it"][1];
        assert_eq!(fill["ty"], "gf");
        assert_eq!(fill["s"]["a"], 1);
        assert_eq!(fill["s"]["k"][0]["t"], 0);
        assert_point(&fill["s"]["k"][0]["s"], [10.0, 13.0]);
        assert_eq!(fill["s"]["k"][1]["t"], 2);
        assert_point(&fill["s"]["k"][1]["s"], [0.0, 9.0]);
        assert_point(&fill["e"]["k"][1]["s"], [1.0, 10.0]);
    }

    #[test]
    fn circular_radial_preserves_affine_center_and_angle_of_focus() {
        let document = paint_fixture(
            json!({
                "kind":"ellipse","x":13,"y":25,"width":80,"height":80
            }),
            json!({"kind":"radial","cx":0.5,"cy":0.5,"r":0.4,"fx":0.6,"fy":0.5,
            "transform":[0,1,-1,0,1,0],"stops":[{"offset":0,"color":"#123"},{"offset":1,"color":"#abcdef"}]}),
        );
        let item = gradient_item(&document);
        assert_eq!(item["t"], 2);
        assert_point(&item["s"]["k"], [40.0, 40.0]);
        assert_point(&item["e"]["k"], [72.0, 40.0]);
        assert!((item["h"]["k"].as_f64().unwrap() - 25.0).abs() < 1e-9);
        assert_eq!(item["a"]["k"], 90.0);
        assert_eq!(item["g"]["k"]["k"].as_array().unwrap().len(), 8);
    }

    #[test]
    fn unsupported_gradient_geometry_gives_frames_guidance() {
        for (geometry, gradient, reason) in [
            (
                json!({"kind":"ellipse","x":0,"y":0,"width":90,"height":40}),
                json!({"kind":"radial","stops":[{"offset":0,"color":"#000"},{"offset":1,"color":"#fff"}]}),
                "elliptical radial",
            ),
            (
                json!({"kind":"rectangle","x":0,"y":0,"width":90,"height":90}),
                json!({"kind":"radial","fx":1,"stops":[{"offset":0,"color":"#000"},{"offset":1,"color":"#fff"}]}),
                "focus beyond",
            ),
            (
                json!({"kind":"rectangle","x":0,"y":0,"width":90,"height":90}),
                json!({"kind":"linear","spread":"reflect","stops":[{"offset":0,"color":"#000"},{"offset":1,"color":"#fff"}]}),
                "repeat or reflect",
            ),
        ] {
            let document = paint_fixture(geometry, gradient);
            let error =
                super::super::layer_items(&document.layers[0], 0..1, 0, &mut || false).unwrap_err();
            assert!(
                error.contains(reason) && error.contains("frames"),
                "{error}"
            );
        }
    }
}
