use std::collections::HashSet;

use roxmltree::{Node, ParsingOptions};

use super::{Document, FillRule, Layer, Shape, valid_layer_id};

mod path;

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_NODES: u32 = 20_000;
const MAX_DEPTH: usize = 64;

impl Document {
    /// Imports supported SVG geometry as editable layers in SVG paint order.
    pub fn from_svg(source: &str) -> Result<Self, String> {
        if source.len() > MAX_BYTES {
            return Err(format!("SVG exceeds the {MAX_BYTES} byte input limit"));
        }
        let xml = roxmltree::Document::parse_with_options(
            source,
            ParsingOptions {
                allow_dtd: false,
                nodes_limit: MAX_NODES,
                ..ParsingOptions::default()
            },
        )
        .map_err(|error| format!("invalid SVG XML: {error}"))?;
        for node in xml.descendants() {
            if node.is_pi() {
                return Err("SVG processing instructions are unsupported".into());
            }
        }
        let root = xml.root_element();
        let namespace = root.tag_name().namespace();
        if root.tag_name().name() != "svg" || !matches!(namespace, Some(SVG_NS) | None) {
            return Err("expected an <svg> root element".into());
        }
        let view_box = root.attribute("viewBox").map(parse_view_box).transpose()?;
        let width = dimension(root, "width", view_box.map(|view| view[2]))?;
        let height = dimension(root, "height", view_box.map(|view| view[3]))?;
        let transform = viewport_transform(root, view_box, width, height)?;
        let mut document = Self::new(width, height)?;
        let mut importer = Importer {
            namespace,
            document: &mut document,
            ids: HashSet::new(),
            reserved_ids: xml
                .descendants()
                .filter(|node| node.is_element())
                .filter_map(|node| node.attribute("id").filter(|id| valid_layer_id(id)))
                .collect(),
            next_id: 1,
        };
        importer.visit(root, &Paint::default(), transform, None, 0)?;
        document.validate()?;
        Ok(document)
    }
}

struct Importer<'a, 'input> {
    namespace: Option<&'input str>,
    document: &'a mut Document,
    ids: HashSet<String>,
    reserved_ids: HashSet<&'input str>,
    next_id: usize,
}

impl<'input> Importer<'_, 'input> {
    fn visit(
        &mut self,
        node: Node<'input, '_>,
        inherited: &Paint,
        parent_transform: Transform,
        group_id: Option<&str>,
        depth: usize,
    ) -> Result<(), String> {
        let tag = node.tag_name().name();
        let result = self.visit_inner(node, inherited, parent_transform, group_id, depth);
        result.map_err(|error| {
            if depth == 0 || !error.starts_with("at <") {
                let row = node.document().text_pos_at(node.range().start).row;
                format!("at <{tag}> on line {row}: {error}")
            } else {
                error
            }
        })
    }

    fn visit_inner(
        &mut self,
        node: Node<'input, '_>,
        inherited: &Paint,
        parent_transform: Transform,
        group_id: Option<&str>,
        depth: usize,
    ) -> Result<(), String> {
        if depth > MAX_DEPTH {
            return Err(format!(
                "SVG nesting exceeds the depth limit of {MAX_DEPTH}"
            ));
        }
        if node.tag_name().namespace() != self.namespace {
            return Err("foreign XML elements are unsupported".into());
        }
        let tag = node.tag_name().name();
        match tag {
            "svg" if depth == 0 => {}
            "title" | "desc" => {
                if node.children().any(|child| child.is_element()) {
                    return Err("embedded markup in SVG descriptions is unsupported".into());
                }
                return Ok(());
            }
            "g" | "rect" | "circle" | "ellipse" | "path" | "line" | "polyline" | "polygon" => {}
            _ => return Err(format!("unsupported SVG element <{tag}>")),
        }
        validate_attributes(node, tag)?;
        let paint = Paint::for_node(node, inherited)?;
        let transform = match node.attribute("transform") {
            Some(value) => parent_transform.compose(parse_transform(value)?)?,
            None => parent_transform,
        };
        if matches!(tag, "svg" | "g") {
            if paint.opacity != 1.0 {
                return Err("opacity on SVG groups or the viewport is unsupported".into());
            }
            let id = if tag == "g" && graphic_children(node).count() == 1 {
                node.attribute("id")
                    .filter(|id| valid_layer_id(id))
                    .or(group_id)
            } else {
                None
            };
            for child in graphic_children(node) {
                self.visit(child, &paint, transform, id, depth + 1)?;
            }
        } else {
            if graphic_children(node).next().is_some() {
                return Err("nested graphics or animation inside a shape are unsupported".into());
            }
            let id = self.layer_id(node.attribute("id"), group_id);
            let layer = to_layer(
                node,
                id,
                &paint,
                transform,
                (self.document.width, self.document.height),
            )?;
            layer.validate()?;
            self.document.layers.push(layer);
        }
        for description in node.children().filter(|child| {
            child.is_element() && matches!(child.tag_name().name(), "title" | "desc")
        }) {
            self.visit(description, &paint, transform, None, depth + 1)?;
        }
        Ok(())
    }

    fn layer_id(&mut self, explicit: Option<&str>, group_id: Option<&str>) -> String {
        if let Some(id) = explicit.or(group_id).filter(|id| valid_layer_id(id))
            && self.ids.insert(id.to_owned())
        {
            return id.to_owned();
        }
        loop {
            let generated = format!("layer-{}", self.next_id);
            self.next_id += 1;
            if !self.reserved_ids.contains(generated.as_str()) && self.ids.insert(generated.clone())
            {
                return generated;
            }
        }
    }
}

