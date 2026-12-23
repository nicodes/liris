use crate::stroke_style::Join;
use kurbo::{ParamCurve, PathEl, PathSeg, Shape as _, StrokeOpts};
use serde::{Deserialize, Serialize};

use super::{Document, Extent, Hierarchy, Layer, Matrix, Node, Point, Shape, layer_extent, point};
use crate::Artboard;

/// World-space rectangle used by the editor camera.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ViewBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Document {
    /// Reads fit bounds without editing the artboard or selecting geometry.
    ///
    /// Targets are `all`, `artboard`, `selection`, or `selection:ID[,ID…]`.
    pub fn view_bounds(&self, board: Option<&str>, target: &str) -> Result<ViewBounds, String> {
        if let Some(bent) = self.with_bent_groups()? {
            return bent.view_bounds(board, target);
        }
        let boards = self.artboards();
        let board = match board {
            None => &boards[0],
            Some(id) => boards
                .iter()
                .find(|board| board.id == id)
                .ok_or_else(|| format!("unknown artboard {id:?}"))?,
        };
        let artboard = ViewBounds {
            x: board.x,
            y: board.y,
            width: board.width,
            height: board.height,
        };
        // Publication page artwork is already cropped to its page in Studio.
        if target == "artboard" || target == "all" && self.managed_publication_board(&board.id) {
            return Ok(artboard);
        }
        let hierarchy = Hierarchy::new(self)?;
        let mut union = None;
        if target == "all" {
            self.validate_dash_work()?;
            for id in hierarchy.roots(self)? {
                if let Some(extent) = fit_extent(
                    self,
                    &hierarchy,
                    hierarchy.nodes[id],
                    Matrix::IDENTITY,
                    true,
                )? {
                    union = Some(merge(union, extent)?);
                }
            }
        } else {
            let ids = if target == "selection" {
                self.resolve_selection("@selection")?
            } else {
                target
                    .strip_prefix("selection:")
                    .ok_or("unknown view bounds target")?
            };
            if ids.len() > 8192 || ids.split(',').count() > 128 {
                return Err("too many selections to fit".into());
            }
            for id in ids.split(',') {
                let node = hierarchy
                    .nodes
                    .get(id)
                    .ok_or_else(|| format!("unknown layer or group {id:?}"))?;
                let parent = super::parent_transform(self, &hierarchy, id)?;
                union = Some(merge(
                    union,
                    super::node_extent(self, &hierarchy, *node, parent)?,
                )?);
            }
        }
        let Some(extent) = union else {
            return Ok(artboard);
        };
        let [x, y] = extent.min;
        let [right, bottom] = extent.max;
        let (width, height) = (right - x, bottom - y);
        if ![width, height].into_iter().all(f64::is_finite) {
            return Err("viewport bounds exceed the numeric range".into());
        }
        Ok(ViewBounds {
            x,
            y,
            width,
            height,
        })
    }

    pub(crate) fn fit_viewport(
        &self,
        board: &Artboard,
        target: Option<&str>,
    ) -> Result<ViewBounds, String> {
        if let Some(bent) = self.with_bent_groups()? {
            return bent.fit_viewport(board, target);
        }
        // A fit can be part of the same batch that supplies new dash geometry.
        self.validate_dash_work()?;
        let hierarchy = Hierarchy::new(self)?;
        let extent = match target {
            Some(id) => {
                let id = self.whole_id(id);
                let node = hierarchy
                    .nodes
                    .get(id)
                    .ok_or_else(|| format!("unknown layer or group {id:?}"))?;
                let parent = super::parent_transform(self, &hierarchy, id)?;
                fit_extent(self, &hierarchy, *node, parent, false)?
                    .ok_or("fit target has no geometry")?
            }
            None => {
                let mut union: Option<Extent> = None;
                for root in hierarchy.roots(self)? {
                    let item = fit_extent(
                        self,
                        &hierarchy,
                        hierarchy.nodes[root],
                        Matrix::IDENTITY,
                        true,
                    )?;
                    if let Some(extent) = item
                        && overlaps_board(extent, board)
                    {
                        union = Some(merge(union, extent)?);
                    }
                }
                union.ok_or("artboard has no overlapping painted artwork")?
            }
        };
        Ok(ViewBounds {
            x: extent.min[0],
            y: extent.min[1],
            width: fit_dimension(extent.max[0] - extent.min[0])?,
            height: fit_dimension(extent.max[1] - extent.min[1])?,
        })
    }
}

