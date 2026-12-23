use std::{
    collections::{BTreeMap, BTreeSet},
    sync::OnceLock,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    Artboard, Blend, Document, Layer, Typography,
    components::{ComponentEdit, ComponentInstance, Fields},
    frame::{Frame, FrameItem},
    groups::{Group, Hierarchy, Matrix, Node},
    prototype::{Action, Interaction, Trigger},
    valid_hex_paint,
};

use super::{
    MAX_DEPTH, MAX_PAGES, MAX_SHAPES, PenpotReport, ROOT, Rect, label, package::Package, tokens,
    valid_id,
};

#[derive(Deserialize)]
struct Manifest {
    #[serde(rename = "type")]
    kind: String,
    version: u32,
    files: Vec<File>,
    #[serde(default)]
    relations: Vec<Value>,
}

#[derive(Deserialize)]
struct File {
    id: String,
    name: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(rename = "type")]
    kind: String,
    parent_id: String,
    #[serde(flatten)]
    rect: Rect,
    #[serde(default)]
    shapes: Vec<String>,
    #[serde(default)]
    is_variant_container: bool,
    #[serde(default)]
    main_instance: bool,
    #[serde(default)]
    component_id: Option<String>,
    #[serde(default)]
    component_file: Option<String>,
    #[serde(default)]
    shape_ref: Option<String>,
    #[serde(flatten)]
    props: serde_json::Map<String, Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Master {
    id: String,
    name: String,
    main_instance_id: String,
    main_instance_page: String,
    variant_id: Option<String>,
    #[serde(default)]
    variant_properties: Vec<VariantProperty>,
}

#[derive(Deserialize)]
struct VariantProperty {
    name: String,
    value: String,
}

struct Scene {
    file: String,
    records: BTreeMap<String, Record>,
    pages: Vec<Page>,
    masters: Vec<Master>,
}

struct Page {
    id: String,
    roots: Vec<String>,
}

struct Build {
    doc: Document,
    report: PenpotReport,
    bindings: tokens::Bindings,
    roots: Vec<String>,
    nodes: BTreeMap<String, String>,
    source_backgrounds: BTreeMap<String, String>,
    boards: BTreeMap<String, String>,
    locked: Vec<String>,
    fallback_font: Option<String>,
    work: usize,
}

pub(super) fn parse(bytes: &[u8]) -> Result<(Document, PenpotReport), String> {
    let mut zip = Package::open(bytes)?;
    let manifest: Manifest = zip.json("manifest.json")?;
    if manifest.kind != "penpot/export-files" || manifest.version != 1 || manifest.files.len() != 1
    {
        return Err("expected a Penpot 2.x export with one design file".into());
    }
    let file = manifest.files.into_iter().next().unwrap();
    if !valid_id(&file.id) {
        return Err("invalid Penpot file UUID".into());
    }
    let prefix = format!("files/{}", file.id);
    let metadata: Value = zip.json(&format!("{prefix}.json"))?;
    if metadata["id"] != file.id || metadata["version"].as_u64().is_none() {
        return Err("Penpot file metadata does not match its manifest".into());
    }

    let mut report = PenpotReport {
        name: label(&file.name)?,
        source_file: Some(file.id.clone()),
        ..Default::default()
    };
    if !manifest.relations.is_empty() {
        report.warn("External Penpot library relationships were omitted");
    }
    if !zip.paths("objects/").is_empty() || !zip.paths(&format!("{prefix}/media/")).is_empty() {
        report.warn("Penpot media objects outside the editable vector subset were omitted");
    }
    let design = read_scene(&mut zip, file.id, &prefix, &mut report)?;
    let mut doc = Document::new(1024, 768)?;
    let tokens_path = format!("{prefix}/tokens.json");
    let bindings = if zip.has(&tokens_path) {
        tokens::import(&mut doc, &zip.json(&tokens_path)?, &mut report)?
    } else {
        tokens::Bindings::new()
    };
    let mut build = Build {
        doc,
        report,
        bindings,
        roots: Vec::new(),
        nodes: BTreeMap::new(),
        source_backgrounds: BTreeMap::new(),
        boards: BTreeMap::new(),
        locked: Vec::new(),
        fallback_font: None,
        work: 0,
    };
    let mut y_offset = 0.0;
    for page in &design.pages {
        let mut bottom = y_offset;
        for id in &page.roots {
            let rec = &design.records[id];
            if let Some(node) = build.add_tree(&design, id, y_offset, true, 0)? {
                build.roots.push(node);
            }
            bottom = bottom.max(rec.rect.bottom() + y_offset);
        }
        y_offset = bottom + 64.0;
    }
    build.link_components(&design)?;
    build.read_interactions(&design)?;
    build.doc.reorder_leaves(&build.roots)?;
    build.doc.reflow_frames(&mut build.work)?;
    for id in &build.locked {
        if let Some(layer) = build.doc.layers.iter_mut().find(|layer| &layer.id == id) {
            layer.locked = true;
        }
    }
    if let Some(board) = build
        .doc
        .artboards
        .as_ref()
        .and_then(|boards| boards.first())
    {
        build.doc.width = board.width;
        build.doc.height = board.height;
    } else if let Some(extent) = build
        .doc
        .layers
        .iter()
        .map(|layer| (layer.x + layer.width, layer.y + layer.height))
        .reduce(|a, b| (a.0.max(b.0), a.1.max(b.1)))
    {
        build.doc.width = extent.0.ceil().clamp(1.0, 1_000_000.0);
        build.doc.height = extent.1.ceil().clamp(1.0, 1_000_000.0);
    }
    build.doc.selection = None;
    build.doc.validate()?;
    build.report.shapes = build.doc.layers.len();
    Ok((build.doc, build.report))
}