fn graphic_children<'a, 'input>(node: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children()
        .filter(|child| child.is_element() && !matches!(child.tag_name().name(), "title" | "desc"))
}

fn validate_attributes(node: Node<'_, '_>, tag: &str) -> Result<(), String> {
    let geometry = match tag {
        "svg" => &[
            "width",
            "height",
            "viewBox",
            "preserveAspectRatio",
            "version",
        ][..],
        "g" => &[],
        "rect" => &["x", "y", "width", "height", "rx", "ry"],
        "circle" => &["cx", "cy", "r"],
        "ellipse" => &["cx", "cy", "rx", "ry"],
        "path" => &["d"],
        "line" => &["x1", "y1", "x2", "y2"],
        "polyline" | "polygon" => &["points"],
        _ => unreachable!(),
    };
    for attribute in node.attributes() {
        let name = attribute.name();
        if attribute.namespace().is_some()
            || !(geometry.contains(&name)
                || PRESENTATION.contains(&name)
                || matches!(name, "id" | "style")
                || (name == "transform" && tag != "svg")
                || name.starts_with("data-"))
        {
            return Err(format!("unsupported SVG attribute {name:?}"));
        }
    }
    Ok(())
}

fn finite_number(value: &str) -> Result<f64, String> {
    // Unlike Rust floats, SVG numbers cannot contain non-finite values.
    match value.parse::<f64>() {
        Ok(number) if number.is_finite() => Ok(number),
        _ => Err(format!("expected a finite SVG number, got {value:?}")),
    }
}

fn length(value: &str) -> Result<f64, String> {
    let value = value.trim();
    finite_number(value.strip_suffix("px").unwrap_or(value))
}

fn numbers(value: &str) -> Result<Vec<f64>, String> {
    let mut result = Vec::new();
    for part in value.split(',') {
        let mut words = part.split_ascii_whitespace().peekable();
        if words.peek().is_none() {
            return Err("empty value in SVG number list".into());
        }
        for word in words {
            result.push(finite_number(word)?);
            if result.len() > 6 {
                return Err("too many values in SVG number list".into());
            }
        }
    }
    Ok(result)
}

