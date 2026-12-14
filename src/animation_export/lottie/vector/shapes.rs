use std::ops::Range;

use serde_json::{Value, json};

use crate::{
    FillRule, Layer, Shape,
    stroke_style::{Cap, Join},
};

use super::{
    property, require_numbers,
    shape_track::{GeometrySample, path_property},
    unsupported,
};

mod gradient;

pub(super) fn layer_items(
    layer: &Layer,
    frames: Range<u32>,
    origin: u32,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<Vec<Value>, String> {
    require_numbers([layer.width, layer.height, layer.stroke_width])
        .map_err(|_| unsupported(layer, "extreme geometry"))?;
    let mut items = Vec::new();
    let center = [layer.width * 0.5, layer.height * 0.5];
    let size = [layer.width, layer.height];
    let dashed = layer.stroke != "none" && !layer.stroke_style.dashes.is_empty();
    let path_scale = match layer.kind {
        Shape::Rectangle | Shape::Ellipse if dashed => {
            dashed_primitive(layer.kind, layer.width, layer.height, &mut items)?;
            [100.0; 2]
        }
        Shape::Rectangle => {
            items.push(json!({"ty":"rc","nm":"Rectangle","d":1,"p":fixed(center),"s":fixed(size),"r":fixed(0)}));
            [100.0; 2]
        }
        Shape::Ellipse => {
            items.push(json!({"ty":"el","nm":"Ellipse","d":1,"p":fixed(center),"s":fixed(size)}));
            [100.0; 2]
        }
        Shape::Path => {
            add_paths(layer, &mut items)
                .map_err(|_| unsupported(layer, "extreme path coordinates"))?;
            [
                layer.width / layer.view_width.expect("validated path view") * 100.0,
                layer.height / layer.view_height.expect("validated path view") * 100.0,
            ]
        }
        Shape::Raster => return Err(unsupported(layer, "raster artwork")),
    };
    require_numbers(path_scale).map_err(|_| unsupported(layer, "extreme path scale"))?;
    // The player traverses paint items in reverse. Put the stroke in front.
    if layer.stroke != "none" && layer.stroke_width > 0.0 {
        items.push(stroke(layer)?);
    }
    if layer.gradient.is_some() || layer.fill != "none" {
        let rule = if matches!(layer.fill_rule, FillRule::Evenodd) {
            2
        } else {
            1
        };
        items.push(match &layer.gradient {
            Some(paint) => gradient::fill(layer, paint, rule, frames, origin, cancelled)?,
            None => json!({"ty":"fl","nm":"Fill","c":fixed(color(&layer.fill)?),"o":fixed(100),"r":rule,"bm":0}),
        });
    }
    items.push(json!({"ty":"tr","p":fixed([0,0]),"a":fixed([0,0]),"s":fixed(path_scale),"r":fixed(0),"o":fixed(100),"sk":fixed(0),"sa":fixed(0)}));
    Ok(vec![
        json!({"ty":"gr","nm":"Geometry","it":items,"np":items.len(),"bm":0}),
    ])
}

pub(super) fn tween_items(
    layer: &Layer,
    samples: &[GeometrySample],
    origin: u32,
) -> Result<Vec<Value>, String> {
    require_numbers([layer.stroke_width])?;
    let offset = samples[0].frame - origin;
    let segments = samples
        .iter()
        .map(|sample| (&sample.contour, sample.hold))
        .collect::<Vec<_>>();
    let mut items =
        vec![json!({"ty":"sh","nm":"Shape tween","ks":path_property(&segments,offset)})];
    if layer.stroke != "none" && layer.stroke_width > 0.0 {
        items.push(stroke(layer)?);
    }
    let colors = samples
        .iter()
        .map(|sample| color(&sample.fill))
        .collect::<Result<Vec<_>, _>>()?;
    let rule = if matches!(layer.fill_rule, FillRule::Evenodd) {
        2
    } else {
        1
    };
    let animated = if samples.iter().skip(1).any(|sample| sample.hold) {
        tween_colors(&colors, samples, offset)
    } else {
        property(&colors, offset)
    };
    items.push(json!({"ty":"fl","nm":"Fill","c":animated,"o":fixed(100),"r":rule,"bm":0}));
    items.push(json!({"ty":"tr","p":fixed([0,0]),"a":fixed([0,0]),"s":fixed([100,100]),"r":fixed(0),"o":fixed(100),"sk":fixed(0),"sa":fixed(0)}));
    Ok(vec![
        json!({"ty":"gr","nm":"Geometry","it":items,"np":items.len(),"bm":0}),
    ])
}

fn tween_colors(colors: &[[f64; 4]], samples: &[GeometrySample], offset: u32) -> Value {
    if colors.iter().all(|value| *value == colors[0]) {
        return fixed(colors[0]);
    }
    let keys = colors
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let time = offset + index as u32;
            if let Some(next) = colors.get(index + 1) {
                if samples[index + 1].hold {
                    json!({"t":time,"s":value,"h":1})
                } else {
                    json!({"t":time,"s":value,"e":next,"o":{"x":0,"y":0},"i":{"x":1,"y":1}})
                }
            } else {
                json!({"t":time,"s":value})
            }
        })
        .collect::<Vec<_>>();
    json!({"a":1,"k":keys})
}