fn read_scene(
    zip: &mut Package<'_>,
    file: String,
    prefix: &str,
    report: &mut PenpotReport,
) -> Result<Scene, String> {
    let path = format!("{prefix}/pages/");
    let pages = zip
        .paths(&path)
        .into_iter()
        .filter(|part| !part[path.len()..].contains('/'))
        .collect::<Vec<_>>();
    if pages.is_empty() || pages.len() > MAX_PAGES {
        return Err("Penpot page count is outside the supported limit".into());
    }
    report.pages = pages.len();
    if pages.len() > 1 {
        report.warn("Penpot pages were arranged vertically in Canvas shared coordinates");
    }
    let mut indexed = BTreeMap::new();
    let mut records = BTreeMap::new();
    for part in pages {
        let page: Value = zip.json(&part)?;
        let id = page["id"]
            .as_str()
            .filter(|id| valid_id(id))
            .ok_or("invalid Penpot page UUID")?;
        if part != format!("{path}{id}.json") {
            return Err("Penpot page UUID does not match its ZIP entry".into());
        }
        let index = page["index"]
            .as_u64()
            .ok_or("Penpot page has no valid index")?;
        if page["flows"]
            .as_array()
            .is_some_and(|flows| !flows.is_empty())
        {
            report.warn("Penpot prototype flow starting points were omitted");
        }
        let objects = format!("{path}{id}/");
        let root: Record = zip.json(&format!("{objects}{ROOT}.json"))?;
        if root.id != ROOT || root.parent_id != ROOT {
            return Err("invalid Penpot page root".into());
        }
        let mut local = BTreeMap::new();
        for part in zip.paths(&objects) {
            let record: Record = zip.json(&part)?;
            record.rect.checked()?;
            if record.id == ROOT {
                continue;
            }
            if !valid_id(&record.id) || part != format!("{objects}{}.json", record.id) {
                return Err("Penpot shape UUID does not match its ZIP entry".into());
            }
            local.insert(record.id.clone(), record);
        }
        if records.len() + local.len() > MAX_SHAPES {
            return Err("Penpot exceeds the editable shape limit".into());
        }
        let mut visited = BTreeSet::new();
        verify_tree(&root.shapes, ROOT, &local, &mut visited, 0)?;
        if visited.len() != local.len() {
            return Err("Penpot page contains unreachable shapes".into());
        }
        for (id, record) in local {
            if records.insert(id, record).is_some() {
                return Err("duplicate Penpot shape UUID across pages".into());
            }
        }
        if indexed
            .insert(
                index,
                Page {
                    id: id.into(),
                    roots: root.shapes.into_iter().rev().collect(),
                },
            )
            .is_some()
        {
            return Err("duplicate Penpot page index".into());
        }
    }
    let components = format!("{prefix}/components/");
    let masters = zip
        .paths(&components)
        .into_iter()
        .map(|path| {
            let master: Master = zip.json(&path)?;
            if !valid_id(&master.id) || path != format!("{components}{}.json", master.id) {
                return Err("Penpot component UUID does not match its ZIP entry".into());
            }
            Ok(master)
        })
        .collect::<Result<Vec<_>, String>>()?;
    if masters.len() > 128 {
        return Err("too many Penpot component sources".into());
    }
    Ok(Scene {
        file,
        records,
        pages: indexed.into_values().collect(),
        masters,
    })
}

fn verify_tree<'a>(
    children: &'a [String],
    parent: &str,
    records: &'a BTreeMap<String, Record>,
    visited: &mut BTreeSet<&'a str>,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("Penpot shape nesting limit exceeded".into());
    }
    for id in children {
        let record = records
            .get(id)
            .ok_or("Penpot parent references a missing child")?;
        if parent != record.parent_id || !visited.insert(id) {
            return Err("invalid, duplicate or cyclic Penpot child membership".into());
        }
        verify_tree(&record.shapes, id, records, visited, depth + 1)?;
    }
    Ok(())
}

impl Record {
    fn string(&self, key: &str) -> Option<&str> {
        self.props.get(key).and_then(Value::as_str)
    }

