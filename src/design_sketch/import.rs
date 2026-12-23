use std::{collections::BTreeSet, fmt::Write, sync::OnceLock};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{
    Artboard, Blend, Document, Layer,
    groups::{Group, Matrix},
    raster::Placement,
};

use super::{
    COORDINATE_LIMIT, MAX_DEPTH, MAX_NODES, MAX_PAGES, PreparedSketchDesign, SketchDesignReport,
    label,
    package::{Package, safe_path},
};

#[derive(Deserialize)]
struct Design {
    #[serde(rename = "_class")]
    kind: String,
    #[serde(default)]
    name: String,
    pages: Vec<PageRef>,
}

#[derive(Deserialize)]
struct PageRef {
    #[serde(rename = "_ref")]
    path: String,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
struct Frame {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl Frame {
    fn check(self) -> Result<Self, String> {
        if [self.x, self.y, self.width, self.height]
            .into_iter()
            .any(|v| !v.is_finite() || v.abs() > COORDINATE_LIMIT)
            || self.width < 0.0
            || self.height < 0.0
        {
            return Err("Sketch geometry is out of range".into());
        }
        Ok(self)
    }

    fn matrix(self, node: &Record) -> Result<Matrix, String> {
        let angle = -node.number("rotation", 0.0)?.to_radians();
        let (s, c) = angle.sin_cos();
        let flips = ["isFlippedHorizontal", "isFlippedVertical"]
            .map(|key| if node.flag(key) { -1.0 } else { 1.0 });
        let [a, b, g, d] = [c * flips[0], s * flips[0], -s * flips[1], c * flips[1]];
        let [x, y] = [self.width * 0.5, self.height * 0.5];
        Ok(Matrix([
            a,
            b,
            g,
            d,
            self.x + x - a * x - g * y,
            self.y + y - b * x - d * y,
        ]))
    }
}

#[derive(Deserialize)]
struct Record {
    #[serde(rename = "_class")]
    kind: String,
    #[serde(rename = "do_objectID")]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    frame: Frame,
    #[serde(default)]
    layers: Vec<Record>,
    #[serde(flatten)]
    fields: Map<String, Value>,
}

impl Record {
    fn value(&self, key: &str) -> &Value {
        self.fields.get(key).unwrap_or(&Value::Null)
    }

    fn flag(&self, key: &str) -> bool {
        self.value(key) == true
    }

    fn number(&self, key: &str, default: f64) -> Result<f64, String> {
        if self.value(key).is_null() {
            return Ok(default);
        }
        self.value(key)
            .as_f64()
            .filter(|n| n.is_finite() && n.abs() <= COORDINATE_LIMIT)
            .ok_or_else(|| format!("invalid Sketch {key} on {:?}", self.name))
    }

