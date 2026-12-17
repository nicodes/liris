//! Editable interchange for bodymovin JSON. Shape transforms remain local
//! to the layer, while static null parents become an outer affine matrix.
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    sync::Arc,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

use crate::Matrix;

use super::{Composition, EditableLayer, MAX_KEYS, MAX_LAYERS, clean_name, frame, near};

const MAX_VERTICES: usize = 8192;
const MAX_PARENTS: usize = 32;
// Limit total decode work as well as compressed input, including reused images.
const MAX_IMAGE_PIXELS: u64 = 32_000_000;
const MAX_IMAGES: usize = 128;

pub(super) fn read(bytes: &[u8]) -> Result<Composition, String> {
    limit_structure(bytes)?;
    let root: Value =
        serde_json::from_slice(bytes).map_err(|error| format!("invalid Lottie JSON: {error}"))?;
    if root["v"].as_str().is_none() {
        return Err("Lottie JSON needs a bodymovin version".into());
    }
    let origin = number(&root["ip"], "composition in point")?;
    let frames = frame(
        number(&root["op"], "composition out point")? - origin,
        "Lottie duration",
    )?;
    let width = dimension(&root["w"])?;
    let height = dimension(&root["h"])?;
    let fps = number(&root["fr"], "frame rate")?;
    let list = array(&root["layers"], "layers")?;
    if list.len() > MAX_LAYERS {
        return Err(format!("Lottie exceeds {MAX_LAYERS} layers"));
    }
    let mut comp = Composition {
        id: "1".into(),
        name: name(&root, "Lottie animation"),
        width,
        height,
        fps,
        frames,
        source_layers: list.len(),
        losses: Vec::new(),
        layers: Vec::new(),
    };
    comp.validate()?;
    let mut indexed = BTreeMap::new();
    for layer in list {
        if let Some(index) = layer["ind"].as_u64()
            && indexed.insert(index, layer).is_some()
        {
            return Err(format!("duplicate Lottie layer index {index}"));
        }
    }
    if present(&root["markers"]) {
        comp.losses
            .push("Lottie composition markers will be omitted".into());
    }
    if root["ddd"].as_u64().unwrap_or(0) != 0 {
        comp.losses
            .push("Lottie composition 3D settings will be omitted".into());
    }
    let mut images = EmbeddedImages::new(&root["assets"])?;
    let mut key_count = 0;
    for layer in list {
        let layer_name = name(layer, "Layer");
        if layer["ty"] == 3 {
            continue;
        }
        match parse_layer(layer, &indexed, &mut images, origin, frames) {
            Ok(layer) => {
                key_count += layer.keys.len();
                if key_count > MAX_KEYS {
                    return Err(format!("Lottie exceeds {MAX_KEYS} editable keys"));
                }
                comp.layers.push(layer);
            }
            Err(reason) => comp
                .losses
                .push(format!("Layer {layer_name:?} omitted: {reason}")),
        }
    }
    Ok(comp)
}

struct EmbeddedImages<'a> {
    by_id: BTreeMap<&'a str, &'a Value>,
    cached: BTreeMap<&'a str, (Arc<[u8]>, u64)>,
    decoded_pixels: u64,
}

impl<'a> EmbeddedImages<'a> {
    fn new(assets: &'a Value) -> Result<Self, String> {
        let mut by_id = BTreeMap::new();
        if !assets.is_null() {
            let assets = array(assets, "assets")?;
            if assets.len() > MAX_IMAGES {
                return Err(format!("Lottie exceeds {MAX_IMAGES} asset records"));
            }
            for asset in assets {
                let id = asset["id"]
                    .as_str()
                    .filter(|id| id.len() <= 256)
                    .ok_or("invalid Lottie asset ID")?;
                if by_id.insert(id, asset).is_some() {
                    return Err("duplicate Lottie asset ID".into());
                }
            }
        }
        Ok(Self {
            by_id,
            cached: BTreeMap::new(),
            decoded_pixels: 0,
        })
    }

