use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use crate::{
    Artboard, Document, FillRule, Layer, Shape,
    bounds::{node_extent, parent_transform},
    groups::{Group, Hierarchy, Matrix, Node},
    prototype::Action,
};

use super::{MAX_DEPTH, MAX_SHAPES, PenpotReport, ROOT, Rect, package::Output, tokens, uid};

const FEATURES: [&str; 5] = [
    "fdata/path-data",
    "design-tokens/v1",
    "variants/v1",
    "components/v2",
    "fdata/shape-data-type",
];
const IDENTITY: [f64; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

struct Export<'a> {
    document: &'a Document,
    tree: Hierarchy<'a>,
    file: String,
    page: String,
    report: PenpotReport,
    records: BTreeMap<String, Value>,
    masters: BTreeMap<String, Value>,
    node_ids: BTreeMap<&'a str, String>,
    board_ids: BTreeMap<&'a str, String>,
    bindings: tokens::Bindings,
}

#[derive(Clone)]
struct Context<'a> {
    parent: &'a str,
    frame: &'a str,
    references: Option<&'a BTreeMap<&'a str, &'a str>>,
}

pub(super) fn prepare(document: &Document) -> Result<(Output, PenpotReport), String> {
    if document.has_draw_envelopes() {
        return Err("Expand Draw envelopes before exporting to Penpot".into());
    }
    if document.has_ink() {
        return prepare(&document.project_ink()?);
    }
    document.validate()?;
    if document.layers.len() + document.groups.len() > MAX_SHAPES {
        return Err("Canvas project exceeds the Penpot shape limit".into());
    }
    let mut report = PenpotReport {
        name: "Canvas design".into(),
        pages: 1,
        ..Default::default()
    };
    if !document.board_color_modes.is_empty() {
        report.warn(
            "Artboard color-mode assignments are omitted; the project-wide color mode is used",
        );
    }
    if document.has_draw_appearance() {
        report
            .warn("Draw vector patterns and filters were omitted from the editable Penpot design");
    }
    if document.has_draw_compounds() {
        report.warn("Draw compounds export their current outlines without native member links or live modes");
    }
    if document.publication.is_some() {
        report.warn(
            "Publication pages, parents, tables and stories are outside the Penpot design exchange",
        );
    }
    if document.timeline.is_some() || document.symbols.is_some() || document.captions.is_some() {
        report.warn("Animation, timeline and Draw symbol metadata were omitted");
    }
    if document.docs.is_some()
        || document.audio.is_some()
        || document.sculpt.is_some()
        || document.sketch.is_some()
    {
        report.warn("Content from workspaces other than Canvas was omitted");
    }
    let boards = document.artboards();
    let title = boards
        .first()
        .map_or("Canvas design", |board| board.name.as_str());
    report.name = title.to_owned();
    let tree = Hierarchy::new(document)?;
    let identity = serde_json::to_string(&(
        title,
        tree.roots(document)?,
        document.width,
        document.height,
    ))
    .map_err(|error| error.to_string())?;
    let file = uid("file", &identity);
    let page = uid("page", &file);
    let (tokens, bindings) = tokens::export(document, &mut report)?;
    let board_ids = boards
        .iter()
        .map(|board| (board.id.as_str(), uid("board", &board.id)))
        .collect();
    let mut export = Export {
        document,
        tree,
        file,
        page,
        report,
        records: BTreeMap::new(),
        masters: BTreeMap::new(),
        node_ids: BTreeMap::new(),
        board_ids,
        bindings,
    };
    let roots = export.artwork(&boards)?;
    export.interactions();
    let (width, height) = (document.width, document.height);
    let mut root = export.record(
        ROOT,
        "Root",
        "frame",
        ROOT,
        ROOT,
        Rect {
            x: 0.0,
            y: 0.0,
            width,
            height,
        },
    )?;
    root["shapes"] = json!(roots.into_iter().rev().collect::<Vec<_>>());
    root["showContent"] = json!(true);
    export.put(ROOT, root)?;
    let mut output = Output::default();
    let file = &export.file;
    let page = &export.page;
    output.put(
        "manifest.json".into(),
        &json!({
            "type":"penpot/export-files","version":1,"refer":"penpot","generatedBy":"Liris",
            "files":[{"id":file,"name":title,"features":FEATURES}],"relations":[]
        }),
    )?;
    output.put(format!("files/{file}.json"), &json!({
        "id":file,"name":title,"version":67,"revn":0,"vern":0,"features":FEATURES,
        "isShared":false,"hasMediaTrimmed":false,"options":{"componentsV2":true,"baseFontSize":"16px"}
    }))?;
    output.put(
        format!("files/{file}/pages/{page}.json"),
        &json!({
            "id":page,"name":"Canvas","index":0,"background":"#f5f5f5"
        }),
    )?;
    if !document.color_tokens.is_empty() {
        output.put(format!("files/{file}/tokens.json"), &tokens)?;
    }
    for (id, shape) in export.records {
        output.put(format!("files/{file}/pages/{page}/{id}.json"), &shape)?;
    }
    for (id, component) in export.masters {
        output.put(format!("files/{file}/components/{id}.json"), &component)?;
    }
    Ok((output, export.report))
}

