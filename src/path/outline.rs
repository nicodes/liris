use kurbo::{Affine, BezPath, PathEl, Point, Shape as _, StrokeOpts};

use super::PathData;
use crate::{
    Document, FillRule, Layer, Shape, bounds::parent_transform, default_stroke,
    default_stroke_width, groups::Hierarchy,
};

pub const MAX_OUTLINE_SOURCE_COMMANDS: usize = 2_048;
pub const MAX_OUTLINE_OUTPUT_COMMANDS: usize = 16_384;
const MAX_OUTLINE_DASH_INTERVALS: f64 = 8_192.0;
const STROKE_TOLERANCE: f64 = 0.01;

#[derive(serde::Serialize)]
pub struct StrokeOutline {
    pub id: String,
    pub outline_id: String,
    pub contours: usize,
    pub commands: usize,
    pub retains_fill: bool,
    pub bounds: [f64; 4],
    pub transform: [f64; 6],
    pub path: String,
}

impl Document {
    /// Computes editable fill geometry from a static path's painted stroke.
    pub fn preview_outline_stroke(&self, id: &str) -> Result<StrokeOutline, String> {
        let id = self.resolve_selection(id)?;
        let index = self.unlocked_index(id)?;
        let layer = &self.layers[index];
        if !matches!(layer.kind, Shape::Path) || layer.typography.is_some() {
            return Err("Choose an editable vector path".into());
        }
        if layer.stroke == "none" || layer.stroke_width <= 0.0 {
            return Err("Choose a path with a painted stroke".into());
        }
        if self.publication.is_some()
            || layer.guide
            || layer.keep_area
            || layer.span.is_some()
            || !layer.keyframes.is_empty()
            || self.expressions.contains_key(id)
            || layer.instance.is_some()
            || layer.envelope.is_some()
            || !layer.effects.is_empty()
        {
            return Err(
                "Choose a static path outside Publication, guides, motion and live effects".into(),
            );
        }
        let hierarchy = Hierarchy::new(self)?;
        let mut node = id;
        loop {
            if self.components.clipboard_member(node)
                || self.component_incompatible_compound_node(node)
            {
                return Err("Choose a path outside components and live compounds".into());
            }
            let Some(&parent) = hierarchy.parents.get(node) else {
                break;
            };
            let group = &self.groups[parent];
            if group.clip.as_deref() == Some(node) || group.frame.is_some() {
                return Err("Choose a path outside clipping masks and layout frames".into());
            }
            node = &group.id;
        }
        let retains_fill = layer.fill != "none"
            || layer.gradient.is_some()
            || layer.pattern.is_some()
            || layer.fill_token.is_some();
        if retains_fill && (layer.opacity != 1.0 || !layer.blend.is_normal()) {
            return Err("A path with both paints requires full opacity and normal blending to outline its stroke".into());
        }

        let parent = parent_transform(self, &hierarchy, id)?;
        let world = Affine::new(layer.stroke_geometry_matrix(parent)?.0);
        if layer.stroke_style.edge.is_some() {
            return Err("A stroke with an edge has two colors. Remove the edge before you outline the stroke".into());
        }
        let outline = if layer.has_ink() {
            layer.ink_outline()?
        } else {
            self.plain_outline(layer, parent, world)?
        };
        let bounds = (world * &outline).bounding_box();
        if !bounds.is_finite() || bounds.width() <= 0.0 || bounds.height() <= 0.0 {
            return Err("The outlined stroke has no finite painted area".into());
        }
        let contours = outline
            .elements()
            .iter()
            .filter(|element| matches!(element, PathEl::ClosePath))
            .count();
        if contours == 0 {
            return Err("The stroke left no closed outline contours".into());
        }
        let path = PathData::try_from(if layer.has_ink() {
            crate::ink::points::path_data(&outline)
        } else {
            outline.to_svg()
        })?;
        let outline_id = if retains_fill {
            let base = format!("{id}-outline");
            let mut candidate = base.clone();
            for suffix in 2.. {
                if !hierarchy.nodes.contains_key(candidate.as_str()) {
                    break;
                }
                candidate = format!("{base}-{suffix}");
            }
            candidate
        } else {
            id.to_owned()
        };
        Ok(StrokeOutline {
            id: id.to_owned(),
            outline_id,
            retains_fill,
            contours,
            commands: outline.elements().len(),
            bounds: [bounds.x0, bounds.y0, bounds.width(), bounds.height()],
            transform: world.as_coeffs(),
            path: path.as_str().to_owned(),
        })
    }

    fn plain_outline(
        &self,
        layer: &Layer,
        parent: crate::Matrix,
        world: Affine,
    ) -> Result<BezPath, String> {
        let resolved = layer.resolved_stroke(parent)?;
        let mut path = centerline(layer.d.as_ref().expect("validated path data"))?;
        let document_stroke = layer.uses_document_stroke();
        if document_stroke {
            path.apply_affine(world);
        }
        let outline = stroke_geometry(
            path,
            &resolved,
            if document_stroke {
                Affine::IDENTITY
            } else {
                world
            },
        )?;
        Ok(if document_stroke {
            world.inverse() * &outline
        } else {
            outline
        })
    }

