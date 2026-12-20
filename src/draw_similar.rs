use serde_json::{Value, json};

use crate::{Document, Layer, Shape, color_tokens::same_color, groups::Hierarchy};

pub const DRAW_SIMILAR_CRITERIA: &[&str] = &[
    "fill",
    "stroke",
    "stroke-weight",
    "fill-and-stroke",
    "shape",
    "opacity",
    "blend",
];

enum Criterion {
    Fill,
    Stroke,
    StrokeWeight,
    FillAndStroke,
    Shape,
    Opacity,
    Blend,
}

impl Criterion {
    fn parse(by: &str) -> Result<Self, String> {
        match by {
            "fill" => Ok(Self::Fill),
            "stroke" => Ok(Self::Stroke),
            "stroke-weight" => Ok(Self::StrokeWeight),
            "fill-and-stroke" => Ok(Self::FillAndStroke),
            "shape" => Ok(Self::Shape),
            "opacity" => Ok(Self::Opacity),
            "blend" => Ok(Self::Blend),
            _ => Err(format!(
                "Choose a similarity criterion: {}",
                DRAW_SIMILAR_CRITERIA.join(", ")
            )),
        }
    }

    fn value(&self, layer: &Layer) -> Option<Value> {
        let solid_fill = || {
            (layer.gradient.is_none()
                && layer.pattern.is_none()
                && layer.typography.is_none()
                && !matches!(layer.kind, Shape::Raster))
            .then_some(&layer.fill)
        };
        let has_stroke = layer.stroke != "none" && layer.stroke_width > 0.0;
        let stroke = || {
            (!matches!(layer.kind, Shape::Raster) && layer.typography.is_none()).then_some(
                if has_stroke {
                    layer.stroke.as_str()
                } else {
                    "none"
                },
            )
        };
        let shape = || {
            if layer.typography.is_some() {
                "text"
            } else {
                match layer.kind {
                    Shape::Rectangle => "rectangle",
                    Shape::Ellipse => "ellipse",
                    Shape::Path => "path",
                    Shape::Raster => "raster",
                }
            }
        };
        Some(match self {
            Self::Fill => json!(solid_fill()?),
            Self::Stroke => json!(stroke()?),
            Self::StrokeWeight => {
                json!(stroke().map(|_| if has_stroke { layer.stroke_width } else { 0.0 })?)
            }
            Self::FillAndStroke => json!([solid_fill()?, stroke()?]),
            Self::Shape => json!(shape()),
            Self::Opacity => json!(layer.opacity),
            Self::Blend => json!(layer.blend),
        })
    }

    fn matches(&self, reference: &Value, candidate: &Value) -> bool {
        let paints_match = |left: &Value, right: &Value| {
            left.as_str()
                .zip(right.as_str())
                .is_some_and(|(left, right)| left == right || same_color(left, right))
        };
        match self {
            Self::Fill | Self::Stroke => paints_match(reference, candidate),
            Self::FillAndStroke => {
                paints_match(&reference[0], &candidate[0])
                    && paints_match(&reference[1], &candidate[1])
            }
            _ => reference == candidate,
        }
    }
}

pub(super) fn private_layer(
    document: &Document,
    tree: &Hierarchy<'_>,
    layer: &Layer,
) -> Option<&'static str> {
    if layer.instance.is_some() {
        return Some("instance");
    }
    if layer.guide {
        return Some("guide");
    }
    if document.component_incompatible_compound_node(&layer.id) {
        return Some("compound");
    }
    if tree
        .parents
        .get(layer.id.as_str())
        .is_some_and(|&index| document.groups[index].clip.as_deref() == Some(layer.id.as_str()))
    {
        return Some("clip_mask");
    }
    None
}

pub(super) fn ineligible_layer(
    document: &Document,
    tree: &Hierarchy<'_>,
    layer: &Layer,
) -> Option<&'static str> {
    if !layer.visible {
        return Some("hidden");
    }
    if layer.locked || layer.track_locked {
        return Some("locked");
    }
    let mut id = layer.id.as_str();
    while let Some(&index) = tree.parents.get(id) {
        let parent = &document.groups[index];
        if !parent.visible {
            return Some("hidden_ancestor");
        }
        id = &parent.id;
    }
    None
}