fn overlaps_board(extent: Extent, board: &Artboard) -> bool {
    let origin = [board.x, board.y];
    let end = [board.x + board.width, board.y + board.height];
    (0..2).all(|axis| extent.min[axis].max(origin[axis]) < extent.max[axis].min(end[axis]))
}

fn fit_dimension(size: f64) -> Result<f64, String> {
    if !size.is_finite() || size <= 0.0 {
        return Err("fit requires positive finite artwork dimensions".into());
    }
    if size > f64::from(u32::MAX) {
        return Err("fitted artboard exceeds the supported dimensions".into());
    }
    Ok(size.max(1.0))
}

fn merge(extent: Option<Extent>, next: Extent) -> Result<Extent, String> {
    let mut combined = extent.unwrap_or_else(Extent::empty);
    combined.include(next.min)?;
    combined.include(next.max)?;
    Ok(combined)
}

fn is_painted(layer: &Layer) -> bool {
    layer.visible
        && !layer.empty_path_text()
        && (matches!(layer.kind, Shape::Raster) || layer.fill != "none" || layer.stroke != "none")
}

fn has_paint(document: &Document, hierarchy: &Hierarchy<'_>, node: Node) -> bool {
    match node {
        Node::Layer(index) => is_painted(&document.layers[index]),
        Node::Group(index) => {
            let group = &document.groups[index];
            group.visible
                && group
                    .members
                    .iter()
                    .any(|id| has_paint(document, hierarchy, hierarchy.nodes[id.as_str()]))
        }
    }
}

pub(crate) fn fit_extent(
    document: &Document,
    hierarchy: &Hierarchy<'_>,
    node: Node,
    parent: Matrix,
    painted_only: bool,
) -> Result<Option<Extent>, String> {
    match node {
        Node::Layer(index) => {
            let layer = &document.layers[index];
            if layer.empty_path_text() || (painted_only && !is_painted(layer)) {
                return Ok(None);
            }
            if layer.stroke == "none" {
                return layer_extent(layer, parent).map(Some);
            }
            let stroked = stroke_extent(layer, parent)?;
            if layer.fill == "none" {
                return Ok(stroked);
            }
            let geometry = layer_extent(layer, parent)?;
            stroked.map_or(Ok(Some(geometry)), |stroke| {
                merge(Some(geometry), stroke).map(Some)
            })
        }
        Node::Group(index) => {
            let group = &document.groups[index];
            if painted_only && !group.visible {
                return Ok(None);
            }
            let world = parent.compose(group.transform)?;
            if let Some(mask) = &group.clip {
                if painted_only && !has_paint(document, hierarchy, node) {
                    return Ok(None);
                }
                let Node::Layer(index) = hierarchy.nodes[mask.as_str()] else {
                    unreachable!("validated vector mask");
                };
                let mask = &document.layers[index];
                if mask.empty_path_text() {
                    return Ok(None);
                }
                let extent = layer_extent(mask, world)?;
                if mask.visible
                    && mask.stroke != "none"
                    && let Some(stroke) = stroke_extent(mask, world)?
                {
                    return merge(Some(extent), stroke).map(Some);
                }
                return Ok(Some(extent));
            }
            let mut bounds = None;
            for member in &group.members {
                if let Some(child) = fit_extent(
                    document,
                    hierarchy,
                    hierarchy.nodes[member.as_str()],
                    world,
                    painted_only,
                )? {
                    bounds = Some(merge(bounds, child)?);
                }
            }
            Ok(bounds)
        }
    }
}