    fn read(&mut self, id: &str) -> Result<Arc<[u8]>, String> {
        let (id, asset) = self
            .by_id
            .get_key_value(id)
            .ok_or("missing Lottie image asset")?;
        let (png, pixels) = if let Some((png, pixels)) = self.cached.get(id) {
            (Arc::clone(png), *pixels)
        } else {
            if asset["e"] != 1 || asset["u"].as_str().is_some_and(|path| !path.is_empty()) {
                return Err("external image asset; source paths and URLs are never opened".into());
            }
            let data = asset["p"]
                .as_str()
                .and_then(|value| value.strip_prefix("data:image/png;base64,"))
                .ok_or("only inline PNG image data is supported")?;
            let png: Arc<[u8]> = STANDARD
                .decode(data)
                .map_err(|_| "invalid inline PNG encoding")?
                .into();
            if !png.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") || png.len() < 24 {
                return Err("inline image lacks a PNG header".into());
            }
            let size =
                |at| u32::from_be_bytes(png[at..at + 4].try_into().expect("checked PNG header"));
            let [width, height] = [dimension(&asset["w"])?, dimension(&asset["h"])?];
            if size(16) != width || size(20) != height {
                return Err("inline PNG dimensions differ from its asset record".into());
            }
            let pixels = u64::from(width) * u64::from(height);
            self.cached.insert(id, (Arc::clone(&png), pixels));
            (png, pixels)
        };
        if self.decoded_pixels + pixels > MAX_IMAGE_PIXELS {
            return Err("embedded PNGs exceed the total pixel limit".into());
        }
        self.decoded_pixels += pixels;
        Ok(png)
    }
}

fn parse_layer(
    layer: &Value,
    indexed: &BTreeMap<u64, &Value>,
    images: &mut EmbeddedImages<'_>,
    origin: f64,
    frames: u32,
) -> Result<EditableLayer, String> {
    layer_options(layer)?;
    let start = frame(
        (number(&layer["ip"], "layer in point")? - origin).max(0.0),
        "Lottie layer in point",
    )?;
    let end = frame(
        (number(&layer["op"], "layer out point")? - origin).min(f64::from(frames)),
        "Lottie layer out point",
    )?;
    if start >= end {
        return Err("empty layer span".into());
    }
    let mut png = None;
    let (geometry, offset) = match layer["ty"].as_u64() {
        Some(1) => {
            let [w, h] = [dimension(&layer["sw"])?, dimension(&layer["sh"])?];
            let fill = layer["sc"]
                .as_str()
                .filter(|s| {
                    s.starts_with('#')
                        && s.len() == 7
                        && s.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
                })
                .ok_or("invalid Lottie solid RGB color")?;
            (
                json!({"kind":"rectangle","width":w,"height":h,"fill":fill}),
                [0.0; 2],
            )
        }
        Some(4) => shape(layer)?,
        Some(2) => {
            png = Some(
                images.read(
                    layer["refId"]
                        .as_str()
                        .ok_or("image layer lacks an asset ID")?,
                )?,
            );
            (Value::Null, [0.0; 2])
        }
        Some(0) => return Err("nested composition".into()),
        _ => return Err("unsupported layer type".into()),
    };
    let mut editable = EditableLayer {
        name: name(layer, "Layer"),
        span: [start, end],
        visible: layer["hd"] != true,
        origin: [0.0; 2],
        opacity: 1.0,
        geometry,
        png,
        keys: BTreeMap::new(),
        matrix: parent_transform(layer, indexed)?,
    };
    let transform = &layer["ks"];
    if !transform.is_object() {
        return Err("missing layer transform".into());
    }
    let [ax, ay] = fixed(transform, "a", [0.0; 2])?;
    let ax = ax - offset[0];
    let ay = ay - offset[1];
    editable.key(0, "anchor_x", ax, None);
    editable.key(0, "anchor_y", ay, None);
    let position = property(transform, "p", [0.0; 2], origin, frames)?;
    match position.as_slice() {
        [key] => editable.origin = [key.values[0] - ax, key.values[1] - ay],
        _ => {
            for key in position {
                editable.key(key.frame, "x", key.values[0] - ax, key.easing[0].as_ref());
                editable.key(key.frame, "y", key.values[1] - ay, key.easing[1].as_ref());
            }
        }
    }
    for key in property(transform, "s", [100.0; 2], origin, frames)? {
        editable.key(
            key.frame,
            "scale_x",
            key.values[0] / 100.0,
            key.easing[0].as_ref(),
        );
        editable.key(
            key.frame,
            "scale_y",
            key.values[1] / 100.0,
            key.easing[1].as_ref(),
        );
    }
    if !transform["rz"].is_null() {
        return Err("3D rotation".into());
    }
    for key in property(transform, "r", [0.0], origin, frames)? {
        editable.key(key.frame, "rotation", key.values[0], key.easing[0].as_ref());
    }
    let opacity = property(transform, "o", [100.0], origin, frames)?;
    let opacity_animated = opacity.len() > 1;
    for key in opacity {
        if !(0.0..=100.0).contains(&key.values[0]) {
            return Err("opacity outside its editable range".into());
        }
        if opacity_animated {
            editable.key(
                key.frame,
                "opacity",
                key.values[0] / 100.0,
                key.easing[0].as_ref(),
            );
        } else {
            editable.opacity = key.values[0] / 100.0;
        }
    }
    Ok(editable)
}

