use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::{
    Artboard, Blend, Bounds, Document, Layer, Shape,
    groups::{Hierarchy, Matrix, Node},
};

use super::{
    COORDINATE_LIMIT, MAX_DEPTH, MAX_NODES, SketchDesignReport, package::Output, stable_id,
};

struct Export<'a> {
    doc: &'a Document,
    tree: Hierarchy<'a>,
    output: Output,
    images: BTreeSet<String>,
    report: SketchDesignReport,
}

pub(super) fn prepare(doc: &Document) -> Result<(Output, SketchDesignReport), String> {
    if doc.has_draw_envelopes() {
        return Err("Expand Draw envelopes before exporting to Sketch".into());
    }
    if doc.has_ink() {
        return prepare(&doc.project_ink()?);
    }
    doc.validate()?;
    if doc.layers.len() + doc.groups.len() > MAX_NODES {
        return Err("Canvas project exceeds the Sketch artwork limit".into());
    }
    let mut writer = Export {
        doc,
        tree: Hierarchy::new(doc)?,
        output: Output::default(),
        images: BTreeSet::new(),
        report: SketchDesignReport {
            pages: 1,
            ..Default::default()
        },
    };
    diagnostics(doc, &mut writer.report);
    if !doc.board_color_modes.is_empty() {
        writer.report.warn(
            "Artboard color-mode assignments are omitted; the project-wide color mode is used",
        );
    }
    let boards = doc.artboards();
    if doc.layers.len() + doc.groups.len() + boards.len() > MAX_NODES {
        return Err("Canvas artwork and artboards exceed the Sketch output node limit".into());
    }
    writer.report.name = boards
        .first()
        .map_or("Canvas design", |board| board.name.as_str())
        .to_owned();
    let page_id = stable_id("page", &writer.report.name);
    let file_id = stable_id("file", &writer.report.name);
    let mut page_nodes = Vec::new();
    let mut assignments: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for id in writer.tree.roots(doc)? {
        let bounds = doc.bounds(id)?;
        if let Some(board) = find_board(&boards, id, &bounds, &mut writer.report) {
            assignments.entry(&board.id).or_default().push(id);
        } else if let Some(node) = writer.node(id, Matrix::IDENTITY, [0.0, 0.0], None, 0)? {
            page_nodes.push(node);
        }
    }
    let mut artboards = BTreeMap::new();
    for board in boards.iter() {
        if !bounded(&[board.x, board.y, board.width, board.height]) {
            return Err(format!(
                "artboard {:?} exceeds the Sketch coordinate range",
                board.name
            ));
        }
        let id = stable_id("artboard", &board.id);
        let [x, y] = [board.x, board.y];
        let roots = assignments.remove(board.id.as_str()).unwrap_or_default();
        let mut background = transparent();
        let mut nodes = Vec::new();
        for root in roots {
            if board
                .id
                .strip_prefix("skboard-")
                .is_some_and(|uuid| root == format!("sk-{uuid}"))
                && let Node::Group(index) = writer.tree.nodes[root]
            {
                let group = &doc.groups[index];
                let artboard_origin = Matrix([1.0, 0.0, 0.0, 1.0, x, y]);
                let standard_clip = group.clip.as_ref().is_some_and(|id| {
                    id == &format!("{root}-mask")
                        && matches!(writer.tree.nodes[id.as_str()], Node::Layer(index)
                        if plain_artboard_rect(&doc.layers[index], board))
                });
                if group.transform == artboard_origin
                    && standard_clip
                    && group.opacity == 1.0
                    && group.visible
                    && group.blend == Blend::PassThrough
                {
                    let synthetic = format!("{root}-background");
                    for member in &group.members {
                        if group.clip.as_ref() == Some(member) {
                            continue;
                        }
                        if member == &synthetic
                            && let Node::Layer(index) = writer.tree.nodes[member.as_str()]
                        {
                            let layer = &doc.layers[index];
                            if layer.fill != "none" && plain_artboard_rect(layer, board) {
                                background = color(&layer.fill, layer.opacity)?;
                                continue;
                            }
                        }
                        if let Some(node) = writer.node(member, group.transform, [x, y], None, 0)? {
                            nodes.push(node);
                        }
                    }
                    continue;
                }
                writer
                    .report
                    .warn("Modified Sketch artboards use the saved Canvas viewport for clipping");
            }
            if let Some(node) = writer.node(root, Matrix::IDENTITY, [x, y], None, 0)? {
                nodes.push(node);
            }
        }
        let mut item = record(
            "artboard",
            &id,
            &board.name,
            [x, y, board.width, board.height],
        );
        item["layers"] = json!(nodes);
        item["hasBackgroundColor"] = json!(true);
        item["backgroundColor"] = background;
        item["includeBackgroundColorInExport"] = json!(true);
        item["clipsContent"] = json!(true);
        item["isLocked"] = json!(board.locked);
        page_nodes.push(item);
        artboards.insert(id, json!({"name":board.name}));
        writer.report.artboards += 1;
    }
    if writer.report.shapes + writer.report.texts + writer.report.images == 0
        && writer.report.warnings.is_empty()
        && boards.is_empty()
    {
        return Err("there is no Canvas artwork to export as Sketch".into());
    }
    let page_path = format!("pages/{page_id}");
    let mut page = record("page", &page_id, &writer.report.name, [0.0; 4]);
    page["layers"] = json!(page_nodes);
    writer.output.json("document.json".into(), &json!({
        "_class":"document","do_objectID":file_id,"name":writer.report.name,
        "pages":[{"_class":"MSJSONFileReference","_ref_class":"MSImmutablePage","_ref":page_path}]
    }))?;
    writer.output.json("meta.json".into(), &json!({
        "version":136,"compatibilityVersion":99,"appVersion":"96.1","app":"com.bohemiancoding.sketch3",
        "pagesAndArtboards":{page_id:{"name":writer.report.name,"artboards":artboards}}
    }))?;
    writer.output.json("user.json".into(), &json!({}))?;
    writer.output.json(format!("{page_path}.json"), &page)?;
    Ok((writer.output, writer.report))
}