impl<'a> Export<'a> {
    fn record(
        &self,
        id: &str,
        name: &str,
        kind: &str,
        parent: &str,
        frame: &str,
        rect: Rect,
    ) -> Result<Value, String> {
        let mut row = json!({
            "id":id,"pageId":self.page,"name":name,"type":kind,"frameId":frame,"parentId":parent,
            "constraintsH":"left","constraintsV":"top","fills":[],"strokes":[],
            "rotation":0,"transform":matrix(IDENTITY),"transformInverse":matrix(IDENTITY),
        });
        rect.checked()?.write(&mut row);
        Ok(row)
    }

    fn put(&mut self, id: &str, record: Value) -> Result<(), String> {
        if self.records.len() > MAX_SHAPES {
            return Err("generated Penpot shape count exceeds the limit".into());
        }
        if self.records.insert(id.to_owned(), record).is_some() {
            return Err("duplicate generated Penpot shape UUID".into());
        }
        Ok(())
    }

    fn bounds(&self, id: &str) -> Result<Rect, String> {
        let parent = parent_transform(self.document, &self.tree, id)?;
        let extent = node_extent(self.document, &self.tree, self.tree.nodes[id], parent)?;
        let [x, y] = extent.min;
        Ok(Rect {
            x,
            y,
            width: extent.max[0] - x,
            height: extent.max[1] - y,
        })
    }

    fn artwork(&mut self, boards: &'a [Artboard]) -> Result<Vec<String>, String> {
        let doc = self.document;
        let source_roots = doc
            .components
            .definitions
            .values()
            .flat_map(|definition| {
                definition
                    .variants
                    .values()
                    .map(|variant| variant.root.as_str())
            })
            .collect::<BTreeSet<_>>();
        // Each Penpot shape has one parent. In overlapping boards, place a
        // grouped hotspot with the screen that owns its click action.
        let mut hotspot_boards = BTreeSet::new();
        for link in &doc.interactions {
            let mut root = link.id.as_str();
            while let Some(&parent) = self.tree.parents.get(root) {
                root = &doc.groups[parent].id;
            }
            hotspot_boards.insert((root, link.board.as_str()));
        }
        let mut assigned = BTreeMap::<&str, Vec<&str>>::new();
        let mut ordinary = Vec::new();
        for id in self.tree.roots(doc)? {
            if source_roots.contains(id) {
                continue;
            }
            let bounds = self.bounds(id)?;
            let mut matching = boards.iter().filter(|board| contained(bounds, board));
            if let Some(mut board) = matching.next() {
                for other in matching {
                    self.report
                        .warn("Artwork shared by overlapping Canvas boards appears once in Penpot");
                    if !hotspot_boards.contains(&(id, board.id.as_str()))
                        && hotspot_boards.contains(&(id, other.id.as_str()))
                    {
                        board = other;
                    }
                }
                assigned.entry(&board.id).or_default().push(id);
            } else {
                ordinary.push(id);
            }
        }
        let ctx = Context {
            parent: ROOT,
            frame: ROOT,
            references: None,
        };
        let mut roots = self.write_masters(&ctx)?;
        for id in ordinary {
            if let Some(output) = self.node(id, &ctx, 0)? {
                roots.push(output);
            }
        }
        for board in boards {
            let id = self.board_ids[board.id.as_str()].clone();
            let rect = Rect {
                x: board.x,
                y: board.y,
                width: board.width,
                height: board.height,
            };
            let mut frame = self.record(&id, &board.name, "frame", ROOT, ROOT, rect)?;
            if board.locked {
                frame["blocked"] = json!(true);
            }
            frame["showContent"] = json!(true);
            let frame_ctx = Context {
                parent: &id,
                frame: &id,
                references: None,
            };
            let mut children = Vec::new();
            for child in assigned.remove(board.id.as_str()).into_iter().flatten() {
                if let Some(output) = self.node(child, &frame_ctx, 0)? {
                    children.push(output);
                }
            }
            frame["shapes"] = json!(children.into_iter().rev().collect::<Vec<_>>());
            self.put(&id, frame)?;
            roots.push(id);
            self.report.boards += 1;
        }
        self.stack_roots(&mut roots)?;
        Ok(roots)
    }