fn layer_options(layer: &Value) -> Result<(), String> {
    if [
        "masksProperties",
        "ef",
        "sy",
        "tt",
        "td",
        "tm",
        "ao",
        "ddd",
        "bm",
    ]
    .iter()
    .any(|&key| present(&layer[key]))
        || layer["sr"].as_f64().is_some_and(|value| !near(value, 1.0))
    {
        return Err("masks, effects, styles, mattes, remapping, 3D or blend options".into());
    }
    Ok(())
}

fn parent_transform(
    layer: &Value,
    indexed: &BTreeMap<u64, &Value>,
) -> Result<Option<[f64; 6]>, String> {
    let mut matrix = Matrix::IDENTITY;
    let mut current = layer;
    let mut visited = BTreeSet::new();
    while let Some(index) = current["parent"].as_u64() {
        if visited.len() >= MAX_PARENTS || !visited.insert(index) {
            return Err("cyclic or excessively nested Lottie parents".into());
        }
        current = indexed.get(&index).ok_or("missing Lottie parent layer")?;
        if current["ty"] != 3 {
            return Err("parent is not a static null layer".into());
        }
        layer_options(current)?;
        matrix = static_transform(&current["ks"])?.compose(matrix)?;
    }
    Ok((matrix != Matrix::IDENTITY).then_some(matrix.0))
}

fn static_transform(transform: &Value) -> Result<Matrix, String> {
    let [x, y] = fixed(transform, "p", [0.0; 2])?;
    let [ax, ay] = fixed(transform, "a", [0.0; 2])?;
    let [sx, sy] = fixed(transform, "s", [100.0; 2])?.map(|value| value / 100.0);
    let [angle] = fixed(transform, "r", [0.0])?;
    let [opacity] = fixed(transform, "o", [100.0])?;
    let [skew] = fixed(transform, "sk", [0.0])?;
    if !near(opacity, 100.0) || !near(skew, 0.0) {
        return Err("group or parent opacity/skew".into());
    }
    let (sin, cos) = angle.to_radians().sin_cos();
    let [a, b, c, d] = [cos * sx, sin * sx, -sin * sy, cos * sy];
    let matrix = Matrix([a, b, c, d, x - a * ax - c * ay, y - b * ax - d * ay]);
    matrix.validate()?;
    Ok(matrix)
}

fn present(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Array(value) => !value.is_empty(),
        Value::Number(value) => value.as_f64() != Some(0.0),
        _ => true,
    }
}