fn dashed_primitive(
    kind: Shape,
    width: f64,
    height: f64,
    items: &mut Vec<Value>,
) -> Result<(), String> {
    let mut path = Path::default();
    if matches!(kind, Shape::Rectangle) {
        for point in [[0.0, 0.0], [width, 0.0], [width, height], [0.0, height]] {
            path.point(point, [0.0; 2]);
        }
    } else {
        let (rx, ry) = (width * 0.5, height * 0.5);
        let k = 4.0 / 3.0 * (std::f64::consts::SQRT_2 - 1.0);
        for (vertex, outgoing) in [
            ([width, ry], [0.0, ry * k]),
            ([rx, height], [-rx * k, 0.0]),
            ([0.0, ry], [0.0, -ry * k]),
            ([rx, 0.0], [rx * k, 0.0]),
        ] {
            path.point(vertex, outgoing.map(|v| -v));
            *path.outgoing.last_mut().expect("ellipse vertex") = outgoing;
        }
    }
    path.flush(items, true)
}

fn stroke(layer: &Layer) -> Result<Value, String> {
    let style = &layer.stroke_style;
    require_numbers(
        style
            .dashes
            .iter()
            .copied()
            .chain([style.dash_offset, style.miter_limit]),
    )?;
    let cap = match style.cap {
        Cap::Butt => 1,
        Cap::Round => 2,
        Cap::Square => 3,
    };
    let join = match style.join {
        Join::Miter => 1,
        Join::Round => 2,
        Join::Bevel => 3,
    };
    let mut stroke = json!({"ty":"st","nm":"Stroke","c":fixed(color(&layer.stroke)?),"o":fixed(100),"w":fixed(layer.stroke_width),"lc":cap,"lj":join,"ml":style.miter_limit,"bm":0});
    if !style.dashes.is_empty() {
        let mut entries = style
            .dashes
            .iter()
            .enumerate()
            .map(|(index, &length)| json!({"n":if index%2==0{"d"}else{"g"},"v":fixed(length)}))
            .collect::<Vec<_>>();
        entries.push(json!({"n":"o","v":fixed(style.dash_offset)}));
        stroke["d"] = json!(entries);
    }
    Ok(stroke)
}

fn fixed(value: impl serde::Serialize) -> Value {
    json!({"a":0,"k":value})
}

fn color(paint: &str) -> Result<[f64; 4], String> {
    let hex = paint.strip_prefix('#').ok_or("unsupported Lottie color")?;
    let number = u32::from_str_radix(hex, 16).map_err(|_| "unsupported Lottie color")?;
    let (r, g, b) = if hex.len() == 3 {
        (
            (number >> 8) * 17,
            ((number >> 4) & 15) * 17,
            (number & 15) * 17,
        )
    } else {
        (number >> 16, (number >> 8) & 255, number & 255)
    };
    Ok([
        f64::from(r) / 255.0,
        f64::from(g) / 255.0,
        f64::from(b) / 255.0,
        1.0,
    ])
}

#[derive(Default)]
struct Path {
    vertices: Vec<[f64; 2]>,
    incoming: Vec<[f64; 2]>,
    outgoing: Vec<[f64; 2]>,
}

impl Path {
    fn point(&mut self, vertex: [f64; 2], incoming: [f64; 2]) {
        self.vertices.push(vertex);
        self.incoming.push(incoming);
        self.outgoing.push([0.0; 2]);
    }

    fn flush(&mut self, items: &mut Vec<Value>, closed: bool) -> Result<(), String> {
        if self.vertices.len() >= 2 {
            require_numbers(
                self.vertices
                    .iter()
                    .chain(&self.incoming)
                    .chain(&self.outgoing)
                    .flatten()
                    .copied(),
            )?;
            items.push(json!({"ty":"sh","nm":"Path","ks":fixed(json!({
                "v":self.vertices,"i":self.incoming,"o":self.outgoing,"c":closed,
            }))}));
        }
        self.vertices.clear();
        self.incoming.clear();
        self.outgoing.clear();
        Ok(())
    }
}

fn add_paths(layer: &Layer, items: &mut Vec<Value>) -> Result<(), String> {
    let data = layer.d.as_ref().expect("checked path");
    let mut path = Path::default();
    let mut start = [0.0; 2];
    let segments = data.segments();
    if segments.len() > 32_768 {
        return Err("Lottie path exceeds 32768 segments".into());
    }
    for segment in segments {
        let at = |pair: usize| {
            [
                segment.coordinates[pair * 2].value,
                segment.coordinates[pair * 2 + 1].value,
            ]
        };
        match segment.command {
            b'M' => {
                path.flush(items, false)?;
                start = at(0);
                path.point(start, [0.0; 2]);
            }
            b'Z' => path.flush(items, true)?,
            command => {
                if path.vertices.is_empty() {
                    path.point(start, [0.0; 2]);
                }
                let before = *path.vertices.last().expect("path start");
                let (end, incoming, outgoing) = match command {
                    b'L' => (at(0), [0.0; 2], [0.0; 2]),
                    b'Q' => (
                        at(1),
                        difference(at(0), at(1), 2.0 / 3.0),
                        difference(at(0), before, 2.0 / 3.0),
                    ),
                    b'C' => (
                        at(2),
                        difference(at(1), at(2), 1.0),
                        difference(at(0), before, 1.0),
                    ),
                    _ => unreachable!("validated SVG path segment"),
                };
                *path.outgoing.last_mut().expect("path start") = outgoing;
                path.point(end, incoming);
            }
        }
    }
    path.flush(items, false)
}

fn difference(a: [f64; 2], b: [f64; 2], factor: f64) -> [f64; 2] {
    [(a[0] - b[0]) * factor, (a[1] - b[1]) * factor]
}