fn parse_view_box(value: &str) -> Result<[f64; 4], String> {
    let view: [f64; 4] = numbers(value)?
        .try_into()
        .map_err(|_| "viewBox requires four numbers")?;
    if view[2] <= 0.0 || view[3] <= 0.0 {
        return Err("viewBox dimensions must be positive".into());
    }
    Ok(view)
}

fn dimension(node: Node<'_, '_>, key: &str, fallback: Option<f64>) -> Result<u32, String> {
    let value = node.attribute(key).map(length).transpose()?.or(fallback);
    match value {
        Some(value) if value.fract() == 0.0 && (1.0..=f64::from(u32::MAX)).contains(&value) => {
            Ok(value as u32)
        }
        _ => Err(format!(
            "SVG {key} must be a positive whole number of pixels"
        )),
    }
}

#[derive(Clone, Copy)]
struct Transform {
    x: f64,
    y: f64,
    sx: f64,
    sy: f64,
}

impl Transform {
    const IDENTITY: Self = Self {
        x: 0.0,
        y: 0.0,
        sx: 1.0,
        sy: 1.0,
    };

    fn checked(self) -> Result<Self, String> {
        if ![self.x, self.y, self.sx, self.sy]
            .into_iter()
            .all(f64::is_finite)
            || self.sx <= 0.0
            || self.sy <= 0.0
        {
            return Err("SVG transforms require finite coordinates and positive scales".into());
        }
        Ok(self)
    }

    fn compose(self, local: Self) -> Result<Self, String> {
        Self {
            x: self.x + self.sx * local.x,
            y: self.y + self.sy * local.y,
            sx: self.sx * local.sx,
            sy: self.sy * local.sy,
        }
        .checked()
    }
}

fn viewport_transform(
    node: Node<'_, '_>,
    view_box: Option<[f64; 4]>,
    width: u32,
    height: u32,
) -> Result<Transform, String> {
    let aspect = node.attribute("preserveAspectRatio").map(str::trim);
    if !matches!(aspect, None | Some("none" | "xMidYMid" | "xMidYMid meet")) {
        return Err("unsupported SVG preserveAspectRatio value".into());
    }
    let Some([min_x, min_y, view_width, view_height]) = view_box else {
        return Ok(Transform::IDENTITY);
    };
    let (width, height) = (f64::from(width), f64::from(height));
    let (sx, sy) = (width / view_width, height / view_height);
    let (sx, sy, inset_x, inset_y) = if aspect == Some("none") || sx == sy {
        (sx, sy, 0.0, 0.0)
    } else {
        let scale = sx.min(sy);
        (
            scale,
            scale,
            (width - scale * view_width) / 2.0,
            (height - scale * view_height) / 2.0,
        )
    };
    Transform {
        x: inset_x - min_x * sx,
        y: inset_y - min_y * sy,
        sx,
        sy,
    }
    .checked()
}

fn parse_transform(mut input: &str) -> Result<Transform, String> {
    let mut transform = Transform::IDENTITY;
    loop {
        let (name, rest) = input
            .trim_start()
            .split_once('(')
            .ok_or("expected an SVG transform function")?;
        let (arguments, rest) = rest.split_once(')').ok_or("unclosed SVG transform")?;
        let args = numbers(arguments)?;
        let local = match (name.trim_end(), args.as_slice()) {
            ("translate", [x]) => Transform {
                x: *x,
                ..Transform::IDENTITY
            },
            ("translate", [x, y]) => Transform {
                x: *x,
                y: *y,
                ..Transform::IDENTITY
            },
            ("scale", [scale]) => Transform {
                sx: *scale,
                sy: *scale,
                ..Transform::IDENTITY
            },
            ("scale", [sx, sy]) => Transform {
                sx: *sx,
                sy: *sy,
                ..Transform::IDENTITY
            },
            ("matrix", [sx, 0.0, 0.0, sy, x, y]) => Transform {
                x: *x,
                y: *y,
                sx: *sx,
                sy: *sy,
            },
            _ => return Err(format!("unsupported SVG transform {:?}", name.trim_end())),
        };
        transform = transform.compose(local.checked()?)?;
        let remaining = rest.trim_start();
        if remaining.is_empty() {
            return Ok(transform);
        }
        input = remaining.strip_prefix(',').unwrap_or(remaining);
    }
}