fn property_data<'a>(transform: &'a Value, key: &str) -> Result<Option<&'a Value>, String> {
    let value = &transform[key];
    if value.is_null() {
        return Ok(None);
    }
    if !value.is_object() || value["s"] == true || present(&value["x"]) {
        return Err(format!("expression or separated channel {key}"));
    }
    if value["k"].is_null() {
        return Err(format!("Lottie property {key} has no value"));
    }
    Ok(Some(value))
}

fn fixed<const N: usize>(
    transform: &Value,
    key: &str,
    default: [f64; N],
) -> Result<[f64; N], String> {
    let Some(property) = property_data(transform, key)? else {
        return Ok(default);
    };
    if property["a"].as_u64().unwrap_or(0) != 0 {
        return Err(format!(
            "animated property {key} is unsupported in this context"
        ));
    }
    components(&property["k"], key)
}

struct Key<const N: usize> {
    frame: u32,
    values: [f64; N],
    easing: [Option<Value>; N],
}

fn property<const N: usize>(
    transform: &Value,
    key: &str,
    default: [f64; N],
    origin: f64,
    frames: u32,
) -> Result<Vec<Key<N>>, String> {
    let actual = property_data(transform, key)?;
    if actual.is_none_or(|value| value["a"].as_u64().unwrap_or(0) == 0) {
        return Ok(vec![Key {
            frame: 0,
            values: fixed(transform, key, default)?,
            easing: [(); N].map(|_| None),
        }]);
    }
    let entries = array(&actual.expect("animated property")["k"], key)?;
    if entries.is_empty() || entries.len() > MAX_KEYS {
        return Err(format!("invalid Lottie key count for {key}"));
    }
    let mut result: Vec<Key<N>> = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let time = number(&entry["t"], "key time")? - origin;
        let at = frame(time, "Lottie key")?;
        if at >= frames || result.last().is_some_and(|old| old.frame >= at) {
            return Err("keys must be strictly ordered within the composition".into());
        }
        let previous = index.checked_sub(1).map(|i| &entries[i]);
        let start = if entry["s"].is_null() {
            &previous.ok_or("Lottie key has no value")?["e"]
        } else {
            &entry["s"]
        };
        let values = components(start, key)?;
        if let Some(previous) = previous
            && previous["h"] != 1
            && !previous["e"].is_null()
            && components::<N>(&previous["e"], key)? != values
        {
            return Err("discontinuous Lottie key values".into());
        }
        let mut easing = [(); N].map(|_| None);
        if let Some(next) = entries.get(index + 1) {
            if entry["h"] == 1 {
                easing.fill(Some(json!("hold")));
            } else {
                spatial(entry, next, &values, key)?;
                for (channel, curve) in easing.iter_mut().enumerate() {
                    *curve = temporal(entry, channel)?;
                }
            }
        }
        result.push(Key {
            frame: at,
            values,
            easing,
        });
    }
    Ok(result)
}

fn temporal(entry: &Value, channel: usize) -> Result<Option<Value>, String> {
    if entry["i"].is_null() && entry["o"].is_null() {
        return Ok(None);
    }
    let control = |direction: &str, axis: &str| {
        let value = &entry[direction][axis];
        let value = if let Some(controls) = value.as_array() {
            controls
                .get(channel)
                .or_else(|| controls.first())
                .ok_or("missing easing control")?
        } else {
            value
        };
        number(value, "easing control")
    };
    let [x1, y1, x2, y2] = [
        control("o", "x")?,
        control("o", "y")?,
        control("i", "x")?,
        control("i", "y")?,
    ];
    if ![x1, y1, x2, y2]
        .into_iter()
        .all(|x| (0.0..=1.0).contains(&x))
    {
        return Err("overshooting or non-monotone Lottie easing".into());
    }
    Ok((!near(x1, y1) || !near(x2, y2)).then(|| json!([x1, y1, x2, y2])))
}