fn stroke_extent(layer: &Layer, parent: Matrix) -> Result<Option<Extent>, String> {
    if layer.has_ink() {
        let bounds = layer.ink_bounds(parent)?;
        let mut extent = Extent::empty();
        extent.include([bounds.x0, bounds.y0])?;
        extent.include([bounds.x1, bounds.y1])?;
        return Ok(Some(extent));
    }
    if layer.uses_document_stroke() {
        let stroke = layer.resolved_stroke(parent)?;
        let mut path = layer.fixed_stroke_path(parent)?;
        let origin = crate::stroke_style::fixed::elements_points(&path)
            .next()
            .unwrap_or_default();
        path.apply_affine(kurbo::Affine::translate((-origin.x, -origin.y)));
        let magnitude = crate::stroke_style::fixed::elements_points(&path)
            .fold(stroke.width, |m, p| m.max(p.x.abs()).max(p.y.abs()));
        let scale = fit_stroke_scale(magnitude);
        if !scale.recip().is_finite() {
            return Err("fixed stroke exceeds the fit precision".into());
        }
        path.apply_affine(kurbo::Affine::scale(scale.recip()));
        let origin = Matrix([1.0, 0.0, 0.0, 1.0, origin.x, origin.y]);
        return stroke_outline(&stroke, origin, scale, path.into_iter().collect());
    }
    let world = parent.compose(layer.transform.unwrap_or(Matrix::IDENTITY))?;
    let radius = layer.stroke_width / 2.0;
    let mut extent = Extent::empty();
    match layer.kind {
        Shape::Rectangle
            if !layer.stroke_style.dashes.is_empty()
                || layer.stroke_style.join != Join::Miter
                || layer.stroke_style.miter_limit < std::f64::consts::SQRT_2 =>
        {
            return stroke_primitive(layer, world);
        }
        Shape::Rectangle => {
            let x0 = layer.x - radius;
            let x1 = layer.x + layer.width + radius;
            let y0 = layer.y - radius;
            let y1 = layer.y + layer.height + radius;
            for corner in [[x0, y0], [x0, y1], [x1, y0], [x1, y1]] {
                extent.include(point(world, corner))?;
            }
        }
        Shape::Ellipse if !layer.stroke_style.dashes.is_empty() => {
            return stroke_primitive(layer, world);
        }
        Shape::Ellipse => {
            let geometry = layer_extent(layer, parent)?;
            let [a, b, c, d, ..] = world.0;
            let x = radius * a.hypot(c);
            let y = radius * b.hypot(d);
            extent.include([geometry.min[0] - x, geometry.min[1] - y])?;
            extent.include([geometry.max[0] + x, geometry.max[1] + y])?;
        }
        Shape::Path => return stroke_path(layer, world),
        Shape::Raster => unreachable!("validated raster layers have no stroke"),
    }
    Ok(Some(extent))
}

fn stroke_path(layer: &Layer, world: Matrix) -> Result<Option<Extent>, String> {
    let geometry = world.compose(Matrix([
        layer.width / layer.view_width.expect("validated path width"),
        0.0,
        0.0,
        layer.height / layer.view_height.expect("validated path height"),
        layer.x,
        layer.y,
    ]))?;
    let segments = layer.d.as_ref().expect("validated path").segments();
    let magnitude = segments
        .iter()
        .flat_map(|segment| &segment.coordinates)
        .map(|coordinate| coordinate.value.abs())
        .fold(layer.stroke_width, f64::max);
    let scale = fit_stroke_scale(magnitude);
    // Run curve offsetting in a bounded coordinate range.
    let mut elements = Vec::with_capacity(segments.len());
    let mut start = kurbo::Point::ORIGIN;
    let mut closed = false;
    for segment in segments {
        let p = |index: usize| {
            kurbo::Point::new(
                segment.coordinates[index].value / scale,
                segment.coordinates[index + 1].value / scale,
            )
        };
        if closed && matches!(segment.command, b'L' | b'Q' | b'C') {
            elements.push(PathEl::MoveTo(start));
        }
        closed = segment.command == b'Z';
        let element = match segment.command {
            b'M' => {
                start = p(0);
                PathEl::MoveTo(start)
            }
            b'L' => PathEl::LineTo(p(0)),
            b'Q' => PathEl::QuadTo(p(0), p(2)),
            b'C' => PathEl::CurveTo(p(0), p(2), p(4)),
            b'Z' => PathEl::ClosePath,
            _ => unreachable!("validated path"),
        };
        elements.push(element);
    }
    stroke_outline(
        &layer.resolved_stroke(Matrix::IDENTITY)?,
        geometry,
        scale,
        elements,
    )
}

