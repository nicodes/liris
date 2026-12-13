use kurbo::{Cap, Join, ParamCurve, PathEl, PathSeg, Stroke, StrokeOpts};

use super::{Document, Extent, Hierarchy, Layer, Matrix, Node, Point, Shape, layer_extent, point};
use crate::Artboard;

pub(crate) struct FitViewport {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
}

impl Document {
    pub(crate) fn fit_viewport(
        &self,
        board: &Artboard,
        target: Option<&str>,
    ) -> Result<FitViewport, String> {
        let hierarchy = Hierarchy::new(self)?;
        let extent = match target {
            Some(id) => {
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
        Ok(FitViewport {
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

fn fit_extent(
    document: &Document,
    hierarchy: &Hierarchy<'_>,
    node: Node,
    parent: Matrix,
    painted_only: bool,
) -> Result<Option<Extent>, String> {
    match node {
        Node::Layer(index) => {
            let layer = &document.layers[index];
            if painted_only && !is_painted(layer) {
                return Ok(None);
            }
            if layer.stroke == "none" {
                return layer_extent(layer, parent).map(Some);
            }
            let stroked = stroke_extent(layer, parent)?;
            if painted_only && layer.fill == "none" {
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
    let world = parent.compose(layer.transform.unwrap_or(Matrix::IDENTITY))?;
    let radius = layer.stroke_width / 2.0;
    let mut extent = Extent::empty();
    match layer.kind {
        Shape::Rectangle => {
            let x0 = layer.x - radius;
            let x1 = layer.x + layer.width + radius;
            let y0 = layer.y - radius;
            let y1 = layer.y + layer.height + radius;
            for corner in [[x0, y0], [x0, y1], [x1, y0], [x1, y1]] {
                extent.include(point(world, corner))?;
            }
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
    let scale = segments
        .iter()
        .flat_map(|segment| &segment.coordinates)
        .map(|coordinate| coordinate.value.abs())
        .fold(layer.stroke_width, f64::max);
    let width = layer.stroke_width / scale;
    if width == 0.0 {
        return Err("path stroke exceeds the fit precision".into());
    }

    // Run curve offsetting in a bounded coordinate range. Strokes use the
    // same butt caps and miter joins as the exported SVG.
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
    let style = Stroke::new(width)
        .with_caps(Cap::Butt)
        .with_join(Join::Miter);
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