fn spatial<const N: usize>(
    entry: &Value,
    next: &Value,
    start: &[f64; N],
    key: &str,
) -> Result<(), String> {
    if entry["ti"].is_null() && entry["to"].is_null() {
        return Ok(());
    }
    if key != "p" {
        return Err("spatial control on a non-position Lottie property".into());
    }
    let end: [f64; N] = components(
        if next["s"].is_null() {
            &entry["e"]
        } else {
            &next["s"]
        },
        key,
    )?;
    let outgoing: [f64; N] = components(&entry["to"], "outgoing tangent")?;
    let incoming: [f64; N] = components(&entry["ti"], "incoming tangent")?;
    if (0..N).all(|i| {
        near(outgoing[i], (end[i] - start[i]) / 6.0) && near(incoming[i], (start[i] - end[i]) / 6.0)
    }) || outgoing.iter().chain(&incoming).all(|v| near(*v, 0.0))
    {
        Ok(())
    } else {
        Err("curved spatial path".into())
    }
}

fn shape(layer: &Value) -> Result<(Value, [f64; 2]), String> {
    let mut shapes = array(&layer["shapes"], "shape items")?;
    let mut matrix = Matrix::IDENTITY;
    if shapes.len() == 1 && shapes[0]["ty"] == "gr" && shapes[0]["hd"] != true {
        shapes = array(&shapes[0]["it"], "shape group items")?;
    }
    if shapes.len() > MAX_VERTICES {
        return Err("too many Lottie shape items".into());
    }
    let mut shape_items = Vec::new();
    let mut fill = "none".to_owned();
    let mut rule = "nonzero";
    let mut stroke = "none".to_owned();
    let mut style = None;
    let mut stroke_width = 1.0;
    let mut seen_transform = false;
    let mut seen_fill = false;
    for item in shapes {
        if item["hd"] == true {
            continue;
        }
        if present(&item["bm"]) {
            return Err("shape item uses a non-normal blend".into());
        }
        match item["ty"].as_str() {
            Some("rc" | "el" | "sh") => shape_items.push(item),
            Some("tr") if !seen_transform => {
                matrix = static_transform(item)?;
                seen_transform = true;
            }
            Some("fl") if !seen_fill => {
                fill = paint(item)?;
                rule = if item["r"] == 2 { "evenodd" } else { "nonzero" };
                seen_fill = true;
            }
            Some("st") if style.is_none() && style_order(shapes) => {
                stroke = paint(item)?;
                [stroke_width] = fixed(item, "w", [0.0])?;
                style = Some(stroke_style(item)?);
            }
            _ => {
                return Err(
                    "unsupported shape group, geometry modifier, gradient or paint order".into(),
                );
            }
        }
    }
    let [a, b, c, d, e, f] = matrix.0;
    if !near(b, 0.0) || !near(c, 0.0) || a <= 0.0 || d <= 0.0 {
        return Err("rotated, skewed or reflected geometry group".into());
    }
    if stroke == "none" || near(stroke_width, 0.0) {
        stroke = "none".into();
        stroke_width = 1.0;
        style = None;
    }
    if style.is_some() {
        if stroke_width < 0.0 {
            return Err("negative stroke width".into());
        }
        if !near(a, d) {
            return Err("non-uniformly scaled stroke".into());
        }
        stroke_width *= a;
    }
    let mut geometry =
        json!({"fill":fill,"fill_rule":rule,"stroke":stroke,"stroke_width":stroke_width});
    if let Some(style) = style {
        geometry["stroke_style"] = style;
    }
    let offset;
    match shape_items.as_slice() {
        [item] if item["ty"] == "rc" || item["ty"] == "el" => {
            let [x, y] = fixed(item, "p", [0.0; 2])?;
            let [w, h] = fixed(item, "s", [0.0; 2])?;
            let [radius] = fixed(item, "r", [0.0])?;
            if !near(radius, 0.0) || w <= 0.0 || h <= 0.0 {
                return Err("rounded rectangle or invalid primitive dimensions".into());
            }
            geometry["kind"] = json!(if item["ty"] == "rc" {
                "rectangle"
            } else {
                "ellipse"
            });
            geometry["width"] = json!(a * w);
            geometry["height"] = json!(d * h);
            offset = [(x - w / 2.0) * a + e, (y - h / 2.0) * d + f];
        }
        items if !items.is_empty() && items.iter().all(|item| item["ty"] == "sh") => {
            let mut contours = Vec::new();
            let mut vertices = 0;
            for item in items {
                let path = &item["ks"];
                if path["a"].as_u64().unwrap_or(0) != 0 || present(&path["x"]) {
                    return Err("animated or expression-driven shape path".into());
                }
                let contour = Contour::read(&path["k"], a, d, e, f)?;
                vertices += contour.vertices.len();
                if vertices > MAX_VERTICES {
                    return Err("too many Lottie path vertices".into());
                }
                contours.push(contour);
            }
            let points = contours
                .iter()
                .flat_map(|contour| contour.vertices.iter())
                .collect::<Vec<_>>();
            let bounds = |index| {
                points
                    .iter()
                    .fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], point| {
                        [low.min(point[index]), high.max(point[index])]
                    })
            };
            let [x, right] = bounds(0);
            let [y, bottom] = bounds(1);
            offset = [x, y];
            let mut path = String::new();
            for contour in contours {
                contour.write(&mut path, offset);
            }
            geometry["kind"] = json!("path");
            geometry["width"] = json!((right - x).max(1.0));
            geometry["height"] = json!((bottom - y).max(1.0));
            geometry["d"] = json!(path);
        }
        _ => return Err("expected one rectangle, one ellipse or a compound path".into()),
    }
    Ok((geometry, offset))
}