    fn warn_about_features(&self, style: &Value, report: &mut SketchDesignReport) {
        let list = |value: &Value| {
            value
                .as_array()
                .is_some_and(|rows| rows.iter().any(enabled))
        };
        if list(&style["shadows"])
            || list(&style["innerShadows"])
            || style["blur"]["isEnabled"] == true
            || style["contextSettings"]["blendMode"]
                .as_u64()
                .is_some_and(|mode| mode != 0)
        {
            report.warn("Sketch effects and non-normal blend modes were omitted");
        }
        if self.flag("hasClippingMask") || self.flag("shouldBreakMaskChain") {
            report.warn("Sketch layer masks were omitted");
        }
        if ["fixedRadius", "cornerRadius"]
            .iter()
            .any(|key| self.value(key).as_f64().is_some_and(|n| n != 0.0))
        {
            report.warn("Rounded Sketch rectangles became square");
        }
        if self.value("layout").is_object()
            || self
                .value("groupLayout")
                .get("_class")
                .and_then(Value::as_str)
                .is_some_and(|class| class != "MSImmutableFreeformGroupLayout")
        {
            report.warn("Sketch layout constraints became fixed coordinates");
        }
        if self.value("flow").is_object() {
            report.warn("Sketch prototype links were omitted");
        }
    }
}

pub(super) fn read(bytes: &[u8]) -> Result<PreparedSketchDesign, String> {
    let mut zip = Package::open(bytes)?;
    let meta: Value = zip.json("meta.json")?;
    if !meta["version"]
        .as_u64()
        .is_some_and(|version| (1..=999).contains(&version))
    {
        return Err("expected a modern Sketch ZIP with a numeric format version".into());
    }
    let design: Design = zip.json("document.json")?;
    if design.kind != "document" || design.pages.is_empty() || design.pages.len() > MAX_PAGES {
        return Err(format!("Sketch requires one to {MAX_PAGES} pages"));
    }
    let mut build = Build {
        doc: Document::new(960, 540)?,
        report: SketchDesignReport {
            name: label(&design.name, "Sketch design")?,
            pages: design.pages.len(),
            ..Default::default()
        },
        ids: BTreeSet::new(),
        nodes: 0,
        font: None,
        work: 0,
    };
    build.doc.artboards = Some(Vec::new());
    if design.pages.len() > 1 {
        build
            .report
            .warn("Sketch pages were arranged vertically on one Canvas");
    }
    let mut page_bottom = 0.0;
    for (page_index, reference) in design.pages.into_iter().enumerate() {
        let path = reference.path;
        let part = path
            .strip_prefix("pages/")
            .ok_or("Sketch page reference must use the pages directory")?;
        let page_id = part.strip_suffix(".json").unwrap_or(part);
        let expected = canonical_id(page_id)?;
        if !safe_path(&path) {
            return Err("invalid Sketch page path".into());
        }
        let page: Record = zip.json(&format!("pages/{page_id}.json"))?;
        if page.kind != "page"
            || canonical_id(&page.id)? != expected
            || !build.ids.insert(expected.clone())
        {
            return Err("invalid or duplicate Sketch page identity".into());
        }
        if page_index == 0 && design.name.trim().is_empty() {
            build.report.name = label(&page.name, "Sketch design")?;
        }
        let top = page
            .layers
            .iter()
            .map(|node| node.frame.y)
            .reduce(f64::min)
            .unwrap_or(0.0);
        let offset = if page_index == 0 {
            0.0
        } else {
            page_bottom + 64.0 - top
        };
        let mut roots = Vec::new();
        let before_boards = build.report.artboards;
        for node in &page.layers {
            if let Some(root) = build.node(&mut zip, node, offset, &Value::Null, false, 0)? {
                roots.push(root);
            }
        }
        let mut extents: Option<[f64; 4]> = None;
        for root in &roots {
            let bounds = build.doc.bounds(root)?;
            let [x, y, w, h] = [bounds.x, bounds.y, bounds.width, bounds.height];
            extents = Some(match extents {
                None => [x, y, x + w, y + h],
                Some([a, b, c, d]) => [a.min(x), b.min(y), c.max(x + w), d.max(y + h)],
            });
        }
        if let Some([x, y, right, bottom]) = extents {
            page_bottom = page_bottom.max(bottom);
            if before_boards == build.report.artboards {
                build.doc.add_board(Artboard {
                    id: format!("skpage-{expected}"),
                    name: label(&page.name, "Page")?,
                    x,
                    y,
                    width: (right - x).max(1.0),
                    height: (bottom - y).max(1.0),
                    locked: false,
                })?;
            }
        }
    }
    if build.doc.layers.is_empty() {
        return Err("Sketch file has no supported editable artwork".into());
    }
    if let Some(board) = build
        .doc
        .artboards
        .as_ref()
        .and_then(|boards| boards.first())
    {
        build.doc.width = board.width;
        build.doc.height = board.height;
    }
    build.doc.selection = None;
    build.doc.validate()?;
    Ok(PreparedSketchDesign {
        document: build.doc,
        report: build.report,
    })
}

fn canonical_id(id: &str) -> Result<String, String> {
    if id.len() != 36 {
        return Err("expected a Sketch UUID".into());
    }
    uuid::Uuid::parse_str(id)
        .map(|id| id.to_string())
        .map_err(|_| "invalid Sketch UUID".into())
}

struct Build {
    doc: Document,
    report: SketchDesignReport,
    ids: BTreeSet<String>,
    nodes: usize,
    font: Option<String>,
    work: usize,
}

impl Build {
    fn node(
        &mut self,
        zip: &mut Package<'_>,
        node: &Record,
        offset: f64,
        inherited: &Value,
        locked: bool,
        depth: usize,
    ) -> Result<Option<String>, String> {
        self.nodes += 1;
        if self.nodes > MAX_NODES || depth > MAX_DEPTH {
            return Err("Sketch node count or nesting limit exceeded".into());
        }
        let uuid = canonical_id(&node.id)?;
        if !self.ids.insert(uuid.clone()) {
            return Err(format!("duplicate Sketch layer identifier {uuid}"));
        }
        let id = format!("sk-{uuid}");
        let frame = Frame {
            y: node.frame.y + offset,
            ..node.frame
        }
        .check()?;
        let name = label(&node.name, &node.kind)?;
        let style = if inherited.is_object() {
            inherited
        } else {
            node.value("style")
        };
        let locked = locked || node.flag("isLocked");
        node.warn_about_features(style, &mut self.report);
        let visible = node.value("isVisible") != false;
        let layer_opacity = unit(&style["contextSettings"]["opacity"], 1.0)?;
        let transform = frame.matrix(node)?;
        if matches!(
            node.kind.as_str(),
            "artboard" | "group" | "shapeGroup" | "symbolMaster"
        ) {
            let is_board = node.kind == "artboard";
            let is_symbol = node.kind == "symbolMaster";
            if locked && !is_board {
                self.report
                    .warn("Locked Sketch groups protect their member layers in Canvas");
            }
            if is_symbol {
                self.report
                    .warn("Sketch symbol masters became ordinary editable groups");
            }
            if node.kind == "shapeGroup"
                && (node.layers.len() > 1
                    || node.layers.iter().any(|child| {
                        child
                            .value("booleanOperation")
                            .as_i64()
                            .is_some_and(|op| op >= 0)
                    }))
            {
                self.report
                    .warn("Sketch compound shapes became ordinary editable groups");
            }
            let mut members = Vec::new();
            let mut clip = None;
            if is_board {
                if depth == 0 {
                    self.doc.add_board(Artboard {
                        id: format!("skboard-{uuid}"),
                        name: name.clone(),
                        x: frame.x,
                        y: frame.y,
                        width: frame.width,
                        height: frame.height,
                        locked,
                    })?;
                    self.report.artboards += 1;
                } else {
                    self.report
                        .warn("Nested Sketch artboards became clipped groups");
                }
                if node.flag("hasBackgroundColor") {
                    let (fill, alpha) = paint_color(node.value("backgroundColor"))?;
                    let bg = format!("{id}-background");
                    if alpha > 0.0 {
                        self.doc.append(layer(
                            &bg,
                            "Artboard background",
                            "rectangle",
                            frame,
                            &fill,
                            "none",
                            1.0,
                            alpha,
                            true,
                            locked,
                        )?)?;
                        members.push(bg);
                    }
                }
                if node.value("clipsContent") != false {
                    let mask = format!("{id}-mask");
                    self.doc.append(layer(
                        &mask,
                        "Artboard clip",
                        "rectangle",
                        frame,
                        "none",
                        "none",
                        1.0,
                        1.0,
                        true,
                        true,
                    )?)?;
                    members.push(mask.clone());
                    clip = Some(mask);
                }
                if transform.0[..4] != [1.0, 0.0, 0.0, 1.0] {
                    self.report
                        .warn("A rotated Sketch artboard uses an axis-aligned Canvas viewport");
                }
            }
            for child in &node.layers {
                let fallback = if node.kind == "shapeGroup" {
                    style
                } else {
                    &Value::Null
                };
                if let Some(member) = self.node(zip, child, 0.0, fallback, locked, depth + 1)? {
                    members.push(member);
                }
            }
            if members.is_empty() {
                if !is_board {
                    self.report.warn("Empty Sketch groups were omitted");
                }
                return Ok(None);
            }
            self.doc.groups.push(Group {
                keyframes: Vec::new(),
                effects: Vec::new(),
                envelope: None,
                object_blend: None,
                id: id.clone(),
                members,
                transform,
                clip,
                name: Some(name),
                frame: None,
                frame_items: Default::default(),
                blend: if layer_opacity == 1.0 {
                    Blend::PassThrough
                } else {
                    Blend::Normal
                },
                opacity: layer_opacity,
                visible,
            });
            if !is_board {
                self.report.groups += 1;
            }
            return Ok(Some(id));
        }
        let (fill, fa, _) = paint(style, "fills", &mut self.report)?;
        let (stroke, sa, width) = paint(style, "borders", &mut self.report)?;
        let alpha = if stroke == "none" || fill == "none" {
            if fill == "none" { sa } else { fa }
        } else if fa == sa {
            fa
        } else {
            self.report
                .warn("Sketch fill and border transparency were simplified to one layer opacity");
            fa
        };
        let opacity = layer_opacity * alpha;
        match node.kind.as_str() {
            "rectangle" | "oval" | "shapePath" => {
                let kind = match node.kind.as_str() {
                    "rectangle" => "rectangle",
                    "oval" => "ellipse",
                    _ => "path",
                };
                let mut shape = layer(
                    &id, &name, kind, frame, &fill, &stroke, width, opacity, visible, locked,
                )?;
                if kind == "path" {
                    shape.d = Some(path(node, frame)?.try_into()?);
                    shape.view_width = Some(frame.width.max(1e-6));
                    shape.view_height = Some(frame.height.max(1e-6));
                }
                shape.transform = (transform != Matrix::IDENTITY).then_some(transform);
                self.doc.append(shape)?;
                self.report.shapes += 1;
            }
            "text" => {
                let text_alpha = self.text(node, &id, &name, frame, &fill)?;
                let text = self
                    .doc
                    .layers
                    .last_mut()
                    .ok_or("Sketch text insertion failed")?;
                text.opacity = text_alpha.map_or(opacity, |alpha| alpha * layer_opacity);
                text.visible = visible;
                text.locked = locked;
                text.transform = (transform != Matrix::IDENTITY).then_some(transform);
                if stroke != "none" {
                    self.report.warn("Sketch text borders were omitted");
                }
                self.report.texts += 1;
            }
            "bitmap" => {
                let image = node.value("image")["_ref"]
                    .as_str()
                    .ok_or("missing Sketch bitmap reference")?;
                if !image.starts_with("images/") || !safe_path(image) {
                    return Err("Sketch bitmap reference must identify an archive image".into());
                }
                let bytes = zip.read(image)?;
                let bitmap = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                    Placement::new(&bytes, &id, 0.0, 0.0)?
                } else if bytes.starts_with(&[0xff, 0xd8]) {
                    Placement::jpeg(&bytes, &id, 0.0, 0.0)?
                } else {
                    self.report
                        .warn("Sketch bitmap with an unsupported image encoding was omitted");
                    return Ok(None);
                };
                self.doc.apply_raster(bitmap)?;
                let layer = self
                    .doc
                    .layers
                    .last_mut()
                    .ok_or("Sketch image insertion failed")?;
                layer.width = frame.width.max(1e-6);
                layer.height = frame.height.max(1e-6);
                layer.name = Some(name);
                layer.opacity = opacity;
                layer.visible = visible;
                layer.locked = locked;
                layer.transform = (transform != Matrix::IDENTITY).then_some(transform);
                self.report.images += 1;
            }
            _ => {
                self.report.warn(format!(
                    "Unsupported Sketch layer type {:?} was omitted",
                    node.kind
                ));
                return Ok(None);
            }
        }
        Ok(Some(id))
    }