fn diagnostics(doc: &Document, report: &mut SketchDesignReport) {
    if doc.has_canvas_components() || doc.symbols.is_some() {
        report.warn("Canvas components and symbols became independent editable artwork");
    }
    if !doc.interactions.is_empty() {
        report.warn("Canvas prototype links were omitted");
    }
    if !doc.color_tokens.is_empty() {
        report.warn("Canvas palette modes and token links were replaced by current paint values");
    }
    if doc.has_draw_compounds() {
        report.warn("Draw compound relationships were omitted");
    }
    if doc.timeline.is_some() || doc.captions.is_some() {
        report.warn("Canvas timing metadata was omitted");
    }
    if doc.publication.is_some()
        || doc.docs.is_some()
        || doc.audio.is_some()
        || doc.sculpt.is_some()
        || doc.sketch.is_some()
        || doc.stencil.is_some()
    {
        report.warn("Other workspace content was omitted from the Sketch design");
    }
}

fn find_board<'a>(
    boards: &'a [Artboard],
    root: &str,
    bounds: &Bounds,
    report: &mut SketchDesignReport,
) -> Option<&'a Artboard> {
    if let Some(uuid) = root.strip_prefix("sk-")
        && let Some(board) = boards
            .iter()
            .find(|board| board.id.strip_prefix("skboard-") == Some(uuid))
    {
        return Some(board);
    }
    let right = bounds.x + bounds.width;
    let bottom = bounds.y + bounds.height;
    let intersects = |board: &&Artboard| {
        bounds.x < board.x + board.width
            && right > board.x
            && bounds.y < board.y + board.height
            && bottom > board.y
    };
    let mut matched = boards.iter().filter(intersects);
    let one = matched.next()?;
    if matched.next().is_some() {
        report.warn("Artwork overlapping several Canvas artboards was written as page artwork");
        return None;
    }
    if bounds.x < one.x
        || bounds.y < one.y
        || right > one.x + one.width
        || bottom > one.y + one.height
    {
        report.warn("Artwork crossing a Canvas artboard edge is clipped by the Sketch artboard");
    }
    Some(one)
}

fn plain_artboard_rect(layer: &Layer, board: &Artboard) -> bool {
    matches!(layer.kind, Shape::Rectangle)
        && layer.x == 0.0
        && layer.y == 0.0
        && layer.width == board.width
        && layer.height == board.height
        && layer.transform.is_none()
        && layer.visible
        && layer.gradient.is_none()
        && layer.pattern.is_none()
        && layer.effects.is_empty()
        && layer.stroke == "none"
        && layer.blend == Blend::Normal
}