fn style_order(shapes: &[Value]) -> bool {
    let stroke = shapes
        .iter()
        .position(|item| item["ty"] == "st" && item["hd"] != true);
    let fill = shapes
        .iter()
        .position(|item| item["ty"] == "fl" && item["hd"] != true);
    fill.is_none_or(|fill| stroke.is_some_and(|stroke| stroke < fill))
}

fn stroke_style(item: &Value) -> Result<Value, String> {
    let cap = match item["lc"].as_u64().unwrap_or(1) {
        1 => "butt",
        2 => "round",
        3 => "square",
        _ => return Err("unknown stroke cap".into()),
    };
    let join = match item["lj"].as_u64().unwrap_or(1) {
        1 => "miter",
        2 => "round",
        3 => "bevel",
        _ => return Err("unknown stroke join".into()),
    };
    if present(&item["d"]) {
        return Err("dashed stroke".into());
    }
    Ok(json!({"cap":cap,"join":join,"miter_limit":item["ml"].as_f64().unwrap_or(4.0)}))
}

fn paint(item: &Value) -> Result<String, String> {
    let [r, g, b] = fixed(item, "c", [0.0; 3])?;
    let alpha = item["c"]["k"].get(3).and_then(Value::as_f64).unwrap_or(1.0);
    let [opacity] = fixed(item, "o", [100.0])?;
    if ![r, g, b, alpha, opacity / 100.0]
        .into_iter()
        .all(|x| (0.0..=1.0).contains(&x))
    {
        return Err("paint components outside their editable range".into());
    }
    let alpha = alpha * opacity / 100.0;
    if near(alpha, 0.0) {
        return Ok("none".into());
    }
    if !near(alpha, 1.0) {
        return Err("translucent shape paint".into());
    }
    let [r, g, b] = [r, g, b].map(|x| (x * 255.0).round() as u8);
    Ok(format!("#{r:02x}{g:02x}{b:02x}"))
}

struct Contour {
    vertices: Vec<[f64; 2]>,
    incoming: Vec<[f64; 2]>,
    outgoing: Vec<[f64; 2]>,
    closed: bool,
}