    fn text(
        &mut self,
        node: &Record,
        id: &str,
        name: &str,
        frame: Frame,
        fill: &str,
    ) -> Result<Option<f64>, String> {
        let attributed = node.value("attributedString");
        let raw = attributed["string"]
            .as_str()
            .ok_or("Sketch text has no string")?;
        let text = raw
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .replace('\t', "    ");
        if attributed["attributes"]
            .as_array()
            .is_some_and(|entries| entries.len() > 1)
        {
            self.report
                .warn("Sketch mixed text runs use the first run style");
        }
        if node
            .value("textBehaviour")
            .as_u64()
            .is_some_and(|mode| mode != 0)
        {
            self.report
                .warn("Fixed Sketch text boxes became editable point text");
        }
        if text.contains('\n') {
            self.report
                .warn("Sketch multiline text uses Canvas line layout");
        }
        if raw.contains('\t') {
            self.report.warn("Sketch text tabs became spaces");
        }
        let run = &attributed["attributes"][0]["attributes"];
        let style = &node.value("style")["textStyle"]["encodedAttributes"];
        let attr = |key| {
            if run[key].is_null() {
                &style[key]
            } else {
                &run[key]
            }
        };
        let font = &attr("MSAttributedStringFontAttribute")["attributes"];
        if font["name"]
            .as_str()
            .is_some_and(|name| !matches!(name, "DejaVuSans" | "DejaVu Sans" | "Deja Vu Sans"))
        {
            self.report
                .warn("Unavailable Sketch fonts use editable DejaVu Sans");
        }
        let text_fill = attr("MSAttributedStringColorAttribute");
        let paint = text_fill
            .is_object()
            .then(|| paint_color(text_fill))
            .transpose()?;
        let (fill, alpha) = match paint {
            Some((fill, alpha)) => (fill, Some(alpha)),
            None if fill == "none" => ("#000000".into(), None),
            None => (fill.into(), None),
        };
        if self.font.is_none() {
            static FONT: OnceLock<String> = OnceLock::new();
            self.font = Some(self.doc.font_assets.add_base64(FONT.get_or_init(|| {
                STANDARD.encode(include_bytes!("../docs/slides/fonts/DejaVuSans.ttf"))
            }))?);
        }
        let size = font["size"].as_f64().unwrap_or(16.0);
        let args = serde_json::from_value(json!({
            "id":id,"text":text,"font":self.font,"x":0,"y":0,"size":size,
            "fill":fill,"tracking":attr("kerning").as_f64().unwrap_or(0.0),
            "align":match attr("paragraphStyle")["alignment"].as_u64() { Some(1)=>"right",Some(2)=>"center",_=>"left" }
        })).map_err(|error| error.to_string())?;
        self.doc.add_text(args, &mut self.work)?;
        let layer = self
            .doc
            .layers
            .last_mut()
            .ok_or("Sketch text insertion failed")?;
        layer.name = Some(name.into());
        if frame.width == 0.0 {
            self.report
                .warn("Sketch zero-width text uses editable point geometry");
        }
        Ok(alpha)
    }
}

#[allow(clippy::too_many_arguments)]
fn layer(
    id: &str,
    name: &str,
    kind: &str,
    frame: Frame,
    fill: &str,
    stroke: &str,
    width: f64,
    opacity: f64,
    visible: bool,
    locked: bool,
) -> Result<Layer, String> {
    let mut value = json!({
        "id":id,"name":name,"kind":kind,"x":0,"y":0,"width":frame.width.max(1e-6),"height":frame.height.max(1e-6),
        "fill":fill,"stroke":stroke,"stroke_width":width.max(1e-6),"opacity":opacity,"visible":visible,"locked":locked
    });
    if kind == "path" {
        value["d"] = json!("M0 0 L0 0");
        value["view_width"] = value["width"].clone();
        value["view_height"] = value["height"].clone();
    }
    serde_json::from_value(value).map_err(|error| error.to_string())
}

fn enabled(paint: &Value) -> bool {
    paint["isEnabled"] != false
}

fn unit(value: &Value, default: f64) -> Result<f64, String> {
    if value.is_null() {
        return Ok(default);
    }
    value
        .as_f64()
        .filter(|n| (0.0..=1.0).contains(n))
        .ok_or_else(|| "Sketch paint channels must be in the unit interval".into())
}

fn paint_color(color: &Value) -> Result<(String, f64), String> {
    if !color.is_object() {
        return Err("missing Sketch solid paint color".into());
    }
    let [r, g, b] = ["red", "green", "blue"].map(|key| unit(&color[key], 0.0));
    let to_byte = |n: f64| (n * 255.0).round() as u8;
    let alpha = unit(&color["alpha"], 1.0)?;
    Ok((
        format!("#{:02x}{:02x}{:02x}", to_byte(r?), to_byte(g?), to_byte(b?)),
        alpha,
    ))
}

fn paint(
    style: &Value,
    key: &str,
    report: &mut SketchDesignReport,
) -> Result<(String, f64, f64), String> {
    let mut paints = style[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|value| enabled(value));
    let Some(value) = paints.next() else {
        return Ok(("none".into(), 1.0, 1.0));
    };
    if paints.next().is_some() {
        report.warn("Sketch multiple fills or borders use the first enabled paint");
    }
    if value["fillType"].as_u64().unwrap_or(0) != 0 {
        report.warn("Sketch gradient and pattern paints were omitted");
        return Ok(("none".into(), 1.0, 1.0));
    }
    if key == "borders"
        && (value["position"].as_u64().is_some_and(|mode| mode != 0)
            || style["borderOptions"]["dashPattern"]
                .as_array()
                .is_some_and(|dashes| !dashes.is_empty()))
    {
        report.warn("Sketch inside, outside or dashed borders became centered solid strokes");
    }
    let (fill, alpha) = paint_color(&value["color"])?;
    Ok((fill, alpha, value["thickness"].as_f64().unwrap_or(1.0)))
}

struct Point {
    at: [f64; 2],
    incoming: [f64; 2],
    outgoing: [f64; 2],
}

fn path(node: &Record, frame: Frame) -> Result<String, String> {
    let points = node
        .value("points")
        .as_array()
        .ok_or("Sketch path has no control points")?;
    if points.len() < 2 || points.len() > 4096 {
        return Err("Sketch path needs 2 to 4096 control points".into());
    }
    let point = |value: &Value| -> Result<[f64; 2], String> {
        let text = value
            .as_str()
            .and_then(|x| x.trim().strip_prefix('{'))
            .and_then(|x| x.strip_suffix('}'))
            .ok_or("invalid Sketch path point")?;
        let (x, y) = text
            .split_once(',')
            .ok_or("invalid Sketch path point pair")?;
        let coordinate = |val: &str| {
            val.trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && v.abs() <= 100.0)
                .ok_or("Sketch path coordinate exceeds normalized range")
        };
        Ok([coordinate(x)? * frame.width, coordinate(y)? * frame.height])
    };
    let points = points
        .iter()
        .map(|value| {
            let at = point(&value["point"])?;
            Ok::<_, String>(Point {
                at,
                incoming: if value["hasCurveTo"] == true {
                    point(&value["curveTo"])?
                } else {
                    at
                },
                outgoing: if value["hasCurveFrom"] == true {
                    point(&value["curveFrom"])?
                } else {
                    at
                },
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let first = &points[0];
    let mut out = format!("M{} {}", first.at[0], first.at[1]);
    let segment = |out: &mut String, a: &Point, b: &Point| {
        if a.outgoing == a.at && b.incoming == b.at {
            write!(out, " L{} {}", b.at[0], b.at[1]).unwrap();
        } else {
            write!(
                out,
                " C{} {} {} {} {} {}",
                a.outgoing[0], a.outgoing[1], b.incoming[0], b.incoming[1], b.at[0], b.at[1]
            )
            .unwrap();
        }
    };
    for pair in points.windows(2) {
        segment(&mut out, &pair[0], &pair[1]);
    }
    if node.flag("isClosed") {
        let last = points.last().expect("at least two points");
        if last.outgoing != last.at || first.incoming != first.at {
            segment(&mut out, last, first);
        }
        out.push_str(" Z");
    }
    Ok(out)
}
