use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::{Document, Layer, Shape, presentation, valid_hex_paint, valid_layer_id};

mod export;
mod import;
pub use import::COLOR_IMPORT_MAX_BYTES;
mod modes;
pub use export::{COLOR_EXPORT_MAX_BYTES, ColorFormat};

use modes::BASE;
pub(super) use modes::ColorMode;
pub use modes::{MAX_COLOR_MODE_VALUES, MAX_COLOR_MODES};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ColorToken {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) value: String,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum PaintField {
    Fill,
    Stroke,
}

impl PaintField {
    fn fields(self, layer: &mut Layer) -> (&mut String, &mut Option<String>) {
        match self {
            Self::Fill => (&mut layer.fill, &mut layer.fill_token),
            Self::Stroke => (&mut layer.stroke, &mut layer.stroke_token),
        }
    }
}

impl Layer {
    // A UI may round-trip a bound color in a different case or hex notation.
    pub(super) fn write_solid_paint(&mut self, field: PaintField, value: String) {
        if matches!(field, PaintField::Fill) {
            self.pattern = None;
        }
        let (paint, token) = field.fields(self);
        if token.is_some() && same_color(paint, &value) {
            return;
        }
        *token = None;
        *paint = value;
    }
}

impl Document {
    fn color_index(&self, id: &str) -> Result<usize, String> {
        self.color_tokens
            .iter()
            .position(|token| token.id == id)
            .ok_or_else(|| format!("unknown color token {id:?}"))
    }

    pub(super) fn add_color(
        &mut self,
        id: String,
        name: Option<String>,
        value: String,
    ) -> Result<(), String> {
        if !valid_layer_id(&id) {
            return Err(format!("invalid color token ID {id:?}"));
        }
        if self.color_tokens.iter().any(|token| token.id == id) {
            return Err(format!("duplicate color token ID {id:?}"));
        }
        validate_value(&value)?;
        let name = name
            .as_deref()
            .map(presentation::parse_name)
            .transpose()?
            .flatten()
            .unwrap_or_else(|| id.clone());
        presentation::validate_name(&name)?;
        self.check_mode_budget(self.color_modes.len(), Some(&id))?;
        for mode in &mut self.color_modes {
            mode.values.insert(id.clone(), value.clone());
        }
        self.color_tokens.push(ColorToken { id, name, value });
        Ok(())
    }

    pub(super) fn set_color(
        &mut self,
        id: &str,
        name: Option<String>,
        value: Option<String>,
        mode: Option<String>,
    ) -> Result<(), String> {
        let index = self.color_index(id)?;
        if name.is_none() && value.is_none() {
            return Err("set_color requires name or value".into());
        }
        if mode.is_some() && value.is_none() {
            return Err("set_color with mode requires value".into());
        }
        let name = name.as_deref().map(presentation::parse_name).transpose()?;
        if let Some(name) = name {
            let name = name.unwrap_or_else(|| id.to_owned());
            presentation::validate_name(&name)?;
            self.color_tokens[index].name = name;
        }
        if let Some(value) = value {
            validate_value(&value)?;
            let target = mode.as_deref().unwrap_or_else(|| self.active_mode());
            let updates_active = target == self.active_mode();
            let mode_index = if target == BASE {
                None
            } else {
                Some(self.color_mode_index(target)?)
            };
            if updates_active {
                for layer in &mut self.layers {
                    if layer.fill_token.as_deref() == Some(id) {
                        layer.fill.clone_from(&value);
                    }
                    if layer.stroke_token.as_deref() == Some(id) {
                        layer.stroke.clone_from(&value);
                    }
                }
            }
            if let Some(mode) = mode_index {
                *self.color_modes[mode]
                    .values
                    .get_mut(id)
                    .ok_or_else(|| format!("mode missing value for color token {id:?}"))? = value;
            } else {
                self.color_tokens[index].value = value;
            }
        }
        Ok(())
    }