impl Contour {
    fn read(value: &Value, sx: f64, sy: f64, x: f64, y: f64) -> Result<Self, String> {
        let points = |key, x, y| -> Result<Vec<[f64; 2]>, String> {
            let points = array(&value[key], "Bezier points")?;
            if points.len() > MAX_VERTICES {
                return Err("too many Lottie path vertices".into());
            }
            points
                .iter()
                .map(|point| {
                    let [u, v] = components(point, "Bezier point")?;
                    Ok([u * sx + x, v * sy + y])
                })
                .collect()
        };
        let vertices = points("v", x, y)?;
        let incoming = points("i", 0.0, 0.0)?;
        let outgoing = points("o", 0.0, 0.0)?;
        let closed = value["c"]
            .as_bool()
            .ok_or("Lottie path lacks a closed flag")?;
        if vertices.len() < 2
            || incoming.len() != vertices.len()
            || outgoing.len() != vertices.len()
        {
            return Err("inconsistent Lottie Bezier path".into());
        }
        Ok(Self {
            vertices,
            incoming,
            outgoing,
            closed,
        })
    }

    fn write(&self, path: &mut String, [x, y]: [f64; 2]) {
        write!(
            path,
            "M{} {}",
            self.vertices[0][0] - x,
            self.vertices[0][1] - y
        )
        .unwrap();
        for step in 1..self.vertices.len() + usize::from(self.closed) {
            let a = step - 1;
            let b = step % self.vertices.len();
            let [u, v] = self.vertices[a];
            let [p, q] = self.vertices[b];
            let [ou, ov] = self.outgoing[a];
            let [ip, iq] = self.incoming[b];
            if [ou, ov, ip, iq] == [0.0; 4] {
                write!(path, " L{} {}", p - x, q - y).unwrap();
            } else {
                write!(
                    path,
                    " C{} {} {} {} {} {}",
                    u + ou - x,
                    v + ov - y,
                    p + ip - x,
                    q + iq - y,
                    p - x,
                    q - y
                )
                .unwrap();
            }
        }
        if self.closed {
            path.push_str(" Z ");
        }
    }
}

fn components<const N: usize>(value: &Value, label: &str) -> Result<[f64; N], String> {
    let mut out = [0.0; N];
    if N == 1 && value.is_number() {
        out[0] = number(value, label)?;
    } else {
        let values = array(value, label)?;
        if values.len() < N || values.len() > 4 {
            return Err(format!("invalid number of Lottie components for {label}"));
        }
        for (dest, value) in out.iter_mut().zip(values) {
            *dest = number(value, label)?;
        }
    }
    Ok(out)
}

fn dimension(value: &Value) -> Result<u32, String> {
    value
        .as_u64()
        .filter(|w| (1..=u64::from(super::MAX_DIMENSION)).contains(w))
        .map(|n| n as u32)
        .ok_or_else(|| "invalid Lottie dimension".into())
}

fn name(value: &Value, fallback: &str) -> String {
    clean_name(value["nm"].as_str().unwrap_or_default(), fallback)
}

fn number(value: &Value, label: &str) -> Result<f64, String> {
    value
        .as_f64()
        .filter(|x| x.is_finite() && x.abs() <= 1e7)
        .ok_or_else(|| format!("invalid or extreme Lottie {label}"))
}

fn array<'a>(value: &'a Value, what: &str) -> Result<&'a [Value], String> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| format!("Lottie {what} must be an array"))
}

fn limit_structure(bytes: &[u8]) -> Result<(), String> {
    let mut strings = false;
    let mut escaped = false;
    let mut depth = 0u32;
    let mut tokens = 0u32;
    for &byte in bytes {
        if strings {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                strings = false;
            }
            continue;
        }
        match byte {
            b'"' => strings = true,
            b'{' | b'[' => {
                depth += 1;
                tokens += 1;
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            b',' | b':' => tokens += 1,
            _ => {}
        }
        if depth > 64 || tokens > 500_000 {
            return Err("Lottie JSON exceeds nesting or object size limits".into());
        }
    }
    Ok(())
}