    // Penpot requires separate page roots for component sources and screens.
    // Preserve the original paint order where their visible bounds overlap.
    fn stack_roots(&mut self, roots: &mut [String]) -> Result<(), String> {
        if roots.len() < 2 {
            return Ok(());
        }
        let slots: BTreeMap<_, _> = roots
            .iter()
            .enumerate()
            .map(|(i, id)| (id.as_str(), i))
            .collect();
        let mut paint = Vec::new();
        for id in self.tree.roots(self.document)? {
            let Some(shape) = self.node_ids.get(id) else {
                continue;
            };
            let mut parent = shape.as_str();
            while let Some(next) = self.records[parent]["parentId"].as_str() {
                if next == ROOT {
                    break;
                }
                parent = next;
            }
            let slot = *slots.get(parent).ok_or("Penpot artwork has no page root")?;
            paint.push((slot, self.bounds(id)?));
        }
        let mut edges = vec![vec![false; roots.len()]; roots.len()];
        let mut pending = vec![0usize; roots.len()];
        for (i, &(above, a)) in paint.iter().enumerate() {
            for &(below, b) in &paint[..i] {
                if below != above
                    && !edges[below][above]
                    && a.x < b.right()
                    && b.x < a.right()
                    && a.y < b.bottom()
                    && b.y < a.bottom()
                {
                    edges[below][above] = true;
                    pending[above] += 1;
                }
            }
        }
        let mut sorted = Vec::with_capacity(roots.len());
        for _ in 0..roots.len() {
            let Some(next) = pending.iter().position(|n| *n == 0) else {
                self.report.warn("Interleaved Canvas layers cannot keep their full stacking order across separate Penpot screens and components");
                return Ok(());
            };
            pending[next] = usize::MAX;
            for (i, dependent) in edges[next].iter().enumerate() {
                if *dependent {
                    pending[i] -= 1
                }
            }
            sorted.push(roots[next].clone());
        }
        roots.swap_with_slice(&mut sorted);
        Ok(())
    }

    fn write_masters(&mut self, ctx: &Context<'_>) -> Result<Vec<String>, String> {
        let mut roots = Vec::new();
        let doc = self.document;
        for (id, definition) in &doc.components.definitions {
            let is_set = definition.variants.len() > 1;
            let set = uid("component-set", id);
            let root_ctx = if is_set {
                Context {
                    parent: &set,
                    frame: &set,
                    references: None,
                }
            } else {
                ctx.clone()
            };
            let mut children = Vec::new();
            let mut boxes = Vec::new();
            let order = std::iter::once((
                &definition.default_variant,
                &definition.variants[&definition.default_variant],
            ))
            .chain(
                definition
                    .variants
                    .iter()
                    .filter(|(key, _)| *key != &definition.default_variant),
            );
            for (tag, variant) in order {
                let shape = self
                    .node(&variant.root, &root_ctx, 0)?
                    .ok_or("component source cannot be represented in Penpot")?;
                let component = component_uuid(id, tag);
                let file = self.file.clone();
                let obj = self.ensure_frame(&shape, &variant.root, &root_ctx)?;
                obj["componentId"] = json!(component);
                obj["componentFile"] = json!(file);
                obj["componentRoot"] = json!(true);
                obj["mainInstance"] = json!(true);
                let mut master = json!({"id":component,"name":definition.name,"mainInstanceId":shape,"mainInstancePage":self.page,"path":""});
                if is_set {
                    let obj = self.records.get_mut(&shape).unwrap();
                    obj["variantId"] = json!(set);
                    obj["variantName"] = json!(variant.name);
                    obj["name"] = json!(format!("State={}", variant.name));
                    master["variantId"] = json!(set);
                    master["variantProperties"] = json!([{"name":"State","value":variant.name}]);
                }
                boxes.push(self.bounds(&variant.root)?);
                self.masters.insert(component, master);
                children.push(shape);
                self.report.variants += 1;
            }
            if is_set {
                let rect = enclosing(&boxes).ok_or("empty Penpot variant set")?;
                let mut obj = self.record(&set, &definition.name, "frame", ROOT, ROOT, rect)?;
                obj["isVariantContainer"] = json!(true);
                obj["showContent"] = json!(true);
                obj["shapes"] = json!(children);
                self.put(&set, obj)?;
                roots.push(set);
            } else {
                roots.extend(children);
            }
            self.report.components += 1;
        }
        Ok(roots)
    }

