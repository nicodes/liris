//! Editable vector documents with atomic changes and SVG export.

use std::{collections::HashSet, fmt::Write};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(try_from = "DocumentData")]
pub struct Document {
    width: u32,
    height: u32,
    layers: Vec<Layer>,
    selection: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DocumentData {
    width: u32,
    height: u32,
    layers: Vec<Layer>,
    selection: Option<String>,
}

impl TryFrom<DocumentData> for Document {
    type Error = String;

    fn try_from(data: DocumentData) -> Result<Self, Self::Error> {
        let document = Self {
            width: data.width,
            height: data.height,
            layers: data.layers,
            selection: data.selection,
        };
        document.validate()?;
        Ok(document)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Layer {
    kind: Shape,
    id: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    fill: String,
    opacity: f64,
    visible: bool,
    locked: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Shape {
    Rectangle,
    Ellipse,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Change {
    Create {
        kind: Shape,
        id: String,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        #[serde(default = "default_fill")]
        fill: String,
        #[serde(default = "default_opacity")]
        opacity: f64,
        #[serde(default = "default_visibility")]
        visible: bool,
        #[serde(default)]
        locked: bool,
    },
    Move {
        id: String,
        x: f64,
        y: f64,
    },
    Set {
        id: String,
        #[serde(default, deserialize_with = "present")]
        fill: Option<String>,
        #[serde(default, deserialize_with = "present")]
        opacity: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        visible: Option<bool>,
        #[serde(default, deserialize_with = "present")]
        locked: Option<bool>,
        #[serde(default, deserialize_with = "present")]
        width: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        height: Option<f64>,
    },
    Delete {
        id: String,
    },
    Select {
        id: String,
    },
    Duplicate {
        id: String,
        new_id: String,
    },
    Reorder {
        id: String,
        index: usize,
    },
}

fn default_fill() -> String {
    "#000000".to_owned()
}

fn default_opacity() -> f64 {
    1.0
}

fn default_visibility() -> bool {
    true
}

// An omitted patch field keeps its current value. A present field must contain
// the same type accepted by the document schema.
fn present<'de, T, D>(deserializer: D) -> Result<Option<T>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    T::deserialize(deserializer).map(Some)
}

impl Document {
    pub fn new(width: u32, height: u32) -> Result<Self, String> {
        Self::try_from(DocumentData {
            width,
            height,
            layers: Vec::new(),
            selection: None,
        })
    }

    /// Applies changes in order and commits only if every change succeeds.
    pub fn edit(&mut self, changes: &[Value]) -> Result<(), String> {
        let mut candidate = self.clone();
        for (index, change) in changes.iter().enumerate() {
            let result = Change::deserialize(change)
                .map_err(|error| error.to_string())
                .and_then(|change| candidate.apply(change));
            result.map_err(|error| format!("change {}: {error}", index + 1))?;
        }
        *self = candidate;
        Ok(())
    }

    pub fn inspect(&self) -> Value {
        serde_json::to_value(self).expect("valid documents are JSON serializable")
    }

    pub fn svg(&self) -> Result<String, String> {
        self.validate()?;
        let mut output = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\">\n",
            self.width, self.height, self.width, self.height
        );
        for layer in self.layers.iter().filter(|layer| layer.visible) {
            layer.write_svg(&mut output);
        }
        output.push_str("</svg>\n");
        Ok(output)
    }

    fn apply(&mut self, change: Change) -> Result<(), String> {
        match change {
            Change::Create {
                kind,
                id,
                x,
                y,
                width,
                height,
                fill,
                opacity,
                visible,
                locked,
            } => {
                self.append(Layer {
                    kind,
                    id,
                    x,
                    y,
                    width,
                    height,
                    fill,
                    opacity,
                    visible,
                    locked,
                })?;
            }
            Change::Move { id, x, y } => {
                let index = self.unlocked_index(&id)?;
                let layer = &mut self.layers[index];
                layer.x = x;
                layer.y = y;
                layer.validate()?;
            }
            Change::Set {
                id,
                fill,
                opacity,
                visible,
                locked,
                width,
                height,
            } => {
                let index = self.layer_index(&id)?;
                let layer = &mut self.layers[index];
                let modifies_layer = fill.is_some()
                    || opacity.is_some()
                    || visible.is_some()
                    || width.is_some()
                    || height.is_some();
                if modifies_layer {
                    layer.require_unlocked()?;
                }
                if let Some(fill) = fill {
                    layer.fill = fill;
                }
                if let Some(opacity) = opacity {
                    layer.opacity = opacity;
                }
                if let Some(visible) = visible {
                    layer.visible = visible;
                }
                if let Some(locked) = locked {
                    layer.locked = locked;
                }
                if let Some(width) = width {
                    layer.width = width;
                }
                if let Some(height) = height {
                    layer.height = height;
                }
                layer.validate()?;
            }
            Change::Delete { id } => {
                let index = self.unlocked_index(&id)?;
                self.layers.remove(index);
                if self.selection.as_deref() == Some(&id) {
                    self.selection = None;
                }
            }
            Change::Select { id } => {
                self.layer_index(&id)?;
                self.selection = Some(id);
            }
            Change::Duplicate { id, new_id } => {
                let index = self.unlocked_index(&id)?;
                let mut layer = self.layers[index].clone();
                layer.id = new_id;
                self.append(layer)?;
            }
            Change::Reorder { id, index } => {
                let current = self.unlocked_index(&id)?;
                if index >= self.layers.len() {
                    return Err(format!("layer index {index} is out of bounds"));
                }
                let layer = self.layers.remove(current);
                self.layers.insert(index, layer);
            }
        }
        Ok(())
    }

    fn layer_index(&self, id: &str) -> Result<usize, String> {
        self.layers
            .iter()
            .position(|layer| layer.id == id)
            .ok_or_else(|| format!("unknown layer {id:?}"))
    }

    fn unlocked_index(&self, id: &str) -> Result<usize, String> {
        let index = self.layer_index(id)?;
        self.layers[index].require_unlocked()?;
        Ok(index)
    }

    fn append(&mut self, layer: Layer) -> Result<(), String> {
        layer.validate()?;
        if self.layers.iter().any(|existing| existing.id == layer.id) {
            return Err(format!("duplicate layer ID {:?}", layer.id));
        }
        self.layers.push(layer);
        Ok(())
    }

    fn validate(&self) -> Result<(), String> {
        if self.width == 0 || self.height == 0 {
            return Err("document dimensions must be positive".into());
        }
        let mut ids = HashSet::new();
        for layer in &self.layers {
            layer.validate()?;
            if !ids.insert(layer.id.as_str()) {
                return Err(format!("duplicate layer ID {:?}", layer.id));
            }
        }
        if let Some(selection) = &self.selection
            && !ids.contains(selection.as_str())
        {
            return Err(format!("selection refers to unknown layer {selection:?}"));
        }
        Ok(())
    }
}

impl Layer {
    fn require_unlocked(&self) -> Result<(), String> {
        if self.locked {
            return Err(format!("layer {:?} is locked", self.id));
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), String> {
        // These character sets make IDs and paint safe to embed in SVG attributes.
        let mut chars = self.id.bytes();
        if !chars
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
            || !chars.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
        {
            return Err(format!("invalid layer ID {:?}", self.id));
        }
        if !self.fill.strip_prefix('#').is_some_and(|hex| {
            matches!(hex.len(), 3 | 6) && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
        }) {
            return Err(format!("layer {:?} fill must be #RGB or #RRGGBB", self.id));
        }
        if !(0.0..=1.0).contains(&self.opacity) {
            return Err(format!(
                "layer {:?} opacity must be between 0 and 1",
                self.id
            ));
        }
        let valid_axis = |position: f64, size: f64| {
            position.is_finite() && size.is_finite() && size > 0.0 && (position + size).is_finite()
        };
        if !valid_axis(self.x, self.width) || !valid_axis(self.y, self.height) {
            return Err(format!(
                "layer {:?} requires finite bounds and positive dimensions",
                self.id
            ));
        }
        if matches!(self.kind, Shape::Ellipse)
            && (self.width / 2.0 == 0.0 || self.height / 2.0 == 0.0)
        {
            return Err(format!(
                "layer {:?} requires positive ellipse radii",
                self.id
            ));
        }
        Ok(())
    }

    fn write_svg(&self, output: &mut String) {
        let geometry = match self.kind {
            Shape::Rectangle => format!(
                "rect id=\"{}\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"",
                self.id, self.x, self.y, self.width, self.height
            ),
            Shape::Ellipse => {
                let rx = self.width / 2.0;
                let ry = self.height / 2.0;
                format!(
                    "ellipse id=\"{}\" cx=\"{}\" cy=\"{}\" rx=\"{rx}\" ry=\"{ry}\"",
                    self.id,
                    self.x + rx,
                    self.y + ry
                )
            }
        };
        writeln!(
            output,
            "  <{geometry} fill=\"{}\" opacity=\"{}\"/>",
            self.fill, self.opacity
        )
        .expect("writing to a String is infallible");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ellipse(id: &str) -> Value {
        json!({
            "op": "create", "kind": "ellipse", "id": id,
            "x": 20, "y": 28, "width": 40, "height": 24, "fill": "#ff6535"
        })
    }

    #[test]
    fn edits_round_trip_and_paint_in_layer_order() {
        let mut document = Document::new(128, 96).unwrap();
        document
            .edit(&[
                ellipse("dot"),
                json!({
                    "op": "create", "kind": "rectangle", "id": "box",
                    "x": -1.5, "y": 12, "width": 90, "height": 60
                }),
                json!({"op": "duplicate", "id": "dot", "new_id": "hidden"}),
                json!({"op": "set", "id": "hidden", "visible": false}),
                json!({"op": "move", "id": "dot", "x": 10, "y": 20}),
                json!({"op": "set", "id": "dot", "width": 20, "height": 18, "opacity": 0.5}),
                json!({"op": "reorder", "id": "box", "index": 0}),
                json!({"op": "select", "id": "dot"}),
            ])
            .unwrap();
        let state = document.inspect();
        assert_eq!(state["selection"], "dot");
        assert_eq!(state["layers"][0]["fill"], "#000000");
        assert_eq!(state["layers"][0]["opacity"], 1.0);
        assert_eq!(state["layers"][0]["visible"], true);
        assert_eq!(state["layers"][0]["locked"], false);
        let restored: Document = serde_json::from_value(state.clone()).unwrap();
        assert_eq!(restored.inspect(), state);
        let svg = restored.svg().unwrap();
        assert!(svg.contains("viewBox=\"0 0 128 96\""));
        assert!(svg.contains("<rect id=\"box\" x=\"-1.5\" y=\"12\""));
        assert!(svg.contains(
            "<ellipse id=\"dot\" cx=\"20\" cy=\"29\" rx=\"10\" ry=\"9\" fill=\"#ff6535\" opacity=\"0.5\"/>"
        ));
        assert!(svg.find("id=\"box\"").unwrap() < svg.find("id=\"dot\"").unwrap());
        assert!(!svg.contains("hidden"));
    }

    #[test]
    fn schema_and_invalid_geometry_roll_back_entire_batches() {
        let mut document = Document::new(10, 10).unwrap();
        document.edit(&[ellipse("dot")]).unwrap();
        let before = document.inspect();
        for rejected in [
            ellipse("dot"),
            ellipse("dot\" onclick=\"alert(1)"),
            json!({"op": "move", "id": "dot", "x": 3, "y": 5, "fill": "#eee"}),
            json!({"op": "set", "id": "dot", "width": 0}),
            json!({"op": "set", "id": "dot", "opacity": 1.1}),
            json!({"op": "set", "id": "dot", "visible": null}),
            json!({"op": "set", "id": "dot", "fill": "url(https://example.invalid/color)"}),
            json!({"op": "reorder", "id": "dot", "index": 2}),
        ] {
            assert!(document.edit(&[ellipse("extra"), rejected]).is_err());
            assert_eq!(document.inspect(), before);
        }
    }

    #[test]
    fn locks_protect_layers_and_deleting_selected_layer_clears_selection() {
        let mut document = Document::new(10, 10).unwrap();
        document
            .edit(&[
                ellipse("dot"),
                json!({"op": "set", "id": "dot", "locked": true}),
                json!({"op": "select", "id": "dot"}),
            ])
            .unwrap();
        for rejected in [
            json!({"op": "move", "id": "dot", "x": 0, "y": 0}),
            json!({"op": "duplicate", "id": "dot", "new_id": "copy"}),
            json!({"op": "set", "id": "dot", "locked": false, "fill": "#fff"}),
            json!({"op": "delete", "id": "dot"}),
            json!({"op": "reorder", "id": "dot", "index": 0}),
        ] {
            assert!(document.edit(&[rejected]).is_err());
        }
        document
            .edit(&[
                json!({"op": "set", "id": "dot", "locked": false}),
                json!({"op": "delete", "id": "dot"}),
            ])
            .unwrap();
        assert_eq!(document.inspect()["selection"], Value::Null);
        assert_eq!(document.inspect()["layers"], json!([]));
    }

    #[test]
    fn rejects_invalid_serialized_documents_and_rechecks_before_export() {
        assert!(Document::new(0, 20).is_err());
        let mut document = Document::new(10, 10).unwrap();
        document.edit(&[ellipse("dot")]).unwrap();

        let mut duplicate = document.inspect();
        let layers = duplicate["layers"].as_array_mut().unwrap();
        layers.push(layers[0].clone());
        assert!(serde_json::from_value::<Document>(duplicate).is_err());

        let mut dangling = document.inspect();
        dangling["selection"] = json!("missing");
        assert!(serde_json::from_value::<Document>(dangling).is_err());

        document.layers[0].visible = false;
        document.layers[0].fill = "invalid".into();
        assert!(document.svg().is_err());
    }
}