const PRESENTATION: [&str; 7] = [
    "fill",
    "fill-rule",
    "stroke",
    "stroke-width",
    "opacity",
    "visibility",
    "display",
];

struct Paint {
    fill: String,
    fill_rule: FillRule,
    stroke: String,
    stroke_width: f64,
    opacity: f64,
    visible: bool,
    displayed: bool,
}

impl Default for Paint {
    fn default() -> Self {
        Self {
            fill: super::default_fill(),
            fill_rule: FillRule::default(),
            stroke: super::default_stroke(),
            stroke_width: super::default_stroke_width(),
            opacity: 1.0,
            visible: true,
            displayed: true,
        }
    }
}

impl Paint {
    fn for_node(node: Node<'_, '_>, parent: &Self) -> Result<Self, String> {
        let mut values = PRESENTATION.map(|name| node.attribute(name));
        if let Some(style) = node.attribute("style") {
            for declaration in style
                .split(';')
                .map(str::trim)
                .filter(|part| !part.is_empty())
            {
                let (name, value) = declaration
                    .split_once(':')
                    .ok_or("invalid SVG style declaration")?;
                let index = PRESENTATION
                    .iter()
                    .position(|property| *property == name.trim())
                    .ok_or_else(|| format!("unsupported SVG style property {:?}", name.trim()))?;
                values[index] = Some(value);
            }
        }
        let [
            fill,
            fill_rule,
            stroke,
            stroke_width,
            opacity,
            visibility,
            display,
        ] = values.map(|value| value.map(str::trim));
        let paint = Self {
            fill: match fill {
                None | Some("inherit") => parent.fill.clone(),
                Some(value) => color(value)?,
            },
            fill_rule: match fill_rule {
                None | Some("inherit") => parent.fill_rule,
                Some("nonzero") => FillRule::Nonzero,
                Some("evenodd") => FillRule::Evenodd,
                Some(value) => return Err(format!("unsupported SVG fill-rule {value:?}")),
            },
            stroke: match stroke {
                None | Some("inherit") => parent.stroke.clone(),
                Some(value) => color(value)?,
            },
            stroke_width: match stroke_width {
                None | Some("inherit") => parent.stroke_width,
                Some(value) => length(value)?,
            },
            opacity: match opacity {
                None => 1.0,
                Some(value) => opacity_value(value)?,
            },
            visible: match visibility {
                None | Some("inherit") => parent.visible,
                Some("visible") => true,
                Some("hidden" | "collapse") => false,
                Some(value) => return Err(format!("unsupported SVG visibility {value:?}")),
            },
            displayed: parent.displayed
                && match display {
                    None | Some("inline" | "block" | "inherit") => true,
                    Some("none") => false,
                    Some(value) => return Err(format!("unsupported SVG display {value:?}")),
                },
        };
        if paint.stroke_width < 0.0 {
            return Err("SVG stroke-width cannot be negative".into());
        }
        Ok(paint)
    }
}

fn opacity_value(value: &str) -> Result<f64, String> {
    let number = match value.strip_suffix('%') {
        Some(value) => finite_number(value)? / 100.0,
        None => finite_number(value)?,
    };
    Ok(number.clamp(0.0, 1.0))
}