    fn boolean(&self, key: &str) -> bool {
        self.props
            .get(key)
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    fn value(&self, key: &str) -> &Value {
        self.props.get(key).unwrap_or(&Value::Null)
    }

    fn paint(&self, stroke: bool, report: &mut PenpotReport) -> String {
        let (rows, color, opacity) = if stroke {
            ("strokes", "strokeColor", "strokeOpacity")
        } else {
            ("fills", "fillColor", "fillOpacity")
        };
        let Some(rows) = self.value(rows).as_array().filter(|rows| !rows.is_empty()) else {
            return "none".into();
        };
        if rows.len() > 1 || rows[0][opacity].as_f64().is_some_and(|alpha| alpha != 1.0) {
            report.warn("Multiple paints and paint-level transparency were simplified");
        }
        if rows[0]
            .get(if stroke {
                "strokeColorGradient"
            } else {
                "fillColorGradient"
            })
            .is_some()
        {
            report.warn("Penpot gradients were omitted");
        }
        rows[0][color]
            .as_str()
            .filter(|value| valid_hex_paint(value))
            .unwrap_or("none")
            .to_owned()
    }

    fn opacity(&self) -> f64 {
        self.value("opacity").as_f64().unwrap_or(1.0)
    }

    fn layout_item(&self) -> Result<FrameItem, String> {
        let mut fields = json!({
            "absolute": self.boolean("layoutItemAbsolute"),
            "fill_width": self.string("layoutItemHSizing") == Some("fill"),
            "fill_height": self.string("layoutItemVSizing") == Some("fill")
        });
        for (foreign, native) in [
            ("layoutItemMinW", "min_width"),
            ("layoutItemMaxW", "max_width"),
            ("layoutItemMinH", "min_height"),
            ("layoutItemMaxH", "max_height"),
        ] {
            if let Some(value) = self.value(foreign).as_f64() {
                fields[native] = json!(value);
            }
        }
        serde_json::from_value(fields).map_err(|error| error.to_string())
    }

    fn warn_properties(&self, report: &mut PenpotReport) {
        if self
            .value("shadow")
            .as_array()
            .is_some_and(|rows| !rows.is_empty())
            || self.value("blur").is_object()
            || self
                .string("blendMode")
                .is_some_and(|blend| !matches!(blend, "normal" | "pass-through"))
        {
            report.warn("Penpot effects and blend modes were omitted");
        }
        if ["r1", "r2", "r3", "r4"]
            .iter()
            .any(|key| self.value(key).as_f64().is_some_and(|n| n != 0.0))
        {
            report.warn("Rounded Penpot corners became square");
        }
        if self.value("rotation").as_f64().is_some_and(|n| n != 0.0)
            || self.boolean("flipX")
            || self.boolean("flipY")
            || self.value("transform").as_object().is_some_and(|matrix| {
                ["a", "b", "c", "d", "e", "f"]
                    .into_iter()
                    .zip([1.0, 0.0, 0.0, 1.0, 0.0, 0.0])
                    .any(|(key, identity)| {
                        matrix
                            .get(key)
                            .and_then(Value::as_f64)
                            .is_some_and(|n| n != identity)
                    })
            })
        {
            report.warn(
                "Non-translation Penpot transforms were approximated by their stored geometry",
            );
        }
    }
}

impl Build {
    fn add_tree(
        &mut self,
        scene: &Scene,
        id: &str,
        y: f64,
        root: bool,
        depth: usize,
    ) -> Result<Option<String>, String> {
        let rec = &scene.records[id];
        let native = format!("shape-{id}");
        if rec.is_variant_container {
            if !root {
                return Err("nested Penpot variant containers are unsupported".into());
            }
            for child in rec.shapes.iter().rev() {
                if let Some(child) = self.add_tree(scene, child, y, true, depth + 1)? {
                    self.roots.push(child);
                }
            }
            return Ok(None);
        }
        if depth > MAX_DEPTH {
            return Err("Penpot shape nesting limit exceeded".into());
        }
        rec.warn_properties(&mut self.report);
        let rect = Rect {
            y: rec.rect.y + y,
            ..rec.rect
        }
        .checked()?;
        if matches!(rec.kind.as_str(), "frame" | "group") {
            let fixed =
                rec.kind == "frame" && rec.component_id.is_some() && rec.string("layout").is_none();
            let frame = if fixed {
                Some(serde_json::from_value(json!(rect)).map_err(|error| error.to_string())?)
            } else {
                self.frame(rec, rect)?
            };
            let mut members = Vec::new();
            let mut rules = BTreeMap::new();
            if rec.kind == "frame" {
                if rec.value("showContent") == false
                    && rec.shapes.iter().any(|id| {
                        let item = scene.records[id].rect;
                        item.x < rec.rect.x
                            || item.y < rec.rect.y
                            || item.right() > rec.rect.right() + 0.001
                            || item.bottom() > rec.rect.bottom() + 0.001
                    })
                {
                    self.report
                        .warn("Penpot frame overflow clipping was omitted");
                }
                let fill = rec.paint(false, &mut self.report);
                let stroke = rec.paint(true, &mut self.report);
                if fill != "none" || stroke != "none" || rec.shapes.is_empty() {
                    let background = format!("{native}-background");
                    self.add_primitive(
                        rec,
                        rect,
                        &background,
                        "rectangle",
                        None,
                        (&fill, &stroke),
                    )?;
                    self.source_backgrounds
                        .insert(id.to_owned(), background.clone());
                    if frame.is_some() {
                        rules.insert(background.clone(), absolute_item()?);
                    }
                    members.push(background);
                }
            }
            for child in rec.shapes.iter().rev() {
                if let Some(node) = self.add_tree(scene, child, y, false, depth + 1)? {
                    if frame.is_some() {
                        let rule = if fixed {
                            absolute_item()?
                        } else {
                            scene.records[child].layout_item()?
                        };
                        if rule != FrameItem::default() {
                            rules.insert(node.clone(), rule);
                        }
                    }
                    members.push(node);
                }
            }
            if members.is_empty() {
                self.report.warn("Empty Penpot groups were omitted");
                return Ok(None);
            }
            self.doc.groups.push(Group {
                keyframes: Vec::new(),
                effects: Vec::new(),
                envelope: None,
                object_blend: None,
                id: native.clone(),
                members,
                transform: Matrix::IDENTITY,
                clip: None,
                name: Some(label(&rec.name)?),
                frame,
                frame_items: rules,
                blend: Blend::PassThrough,
                opacity: rec.opacity(),
                visible: !rec.boolean("hidden"),
            });
            if root
                && rec.kind == "frame"
                && rec.component_id.is_none()
                && rect.width >= 1.0
                && rect.height >= 1.0
            {
                let board = format!("board-{id}");
                self.doc
                    .artboards
                    .get_or_insert_with(Vec::new)
                    .push(Artboard {
                        id: board.clone(),
                        name: label(&rec.name)?,
                        x: rect.x,
                        y: rect.y,
                        width: rect.width,
                        height: rect.height,
                        locked: rec.boolean("blocked"),
                    });
                self.boards.insert(id.to_owned(), board);
                self.report.boards += 1;
            }
        } else {
            let fill = rec.paint(false, &mut self.report);
            let stroke = rec.paint(true, &mut self.report);
            let (kind, path) = match rec.kind.as_str() {
                "rect" => ("rectangle", None),
                "circle" | "ellipse" => ("ellipse", None),
                "path" => ("path", Some(path_data(rec.value("content"), rect, y)?)),
                "text" => ("text", None),
                _ => {
                    self.report.warn(format!(
                        "Unsupported Penpot shape type {:?} was omitted",
                        rec.kind
                    ));
                    return Ok(None);
                }
            };
            self.add_primitive(rec, rect, &native, kind, path, (&fill, &stroke))?;
        }
        self.nodes.insert(id.to_owned(), native.clone());
        Ok(Some(native))
    }