impl Export<'_> {
    fn node(
        &mut self,
        id: &str,
        parent: Matrix,
        origin: [f64; 2],
        masked: Option<&str>,
        depth: usize,
    ) -> Result<Option<Value>, String> {
        if depth >= MAX_DEPTH {
            return Err("Canvas groups exceed the Sketch nesting limit".into());
        }
        if masked == Some(id) {
            return Ok(None);
        }
        let uuid = stable_id("node", id);
        match self.tree.nodes[id] {
            Node::Group(index) => {
                let group = &self.doc.groups[index];
                if group.frame.is_some() {
                    self.report
                        .warn("Canvas automatic layouts became fixed Sketch groups");
                }
                if group.clip.is_some() {
                    self.report
                        .warn("Canvas clip masks outside imported artboards were omitted");
                }
                if !group.effects.is_empty() {
                    self.report
                        .warn("Canvas gradients, patterns and effects were omitted");
                }
                if !matches!(group.blend, Blend::PassThrough | Blend::Normal) {
                    self.report
                        .warn("Canvas group blend modes were simplified to normal");
                }
                let transform = parent.compose(group.transform)?;
                let bounds = self.doc.bounds(id)?;
                let anchor = [bounds.x, bounds.y];
                let mut members = Vec::new();
                for child in &group.members {
                    if let Some(node) =
                        self.node(child, transform, anchor, group.clip.as_deref(), depth + 1)?
                    {
                        members.push(node);
                    }
                }
                if members.is_empty() {
                    return Ok(None);
                }
                let mut result = record(
                    "group",
                    &uuid,
                    group.name.as_deref().unwrap_or(id),
                    [
                        bounds.x - origin[0],
                        bounds.y - origin[1],
                        bounds.width,
                        bounds.height,
                    ],
                );
                result["layers"] = json!(members);
                result["style"] = style(group.opacity, "none", "none", 1.0)?;
                result["isVisible"] = json!(group.visible);
                self.report.groups += 1;
                Ok(Some(result))
            }
            Node::Layer(index) => {
                let layer = &self.doc.layers[index];
                self.leaf(layer, &uuid, parent, origin)
            }
        }
    }

    fn leaf(
        &mut self,
        layer: &Layer,
        uuid: &str,
        parent: Matrix,
        origin: [f64; 2],
    ) -> Result<Option<Value>, String> {
        let name = layer.name.as_deref().unwrap_or(&layer.id);
        if layer.guide {
            self.report.warn("Canvas guide layers were omitted");
            return Ok(None);
        }
        if layer.gradient.is_some() || layer.pattern.is_some() || !layer.effects.is_empty() {
            self.report
                .warn("Canvas gradients, patterns and effects were omitted");
        }
        if layer.blend != Blend::Normal {
            self.report
                .warn("Canvas layer blend modes were simplified to normal");
        }
        if !layer.stroke_style.is_default() && layer.stroke != "none" {
            self.report
                .warn("Canvas border settings use a centered Sketch stroke");
        }
        let matrix = parent.compose(layer.transform.unwrap_or(Matrix::IDENTITY))?;
        let Some(Pose {
            frame,
            rotation,
            flipped,
            scales,
        }) = geometry(layer, matrix, origin)
        else {
            self.report.warn(format!(
                "Canvas layer {name:?} with skewed or excessive geometry was omitted"
            ));
            return Ok(None);
        };
        if layer.stroke != "none" && (scales[0] - scales[1]).abs() > 1e-8 {
            self.report
                .warn("Anisotropic Canvas border scaling was simplified");
        }
        let stroke_width = layer.stroke_width * scales[0];
        let mut result = record(
            match layer.kind {
                Shape::Rectangle => "rectangle",
                Shape::Ellipse => "oval",
                Shape::Path => "shapePath",
                Shape::Raster => "bitmap",
            },
            uuid,
            name,
            frame,
        );
        result["rotation"] = json!(rotation);
        result["isFlippedVertical"] = json!(flipped);
        result["isVisible"] = json!(layer.visible);
        result["isLocked"] = json!(layer.locked || layer.track_locked);
        result["style"] = style(layer.opacity, &layer.fill, &layer.stroke, stroke_width)?;
        if let Some(text) = &layer.typography {
            if text.component_path_bound() {
                self.report
                    .warn("Canvas path-bound text became an editable vector outline");
            } else {
                result["_class"] = json!("text");
                if !matches!(text.family.as_str(), "DejaVu Sans" | "DejaVuSans")
                    || text.style != "Book" && text.style != "Regular"
                {
                    self.report.warn(
                        "Sketch uses an installed text font; embedded Canvas fonts were omitted",
                    );
                }
                if text.text.contains('\n') || text.leading != 1.2 {
                    self.report.warn("Canvas text uses Sketch paragraph layout");
                }
                if (scales[0] - scales[1]).abs() > 1e-8 {
                    self.report
                        .warn("Anisotropic Canvas text scaling was simplified");
                }
                let paint = if layer.fill == "none" {
                    transparent()
                } else {
                    color(&layer.fill, 1.0)?
                };
                let settings = serde_json::to_value(text).map_err(|error| error.to_string())?;
                if settings.get("axes").is_some() {
                    self.report
                        .warn("Canvas variable font axes were omitted from Sketch text");
                }
                let alignment = match settings["align"].as_str() {
                    Some("right") => 1,
                    Some("center") => 2,
                    _ => 0,
                };
                let attrs = json!({
                    "MSAttributedStringFontAttribute":{"_class":"fontDescriptor","attributes":{"name":text.family,"size":text.size*scales[1]}},
                    "MSAttributedStringColorAttribute":paint,"kerning":text.tracking*scales[0],
                    "paragraphStyle":{"_class":"paragraphStyle","alignment":alignment}
                });
                result["attributedString"] = json!({"_class":"attributedString","string":text.component_text(),
                    "attributes":[{"_class":"stringAttribute","location":0,"length":text.text.encode_utf16().count(),"attributes":attrs}]});
                result["style"]["textStyle"] =
                    json!({"_class":"textStyle","encodedAttributes":attrs});
                result["textBehaviour"] = json!(0);
                self.report.texts += 1;
                return Ok(Some(result));
            }
        }
        match layer.kind {
            Shape::Path => {
                let Some((points, closed)) = path(layer) else {
                    self.report.warn(format!(
                        "Canvas multi-contour or excessive path {name:?} was omitted"
                    ));
                    return Ok(None);
                };
                result["points"] = json!(points);
                result["isClosed"] = json!(closed);
                self.report.shapes += 1;
            }
            Shape::Raster => {
                let raster = layer
                    .raster
                    .as_ref()
                    .ok_or("missing Canvas raster record")?;
                if raster.sequence.is_some()
                    || raster.mask.is_some()
                    || self.doc.is_smart_layer(&layer.id)
                {
                    self.report.warn("Canvas raster sequences, masks and Smart Object editing links were omitted");
                }
                let file = format!("images/{}.png", raster.asset);
                if self.images.insert(file.clone()) {
                    let bytes = self
                        .doc
                        .asset_png(&raster.asset)
                        .ok_or("missing Canvas raster pixels")?;
                    self.output.put(file.clone(), bytes.to_vec())?;
                }
                result["image"] =
                    json!({"_class":"MSJSONFileReference","_ref_class":"MSImageData","_ref":file});
                self.report.images += 1;
            }
            _ => self.report.shapes += 1,
        }
        Ok(Some(result))
    }
}

