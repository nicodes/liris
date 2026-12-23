use serde::Deserialize;

use super::{Document, Layer, Matrix, PathData, Shape, valid_layer_id};

pub(super) mod geometry;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum BooleanMode {
    Union,
    Intersect,
    Exclude,
    Subtract,
    ReverseSubtract,
}

impl BooleanMode {
    fn contains(self, back: bool, front: bool) -> bool {
        match self {
            Self::Union => back || front,
            Self::Intersect => back && front,
            Self::Exclude => back != front,
            Self::Subtract => back && !front,
            Self::ReverseSubtract => !back && front,
        }
    }
}

impl Document {
    pub(super) fn combine(
        &mut self,
        id: String,
        mode: BooleanMode,
        members: [String; 2],
    ) -> Result<(), String> {
        if !valid_layer_id(&id) {
            return Err(format!("invalid boolean result ID {id:?}"));
        }
        if self.layers.iter().any(|layer| layer.id == id)
            || self.groups.iter().any(|group| group.id == id)
        {
            return Err(format!("boolean result ID {id:?} is already in use"));
        }
        if members[0] == members[1] {
            return Err("boolean operations require two distinct layers".into());
        }
        let mut indices = [0, 0];
        for (index, member) in indices.iter_mut().zip(&members) {
            self.require_root_layer(member, "combine")?;
            *index = self.unlocked_index(member)?;
            let layer = &self.layers[*index];
            if layer.typography.is_some() {
                return Err("outline editable text before combining it".into());
            }
            if layer.pattern.is_some() || !layer.effects.is_empty() {
                return Err(
                    "remove vector patterns and live effects before combining these operands"
                        .into(),
                );
            }
            if layer.gradient.is_some() {
                return Err("gradient fills are unsupported on boolean operands".into());
            }
            if !layer.keyframes.is_empty() || layer.span.is_some() {
                return Err("animated layers cannot be destructive boolean operands".into());
            }
            if matches!(layer.kind, Shape::Raster) {
                return Err("raster layers cannot be vector boolean operands".into());
            }
            if !layer.visible || layer.opacity == 0.0 {
                return Err(format!("boolean operand {member:?} must be visible"));
            }
        }
        indices.sort_unstable();
        let [back, front] = indices;
        let paint = if matches!(mode, BooleanMode::Subtract) {
            &self.layers[back]
        } else {
            &self.layers[front]
        };
        let (stroke_width, stroke_style) = if paint.uses_document_stroke() {
            let stroke = paint.resolved_stroke(Matrix::IDENTITY)?;
            (stroke.width, stroke.style.into_owned())
        } else {
            let width = geometry::baked_stroke_width(paint)?;
            let mut style = paint.stroke_style.clone();
            if paint.stroke != "none" {
                style.scale(width / paint.stroke_width)?;
            }
            (width, style)
        };
        let path = geometry::boolean_path(&self.layers[back], &self.layers[front], mode)?;
        let layer = Layer {
            kind: Shape::Path,
            id: id.clone(),
            name: None,
            blend: paint.blend,
            x: path.x,
            y: path.y,
            width: path.width,
            height: path.height,
            fill: paint.fill.clone(),
            fill_token: paint.fill_token.clone(),
            stroke_token: paint.stroke_token.clone(),
            gradient: None,
            pattern: None,
            effects: Vec::new(),
            fill_rule: paint.fill_rule,
            stroke: paint.stroke.clone(),
            stroke_width,
            stroke_style,
            adjustment: None,
            clip_grade: None,
            d: Some(PathData::try_from(path.data)?),
            points: None,
            view_width: Some(path.width),
            view_height: Some(path.height),
            transform: None,
            raster: None,
            typography: None,
            envelope: None,
            shape_cache: Default::default(),
            instance: None,
            keyframes: Vec::new(),
            span: None,
            opacity: paint.opacity,
            visible: true,
            onion: paint.onion,
            keep_area: false,
            guide: false,
            locked: false,
            track_locked: false,
            editorial_label: None,
        };
        layer.validate()?;
        self.interactions.retain(|interaction| {
            interaction.id != self.layers[front].id && interaction.id != self.layers[back].id
        });
        self.layers.remove(front);
        self.layers.remove(back);
        self.layers.insert(front - 1, layer);
        self.selection = Some(id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn rectangle(id: &str, x: f64, y: f64, width: f64, height: f64, fill: &str) -> Value {
        json!({"op":"create","id":id,"kind":"rectangle","x":x,"y":y,"width":width,"height":height,"fill":fill})
    }

    fn step(mode: &str, members: [&str; 2]) -> Value {
        json!({"op":"boolean","id":"result","mode":mode,"members":members})
    }

    fn document() -> Document {
        let mut document = Document::new(128, 100).unwrap();
        document
            .edit(&[
                rectangle("back", 10.0, 10.0, 30.0, 24.0, "#246"),
                rectangle("front", 25.0, 10.0, 30.0, 24.0, "#acf"),
            ])
            .unwrap();
        document
    }

    fn near(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-6, "{actual} != {expected}");
    }

    #[test]
    fn mode_geometry_style_and_order_are_deterministic() {
        for (mode, x, width, fill) in [
            ("union", 10.0, 45.0, "#acf"),
            ("intersect", 25.0, 15.0, "#acf"),
            ("exclude", 10.0, 45.0, "#acf"),
            ("subtract", 10.0, 15.0, "#246"),
            ("reverse-subtract", 40.0, 15.0, "#acf"),
        ] {
            let mut document = Document::new(128, 100).unwrap();
            document
                .edit(&[
                    rectangle("back", 10.0, 10.0, 30.0, 24.0, "#246"),
                    rectangle("middle", 0.0, 0.0, 5.0, 5.0, "#123"),
                    rectangle("front", 25.0, 10.0, 30.0, 24.0, "#acf"),
                    rectangle("top", 0.0, 0.0, 3.0, 3.0, "#abc"),
                    json!({"op":"select","id":"back"}),
                ])
                .unwrap();
            let mut reversed = document.clone();
            document.edit(&[step(mode, ["back", "front"])]).unwrap();
            reversed
                .edit(&[
                    json!({"op":"select","id":"middle"}),
                    step(mode, ["front", "@selection"]),
                ])
                .unwrap();
            assert_eq!(document.inspect(), reversed.inspect());
            assert_eq!(document.inspect()["selection"], "result");
            assert_eq!(
                document
                    .layers
                    .iter()
                    .map(|layer| layer.id.as_str())
                    .collect::<Vec<_>>(),
                ["middle", "result", "top"]
            );
            let result = &document.layers[1];
            let bounds = document.bounds("result").unwrap();
            assert!(matches!(result.kind, Shape::Path));
            assert_eq!(result.fill, fill);
            assert_eq!(result.transform, None);
            near(bounds.x, x);
            near(bounds.y, 10.0);
            near(bounds.width, width);
            near(bounds.height, 24.0);
            let reopened: Document = serde_json::from_value(document.inspect()).unwrap();
            assert_eq!(reopened.svg().unwrap(), document.svg().unwrap());
        }
    }

    #[test]
    fn resolves_each_operands_fill_rule_and_keeps_compound_holes() {
        let mut ring = Document::new(64, 64).unwrap();
        ring.edit(&[
            json!({"op":"create","id":"ring","kind":"path","x":0,"y":0,"width":64,"height":64,
                "d":"M0 0 L40 0 L40 40 L0 40 Z M10 10 L30 10 L30 30 L10 30 Z",
                "fill_rule":"evenodd"}),
            rectangle("inside", 15.0, 15.0, 10.0, 10.0, "#0aa"),
        ])
        .unwrap();
        let before = ring.inspect();
        let error = ring
            .edit(&[step("intersect", ["ring", "inside"])])
            .unwrap_err();
        assert!(error.contains("empty"), "{error}");
        assert_eq!(ring.inspect(), before);
        let mut filled = ring.clone();
        filled
            .edit(&[
                json!({"op":"set","id":"ring","fill_rule":"nonzero"}),
                step("intersect", ["ring", "inside"]),
            ])
            .unwrap();
        near(filled.bounds("result").unwrap().width, 10.0);
        ring.edit(&[step("union", ["ring", "inside"])]).unwrap();
        assert_eq!(
            ring.layers[0]
                .d
                .as_ref()
                .unwrap()
                .as_str()
                .matches('M')
                .count(),
            3
        );
        assert_eq!(
            ring.layers[0]
                .d
                .as_ref()
                .unwrap()
                .as_str()
                .matches('Z')
                .count(),
            3
        );
    }

    #[test]
    fn transformed_curves_remain_editable_and_similarity_strokes_follow_paint_source() {
        let mut doc = Document::new(160, 100).unwrap();
        doc.edit(&[
            rectangle("back", 30.0, 24.0, 52.0, 50.0, "#246"),
            json!({"op":"create","id":"front","kind":"ellipse","x":24,"y":18,"width":40,"height":24,
                "fill":"none","stroke":"#843","stroke_width":2,"opacity":0.7}),
            json!({"op":"transform","id":"front","matrix":[0,1.5,-1.5,0,95,-13]}),
            step("union", ["back", "front"]),
        ])
        .unwrap();
        let layer = &doc.layers[0];
        assert_eq!(layer.fill, "none");
        assert_eq!(layer.stroke, "#843");
        assert_eq!(layer.stroke_width, 3.0);
        assert_eq!(layer.opacity, 0.7);
        assert!(layer.d.as_ref().unwrap().as_str().contains('C'));
        let points = doc.points("result").unwrap();
        let handle = points
            .as_array()
            .unwrap()
            .iter()
            .find(|point| point["role"] == "control")
            .unwrap();
        let old_svg = doc.svg().unwrap();
        doc.edit(&[json!({"op":"move_point","id":"@selection","segment":handle["segment"],"point":0,"x":25,"y":9})]).unwrap();
        assert_ne!(doc.svg().unwrap(), old_svg);

        let mut quad = Document::new(64, 64).unwrap();
        quad.edit(&[
            json!({"op":"create","id":"a","kind":"path","x":0,"y":0,"width":60,"height":60,
                "d":"M0 0 Q20 55 40 0"}),
            rectangle("b", 15.0, 3.0, 10.0, 30.0, "#acf"),
            step("intersect", ["a", "b"]),
        ])
        .unwrap();
        assert!(
            quad.layers[0]
                .d
                .as_ref()
                .unwrap()
                .as_str()
                .contains(['Q', 'C'])
        );
    }

    #[test]
    fn disjoint_touching_or_identical_operands_have_expected_empty_modes() {
        for (front_x, empty) in [
            (40.0, &["intersect"][..]),
            (50.0, &["intersect"][..]),
            (10.0, &["exclude", "subtract", "reverse-subtract"][..]),
        ] {
            for mode in [
                "union",
                "intersect",
                "exclude",
                "subtract",
                "reverse-subtract",
            ] {
                let mut document = document();
                document
                    .edit(&[json!({"op":"move","id":"front","x":front_x,"y":10})])
                    .unwrap();
                let original = document.inspect();
                let result = document.edit(&[step(mode, ["back", "front"])]);
                if empty.contains(&mode) {
                    assert!(result.unwrap_err().contains("empty"));
                    assert_eq!(document.inspect(), original);
                } else {
                    assert!(result.is_ok(), "x={front_x}, mode={mode}: {result:?}");
                    assert!(document.svg().unwrap().contains("id=\"result\""));
                }
            }
        }
    }

    #[test]
    fn tangent_ellipses_have_no_intersection_but_a_nearly_tangent_overlap_has_area() {
        let mut doc = Document::new(100, 100).unwrap();
        doc.edit(&[
            json!({"op":"create","id":"a","kind":"ellipse","x":10,"y":10,"width":20,"height":20}),
            json!({"op":"create","id":"b","kind":"ellipse","x":30,"y":10,"width":20,"height":20}),
        ])
        .unwrap();
        let original = doc.inspect();
        assert!(
            doc.edit(&[step("intersect", ["a", "b"])])
                .unwrap_err()
                .contains("empty")
        );
        assert_eq!(doc.inspect(), original);
        let mut union = doc.clone();
        union.edit(&[step("union", ["a", "b"])]).unwrap();
        near(union.bounds("result").unwrap().width, 40.0);
        doc.edit(&[
            json!({"op":"move","id":"b","x":29.9995,"y":10}),
            step("intersect", ["a", "b"]),
        ])
        .unwrap();
        let bounds = doc.bounds("result").unwrap();
        near(bounds.width, 0.0005);
        assert!(bounds.height > 0.1);
        assert!(doc.layers[0].d.as_ref().unwrap().as_str().contains('C'));
    }

    #[test]
    fn invalid_inputs_leave_artwork_and_selection_unchanged() {
        let mut doc = document();
        let original = doc.inspect();
        for invalid in [
            json!({"op":"boolean","id":"back","mode":"union","members":["back","front"]}),
            json!({"op":"boolean","id":"@selection","mode":"union","members":["back","front"]}),
            json!({"op":"boolean","id":"result","mode":"other","members":["back","front"]}),
            json!({"op":"boolean","id":"result","mode":"union","members":["back"]}),
            json!({"op":"boolean","id":"result","mode":"union","members":["back","front","extra"]}),
            json!({"op":"boolean","id":"result","mode":"union","members":["back","front"],"name":"Invalid"}),
            step("union", ["back", "back"]),
            step("union", ["missing", "back"]),
        ] {
            assert!(
                doc.edit(&[json!({"op":"select","id":"back"}), invalid])
                    .is_err()
            );
            assert_eq!(doc.inspect(), original);
        }
        for first in [
            json!({"op":"set","id":"front","locked":true}),
            json!({"op":"set","id":"front","visible":false}),
            json!({"op":"set","id":"front","opacity":0}),
            json!({"op":"group","id":"pair","members":["back","front"]}),
        ] {
            assert!(
                doc.edit(&[first, step("union", ["back", "front"])])
                    .is_err()
            );
            assert_eq!(doc.inspect(), original);
        }
        let error = doc
            .edit(&[
                json!({"op":"set","id":"front","stroke":"#aaa"}),
                json!({"op":"transform","id":"front","matrix":[1,1,0,1,3,5]}),
                step("union", ["back", "front"]),
            ])
            .unwrap_err();
        assert!(error.contains("sheared stroke"));
        assert_eq!(doc.inspect(), original);
    }

    #[test]
    fn rejects_excessive_collapsed_and_out_of_range_geometry_before_commit() {
        let mut doc = document();
        let original = doc.inspect();
        let long = format!("M0 0{} Z", " L1 1".repeat(130));
        for (data, expected) in [
            (long.as_str(), "complexity"),
            ("M0 0 L10 10 Z", "region"),
            ("M0 0 L20 0 L20 20 Z M0 0 L20 20 L20 0 Z", "region"),
        ] {
            let error = doc.edit(&[
                json!({"op":"create","id":"edge","kind":"path","x":0,"y":0,"width":32,"height":32,"d":data}),
                step("union",["edge","front"]),
            ]).unwrap_err();
            assert!(error.contains(expected), "{error}");
            assert_eq!(doc.inspect(), original);
        }
        let open = doc
            .edit(&[
                json!({"op":"create","id":"edge","kind":"path","x":0,"y":0,"width":16,"height":16,
                "d":"M0 0 L12 0 L0 12","fill":"none","stroke":"#333"}),
                step("union", ["edge", "front"]),
            ])
            .unwrap_err();
        assert!(open.contains("requires closed contours"));
        let tiny = doc
            .edit(&[
                rectangle("tiny", 0.0, 0.0, 1e-15, 1e-15, "#123"),
                step("union", ["tiny", "front"]),
            ])
            .unwrap_err();
        assert!(tiny.contains("precision"));
        let enormous = rectangle("enormous", 0.0, 0.0, 1e200, 1e200, "#123");
        let error = doc
            .edit(&[
                enormous,
                json!({"op":"transform","id":"enormous","matrix":[1e200,0,0,1e200,0,0]}),
                step("union", ["enormous", "front"]),
            ])
            .unwrap_err();
        assert!(error.contains("numeric range"), "{error}");
        assert_eq!(doc.inspect(), original);
    }
}