    fn frame(&mut self, rec: &Record, rect: Rect) -> Result<Option<Frame>, String> {
        let Some(layout) = rec.string("layout") else {
            return Ok(None);
        };
        if layout != "flex" || !matches!(rec.string("layoutFlexDir"), Some("row" | "column")) {
            self.report
                .warn("Unsupported Penpot grids and reversed flex layouts retain fixed placement");
            return Ok(None);
        }
        let row = rec.string("layoutFlexDir") == Some("row");
        let justify = match rec.string("layoutJustifyContent") {
            Some("center") => "center",
            Some("end") => "end",
            Some("space-between") => "between",
            Some("space-around") => "around",
            Some("space-evenly") => "evenly",
            _ => "start",
        };
        let align = match rec.string("layoutAlignItems") {
            Some("center") => "center",
            Some("end") => "end",
            Some("stretch" | "baseline") => {
                self.report
                    .warn("Unsupported Penpot flex alignment became start alignment");
                "start"
            }
            _ => "start",
        };
        let gap = rec.value("layoutGap");
        let gap_value = |axis: &str| gap[axis].as_f64().unwrap_or(0.0);
        let padding = rec.value("layoutPadding");
        let frame = serde_json::from_value(json!({
            "x":rect.x,"y":rect.y,"width":rect.width,"height":rect.height,
            "direction":if row {"row"}else{"column"},
            "gap":gap_value(if row {"columnGap"} else {"rowGap"}),
            "line_gap":gap_value(if row {"rowGap"} else {"columnGap"}),
            "padding": (["p1","p2","p3","p4"].map(|key|padding[key].as_f64().unwrap_or(0.0))),
            "justify":justify,"align":align,"wrap":rec.string("layoutWrapType")==Some("wrap"),
            "lines":if rec.string("layoutAlignContent")==Some("space-between"){"between"}else{"packed"},
            "hug_width":rec.string("layoutItemHSizing")==Some("auto"),
            "hug_height":rec.string("layoutItemVSizing")==Some("auto"),
        })).map_err(|error| error.to_string())?;
        Ok(Some(frame))
    }

    fn add_primitive(
        &mut self,
        rec: &Record,
        rect: Rect,
        id: &str,
        kind: &str,
        path: Option<String>,
        paint: (&str, &str),
    ) -> Result<(), String> {
        let (fill, stroke) = paint;
        if kind == "text" {
            self.add_text(rec, rect, id, fill)?;
            if stroke != "none" {
                let layer = self
                    .doc
                    .layers
                    .last_mut()
                    .ok_or("missing imported text layer")?;
                layer.stroke = stroke.to_owned();
                layer.stroke_width = rec.value("strokes")[0]["strokeWidth"]
                    .as_f64()
                    .unwrap_or(1.0)
                    .max(1e-6);
            }
        } else {
            let mut fields = json!({
                "kind":kind,"id":id,"name":rec.name,"x":rect.x,"y":rect.y,
                "width":rect.width.max(1e-6),"height":rect.height.max(1e-6),
                "fill":fill,"stroke":stroke,"stroke_width":rec.value("strokes")[0]["strokeWidth"].as_f64().unwrap_or(1.0).max(1e-6),
                "opacity":rec.opacity(),"visible":!rec.boolean("hidden"),"locked":false
            });
            if let Some(path) = path {
                fields["d"] = json!(path);
                fields["view_width"] = fields["width"].clone();
                fields["view_height"] = fields["height"].clone();
            }
            let layer: Layer = serde_json::from_value(fields).map_err(|error| error.to_string())?;
            self.doc.append(layer)?;
        }
        if rec.value("strokes")[0]["strokeStyle"]
            .as_str()
            .is_some_and(|style| style != "solid")
            || rec.value("strokes")[0]["strokeAlignment"]
                .as_str()
                .is_some_and(|align| align != "center")
        {
            self.report.warn(
                "Penpot stroke pattern or placement was simplified to a solid centered stroke",
            );
        }
        tokens::bind(
            &mut self.doc,
            id,
            rec.value("appliedTokens"),
            &self.bindings,
            &mut self.report,
        )?;
        if rec.boolean("blocked") {
            self.locked.push(id.to_owned());
        }
        Ok(())
    }