    pub(super) fn remove_color(&mut self, id: &str) -> Result<(), String> {
        let index = self.color_index(id)?;
        self.color_tokens.remove(index);
        for mode in &mut self.color_modes {
            mode.values.remove(id);
        }
        for layer in &mut self.layers {
            for binding in [&mut layer.fill_token, &mut layer.stroke_token] {
                if binding.as_deref() == Some(id) {
                    *binding = None;
                }
            }
        }
        Ok(())
    }

    pub(super) fn bind_color(
        &mut self,
        id: &str,
        field: PaintField,
        token: String,
    ) -> Result<(), String> {
        let index = self.unlocked_index(id)?;
        let color = &self.color_tokens[self.color_index(&token)?];
        let value = if self.active_mode() == BASE {
            &color.value
        } else {
            self.color_modes[self.color_mode_index(self.active_mode())?]
                .values
                .get(&token)
                .ok_or_else(|| format!("mode missing value for color token {token:?}"))?
        };
        let layer = &mut self.layers[index];
        if matches!(layer.kind, Shape::Raster) {
            return Err("raster layers cannot bind color tokens".into());
        }
        if matches!(field, PaintField::Fill) {
            layer.gradient = None;
            layer.pattern = None;
        }
        let (paint, binding) = field.fields(layer);
        paint.clone_from(value);
        *binding = Some(token);
        Ok(())
    }

    pub(super) fn unbind_color(&mut self, id: &str, field: PaintField) -> Result<(), String> {
        let index = self.unlocked_index(id)?;
        let layer = &mut self.layers[index];
        if matches!(layer.kind, Shape::Raster) {
            return Err("raster layers cannot unbind color tokens".into());
        }
        *field.fields(layer).1 = None;
        Ok(())
    }