    fn ensure_frame(
        &mut self,
        shape: &str,
        native: &str,
        ctx: &Context<'_>,
    ) -> Result<&mut Value, String> {
        let old_kind = self.records[shape]["type"].as_str().unwrap_or_default();
        if old_kind == "group" {
            let obj = self.records.get_mut(shape).unwrap();
            obj["type"] = json!("frame");
            obj["showContent"] = json!(true);
            let children = serde_json::from_value::<Vec<String>>(obj["shapes"].clone())
                .map_err(|error| error.to_string())?;
            for child in children {
                self.replace_frame(&child, ctx.frame, shape);
            }
        } else if old_kind != "frame" {
            let body = uid("component-leaf", shape);
            let mut leaf = self
                .records
                .remove(shape)
                .ok_or("missing Penpot source record")?;
            let name = leaf["name"].as_str().unwrap_or("Component");
            let mut frame = self.record(
                shape,
                name,
                "frame",
                ctx.parent,
                ctx.frame,
                self.bounds(native)?,
            )?;
            frame["showContent"] = json!(true);
            frame["shapes"] = json!([body]);
            leaf["id"] = json!(body);
            leaf["parentId"] = json!(shape);
            leaf["frameId"] = json!(shape);
            self.put(&body, leaf)?;
            self.put(shape, frame)?;
        }
        Ok(self.records.get_mut(shape).unwrap())
    }

    fn replace_frame(&mut self, shape: &str, old: &str, new: &str) {
        let row = self.records.get_mut(shape).expect("known Penpot child");
        if row["frameId"] == old {
            row["frameId"] = json!(new);
        }
        let children = row["shapes"].as_array().cloned().unwrap_or_default();
        for child in children.iter().filter_map(Value::as_str) {
            self.replace_frame(child, old, new);
        }
    }