impl Document {
    /// Looks up editable Draw leaves by a saved attribute in bottom-to-top stack order.
    pub fn find_similar_draw_layers(&self, basis: &str, by: &str) -> Result<Value, String> {
        let criterion = Criterion::parse(by)?;
        let id = self.resolve_selection(basis)?;
        let tree = Hierarchy::new(self)?;
        if matches!(tree.nodes.get(id), Some(crate::groups::Node::Group(_))) {
            return Err("Choose one layer inside the group as the similarity reference".into());
        }
        let layer = &self.layers[self.layer_index(id)?];
        if let Some(reason) =
            private_layer(self, &tree, layer).or_else(|| ineligible_layer(self, &tree, layer))
        {
            return Err(format!(
                "The reference layer {id:?} cannot be selected for this query ({reason})"
            ));
        }
        let value = criterion.value(layer).ok_or("This layer has no supported saved value for that criterion. Paint matching uses solid fills and strokes or None.")?;
        let mut ids = Vec::new();
        let mut skipped = Vec::new();
        let mut unsupported = 0;
        for layer in &self.layers {
            if private_layer(self, &tree, layer).is_some() {
                unsupported += 1;
                continue;
            }
            let Some(candidate) = criterion.value(layer) else {
                unsupported += 1;
                continue;
            };
            if criterion.matches(&value, &candidate) {
                if let Some(reason) = ineligible_layer(self, &tree, layer) {
                    skipped.push(json!({"id":layer.id,"reason":reason}));
                } else {
                    ids.push(layer.id.as_str());
                }
            }
        }
        Ok(json!({
            "reference":id, "by":by, "value":value, "ids":ids, "matched":ids.len(),
            "skipped":skipped, "unsupported_layers":unsupported, "order":"bottom-to-top",
            "scope":"saved Draw layers, using stored leaf properties",
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draw_similarity_keeps_stack_order_and_reports_hidden_or_locked_leaves() {
        let mut document = Document::new(120, 80).unwrap();
        document.edit(&[
            json!({"op":"create","kind":"rectangle","id":"anchor","x":0,"y":0,"width":10,"height":10,"fill":"#FAB","stroke":"#123","stroke_width":2}),
            json!({"op":"create","kind":"ellipse","id":"round","x":15,"y":0,"width":10,"height":10,"fill":"#ffaabb","stroke":"#456","stroke_width":2}),
            json!({"op":"create","kind":"rectangle","id":"nested","x":30,"y":0,"width":10,"height":10,"fill":"#ffaabb","stroke":"#112233","stroke_width":5}),
            json!({"op":"create","kind":"ellipse","id":"group-accent","x":30,"y":16,"width":10,"height":10,"fill":"#000","opacity":0.7}),
            json!({"op":"group","id":"translucent","members":["nested","group-accent"]}),
            json!({"op":"set","id":"translucent","opacity":0.4}),
            json!({"op":"create","kind":"rectangle","id":"hidden","x":45,"y":0,"width":10,"height":10,"fill":"#ffaabb"}),
            json!({"op":"create","kind":"ellipse","id":"hidden-accent","x":45,"y":16,"width":10,"height":10,"fill":"#000","opacity":0.6}),
            json!({"op":"group","id":"container","members":["hidden","hidden-accent"]}),
            json!({"op":"set","id":"container","visible":false}),
            json!({"op":"create","kind":"rectangle","id":"locked","x":60,"y":0,"width":10,"height":10,"fill":"#ffaabb"}),
            json!({"op":"set","id":"locked","locked":true}),
            json!({"op":"create","kind":"rectangle","id":"gradient","x":75,"y":0,"width":10,"height":10,
                "gradient":{"kind":"linear","x1":0,"y1":0,"x2":1,"y2":1,"stops":[{"offset":0,"color":"#ffaabb"},{"offset":1,"color":"#222"}]}}),
            json!({"op":"select","id":"anchor"}),
        ]).unwrap();
        let read = |by| document.find_similar_draw_layers("@selection", by).unwrap();
        let svg = document.svg().unwrap();
        let pdf = document.export_vector_pdf(None, false).unwrap().0;
        assert_eq!(read("fill")["ids"], json!(["anchor", "round", "nested"]));
        assert_eq!(
            read("fill")["skipped"],
            json!([
                {"id":"hidden","reason":"hidden_ancestor"},{"id":"locked","reason":"locked"}
            ])
        );
        assert_eq!(read("stroke")["ids"], json!(["anchor", "nested"]));
        assert_eq!(read("stroke-weight")["ids"], json!(["anchor", "round"]));
        assert_eq!(read("fill-and-stroke")["ids"], json!(["anchor", "nested"]));
        assert_eq!(
            read("shape")["ids"],
            json!(["anchor", "nested", "gradient"])
        );
        assert_eq!(
            read("opacity")["ids"],
            json!(["anchor", "round", "nested", "gradient"])
        );
        assert_eq!(
            read("blend")["ids"],
            json!(["anchor", "round", "nested", "group-accent", "gradient"])
        );
        assert!(
            document
                .find_similar_draw_layers("gradient", "fill")
                .is_err()
        );
        assert!(
            document
                .find_similar_draw_layers("hidden", "shape")
                .is_err()
        );
        assert!(
            document
                .find_similar_draw_layers("translucent", "shape")
                .is_err()
        );
        assert_eq!(document.svg().unwrap(), svg);
        assert_eq!(document.export_vector_pdf(None, false).unwrap().0, pdf);
    }
}