fn stroke_primitive(layer: &Layer, world: Matrix) -> Result<Option<Extent>, String> {
    let scale = fit_stroke_scale(layer.width.max(layer.height).max(layer.stroke_width));
    let w = layer.width / scale;
    let h = layer.height / scale;
    let elements = if matches!(layer.kind, Shape::Rectangle) {
        kurbo::Rect::new(0.0, 0.0, w, h)
            .path_elements(1e-7)
            .collect()
    } else {
        kurbo::Ellipse::new((w / 2.0, h / 2.0), (w / 2.0, h / 2.0), 0.0)
            .path_elements(1e-7)
            .collect()
    };
    let geometry = world.compose(Matrix([1.0, 0.0, 0.0, 1.0, layer.x, layer.y]))?;
    stroke_outline(
        &layer.resolved_stroke(Matrix::IDENTITY)?,
        geometry,
        scale,
        elements,
    )
}

fn fit_stroke_scale(magnitude: f64) -> f64 {
    // A power of two preserves the ratio of exact lengths and dash intervals.
    // Arbitrary normalization can create a tiny trailing dash at a period boundary.
    let exponent = magnitude.to_bits() & (0x7ff_u64 << 52);
    if exponent == 0 {
        magnitude
    } else {
        f64::from_bits(exponent)
    }
}