    fn add_text(&mut self, rec: &Record, rect: Rect, id: &str, fill: &str) -> Result<(), String> {
        let content = rec.value("content");
        let paragraphs = content["children"][0]["children"]
            .as_array()
            .ok_or("invalid Penpot text content")?;
        let first = paragraphs.first().ok_or("empty Penpot text structure")?;
        let mut strings = Vec::new();
        for paragraph in paragraphs {
            let runs = paragraph["children"]
                .as_array()
                .ok_or("invalid Penpot text runs")?;
            if runs.len() != 1
                || [
                    "fontFamily",
                    "fontSize",
                    "fontWeight",
                    "fontStyle",
                    "lineHeight",
                    "letterSpacing",
                    "textAlign",
                    "fills",
                ]
                .into_iter()
                .any(|key| {
                    first[key] != paragraph[key]
                        || runs
                            .first()
                            .is_some_and(|run| !run[key].is_null() && run[key] != first[key])
                })
            {
                self.report
                    .warn("Mixed Penpot type styling uses the first paragraph style");
            }
            strings.push(
                runs.iter()
                    .map(|run| run["text"].as_str().unwrap_or(""))
                    .collect::<String>(),
            );
        }
        let font_name = first["fontFamily"].as_str().unwrap_or("DejaVu Sans");
        if font_name != "DejaVu Sans"
            || first["fontWeight"]
                .as_str()
                .is_some_and(|weight| weight != "400")
            || first["fontStyle"]
                .as_str()
                .is_some_and(|style| style != "normal")
        {
            self.report
                .warn("Unavailable or unsupported Penpot font faces use editable DejaVu Sans");
        }
        if rec
            .string("growType")
            .is_some_and(|value| value != "auto-width")
        {
            self.report
                .warn("Fixed Penpot text boxes became editable point text");
        }
        static FONT: OnceLock<String> = OnceLock::new();
        if self.fallback_font.is_none() {
            self.fallback_font = Some(self.doc.font_assets.add_base64(FONT.get_or_init(|| {
                STANDARD.encode(include_bytes!("../docs/slides/fonts/DejaVuSans.ttf"))
            }))?);
        }
        let font = self
            .fallback_font
            .as_ref()
            .expect("initialized fallback font");
        let setting = |key: &str, default| {
            first[key]
                .as_str()
                .and_then(|value| value.parse::<f64>().ok())
                .unwrap_or(default)
        };
        let fill = first["fills"][0]["fillColor"]
            .as_str()
            .filter(|color| valid_hex_paint(color))
            .unwrap_or(fill);
        let args = serde_json::from_value(json!({
            "id":id,"text":strings.join("\n"),"font":font,"x":rect.x,"y":rect.y,
            "size":setting("fontSize",16.0),"tracking":setting("letterSpacing",0.0),
            "leading":setting("lineHeight",1.2),"fill":fill,
            "align":match first["textAlign"].as_str(){Some("center")=>"center",Some("right")=>"right",_=>"left"}
        })).map_err(|error| error.to_string())?;
        self.doc.add_text(args, &mut self.work)?;
        let layer = self
            .doc
            .layers
            .last_mut()
            .ok_or("Penpot text insertion produced no layer")?;
        layer.name = Some(label(&rec.name)?);
        layer.opacity = rec.opacity();
        layer.visible = !rec.boolean("hidden");
        Ok(())
    }
}

fn absolute_item() -> Result<FrameItem, String> {
    serde_json::from_value(json!({"absolute":true})).map_err(|error| error.to_string())
}

fn path_data(value: &Value, rect: Rect, y_offset: f64) -> Result<String, String> {
    use std::fmt::Write;
    let rows = value.as_array().ok_or("invalid Penpot path data")?;
    if rows.len() > 32768 {
        return Err("Penpot path exceeds the segment limit".into());
    }
    let mut out = String::new();
    for row in rows {
        let params = &row["params"];
        let point = |x: &str, y: &str| -> Result<(f64, f64), String> {
            Ok((
                params[x].as_f64().ok_or("Penpot path has missing x")? - rect.x,
                params[y].as_f64().ok_or("Penpot path has missing y")? + y_offset - rect.y,
            ))
        };
        match row["command"].as_str() {
            Some("move-to" | "line-to") => {
                let (x, y) = point("x", "y")?;
                let cmd = if row["command"] == "move-to" {
                    'M'
                } else {
                    'L'
                };
                write!(out, "{cmd}{x},{y} ").unwrap();
            }
            Some("curve-to") => {
                let (ax, ay) = point("c1x", "c1y")?;
                let (bx, by) = point("c2x", "c2y")?;
                let (x, y) = point("x", "y")?;
                write!(out, "C{ax},{ay} {bx},{by} {x},{y} ").unwrap();
            }
            Some("close-path") => out.push_str("Z "),
            _ => return Err("unsupported Penpot path command".into()),
        }
    }
    Ok(out)
}

impl Build {
    fn link_components(&mut self, scene: &Scene) -> Result<(), String> {
        let mut masters = BTreeMap::<&str, Vec<&Master>>::new();
        for master in &scene.masters {
            let Some(record) = scene.records.get(&master.main_instance_id) else {
                self.report
                    .warn("Missing Penpot component sources were omitted");
                continue;
            };
            if !scene
                .pages
                .iter()
                .any(|page| page.id == master.main_instance_page)
                || !record.main_instance
                || record.component_id.as_deref() != Some(master.id.as_str())
                || record.component_file.as_deref() != Some(scene.file.as_str())
            {
                return Err("Penpot component points to an invalid local source".into());
            }
            masters
                .entry(master.variant_id.as_deref().unwrap_or(&master.id))
                .or_default()
                .push(master);
        }
        let mut available = BTreeMap::new();
        for (set, mut variants) in masters {
            let container = scene
                .records
                .get(set)
                .filter(|record| record.is_variant_container);
            if let Some(container) = container {
                variants.sort_by_key(|master| {
                    container
                        .shapes
                        .iter()
                        .position(|id| *id == master.main_instance_id)
                        .unwrap_or(usize::MAX)
                });
            } else if variants.len() != 1 {
                return Err("Penpot variant group has no local container".into());
            }
            let saved = self.doc.components.clone();
            let component = format!("component-{set}");
            let name = container.map_or(variants[0].name.as_str(), |record| &record.name);
            let mut registered = Vec::new();
            for (index, master) in variants.iter().enumerate() {
                let Some(root) = self.nodes.get(&master.main_instance_id).cloned() else {
                    break;
                };
                let variant = format!("variant-{}", master.id);
                let state = master
                    .variant_properties
                    .iter()
                    .map(|field| {
                        if master.variant_properties.len() == 1 {
                            field.value.clone()
                        } else {
                            format!("{}={}", field.name, field.value)
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                let state = if state.is_empty() {
                    "Default".into()
                } else {
                    state
                };
                if master.variant_properties.len() > 1 {
                    self.report.warn("Penpot variant property combinations were combined into Canvas variant names");
                }
                let edit = if index == 0 {
                    ComponentEdit::Create {
                        id: component.clone(),
                        name: label(name)?,
                        root,
                        variant: variant.clone(),
                        variant_name: Some(state),
                    }
                } else {
                    ComponentEdit::AddVariant {
                        id: component.clone(),
                        variant: variant.clone(),
                        root,
                        name: state,
                    }
                };
                if self.doc.edit_component(edit, &mut self.work).is_err() {
                    break;
                }
                registered.push((
                    master.id.as_str(),
                    (component.clone(), variant, master.main_instance_id.as_str()),
                ));
            }
            if registered.len() == variants.len() {
                self.report.components += 1;
                self.report.variants += registered.len();
                available.extend(registered);
            } else {
                self.doc.components = saved;
                self.report.warn(format!("Penpot component {name:?} kept editable artwork with its incompatible variant or source links detached"));
            }
        }
        for record in scene
            .records
            .values()
            .filter(|record| !record.main_instance && record.component_id.is_some())
        {
            let Some(node) = self.nodes.get(&record.id) else {
                continue;
            };
            let available = record
                .component_id
                .as_deref()
                .and_then(|id| available.get(id));
            if let Some((component, variant, source)) =
                available.filter(|_| record.component_file.as_deref() == Some(&scene.file))
            {
                let mut candidate = self.doc.clone();
                match self.attach(
                    &mut candidate,
                    scene,
                    record,
                    node,
                    component,
                    variant,
                    source,
                ) {
                    Ok(work) => {
                        self.doc = candidate;
                        self.work = work;
                        self.report.instances += 1;
                        continue;
                    }
                    Err(error) => {
                        self.report.warn(format!(
                            "Penpot instance {:?} became editable detached artwork ({error})",
                            record.name
                        ));
                        continue;
                    }
                }
            }
            self.report.warn(format!("Penpot instance {:?} became editable detached artwork because its source is unavailable", record.name));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn attach(
        &self,
        doc: &mut Document,
        scene: &Scene,
        record: &Record,
        wrapper: &str,
        component: &str,
        variant: &str,
        source: &str,
    ) -> Result<usize, String> {
        if record
            .shape_ref
            .as_deref()
            .is_some_and(|foreign| foreign != source)
        {
            return Err("Penpot instance root points to another source".into());
        }
        let variant_ref = &doc.components.definitions[component].variants[variant];
        let source_roles = variant_ref
            .nodes
            .iter()
            .map(|(role, node)| (node.as_str(), role.as_str()))
            .collect::<BTreeMap<_, _>>();
        let root_role = source_roles[variant_ref.root.as_str()].to_owned();
        let root_node = format!("{wrapper}-artwork");
        let mut nodes = BTreeMap::from([(root_role, root_node.clone())]);
        let mut overrides = BTreeMap::new();
        let source_boxes = (doc.bounds(wrapper)?, doc.bounds(&variant_ref.root)?);
        if (source_boxes.0.width - source_boxes.1.width).abs() > 0.05
            || (source_boxes.0.height - source_boxes.1.height).abs() > 0.05
        {
            return Err("Penpot instance has independent dimensions".into());
        }
        let hierarchy = Hierarchy::new(doc)?;
        let Node::Group(index) = hierarchy.nodes[wrapper] else {
            return Err("Penpot instance root is not a group".into());
        };
        let original = doc.groups[index].clone();
        let mut pairs = Vec::new();
        self.instance_pairs(scene, &record.id, source, &mut pairs)?;
        for (foreign, source) in pairs {
            let native = &self.nodes[foreign];
            let source = &self.nodes[source];
            let role = source_roles
                .get(source.as_str())
                .ok_or("untracked Penpot instance role")?;
            if native == wrapper {
                continue;
            }
            nodes.insert((*role).to_owned(), native.clone());
            let fields = fields_for_pair(
                doc,
                &hierarchy,
                native,
                source,
                scene.records[foreign].value("touched"),
            )?;
            if !fields.is_empty() {
                overrides.insert((*role).to_owned(), fields);
            }
            verify_offsets(doc, &hierarchy, native, source, &source_boxes)?;
        }
        for (instance, root) in foreign_pairs(scene, &record.id, source) {
            if let (Some(native), Some(base)) = (
                self.source_backgrounds.get(instance),
                self.source_backgrounds.get(root),
            ) {
                let role = source_roles
                    .get(base.as_str())
                    .ok_or("untracked Penpot instance background")?;
                let fields = fields_for_pair(
                    doc,
                    &hierarchy,
                    native,
                    base,
                    scene.records[instance].value("touched"),
                )?;
                nodes.insert((*role).to_owned(), native.clone());
                if !fields.is_empty() {
                    overrides.insert((*role).to_owned(), fields);
                }
            }
        }
        if nodes.len() != source_roles.len() {
            return Err("Penpot instance roles do not match its source".into());
        }
        let origin = source_boxes.0;
        doc.groups[index] = Group {
            members: vec![root_node.clone()],
            frame: None,
            frame_items: BTreeMap::new(),
            transform: Matrix([1.0, 0.0, 0.0, 1.0, origin.x, origin.y]),
            name: Some(record.name.clone()),
            ..original.clone()
        };
        doc.groups.push(Group {
            keyframes: Vec::new(),
            effects: Vec::new(),
            envelope: None,
            object_blend: None,
            id: root_node,
            visible: true,
            opacity: 1.0,
            transform: Matrix([1.0, 0.0, 0.0, 1.0, -origin.x, -origin.y]),
            ..original
        });
        doc.components.instances.insert(
            wrapper.to_owned(),
            ComponentInstance {
                component: component.to_owned(),
                variant: variant.to_owned(),
                nodes,
                overrides,
            },
        );
        doc.components.validate(doc)?;
        let mut work = self.work;
        doc.rebuild_component(wrapper, &mut work)?;
        Ok(work)
    }

    fn instance_pairs<'a>(
        &self,
        scene: &'a Scene,
        instance: &'a str,
        source: &'a str,
        pairs: &mut Vec<(&'a str, &'a str)>,
    ) -> Result<(), String> {
        let copy = &scene.records[instance];
        let master = &scene.records[source];
        if copy.kind != master.kind || copy.shapes.len() != master.shapes.len() {
            return Err("incompatible Penpot instance roles".into());
        }
        pairs.push((instance, source));
        for (instance, expected) in copy.shapes.iter().zip(&master.shapes) {
            let foreign = scene.records[instance]
                .shape_ref
                .as_deref()
                .unwrap_or(expected);
            if foreign != expected
                || !self.nodes.contains_key(instance)
                || !self.nodes.contains_key(expected)
            {
                return Err("incompatible Penpot instance role reference".into());
            }
            self.instance_pairs(scene, instance, expected, pairs)?;
        }
        Ok(())
    }

    fn read_interactions(&mut self, scene: &Scene) -> Result<(), String> {
        for rec in scene.records.values() {
            let Some(interactions) = rec
                .value("interactions")
                .as_array()
                .filter(|items| !items.is_empty())
            else {
                continue;
            };
            let Some(id) = self
                .nodes
                .get(&rec.id)
                .filter(|id| self.doc.layers.iter().any(|layer| &layer.id == *id))
            else {
                self.report
                    .warn("Penpot interactions on non-paintable groups were omitted");
                continue;
            };
            let mut ancestor = rec.parent_id.as_str();
            let board = loop {
                if let Some(board) = self.boards.get(ancestor) {
                    break Some(board);
                }
                if let Some(node) = scene.records.get(ancestor) {
                    ancestor = &node.parent_id;
                } else {
                    break None;
                }
            };
            let Some(board) = board else {
                self.report
                    .warn("Penpot interactions outside a top-level screen were omitted");
                continue;
            };
            if interactions.len() > 1 {
                self.report
                    .warn("Each Canvas hotspot retains only its first supported click action");
            }
            for item in interactions {
                let action = match (item["eventType"].as_str(), item["actionType"].as_str()) {
                    (Some("click"), Some("navigate")) => Action::Navigate,
                    (Some("click"), Some("prev-screen" | "back")) => Action::Back,
                    _ => {
                        self.report
                            .warn("Unsupported Penpot prototype actions or triggers were omitted");
                        continue;
                    }
                };
                let target = item["destination"]
                    .as_str()
                    .and_then(|id| self.boards.get(id))
                    .cloned();
                if matches!(action, Action::Navigate) && target.is_none() {
                    self.report
                        .warn("Penpot navigation to an unsupported target was omitted");
                    continue;
                }
                if item["preserveScroll"] == true || item.get("animation").is_some() {
                    self.report
                        .warn("Penpot scroll preservation and transition animations were omitted");
                }
                self.doc.interactions.push(Interaction {
                    board: board.clone(),
                    id: id.clone(),
                    trigger: Trigger::Click,
                    delay_ms: None,
                    overlay: None,
                    action,
                    target,
                    else_target: None,
                    state: None,
                });
                self.report.interactions += 1;
                break;
            }
        }
        Ok(())
    }
}

fn foreign_pairs<'a>(
    scene: &'a Scene,
    instance: &'a str,
    source: &'a str,
) -> Vec<(&'a str, &'a str)> {
    let mut pairs = vec![(instance, source)];
    let mut index = 0;
    while index < pairs.len() {
        let (instance, source) = pairs[index];
        pairs.extend(
            scene.records[instance]
                .shapes
                .iter()
                .zip(&scene.records[source].shapes)
                .map(|(left, right)| (left.as_str(), right.as_str())),
        );
        index += 1;
    }
    pairs
}

fn fields_for_pair(
    doc: &Document,
    tree: &Hierarchy<'_>,
    copy: &str,
    base: &str,
    touched: &Value,
) -> Result<Fields, String> {
    let has = |key| {
        touched
            .as_array()
            .is_some_and(|fields| fields.iter().any(|item| item == key))
    };
    match (tree.nodes[copy], tree.nodes[base]) {
        (Node::Layer(copy), Node::Layer(base)) => {
            let copy = &doc.layers[copy];
            let base = &doc.layers[base];
            if (copy.stroke_width - base.stroke_width).abs() > 0.01 {
                return Err("Penpot instance stroke width override is unsupported".into());
            }
            let text = copy.typography.as_ref().map(Typography::component_text);
            let old = base.typography.as_ref().map(Typography::component_text);
            Ok(Fields {
                text: (text != old || has("content-group"))
                    .then(|| text.map(str::to_owned))
                    .flatten(),
                fill: (copy.fill != base.fill || has("fill-group")).then(|| copy.fill.clone()),
                stroke: (copy.stroke != base.stroke || has("stroke-group"))
                    .then(|| copy.stroke.clone()),
                visible: (copy.visible != base.visible || has("visibility-group"))
                    .then_some(copy.visible),
                opacity: (copy.opacity != base.opacity || has("opacity-group"))
                    .then_some(copy.opacity),
            })
        }
        (Node::Group(copy), Node::Group(base)) => {
            let copy = &doc.groups[copy];
            let base = &doc.groups[base];
            Ok(Fields {
                visible: (copy.visible != base.visible || has("visibility-group"))
                    .then_some(copy.visible),
                opacity: (copy.opacity != base.opacity || has("opacity-group"))
                    .then_some(copy.opacity),
                ..Default::default()
            })
        }
        _ => Err("Penpot instance role kind changed".into()),
    }
}

fn verify_offsets(
    doc: &Document,
    tree: &Hierarchy<'_>,
    copy: &str,
    source: &str,
    roots: &(crate::Bounds, crate::Bounds),
) -> Result<(), String> {
    let (copy_x, copy_y, is_text) = if let Node::Layer(index) = tree.nodes[copy]
        && doc.layers[index].typography.is_some()
    {
        let layer = &doc.layers[index];
        (layer.x, layer.y, true)
    } else {
        let bounds = doc.bounds(copy)?;
        (bounds.x, bounds.y, false)
    };
    let (base_x, base_y) = if let Node::Layer(index) = tree.nodes[source]
        && is_text
    {
        let layer = &doc.layers[index];
        (layer.x, layer.y)
    } else {
        let bounds = doc.bounds(source)?;
        (bounds.x, bounds.y)
    };
    let dx = (copy_x - roots.0.x) - (base_x - roots.1.x);
    let dy = (copy_y - roots.0.y) - (base_y - roots.1.y);
    if dx.abs() > 0.05 || dy.abs() > 0.05 {
        return Err("Penpot instance role has an independent position".into());
    }
    if !is_text && matches!(tree.nodes[copy], Node::Layer(_)) {
        let left = doc.bounds(copy)?;
        let right = doc.bounds(source)?;
        if (left.width - right.width).abs() > 0.05 || (left.height - right.height).abs() > 0.05 {
            return Err("Penpot instance role has independent dimensions".into());
        }
    }
    Ok(())
}