    pub(crate) fn outline_stroke(&mut self, id: &str) -> Result<(), String> {
        let plan = self.preview_outline_stroke(id)?;
        let index = self.unlocked_index(&plan.id)?;
        let mut outline = self.layers[index].clone();
        outline.id = plan.outline_id.clone();
        outline.fill = outline.stroke.clone();
        outline.fill_token = outline.stroke_token.take();
        outline.fill_rule = FillRule::Nonzero;
        outline.gradient = None;
        outline.pattern = None;
        outline.d = Some(PathData::try_from(plan.path)?);
        outline.points = None;
        remove_stroke(&mut outline);
        if plan.retains_fill {
            let hierarchy = Hierarchy::new(self)?;
            if let Some(&parent) = hierarchy.parents.get(plan.id.as_str()) {
                let members = &mut self.groups[parent].members;
                let position = members
                    .iter()
                    .position(|id| id == &plan.id)
                    .expect("validated group member");
                members.insert(position + 1, plan.outline_id.clone());
            }
            remove_stroke(&mut self.layers[index]);
            outline.name = None;
            self.layers.insert(index + 1, outline);
        } else {
            self.layers[index] = outline;
        }
        self.selection = Some(plan.outline_id);
        Ok(())
    }
}

fn remove_stroke(layer: &mut Layer) {
    layer.stroke = default_stroke();
    layer.stroke_width = default_stroke_width();
    layer.stroke_token = None;
    layer.stroke_style = Default::default();
    layer.points = None;
}

fn centerline(path: &PathData) -> Result<BezPath, String> {
    let mut result = BezPath::new();
    let mut start = Point::ORIGIN;
    let mut closed = false;
    let segments = path.bounded_segments(MAX_OUTLINE_SOURCE_COMMANDS).map_err(|_| {
        format!("Stroke conversion supports at most {MAX_OUTLINE_SOURCE_COMMANDS} source path commands")
    })?;
    for segment in segments {
        let point = |index: usize| {
            Point::new(
                segment.coordinates[index].value,
                segment.coordinates[index + 1].value,
            )
        };
        if closed && matches!(segment.command, b'L' | b'Q' | b'C') {
            result.move_to(start);
        }
        match segment.command {
            b'M' => {
                start = point(0);
                result.move_to(start);
            }
            b'L' => result.line_to(point(0)),
            b'Q' => result.quad_to(point(0), point(2)),
            b'C' => result.curve_to(point(0), point(2), point(4)),
            b'Z' => result.close_path(),
            _ => unreachable!("validated SVG path"),
        }
        closed = segment.command == b'Z';
    }
    Ok(result)
}