fn bounded(values: &[f64]) -> bool {
    values
        .iter()
        .all(|num| num.is_finite() && num.abs() <= COORDINATE_LIMIT)
}

struct Pose {
    frame: [f64; 4],
    rotation: f64,
    flipped: bool,
    scales: [f64; 2],
}

fn geometry(layer: &Layer, matrix: Matrix, origin: [f64; 2]) -> Option<Pose> {
    let [a, b, c, d, e, f] = matrix.0;
    let sx = a.hypot(b);
    let sy = c.hypot(d);
    if ((a / sx) * (c / sy) + (b / sx) * (d / sy)).abs() > 1e-8 {
        return None;
    }
    let [x, y] = [layer.x + layer.width * 0.5, layer.y + layer.height * 0.5];
    let [w, h] = [layer.width * sx, layer.height * sy];
    let frame = [
        a * x + c * y + e - origin[0] - w * 0.5,
        b * x + d * y + f - origin[1] - h * 0.5,
        w,
        h,
    ];
    bounded(&frame).then_some(Pose {
        frame,
        rotation: -b.atan2(a).to_degrees(),
        flipped: a * d - b * c < 0.0,
        scales: [sx, sy],
    })
}

fn record(kind: &str, id: &str, name: &str, [x, y, width, height]: [f64; 4]) -> Value {
    json!({
        "_class":kind,"do_objectID":id,"name":name,"frame":{"_class":"rect","x":x,"y":y,"width":width,"height":height},
        "isVisible":true,"isLocked":false
    })
}