    fn node(
        &mut self,
        native: &'a str,
        ctx: &Context<'_>,
        depth: usize,
    ) -> Result<Option<String>, String> {
        if depth >= MAX_DEPTH {
            return Err("Canvas shape nesting exceeds the Penpot exchange limit".into());
        }
        if let Some(instance) = self.document.components.instances.get(native) {
            let doc = self.document;
            let selected =
                &doc.components.definitions[&instance.component].variants[&instance.variant];
            let source = &selected.root;
            let mut references = BTreeMap::new();
            for (role, id) in &instance.nodes {
                references.insert(id.as_str(), selected.nodes[role].as_str());
            }
            let group = match self.tree.nodes[native] {
                Node::Group(index) => &doc.groups[index],
                Node::Layer(_) => return Err("invalid Canvas instance group".into()),
            };
            let linked = group.members[0].as_str();
            let projected = Context {
                references: Some(&references),
                ..ctx.clone()
            };
            let id = self
                .node(linked, &projected, depth + 1)?
                .ok_or("instance contains unsupported layer")?;
            let foreign_source = self.node_ids[source.as_str()].clone();
            let source_shape = self.records[&foreign_source]["shapes"]
                .as_array()
                .and_then(|shapes| shapes.first())
                .and_then(Value::as_str)
                .map(str::to_owned);
            let file = self.file.clone();
            let obj = self.ensure_frame(&id, linked, ctx)?;
            obj["name"] = json!(group.name.as_deref().unwrap_or(native));
            obj["componentId"] = json!(component_uuid(&instance.component, &instance.variant));
            obj["componentFile"] = json!(file);
            obj["componentRoot"] = json!(true);
            obj["shapeRef"] = json!(foreign_source);
            if group.opacity != 1.0 {
                obj["opacity"] = json!(group.opacity);
            }
            if !group.visible {
                obj["hidden"] = json!(true);
            }
            if matches!(self.tree.nodes[source.as_str()], Node::Layer(_))
                && let Some(source_shape) = source_shape
                && let Some(body) = self.records.get_mut(&uid("component-leaf", &id))
            {
                body["shapeRef"] = json!(source_shape);
            }
            for (role, fields) in &instance.overrides {
                if let Some(target) = self.paint_record_id(&instance.nodes[role])
                    && let Some(row) = self.records.get_mut(&target)
                {
                    let mut touched = Vec::new();
                    if fields.text.is_some() {
                        touched.push("content-group");
                    }
                    if fields.fill.is_some() {
                        touched.push("fill-group");
                    }
                    if fields.stroke.is_some() {
                        touched.push("stroke-group");
                    }
                    if fields.visible.is_some() {
                        touched.push("visibility-group");
                    }
                    if fields.opacity.is_some() {
                        touched.push("opacity-group");
                    }
                    row["touched"] = json!(touched);
                }
            }
            self.node_ids.insert(native, id.clone());
            self.report.instances += 1;
            return Ok(Some(id));
        }
        let id = uid("shape", native);
        let doc = self.document;
        let rect = self.bounds(native)?;
        let mut obj = match self.tree.nodes[native] {
            Node::Group(index) => self.group(&doc.groups[index], &id, ctx, rect, depth)?,
            Node::Layer(index) => {
                let layer = &doc.layers[index];
                if matches!(layer.kind, Shape::Raster) || layer.instance.is_some() {
                    self.report.warn(
                        "Embedded raster and Draw symbol layers were omitted from Penpot output",
                    );
                    return Ok(None);
                }
                self.layer(layer, &id, ctx, rect)?
            }
        };
        if let Some(source) = ctx.references.and_then(|refs| refs.get(native)) {
            obj["shapeRef"] = json!(uid("shape", source));
            let name = match self.tree.nodes[source] {
                Node::Layer(index) => doc.layers[index].name.as_deref(),
                Node::Group(index) => doc.groups[index].name.as_deref(),
            };
            obj["name"] = json!(name.unwrap_or(source));
        }
        self.put(&id, obj)?;
        self.node_ids.insert(native, id.clone());
        Ok(Some(id))
    }

    fn group(
        &mut self,
        group: &'a Group,
        id: &str,
        ctx: &Context<'_>,
        rect: Rect,
        depth: usize,
    ) -> Result<Value, String> {
        if group.clip.is_some() || !group.blend.is_pass_through() {
            self.report
                .warn("Canvas clipping and group blend modes were omitted");
        }
        let kind = if group.frame.is_some() {
            "frame"
        } else {
            "group"
        };
        let mut row = self.record(
            id,
            group.name.as_deref().unwrap_or(&group.id),
            kind,
            ctx.parent,
            ctx.frame,
            rect,
        )?;
        if group.opacity != 1.0 {
            row["opacity"] = json!(group.opacity);
        }
        if !group.visible {
            row["hidden"] = json!(true);
        }
        let inner = Context {
            parent: id,
            frame: if kind == "frame" { id } else { ctx.frame },
            ..ctx.clone()
        };
        let mut children = Vec::new();
        let mut keep_layout = false;
        if let Some(frame) = &group.frame {
            if group
                .frame_items
                .values()
                .any(|item| item.has_resize_rules())
            {
                self.report
                    .warn("Canvas frame resize rules retain their current geometry in Penpot");
            }
            row["showContent"] = json!(true);
            let object = serde_json::to_value(frame).map_err(|error| error.to_string())?;
            let dir = object["direction"].as_str().unwrap_or("row");
            let all_absolute = group
                .members
                .iter()
                .all(|id| group.frame_items.get(id).is_some_and(|item| item.absolute));
            if dir == "grid" {
                self.report.warn(
                    "Canvas grid frames retain current geometry with Penpot auto-layout disabled",
                );
            } else if !all_absolute {
                keep_layout = true;
                write_frame(&mut row, &object, dir);
            }
        }
        for child in &group.members {
            if group.clip.as_ref() == Some(child) || self.document.is_compound_source_group(child) {
                continue;
            }
            if let Some(shape) = self.node(child, &inner, depth + 1)? {
                if keep_layout && let Some(rule) = group.frame_items.get(child) {
                    let rule = serde_json::to_value(rule).map_err(|error| error.to_string())?;
                    let child_row = self.records.get_mut(&shape).expect("known child");
                    write_layout_item(child_row, &rule);
                }
                children.push(shape);
            }
        }
        if children.is_empty() && kind == "group" {
            self.report
                .warn("An empty Canvas group became an unpainted Penpot frame");
            row["type"] = json!("frame");
        }
        row["shapes"] = json!(children.into_iter().rev().collect::<Vec<_>>());
        Ok(row)
    }