fn color(value: &str) -> Result<String, String> {
    if value.strip_prefix('#').is_some_and(|hex| {
        matches!(hex.len(), 3 | 6) && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
    }) {
        return Ok(value.to_owned());
    }
    let normalized = match value.to_ascii_lowercase().as_str() {
        "none" => "none",
        "black" => "#000000",
        "silver" => "#c0c0c0",
        "gray" | "grey" => "#808080",
        "white" => "#ffffff",
        "maroon" => "#800000",
        "red" => "#ff0000",
        "purple" => "#800080",
        "fuchsia" | "magenta" => "#ff00ff",
        "green" => "#008000",
        "lime" => "#00ff00",
        "olive" => "#808000",
        "yellow" => "#ffff00",
        "navy" => "#000080",
        "blue" => "#0000ff",
        "teal" => "#008080",
        "aqua" | "cyan" => "#00ffff",
        "orange" => "#ffa500",
        _ => return Err(format!("unsupported SVG paint {value:?}")),
    };
    Ok(normalized.to_owned())
}

fn to_layer(
    node: Node<'_, '_>,
    id: String,
    paint: &Paint,
    transform: Transform,
    viewport: (u32, u32),
) -> Result<Layer, String> {
    let get = |name| node.attribute(name).map(length).transpose();
    let required = |name| get(name)?.ok_or_else(|| format!("missing SVG attribute {name:?}"));
    let zero = |name| Ok::<_, String>(get(name)?.unwrap_or(0.0));
    let mut d = None;
    let (kind, x, y, width, height) = match node.tag_name().name() {
        "rect" => {
            if zero("rx")? != 0.0 || zero("ry")? != 0.0 {
                return Err("rounded SVG rectangles are unsupported".into());
            }
            (
                Shape::Rectangle,
                zero("x")?,
                zero("y")?,
                required("width")?,
                required("height")?,
            )
        }
        tag @ ("circle" | "ellipse") => {
            let (rx, ry) = if tag == "circle" {
                let r = required("r")?;
                (r, r)
            } else {
                (required("rx")?, required("ry")?)
            };
            (
                Shape::Ellipse,
                zero("cx")? - rx,
                zero("cy")? - ry,
                2.0 * rx,
                2.0 * ry,
            )
        }
        tag @ ("path" | "line" | "polyline" | "polygon") => {
            d = Some(match tag {
                "path" => path::parse(node.attribute("d").ok_or("missing SVG path data")?)?,
                "line" => path::line([zero("x1")?, zero("y1")?], [zero("x2")?, zero("y2")?])?,
                _ => path::point_list(
                    node.attribute("points").ok_or("missing SVG points list")?,
                    tag == "polygon",
                )?,
            });
            (
                Shape::Path,
                0.0,
                0.0,
                f64::from(viewport.0),
                f64::from(viewport.1),
            )
        }
        _ => unreachable!(),
    };
    let stroke = if paint.stroke_width == 0.0 {
        "none"
    } else {
        &paint.stroke
    };
    let stroke_width = if stroke == "none" {
        super::default_stroke_width()
    } else if matches!(kind, Shape::Path) {
        paint.stroke_width
    } else if transform.sx == transform.sy {
        paint.stroke_width * transform.sx
    } else {
        return Err(
            "nonuniform SVG scaling of a stroked rectangle or ellipse is unsupported".into(),
        );
    };
    Ok(Layer {
        kind,
        id,
        x: transform.x + transform.sx * x,
        y: transform.y + transform.sy * y,
        width: transform.sx * width,
        height: transform.sy * height,
        fill: paint.fill.clone(),
        fill_rule: paint.fill_rule,
        stroke: stroke.to_owned(),
        stroke_width,
        d,
        view_width: matches!(kind, Shape::Path).then_some(width),
        view_height: matches!(kind, Shape::Path).then_some(height),
        transform: None,
        opacity: paint.opacity,
        visible: paint.visible && paint.displayed,
        locked: false,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{json, to_value};

    use super::*;

    #[test]
    fn imports_reference_shapes_as_editable_layers_in_paint_order() {
        let document = Document::from_svg(
            r##"<?xml version="1.0"?>
            <svg xmlns="http://www.w3.org/2000/svg" width="192" height="96" viewBox="0 0 192 96">
              <title>Sample</title>
              <g id="Layer_1" data-name="Artwork">
                <rect x="8.25" y="6.75" width="24.5" height="15.25" fill="#23ab02"/>
                <circle id="circle" cx="40" cy="48" r="20" fill="#ff6535"/>
                <g id="outside"><ellipse cx="4" cy="13" rx="8" ry="6" fill="#cc22aa"/></g>
              </g>
              <rect id="layer-1" width="1" height="1"/>
            </svg>"##,
        )
        .unwrap();
        let state = to_value(&document).unwrap();
        assert_eq!(state["selection"], json!(null));
        assert_eq!(state["layers"][0]["id"], "layer-2");
        assert_eq!(state["layers"][0]["x"], 8.25);
        assert_eq!(state["layers"][1]["id"], "circle");
        assert_eq!(state["layers"][1]["kind"], "ellipse");
        assert_eq!(state["layers"][1]["width"], 40.0);
        assert_eq!(state["layers"][2]["id"], "outside");
        assert_eq!(state["layers"][2]["x"], -4.0);
        assert_eq!(state["layers"][3]["id"], "layer-1");
        assert_eq!(state["layers"][3]["fill"], "#000000");
        let round_trip = Document::from_svg(&document.svg().unwrap()).unwrap();
        assert_eq!(to_value(round_trip).unwrap(), state);
    }

    #[test]
    fn accepts_view_box_translation_and_inherited_paint() {
        let imported = Document::from_svg(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100px" height="60"
                    viewBox="10 20 50 30">
              <g fill="#123" transform="translate(3 4) scale(2)" stroke="#abc">
                <g visibility="hidden">
                  <rect width="1" height="1"/>
                  <rect id="tile" x="5" y="9" width="10" height="8" visibility="visible"
                        style="stroke-width: 2px; fill: red; opacity: 75%"/>
                </g>
              </g>
            </svg>"##,
        )
        .unwrap();
        let state = to_value(&imported).unwrap();
        assert_eq!(state["layers"][0]["visible"], false);
        let tile = &state["layers"][1];
        assert_eq!(tile["x"], 6.0);
        assert_eq!(tile["y"], 4.0);
        assert_eq!(tile["width"], 40.0);
        assert_eq!(tile["height"], 32.0);
        assert_eq!(tile["fill"], "#ff0000");
        assert_eq!(tile["stroke"], "#abc");
        assert_eq!(tile["stroke_width"], 8.0);
        assert_eq!(tile["opacity"], 0.75);
        assert_eq!(tile["visible"], true);
    }

    #[test]
    fn preserves_scaled_and_stroked_compound_paths_and_allows_anchor_edits() {
        let mut original = Document::new(96, 64).unwrap();
        original
            .edit(&[
                json!({"op": "create", "kind": "path", "id": "logo", "x": 7, "y": -1,
                    "width": 48, "height": 32, "d": "M0 0 L32 0 L32 24 Z M5 4 L24 4 L24 18 Z",
                    "fill": "#135", "stroke": "#ace", "stroke_width": 2.5, "fill_rule": "evenodd"}),
                json!({"op": "set", "id": "logo", "width": 72, "height": 16}),
            ])
            .unwrap();
        let svg = original.svg().unwrap();
        let mut imported = Document::from_svg(&svg).unwrap();
        assert_eq!(imported.svg().unwrap(), svg);
        assert_eq!(
            imported.points("logo").unwrap(),
            original.points("logo").unwrap()
        );
        imported
            .edit(&[
                json!({"op": "move_point", "id": "logo", "segment": 2, "point": 0, "x": 30, "y": 12}),
                json!({"op": "set", "id": "logo", "fill_rule": "nonzero"}),
            ])
            .unwrap();
        let changed = imported.svg().unwrap();
        assert!(changed.contains("L30 12"));
        assert!(!changed.contains("fill-rule"));
    }

    #[test]
    fn imports_line_polyline_and_polygon_as_editable_paths() {
        let mut document = Document::from_svg(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="64">
              <g fill="#123" stroke="#ace" stroke-width="2">
                <line id="axis" x2="27px" y2="24" transform="translate(2 3) scale(2 1)"/>
                <polyline id="open" points="1,2 16,22 24,6"/>
                <polygon id="closed" points="4,8 20,18 33,12" fill-rule="evenodd"/>
              </g>
            </svg>"##,
        )
        .unwrap();
        let before = to_value(&document).unwrap();
        assert_eq!(before["layers"][0]["kind"], "path");
        assert_eq!(before["layers"][0]["d"], "M 0 0 L 27 24");
        assert_eq!(before["layers"][0]["stroke_width"], 2.0);
        assert_eq!(before["layers"][1]["d"], "M 1 2 L 16 22 L 24 6");
        assert_eq!(before["layers"][2]["d"], "M 4 8 L 20 18 L 33 12 Z");
        assert_eq!(before["layers"][2]["fill_rule"], "evenodd");
        document
            .edit(&[
                json!({"op":"move_point", "id":"closed", "segment":2, "point":0, "x":34, "y":11}),
            ])
            .unwrap();
        let svg = document.svg().unwrap();
        assert!(svg.contains("M 4 8 L 20 18 L 34 11 Z"));
        assert!(svg.contains("transform=\"translate(2 3) scale(2 1)\""));
        assert_eq!(Document::from_svg(&svg).unwrap().svg().unwrap(), svg);
    }

    #[test]
    fn rejects_unsupported_visual_features_and_malformed_input() {
        for (source, expected) in [
            ("<svg width='5' height='6'><rect></svg>", "invalid SVG XML"),
            (
                "<!DOCTYPE svg><svg width='5' height='6'/>",
                "invalid SVG XML",
            ),
            (
                "<?xml-stylesheet href='colours.css'?><svg width='5' height='6'/>",
                "processing instructions",
            ),
            (
                "<svg width='5' height='6'><image href='art.png'/></svg>",
                "unsupported SVG element",
            ),
            (
                "<svg width='5' height='6'><rect width='3' height='4' rx='1'/></svg>",
                "rounded",
            ),
            (
                "<svg width='5' height='6'><path d='M1 2 L2 3' style='filter: url(#effect)'/></svg>",
                "unsupported SVG style property",
            ),
            (
                "<svg width='5' height='6'><path d='M1 2 L2 3' fill='url(#gradient)'/></svg>",
                "unsupported SVG paint",
            ),
            (
                "<svg width='5' height='6'><path d='M1 2 L2 3' transform='rotate(30)'/></svg>",
                "unsupported SVG transform",
            ),
            (
                "<svg width='5' height='6'><path d='M1 2 L2 3' transform='scale(-1)'/></svg>",
                "positive scales",
            ),
            (
                "<svg width='5' height='6'><g opacity='.5'><path d='M1 2 L2 3'/></g></svg>",
                "opacity on SVG groups",
            ),
            (
                "<svg width='5' height='6'><path d='M1 2 A3 4 5 0 0 6 7'/></svg>",
                "unsupported SVG elliptical arc",
            ),
            (
                "<svg width='5' height='6'><path d='M1 2 L2 3'><animate/></path></svg>",
                "animation",
            ),
            (
                "<svg width='5' height='6'><rect width='3' height='4' transform='scale(2 3)' stroke='red'/></svg>",
                "nonuniform SVG scaling",
            ),
        ] {
            let error = Document::from_svg(source).unwrap_err();
            assert!(error.contains(expected), "{source}: {error}");
        }
        let deep = format!(
            "<svg width='5' height='6'>{}{}</svg>",
            "<g>".repeat(MAX_DEPTH + 1),
            "</g>".repeat(MAX_DEPTH + 1)
        );
        assert!(
            Document::from_svg(&deep)
                .unwrap_err()
                .contains("depth limit")
        );
        assert!(
            Document::from_svg(&" ".repeat(MAX_BYTES + 1))
                .unwrap_err()
                .contains("byte input limit")
        );
    }
}