fn stroke_outline(
    stroke: &crate::stroke_style::ResolvedStroke<'_>,
    geometry: Matrix,
    scale: f64,
    elements: Vec<PathEl>,
) -> Result<Option<Extent>, String> {
    let width = stroke.width / scale;
    if width == 0.0
        || stroke
            .style
            .dashes
            .iter()
            .any(|&dash| dash > 0.0 && dash / scale == 0.0)
    {
        return Err("stroke exceeds the fit precision".into());
    }
    let style = stroke.style.kurbo(width, scale);
    let stroked =
        std::panic::catch_unwind(|| kurbo::stroke(elements, &style, &StrokeOpts::default(), 1e-7))
            .map_err(|_| "path stroke bounds could not be measured")?;
    let transform = |p: kurbo::Point| -> Point { point(geometry, [p.x * scale, p.y * scale]) };
    let mut extent = Extent::empty();
    let mut painted = false;
    for segment in stroked.segments() {
        painted = true;
        match segment {
            PathSeg::Line(line) => {
                extent.include_segment(&[transform(line.start()), transform(line.end())])?
            }
            PathSeg::Quad(quad) => extent.include_segment(&[
                transform(quad.p0),
                transform(quad.p1),
                transform(quad.p2),
            ])?,
            PathSeg::Cubic(curve) => extent.include_segment(&[
                transform(curve.p0),
                transform(curve.p1),
                transform(curve.p2),
                transform(curve.p3),
            ])?,
        }
    }
    Ok(painted.then_some(extent))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn rect(id: &str, x: f64, y: f64, width: f64, height: f64) -> Value {
        json!({"op":"create","id":id,"kind":"rectangle","x":x,"y":y,"width":width,"height":height})
    }

    fn fit(id: &str, target: &str) -> Value {
        json!({"op":"fit_board","id":id,"target":target})
    }

    fn bounds(doc: &Document) -> (f64, f64, f64, f64) {
        let boards = doc.artboards();
        let board = &boards[0];
        (board.x, board.y, board.width, board.height)
    }

    #[test]
    fn viewport_bounds_measures_pasteboard_selection_and_artboard_without_editing() {
        let mut doc = Document::new(4096, 2304).unwrap();
        let empty = doc.view_bounds(None, "all").unwrap();
        assert_eq!(
            (empty.x, empty.y, empty.width, empty.height),
            (0.0, 0.0, 4096.0, 2304.0)
        );
        doc.edit(&[
            rect("rose", -1100.0, -450.0, 360.0, 280.0),
            rect("mint", 1820.0, 930.0, 210.0, 160.0),
            rect("hidden", -5000.0, -3000.0, 50.0, 50.0),
            json!({"op":"set","id":"hidden","visible":false}),
            json!({"op":"add_board","id":"side","name":"Side","x":-1150.5,"y":-500.25,"width":460,"height":400}),
            json!({"op":"select","id":"mint"}),
        ]).unwrap();
        let before = doc.inspect();
        let all = doc.view_bounds(None, "all").unwrap();
        assert_eq!(
            (all.x, all.y, all.width, all.height),
            (-1100.0, -450.0, 3130.0, 1540.0)
        );
        let selection = doc.view_bounds(None, "selection").unwrap();
        assert_eq!(
            (selection.x, selection.y, selection.width, selection.height),
            (1820.0, 930.0, 210.0, 160.0)
        );
        let multiple = doc.view_bounds(None, "selection:rose,mint").unwrap();
        assert_eq!((multiple.x, multiple.width), (-1100.0, 3130.0));
        let board = doc.view_bounds(Some("side"), "artboard").unwrap();
        assert_eq!(
            (board.x, board.y, board.width, board.height),
            (-1150.5, -500.25, 460.0, 400.0)
        );
        assert!(doc.view_bounds(Some("absent"), "all").is_err());
        assert!(doc.view_bounds(None, "selection:absent").is_err());
        assert_eq!(doc.inspect(), before);
    }

    #[test]
    fn default_fit_uses_whole_bounds_of_overlapping_painted_roots() {
        let mut doc = Document::new(100, 80).unwrap();
        doc.edit(&[
            rect("base", 20.0, 15.0, 30.0, 15.0),
            rect("partial", 95.0, 10.0, 22.0, 30.0),
            rect("touch", 100.0, 0.0, 20.0, 75.0),
            rect("outside", 220.0, 0.0, 40.0, 40.0),
            rect("hidden", 0.0, 0.0, 40.0, 75.0),
            rect("unpainted", 0.0, 0.0, 40.0, 75.0),
            rect("transparent", 8.0, 52.0, 12.0, 10.0),
            rect("locked", 35.0, 64.0, 20.0, 4.0),
            json!({"op":"set","id":"hidden","visible":false}),
            json!({"op":"set","id":"unpainted","fill":"none"}),
            json!({"op":"set","id":"transparent","opacity":0}),
            json!({"op":"set","id":"locked","locked":true}),
        ])
        .unwrap();
        let before = doc.inspect();
        doc.edit(&[json!({"op":"fit_board","id":"main"})]).unwrap();
        assert_eq!(bounds(&doc), (8.0, 10.0, 109.0, 58.0));
        let mut after = doc.inspect();
        after.as_object_mut().unwrap().remove("artboards");
        assert_eq!(before, after);
    }

    #[test]
    fn resolves_selection_at_batch_start_and_allows_named_art_outside_viewport() {
        let mut doc = Document::new(80, 80).unwrap();
        doc.edit(&[
            rect("inside", 5.0, 5.0, 18.0, 12.0),
            rect("art", 160.25, -100.125, 31.25, 20.25),
            json!({"op":"select","id":"art"}),
        ])
        .unwrap();
        doc.edit(&[
            json!({"op":"select","id":"inside"}),
            fit("main", "@selection"),
        ])
        .unwrap();
        assert_eq!(bounds(&doc), (160.25, -100.125, 31.25, 20.25));
        assert_eq!(doc.inspect()["selection"], "inside");
        doc.edit(&[fit("main", "art")]).unwrap();
        assert_eq!(bounds(&doc), (160.25, -100.125, 31.25, 20.25));
        let reopened: Document = serde_json::from_value(doc.inspect()).unwrap();
        assert!(
            reopened
                .svg()
                .unwrap()
                .contains("viewBox=\"160.25 -100.125 31.25 20.25\"")
        );
    }

    #[test]
    fn transformed_groups_use_mask_geometry_while_direct_targets_remain_unclipped() {
        let mut doc = Document::new(80, 80).unwrap();
        doc.edit(&[
            rect("content", 0.0, 0.0, 60.0, 60.0),
            rect("mask", 10.0, 12.0, 20.0, 25.0),
            json!({"op":"group","id":"masked","members":["content","mask"]}),
            json!({"op":"clip","id":"masked","mask":"mask"}),
            rect("unseen", 0.0, 0.0, 100.0, 100.0),
            json!({"op":"set","id":"unseen","visible":false}),
            json!({"op":"group","id":"outer","members":["masked","unseen"]}),
            json!({"op":"transform","id":"outer","matrix":[0,1,-1,0,160,95]}),
            fit("main", "masked"),
        ])
        .unwrap();
        assert_eq!(bounds(&doc), (123.0, 105.0, 25.0, 20.0));
        assert_eq!(doc.bounds("masked").unwrap().width, 25.0);
        doc.edit(&[fit("main", "content")]).unwrap();
        assert_eq!(bounds(&doc), (100.0, 95.0, 60.0, 60.0));
        doc.edit(&[fit("main", "outer")]).unwrap();
        assert_eq!(bounds(&doc), (60.0, 95.0, 100.0, 100.0));
        doc.edit(&[json!({"op":"fit_board","id":"main"})]).unwrap();
        assert_eq!(bounds(&doc), (123.0, 105.0, 25.0, 20.0));
    }

    #[test]
    fn includes_stroke_extents_without_changing_geometry_bounds() {
        let mut doc = Document::new(140, 100).unwrap();
        doc.edit(&[
            rect("outlined", 11.25, 10.5, 15.0, 13.0),
            json!({"op":"set","id":"outlined","stroke":"#f00","stroke_width":5}),
        ])
        .unwrap();
        assert_eq!(doc.bounds("outlined").unwrap().width, 15.0);
        doc.edit(&[fit("main", "outlined")]).unwrap();
        assert_eq!(bounds(&doc), (8.75, 8.0, 20.0, 18.0));

        let mut doc = Document::new(140, 100).unwrap();
        let cos = 30.0_f64.to_radians().cos();
        let sin = 30.0_f64.to_radians().sin();
        doc.edit(&[
            rect("rotated", 0.0, 0.0, 45.0, 35.0),
            json!({"op":"set","id":"rotated","stroke":"#f00","stroke_width":4}),
            json!({"op":"transform","id":"rotated","matrix":[cos,sin,-sin,cos,60,15]}),
            fit("main", "rotated"),
        ])
        .unwrap();
        let (x, y, width, height) = bounds(&doc);
        assert!((x - (60.0 - 2.0 * cos - 37.0 * sin)).abs() < 1e-12);
        assert!((y - (15.0 - 2.0 * sin - 2.0 * cos)).abs() < 1e-12);
        assert!((width - (49.0 * cos + 39.0 * sin)).abs() < 1e-12);
        assert!((height - (49.0 * sin + 39.0 * cos)).abs() < 1e-12);

        let mut doc = Document::new(140, 100).unwrap();
        doc.edit(&[
            json!({"op":"create","id":"line","kind":"path","x":15,"y":18,"width":28,"height":10,
                "d":"M0 0 L20 0","stroke":"#abc","stroke_width":4,"fill":"none"}),
            json!({"op":"set","id":"line","width":56,"height":30}),
            json!({"op":"fit_board","id":"main"}),
        ])
        .unwrap();
        let (x, y, width, height) = bounds(&doc);
        assert!((x - 15.0).abs() < 1e-12 && (y - 12.0).abs() < 1e-12);
        assert_eq!((width, height), (40.0, 12.0));
        assert_eq!(doc.bounds("line").unwrap().height, 0.0);
    }

    #[test]
    fn positive_subpixel_fit_keeps_artwork_and_clamps_only_viewport_size() {
        let mut doc = Document::new(20, 20).unwrap();
        doc.edit(&[rect("tiny", 5.25, 7.9, 0.25, 0.55)]).unwrap();
        let original = doc.inspect()["layers"].clone();
        doc.edit(&[json!({"op":"fit_board","id":"main"})]).unwrap();
        assert_eq!(bounds(&doc), (5.25, 7.9, 1.0, 1.0));
        assert_eq!(doc.inspect()["layers"], original);
        assert!(doc.svg().unwrap().contains(r#"viewBox="5.25 7.9 1 1""#));
    }

    #[test]
    fn fit_dashes_do_not_add_phantom_caps_on_an_exact_period_boundary() {
        for (cap, x, width) in [("butt", 20.0, 90.0), ("square", 15.0, 100.0)] {
            let mut doc = Document::new(160, 96).unwrap();
            doc.edit(&[
                json!({"op":"create","kind":"path","id":"mark","x":20,"y":39,"width":100,"height":2,
                       "d":"M0 1 L100 1","fill":"none","stroke":"#200","stroke_width":10,
                       "stroke_style":{"cap":cap,"dashes":[10,10]}}),
                fit("main", "mark"),
            ])
            .unwrap();
            let actual = bounds(&doc);
            assert!((x - actual.0).abs() < 1e-7);
            assert!((35.0 - actual.1).abs() < 1e-7);
            assert!((width - actual.2).abs() < 1e-7, "{cap} {actual:?}");
            assert!((10.0 - actual.3).abs() < 1e-7);
        }
    }

    #[test]
    fn raster_fit_retains_the_whole_layer_rectangle() {
        let png = crate::png_render::encode_png(4, 3, [255, 0, 0, 0].repeat(12)).unwrap();
        let mut doc = Document::from_png(&png, "transparent").unwrap();
        doc.edit(&[
            json!({"op":"move","id":"transparent","x":1.25,"y":-2}),
            json!({"op":"set","id":"transparent","width":5.25,"height":5,"opacity":0}),
            json!({"op":"fit_board","id":"main"}),
        ])
        .unwrap();
        assert_eq!(bounds(&doc), (1.25, -2.0, 5.25, 5.0));
    }

    #[test]
    fn invalid_and_locked_fits_rollback_the_entire_batch() {
        let mut doc = Document::new(100, 80).unwrap();
        let original = doc.inspect();
        for invalid in [
            json!({"op":"fit_board","id":"main"}),
            json!({"op":"fit_board","id":"main","target":null}),
            json!({"op":"fit_board","id":"main","target":"@selection"}),
            json!({"op":"fit_board","id":"@selection"}),
            json!({"op":"fit_board","id":"main","extra":1}),
            fit("main", "missing"),
        ] {
            assert!(
                doc.edit(&[json!({"op":"set_board","id":"main","x":1}), invalid.clone(),])
                    .is_err(),
                "{invalid}"
            );
            assert_eq!(doc.inspect(), original);
        }
        doc.edit(&[
            rect("wide", 0.0, 0.0, f64::from(u32::MAX) + 1.0, 12.0),
            json!({"op":"create","id":"line","kind":"path","x":0,"y":0,"width":20,"height":20,"d":"M0 0 L10 0"}),
            json!({"op":"add_board","id":"locked","name":"Locked","x":0,"y":0,"width":100,"height":80}),
            json!({"op":"set_board","id":"locked","locked":true}),
        ]).unwrap();
        let before = doc.inspect();
        for invalid in [
            fit("main", "wide"),
            fit("main", "line"),
            fit("locked", "wide"),
        ] {
            assert!(doc.edit(&[invalid]).is_err());
            assert_eq!(doc.inspect(), before);
        }
        assert_eq!(fit_dimension(0.25).unwrap(), 1.0);
        assert_eq!(fit_dimension(10.0001).unwrap(), 10.0001);
    }
}