    fn layer(
        &mut self,
        layer: &'a Layer,
        id: &str,
        ctx: &Context<'_>,
        rect: Rect,
    ) -> Result<Value, String> {
        let transform = parent_transform(self.document, &self.tree, &layer.id)?
            .compose(layer.transform.unwrap_or(Matrix::IDENTITY))?;
        let mut kind = match layer.kind {
            Shape::Rectangle => "rect",
            Shape::Ellipse => "circle",
            Shape::Path => "path",
            Shape::Raster => unreachable!(),
        };
        let mut rect = rect;
        if layer.typography.is_some() {
            kind = "text";
            let [a, b, c, d, e, f] = transform.0;
            rect = Rect {
                x: a * layer.x + c * layer.y + e,
                y: b * layer.x + d * layer.y + f,
                width: layer.width * a.abs(),
                height: layer.height * d.abs(),
            };
        }
        let mut row = self.record(
            id,
            layer.name.as_deref().unwrap_or(&layer.id),
            kind,
            ctx.parent,
            ctx.frame,
            rect,
        )?;
        if !layer.visible {
            row["hidden"] = json!(true);
        }
        if layer.locked {
            row["blocked"] = json!(true);
        }
        if layer.opacity != 1.0 {
            row["opacity"] = json!(layer.opacity);
        }
        if !layer.blend.is_normal()
            || layer.gradient.is_some()
            || matches!(layer.fill_rule, FillRule::Evenodd)
        {
            self.report
                .warn("Canvas blend modes, gradients or even-odd winding were simplified");
        }
        if !layer.stroke_style.is_default() {
            self.report
                .warn("Canvas custom stroke styles became solid centered strokes");
        }
        let [a, b, c, d, _, _] = transform.0;
        if kind != "path"
            && (b != 0.0
                || c != 0.0
                || a < 0.0
                || d < 0.0
                || kind == "text" && (a != 1.0 || d != 1.0))
        {
            self.report
                .warn("Some Canvas transforms became axis-aligned Penpot geometry");
        }
        let fills = if layer.fill != "none" {
            json!([{"fillColor":tokens::full_hex(&layer.fill),"fillOpacity":1}])
        } else {
            json!([])
        };
        row["fills"] = fills.clone();
        if layer.stroke != "none" {
            row["strokes"] = json!([{
                "strokeColor":tokens::full_hex(&layer.stroke),"strokeOpacity":1,"strokeWidth":layer.stroke_width,
                "strokeAlignment":"center","strokeStyle":"solid"
            }]);
        }
        let mut bindings = Map::new();
        for (field, token) in [("fill", &layer.fill_token), ("stroke", &layer.stroke_token)] {
            if let Some(value) = token.as_ref().and_then(|token| self.bindings.get(token)) {
                bindings.insert(field.to_owned(), json!(value));
                self.report.bindings += 1;
            }
        }
        if !bindings.is_empty() {
            row["appliedTokens"] = Value::Object(bindings);
        }
        if let Some(text) = &layer.typography {
            if text.family != "DejaVu Sans" || text.style != "Book" {
                self.report.warn("Penpot stores the editable font name; the receiving application must supply the font");
            }
            let settings = serde_json::to_value(text).map_err(|error| error.to_string())?;
            if settings.get("baseline").is_some() || settings.get("axes").is_some() {
                self.report
                    .warn("Canvas text-on-path and variable font axes became ordinary point text");
            }
            let family = &text.family;
            let font_id = format!("gfont-{}", family.to_ascii_lowercase().replace(' ', "-"));
            let mut style = json!({
                "fills":fills,"fontFamily":family,"fontId":font_id,"fontVariantId":"regular",
                "fontSize":text.size.to_string(),"fontWeight":"400","fontStyle":"normal",
                "letterSpacing":text.tracking.to_string(),"lineHeight":text.leading.to_string(),
                "textAlign":settings["align"],"textDecoration":"none","textTransform":"none"
            });
            let paragraphs = text
                .text
                .split('\n')
                .map(|line| {
                    let mut run = style.clone();
                    run["text"] = json!(line);
                    let mut paragraph = style.clone();
                    paragraph["type"] = json!("paragraph");
                    paragraph["children"] = json!([run]);
                    paragraph
                })
                .collect::<Vec<_>>();
            style["type"] = json!("root");
            style["children"] = json!([{"type":"paragraph-set","children":paragraphs}]);
            row["content"] = style;
            row["growType"] = json!("auto-width");
        } else if kind == "path" {
            row["content"] = export_path(layer, transform)?;
        }
        self.report.shapes += 1;
        Ok(row)
    }