    pub(super) fn validate_color_tokens(&self) -> Result<(), String> {
        let mut colors = HashMap::new();
        for token in &self.color_tokens {
            if !valid_layer_id(&token.id)
                || colors
                    .insert(token.id.as_str(), token.value.as_str())
                    .is_some()
            {
                return Err(format!(
                    "invalid or duplicate color token ID {:?}",
                    token.id
                ));
            }
            if token.name.is_empty() {
                return Err("color token requires a display name".into());
            }
            presentation::validate_name(&token.name)?;
            validate_value(&token.value)?;
        }
        self.validate_color_modes(&colors)?;
        if self.active_mode() != BASE {
            colors = self.color_modes[self.color_mode_index(self.active_mode())?]
                .values
                .iter()
                .map(|(id, value)| (id.as_str(), value.as_str()))
                .collect();
        }
        for layer in &self.layers {
            for (binding, paint) in [
                (&layer.fill_token, &layer.fill),
                (&layer.stroke_token, &layer.stroke),
            ] {
                if let Some(id) = binding {
                    let color = colors.get(id.as_str()).ok_or_else(|| {
                        format!("unknown color token {id:?} on layer {:?}", layer.id)
                    })?;
                    if *color != paint {
                        return Err(format!(
                            "layer {:?} paint does not match color token {id:?}",
                            layer.id
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

fn validate_value(value: &str) -> Result<(), String> {
    if !valid_hex_paint(value) {
        return Err("color token value must be #RGB or #RRGGBB".into());
    }
    Ok(())
}

fn same_color(a: &str, b: &str) -> bool {
    fn rgb(value: &str) -> [u8; 6] {
        let hex = &value.as_bytes()[1..];
        std::array::from_fn(|index| {
            hex[if hex.len() == 3 { index / 2 } else { index }].to_ascii_lowercase()
        })
    }
    valid_hex_paint(a) && valid_hex_paint(b) && rgb(a) == rgb(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn scene() -> Document {
        let mut document = Document::new(48, 48).unwrap();
        document.edit(&[
            json!({"op":"create","id":"accent","kind":"rectangle","x":0,"y":0,"width":16,"height":16}),
            json!({"op":"create","id":"top","kind":"rectangle","x":4,"y":4,"width":16,"height":16}),
            json!({"op":"add_color","id":"accent","value":"#AbC"}),
            json!({"op":"select","id":"accent"}),
        ]).unwrap();
        document
    }

    #[test]
    fn color_modes_copy_complete_palettes_and_resolve_active_paints() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"add_color_mode","id":"dark","name":"Dark"}),
            json!({"op":"set_color","id":"accent","mode":"dark","value":"#135"}),
            json!({"op":"add_color_mode","id":"dusk","from":"dark"}),
            json!({"op":"add_color","id":"border","value":"#111"}),
            json!({"op":"bind_color","id":"top","field":"fill","token":"accent"}),
            json!({"op":"set","id":"top","locked":true,"visible":false}),
            json!({"op":"use_color_mode","id":"dark"}),
            json!({"op":"bind_color","id":"accent","field":"stroke","token":"accent"}),
            json!({"op":"set_color","id":"accent","value":"#246"}),
            json!({"op":"set_color","id":"accent","mode":"base","value":"#f11","name":"Brand"}),
            json!({"op":"rename_color_mode","id":"dusk","name":"Evening"}),
        ])
        .unwrap();
        let inspect = doc.inspect();
        assert_eq!(inspect["active_color_mode"], "dark");
        assert_eq!(inspect["layers"][0]["stroke"], "#246");
        assert_eq!(inspect["layers"][1]["fill"], "#246");
        assert_eq!(inspect["color_tokens"][0]["value"], "#f11");
        assert_eq!(inspect["color_tokens"][0]["name"], "Brand");
        assert_eq!(inspect["color_modes"][1]["name"], "Evening");
        assert_eq!(
            inspect["color_modes"][1]["values"],
            json!({"accent":"#135","border":"#111"})
        );

        let restored: Document =
            serde_json::from_value(serde_json::to_value(&doc).unwrap()).unwrap();
        assert_eq!(restored.inspect(), inspect);
        doc.edit(&[json!({"op":"remove_color_mode","id":"dark"})])
            .unwrap();
        assert!(doc.inspect().get("active_color_mode").is_none());
        assert_eq!(doc.layers[1].fill, "#f11");

        doc.edit(&[
            json!({"op":"use_color_mode","id":"dusk"}),
            json!({"op":"set","id":"accent","stroke":"#113355"}),
            json!({"op":"remove_color","id":"accent"}),
        ])
        .unwrap();
        assert_eq!(doc.layers[0].stroke, "#135");
        assert_eq!(doc.layers[1].fill, "#135");
        assert!(doc.layers[1].fill_token.is_none());
        assert_eq!(
            doc.inspect()["color_modes"][0]["values"],
            json!({"border":"#111"})
        );
    }

    #[test]
    fn rejects_invalid_color_modes_in_edits_and_saved_documents() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"add_color_mode","id":"dark"}),
            json!({"op":"bind_color","id":"top","field":"fill","token":"accent"}),
            json!({"op":"use_color_mode","id":"dark"}),
        ])
        .unwrap();
        let before = doc.inspect();
        for edit in [
            json!({"op":"add_color_mode","id":"base"}),
            json!({"op":"add_color_mode","id":"other","from":"unknown"}),
            json!({"op":"rename_color_mode","id":"base","name":"Not Base"}),
            json!({"op":"remove_color_mode","id":"base"}),
            json!({"op":"use_color_mode","id":"unknown"}),
            json!({"op":"set_color","id":"accent","name":"No color","mode":"dark"}),
        ] {
            assert!(
                doc.edit(&[json!({"op":"set_color","id":"accent","value":"#f00"}), edit])
                    .is_err()
            );
            assert_eq!(doc.inspect(), before);
        }
        let saved = serde_json::to_value(&doc).unwrap();
        for (path, value) in [
            ("/color_modes/0/values", json!({})),
            ("/color_modes/0/values", json!({"accent":"none"})),
            (
                "/color_modes/0/values",
                json!({"accent":"#123","extra":"#fff"}),
            ),
            ("/color_modes/0/id", json!("base")),
            ("/active_color_mode", json!("unknown")),
            ("/layers/1/fill", json!("#012")),
        ] {
            let mut invalid = saved.clone();
            *invalid.pointer_mut(path).unwrap() = value;
            assert!(
                serde_json::from_value::<Document>(invalid).is_err(),
                "{path}"
            );
        }
        let duplicated = serde_json::to_string(&doc).unwrap().replace(
            r##""values":{"accent":"#AbC"}"##,
            r##""values":{"accent":"#123","accent":"#AbC"}"##,
        );
        assert!(serde_json::from_str::<Document>(&duplicated).is_err());
    }

    #[test]
    fn preflights_color_mode_count_and_value_budgets() {
        let mut doc = scene();
        let modes: Vec<_> = (0..MAX_COLOR_MODES)
            .map(|index| json!({"op":"add_color_mode","id":format!("mode{index}")}))
            .collect();
        doc.edit(&modes).unwrap();
        assert!(
            doc.edit(&[json!({"op":"add_color_mode","id":"excess"})])
                .is_err()
        );
        assert!(
            doc.check_mode_budget(MAX_COLOR_MODE_VALUES + 1, None)
                .is_err()
        );

        let mut loaded = scene();
        let base = loaded.color_tokens[0].clone();
        loaded.color_tokens.resize(MAX_COLOR_MODE_VALUES / 2, base);
        assert!(loaded.check_mode_budget(2, Some("extra")).is_err());
    }

    #[test]
    fn preserves_equivalent_paint_bindings_and_freezes_detached_literals() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"bind_color","id":"@selection","field":"fill","token":"accent"}),
            json!({"op":"bind_color","id":"@selection","field":"stroke","token":"accent"}),
            json!({"op":"set","id":"accent","fill":"#aabbcc","stroke":"#012345"}),
            json!({"op":"duplicate","id":"accent","new_id":"copy"}),
            json!({"op":"set","id":"copy","locked":true,"visible":false}),
            json!({"op":"set_color","id":"accent","name":"Highlight","value":"#f90"}),
        ])
        .unwrap();
        let [a, _, copy] = doc.layers.as_slice() else {
            panic!("expected three layers")
        };
        assert_eq!(a.fill_token.as_deref(), Some("accent"));
        assert_eq!(a.fill, "#f90");
        assert!(a.stroke_token.is_none());
        assert_eq!(a.stroke, "#012345");
        assert_eq!(copy.fill, "#f90");
        assert_eq!(copy.fill_token.as_deref(), Some("accent"));
        assert!(
            doc.edit(&[json!({"op":"unbind_color","id":"copy","field":"fill"})])
                .is_err()
        );
        doc.edit(&[
            json!({"op":"unbind_color","id":"accent","field":"fill"}),
            json!({"op":"set_color","id":"accent","value":"#123456"}),
            json!({"op":"remove_color","id":"accent"}),
        ])
        .unwrap();
        assert_eq!(doc.layers[0].fill, "#f90");
        assert_eq!(doc.layers[2].fill, "#123456");
        assert!(doc.layers.iter().all(|layer| layer.fill_token.is_none()));
        assert!(doc.inspect().get("color_tokens").is_none());
    }

    #[test]
    fn replaces_gradients_and_clears_clip_paint_bindings() {
        let mut doc = scene();
        let gradient = json!({"kind":"linear","stops":[{"offset":0,"color":"#AbC"},
            {"offset":1,"color":"#def"}]});
        doc.edit(&[
            json!({"op":"bind_color","id":"accent","field":"fill","token":"accent"}),
            json!({"op":"set","id":"accent","gradient":gradient}),
        ])
        .unwrap();
        assert!(doc.layers[0].fill_token.is_none());
        assert!(doc.layers[0].gradient.is_some());
        doc.edit(&[
            json!({"op":"bind_color","id":"accent","field":"fill","token":"accent"}),
            json!({"op":"bind_color","id":"accent","field":"stroke","token":"accent"}),
        ])
        .unwrap();
        assert!(doc.layers[0].gradient.is_none());
        doc.edit(&[
            json!({"op":"group","id":"group","members":["accent","top"]}),
            json!({"op":"clip","id":"group","mask":"accent"}),
            json!({"op":"set_color","id":"accent","value":"#f00"}),
        ])
        .unwrap();
        assert_eq!(doc.layers[0].fill, "none");
        assert_eq!(doc.layers[0].stroke, "none");
        assert!(doc.layers[0].fill_token.is_none());
        assert!(doc.layers[0].stroke_token.is_none());
    }

    #[test]
    fn preserves_boolean_result_binding_and_validates_saved_resolved_paint() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"bind_color","id":"top","field":"fill","token":"accent"}),
            json!({"op":"boolean","id":"result","members":["accent","top"],"mode":"union"}),
        ])
        .unwrap();
        let saved = serde_json::to_value(&doc).unwrap();
        let reopened: Document = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(doc.inspect(), reopened.inspect());
        assert_eq!(doc.layers[0].fill_token.as_deref(), Some("accent"));
        assert_eq!(doc.layers[0].fill, "#AbC");
        for (field, value) in [
            ("fill_token", json!("missing")),
            ("fill", json!("#bad")),
            ("fill_token", json!(null)),
        ] {
            let mut invalid = saved.clone();
            invalid["layers"][0][field] = value;
            assert!(serde_json::from_value::<Document>(invalid).is_err());
        }
        let mut duplicate = saved;
        let tokens = duplicate["color_tokens"].as_array_mut().unwrap();
        tokens.push(tokens[0].clone());
        assert!(serde_json::from_value::<Document>(duplicate).is_err());
    }

    #[test]
    fn shape_keys_override_only_the_evaluated_fill() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"set_timeline","fps":12,"frames":5}),
            json!({"op":"bind_color","id":"accent","field":"fill","token":"accent"}),
            json!({"op":"bind_color","id":"accent","field":"stroke","token":"accent"}),
            json!({"op":"set_key","id":"accent","frame":0,"shape":{
                "kind":"rectangle","width":16,"height":16,"fill":"#ff0000"
            }}),
            json!({"op":"set_key","id":"accent","frame":4,"shape":{
                "kind":"rectangle","width":16,"height":16,"fill":"#0000ff"
            }}),
            json!({"op":"set_color","id":"accent","value":"#00dd00"}),
        ])
        .unwrap();
        let sample = doc.at_frame(2).unwrap();
        assert_eq!(sample.layers[0].fill, "#800080");
        assert!(sample.layers[0].fill_token.is_none());
        assert_eq!(sample.layers[0].stroke, "#00dd00");
        assert_eq!(sample.layers[0].stroke_token.as_deref(), Some("accent"));
        assert_eq!(doc.layers[0].fill_token.as_deref(), Some("accent"));
        assert_eq!(doc.layers[0].fill, "#00dd00");
        serde_json::from_value::<Document>(serde_json::to_value(&sample).unwrap()).unwrap();
    }

    #[test]
    fn rejects_invalid_batches_without_propagating_partial_changes() {
        let mut doc = scene();
        for edit in [
            json!({"op":"add_color","id":"@selection","value":"#fff"}),
            json!({"op":"add_color","id":"empty","value":"none"}),
            json!({"op":"set_color","id":"accent","name":null}),
            json!({"op":"set_color","id":"accent"}),
            json!({"op":"bind_color","id":"top","field":"background","token":"accent"}),
            json!({"op":"bind_color","id":"top","field":"fill","token":"unknown"}),
        ] {
            let before = doc.inspect();
            assert!(
                doc.edit(&[json!({"op":"set_color","id":"accent","value":"#f00"}), edit])
                    .is_err()
            );
            assert_eq!(doc.inspect(), before);
        }
    }
}