fn color(hex: &str, alpha: f64) -> Result<Value, String> {
    let digits = hex
        .strip_prefix('#')
        .ok_or("unsupported Canvas solid paint")?;
    let padded;
    let digits = if digits.len() == 3 {
        padded = digits.chars().flat_map(|ch| [ch, ch]).collect::<String>();
        &padded
    } else {
        digits
    };
    if digits.len() != 6 || !digits.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("unsupported Canvas solid paint".into());
    }
    let mut values = [0.0; 3];
    for (offset, value) in values.iter_mut().enumerate() {
        *value = f64::from(
            u8::from_str_radix(&digits[offset * 2..offset * 2 + 2], 16)
                .map_err(|_| "invalid Canvas solid paint")?,
        ) / 255.0;
    }
    Ok(json!({"_class":"color","red":values[0],"green":values[1],"blue":values[2],"alpha":alpha}))
}

fn transparent() -> Value {
    json!({"_class":"color","red":0,"green":0,"blue":0,"alpha":0})
}

fn style(opacity: f64, fill: &str, stroke: &str, width: f64) -> Result<Value, String> {
    let fills = if fill == "none" {
        vec![]
    } else {
        vec![json!({"_class":"fill","isEnabled":true,"fillType":0,"color":color(fill,1.0)?})]
    };
    let borders = if stroke == "none" {
        vec![]
    } else {
        vec![
            json!({"_class":"border","isEnabled":true,"fillType":0,"position":0,"thickness":width,"color":color(stroke,1.0)?}),
        ]
    };
    Ok(
        json!({"_class":"style","contextSettings":{"_class":"graphicsContextSettings","opacity":opacity,"blendMode":0},"fills":fills,"borders":borders}),
    )
}

struct Point {
    xy: [f64; 2],
    out: Option<[f64; 2]>,
    incoming: Option<[f64; 2]>,
}

fn path(layer: &Layer) -> Option<(Vec<Value>, bool)> {
    let (width, height) = (layer.view_width?, layer.view_height?);
    let segments = layer.d.as_ref()?.segments();
    if segments.len() > 4096 {
        return None;
    }
    let mut closed = false;
    let mut points: Vec<Point> = Vec::new();
    // Sketch has one contour for each path. Without a stroke, several closed
    // contours become one that goes along a seam to the next contour and back.
    let mut starts: Vec<[f64; 2]> = Vec::new();
    for segment in segments {
        let pairs = &segment.coordinates;
        let at = |i: usize| [pairs[i].value / width, pairs[i + 1].value / height];
        let make = |xy, incoming| Point {
            xy,
            out: None,
            incoming,
        };
        match segment.command {
            b'M' if points.is_empty() => {
                starts.push(at(0));
                points.push(make(at(0), None));
            }
            b'M' if closed && layer.stroke == "none" => {
                let start = *starts.last()?;
                if points.last()?.xy != start {
                    points.push(make(start, None));
                }
                starts.push(at(0));
                points.push(make(at(0), None));
                closed = false;
            }
            b'L' if !closed => points.push(make(at(0), None)),
            b'C' if !closed => {
                points.last_mut()?.out = Some(at(0));
                points.push(make(at(4), Some(at(2))));
            }
            b'Q' if !closed => {
                let from = points.last_mut()?;
                let q = at(0);
                let to = at(2);
                let convert = |point: [f64; 2]| {
                    std::array::from_fn(|i| point[i] + (q[i] - point[i]) * 2.0 / 3.0)
                };
                from.out = Some(convert(from.xy));
                points.push(make(to, Some(convert(to))));
            }
            b'Z' if !closed => closed = true,
            _ => return None,
        }
    }
    if starts.len() > 1 {
        if !closed {
            return None;
        }
        for start in starts.into_iter().rev() {
            if points.last()?.xy != start {
                points.push(Point {
                    xy: start,
                    out: None,
                    incoming: None,
                });
            }
        }
    }
    if closed && points.len() > 2 && points.first()?.xy == points.last()?.xy {
        let duplicate = points.pop()?;
        points.first_mut()?.incoming = duplicate.incoming;
    }
    if points.len() < 2
        || points.iter().any(|p| {
            [Some(p.xy), p.out, p.incoming]
                .into_iter()
                .flatten()
                .flatten()
                .any(|value| !value.is_finite() || value.abs() > 100.0)
        })
    {
        return None;
    }
    let pair = |[x, y]: [f64; 2]| format!("{{{x}, {y}}}");
    Some((points.into_iter().map(|p| json!({
        "_class":"curvePoint","point":pair(p.xy),"curveFrom":pair(p.out.unwrap_or(p.xy)),
        "curveTo":pair(p.incoming.unwrap_or(p.xy)),"hasCurveFrom":p.out.is_some(),"hasCurveTo":p.incoming.is_some(),
        "curveMode":if p.out.is_some() || p.incoming.is_some() {2} else {1},"cornerRadius":0
    })).collect(),closed))
}