    fn paint_record_id(&self, native: &str) -> Option<String> {
        let id = self.node_ids.get(native)?;
        let leaf = uid("component-leaf", id);
        Some(if self.records.contains_key(&leaf) {
            leaf
        } else {
            id.clone()
        })
    }

    fn interactions(&mut self) {
        for entry in &self.document.interactions {
            if entry.trigger == crate::PrototypeTrigger::Delay
                || entry.delay_ms.is_some_and(|delay| delay > 0)
            {
                self.report
                    .warn("Penpot export omitted timed Canvas prototype interactions");
                continue;
            }
            let Some(id) = self.paint_record_id(&entry.id) else {
                self.report
                    .warn("Some Canvas prototype hotspots refer to omitted shapes");
                continue;
            };
            let Some(board) = self.board_ids.get(entry.board.as_str()) else {
                continue;
            };
            let mut node = id.as_str();
            let on_board = loop {
                if node == board {
                    break true;
                }
                let Some(parent) = self
                    .records
                    .get(node)
                    .and_then(|row| row["parentId"].as_str())
                else {
                    break false;
                };
                if parent == ROOT {
                    break false;
                }
                node = parent;
            };
            if !on_board {
                self.report
                    .warn("Some Canvas hotspots are outside their Penpot screen");
                continue;
            }
            let mut interaction = json!({"eventType":"click"});
            match entry.action {
                Action::Navigate => {
                    let Some(target) = entry
                        .target
                        .as_ref()
                        .and_then(|target| self.board_ids.get(target.as_str()))
                    else {
                        continue;
                    };
                    interaction["actionType"] = json!("navigate");
                    interaction["destination"] = json!(target);
                    interaction["preserveScroll"] = json!(false);
                }
                Action::Back => interaction["actionType"] = json!("prev-screen"),
                Action::SetBoolean | Action::Branch => {
                    self.report
                        .warn("Penpot export omitted Canvas Boolean interactions");
                    continue;
                }
                Action::OpenOverlay | Action::SwapOverlay | Action::CloseOverlay => {
                    self.report
                        .warn("Penpot export omitted Canvas overlay interactions");
                    continue;
                }
            }
            self.records.get_mut(&id).expect("known hotspot")["interactions"] =
                json!([interaction]);
            self.report.interactions += 1;
        }
    }
}

fn contained(rect: Rect, board: &Artboard) -> bool {
    rect.x >= board.x - 1e-6
        && rect.y >= board.y - 1e-6
        && rect.right() <= board.x + board.width + 1e-6
        && rect.bottom() <= board.y + board.height + 1e-6
}

fn component_uuid(component: &str, variant: &str) -> String {
    uid("component", &format!("{component}\0{variant}"))
}

fn enclosing(rects: &[Rect]) -> Option<Rect> {
    let first = rects.first()?;
    let (x, y, right, bottom) = rects.iter().fold(
        (first.x, first.y, first.right(), first.bottom()),
        |old, rect| {
            (
                old.0.min(rect.x),
                old.1.min(rect.y),
                old.2.max(rect.right()),
                old.3.max(rect.bottom()),
            )
        },
    );
    Some(Rect {
        x,
        y,
        width: right - x,
        height: bottom - y,
    })
}

fn matrix([a, b, c, d, e, f]: [f64; 6]) -> Value {
    json!({"a":a,"b":b,"c":c,"d":d,"e":e,"f":f})
}