fn stroke_geometry(
    path: BezPath,
    stroke: &crate::stroke_style::ResolvedStroke<'_>,
    render_transform: Affine,
) -> Result<BezPath, String> {
    let bounds = path.control_box();
    let origin = bounds.origin().to_vec2();
    let magnitude = bounds.width().max(bounds.height()).max(stroke.width);
    if !bounds.is_finite() || !magnitude.is_finite() {
        return Err("Stroke geometry exceeds numeric limits".into());
    }
    let exponent = magnitude.to_bits() & (0x7ff_u64 << 52);
    let scale = if exponent == 0 {
        magnitude
    } else {
        f64::from_bits(exponent)
    };
    let width = stroke.width / scale;
    if !width.is_finite()
        || width == 0.0
        || stroke
            .style
            .dashes
            .iter()
            .any(|&dash| dash > 0.0 && dash / scale == 0.0)
    {
        return Err("Stroke width or dashes exceed outline precision".into());
    }
    let normalized = Affine::scale(1.0 / scale) * (Affine::translate(-origin) * path);
    if !normalized.is_finite() {
        return Err("Stroke geometry exceeds outline precision".into());
    }
    let period: f64 = stroke.style.dashes.iter().sum();
    if period > 0.0 {
        let (length, contours) = crate::stroke_style::kurbo_control_length(&normalized);
        let intervals =
            ((length * scale / period).ceil() + contours as f64) * stroke.style.dashes.len() as f64;
        if !intervals.is_finite() || intervals > MAX_OUTLINE_DASH_INTERVALS {
            return Err(format!(
                "Stroke exceeds the outline limit of {MAX_OUTLINE_DASH_INTERVALS:.0} dash intervals"
            ));
        }
    }
    let [a, b, c, d, ..] = render_transform.as_coeffs();
    let scale_in_doc = scale * (a.hypot(b) + c.hypot(d));
    let tolerance = (STROKE_TOLERANCE / scale_in_doc).min(1e-6);
    if !tolerance.is_finite() || tolerance < 1e-10 {
        return Err("Stroke transform exceeds bounded outline precision".into());
    }
    let style = stroke.style.kurbo(width, scale);
    let outline = std::panic::catch_unwind(|| {
        kurbo::stroke(normalized, &style, &StrokeOpts::default(), tolerance)
    })
    .map_err(|_| "Stroke geometry could not be outlined")?;
    if outline.elements().len() > MAX_OUTLINE_OUTPUT_COMMANDS {
        return Err(format!(
            "Stroke outline exceeds {MAX_OUTLINE_OUTPUT_COMMANDS} path commands"
        ));
    }
    // Kurbo can end a painted contour at its starting point without a ClosePath.
    // Make that closure explicit so editing a node preserves the filled contour.
    let mut closed = BezPath::new();
    let mut open = false;
    for element in outline {
        if open && matches!(element, PathEl::MoveTo(_)) {
            closed.close_path();
        }
        open = !matches!(element, PathEl::ClosePath);
        closed.push(element);
    }
    if open {
        closed.close_path();
    }
    if closed.elements().len() > MAX_OUTLINE_OUTPUT_COMMANDS {
        return Err(format!(
            "Stroke outline exceeds {MAX_OUTLINE_OUTPUT_COMMANDS} path commands"
        ));
    }
    Ok(Affine::translate(origin) * Affine::scale(scale) * closed)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn dashed_round_stroke_becomes_closed_contours_without_other_changes() {
        let mut doc = Document::new(120, 64).unwrap();
        doc.edit(&[json!({
            "op":"create","kind":"path","id":"ribbon","x":6,"y":7,"width":100,"height":24,
            "d":"M 10 14 L 86 14","fill":"none","stroke":"#3d8b8a","stroke_width":4,
            "stroke_style":{"cap":"round","join":"round","dashes":[10,10]},
        })])
        .unwrap();
        let before = serde_json::to_vec(&doc).unwrap();
        let outline = doc.preview_outline_stroke("ribbon").unwrap();
        assert_eq!(outline.contours, 4);
        assert!(
            outline
                .bounds
                .iter()
                .zip([14.0, 19.0, 74.0, 4.0])
                .all(|(actual, expected)| (actual - expected).abs() < 1e-5)
        );
        assert_eq!(serde_json::to_vec(&doc).unwrap(), before);
        doc.edit(&[json!({"op":"outline_stroke","id":"ribbon"})])
            .unwrap();
        let state = doc.inspect();
        assert_eq!(state["layers"].as_array().unwrap().len(), 1);
        assert_eq!(state["layers"][0]["id"], "ribbon");
        assert_eq!(state["layers"][0]["fill"], "#3d8b8a");
        assert_eq!(state["layers"][0]["stroke"], "none");
        assert_eq!(state["layers"][0]["d"], outline.path);
    }

    #[test]
    fn retains_painted_fill_below_outline_at_the_same_group_position() {
        let mut doc = Document::new(120, 64).unwrap();
        doc.edit(&[
            json!({"op":"create","kind":"rectangle","id":"back","x":0,"y":0,"width":100,"height":40}),
            json!({"op":"create","kind":"path","id":"tile","x":5,"y":8,"width":25,"height":24,
                "d":"M 2 2 L 22 2 L 22 21 L 2 21 Z","fill":"#bad673","stroke":"#793d6a","stroke_width":4}),
            json!({"op":"create","kind":"rectangle","id":"front","x":1,"y":1,"width":20,"height":10}),
            json!({"op":"group","id":"group","members":["back","tile","front"]}),
        ]).unwrap();
        let outline = doc.preview_outline_stroke("tile").unwrap();
        assert_eq!(outline.contours, 2);
        assert!(outline.retains_fill);
        doc.edit(&[json!({"op":"outline_stroke","id":"tile"})])
            .unwrap();
        let state = doc.inspect();
        assert_eq!(
            state["groups"][0]["members"],
            json!(["back", "tile", "tile-outline", "front"])
        );
        assert_eq!(state["layers"][1]["fill"], "#bad673");
        assert_eq!(state["layers"][1]["stroke"], "none");
        assert_eq!(state["layers"][2]["fill"], "#793d6a");
        assert_eq!(state["layers"][2]["d"], outline.path);
        assert_eq!(state["selection"], "tile-outline");
    }

    #[test]
    fn refuses_unrepresentable_compositing_without_writing() {
        let mut doc = Document::new(120, 64).unwrap();
        doc.edit(&[json!({"op":"create","kind":"path","id":"tile","x":5,"y":8,"width":28,"height":24,
            "d":"M 2 2 L 22 2 L 22 21 Z","fill":"#bad673","stroke":"#793d6a","stroke_width":4,"opacity":0.5})]).unwrap();
        let saved = serde_json::to_vec(&doc).unwrap();
        assert!(
            doc.edit(&[json!({"op":"outline_stroke","id":"tile"})])
                .unwrap_err()
                .contains("full opacity")
        );
        assert_eq!(serde_json::to_vec(&doc).unwrap(), saved);
    }
}