fn write_frame(row: &mut Value, frame: &Value, direction: &str) {
    row["layout"] = json!("flex");
    row["layoutFlexDir"] = json!(direction);
    row["layoutAlignItems"] = frame["align"].clone();
    row["layoutJustifyContent"] = json!(match frame["justify"].as_str() {
        Some("between") => "space-between",
        Some("around") => "space-around",
        Some("evenly") => "space-evenly",
        Some("center") => "center",
        Some("end") => "end",
        _ => "start",
    });
    row["layoutAlignContent"] = if frame["lines"] == "between" {
        json!("space-between")
    } else {
        json!("start")
    };
    row["layoutWrapType"] = if frame["wrap"] == true {
        json!("wrap")
    } else {
        json!("nowrap")
    };
    row["layoutGapType"] = json!("multiple");
    let gap = frame["gap"].as_f64().unwrap_or(0.0);
    let cross = frame["line_gap"].as_f64().unwrap_or(0.0);
    row["layoutGap"] = if direction == "row" {
        json!({"columnGap":gap,"rowGap":cross})
    } else {
        json!({"columnGap":cross,"rowGap":gap})
    };
    row["layoutPaddingType"] = json!("multiple");
    row["layoutPadding"] = json!({
        "p1":frame["padding"][0],"p2":frame["padding"][1],"p3":frame["padding"][2],"p4":frame["padding"][3]
    });
    row["layoutItemHSizing"] = sizing(frame["hug_width"] == true, false);
    row["layoutItemVSizing"] = sizing(frame["hug_height"] == true, false);
}

fn sizing(hug: bool, fill: bool) -> Value {
    json!(if hug {
        "auto"
    } else if fill {
        "fill"
    } else {
        "fix"
    })
}

fn write_layout_item(row: &mut Value, item: &Value) {
    for (native, foreign) in [
        ("min_width", "layoutItemMinW"),
        ("max_width", "layoutItemMaxW"),
        ("min_height", "layoutItemMinH"),
        ("max_height", "layoutItemMaxH"),
    ] {
        if let Some(value) = item.get(native) {
            row[foreign] = value.clone();
        }
    }
    if item["absolute"] == true {
        row["layoutItemAbsolute"] = json!(true);
    }
    if item["fill_width"] == true {
        row["layoutItemHSizing"] = sizing(false, true);
    }
    if item["fill_height"] == true {
        row["layoutItemVSizing"] = sizing(false, true);
    }
}

fn export_path(layer: &Layer, transform: Matrix) -> Result<Value, String> {
    let path = layer.d.as_ref().ok_or("missing Canvas path data")?;
    let [a, b, c, d, e, f] = transform.0;
    let sx = layer.width / layer.view_width.unwrap_or(layer.width);
    let sy = layer.height / layer.view_height.unwrap_or(layer.height);
    let to_world = |x: f64, y: f64| {
        let (x, y) = (layer.x + x * sx, layer.y + y * sy);
        (a * x + c * y + e, b * x + d * y + f)
    };
    let mut content = Vec::new();
    let mut current = (0.0, 0.0);
    let mut origin = current;
    for segment in path.segments() {
        let point = |index: usize| {
            to_world(
                segment.coordinates[index].value,
                segment.coordinates[index + 1].value,
            )
        };
        let item = match segment.command {
            b'M' | b'L' => {
                current = point(0);
                if segment.command == b'M' {
                    origin = current;
                }
                json!({"command":if segment.command==b'M'{"move-to"}else{"line-to"},"params":{"x":current.0,"y":current.1}})
            }
            b'Q' => {
                let control = point(0);
                let end = point(2);
                let c1 = (
                    current.0 + (control.0 - current.0) * 2.0 / 3.0,
                    current.1 + (control.1 - current.1) * 2.0 / 3.0,
                );
                let c2 = (
                    end.0 + (control.0 - end.0) * 2.0 / 3.0,
                    end.1 + (control.1 - end.1) * 2.0 / 3.0,
                );
                current = end;
                curve(c1, c2, end)
            }
            b'C' => {
                current = point(4);
                curve(point(0), point(2), current)
            }
            b'Z' => {
                current = origin;
                json!({"command":"close-path","params":{}})
            }
            _ => return Err("unsupported Canvas path segment in Penpot output".into()),
        };
        content.push(item);
    }
    Ok(json!(content))
}

fn curve(a: (f64, f64), b: (f64, f64), end: (f64, f64)) -> Value {
    json!({"command":"curve-to","params":{"c1x":a.0,"c1y":a.1,"c2x":b.0,"c2y":b.1,"x":end.0,"y":end.1}})
}
