mod aep;
mod lottie;

use std::{collections::BTreeMap, sync::Arc};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Document, timeline::Timeline};

pub const ANIMATION_IMPORT_MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_COMPOSITIONS: usize = 64;
const MAX_LAYERS: usize = 256;
const MAX_KEYS: usize = 16_384;
const MAX_DIMENSION: u32 = 8192;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AnimationImportFormat {
    Aep,
    Aepx,
    Lottie,
}

impl std::str::FromStr for AnimationImportFormat {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "aep" => Ok(Self::Aep),
            "aepx" => Ok(Self::Aepx),
            "lottie" => Ok(Self::Lottie),
            _ => Err("animation format must be aep, aepx or lottie".into()),
        }
    }
}

#[derive(Serialize)]
pub struct AnimationImport {
    pub format: AnimationImportFormat,
    compositions: Vec<Composition>,
}

#[derive(Serialize)]
struct Composition {
    id: String,
    name: String,
    width: u32,
    height: u32,
    fps: f64,
    frames: u32,
    source_layers: usize,
    losses: Vec<String>,
    #[serde(skip)]
    layers: Vec<EditableLayer>,
}

struct EditableLayer {
    name: String,
    visible: bool,
    origin: [f64; 2],
    opacity: f64,
    span: [u32; 2],
    geometry: Value,
    png: Option<Arc<[u8]>>,
    // Each native channel may have independent times and easing.
    keys: BTreeMap<u32, Value>,
    matrix: Option<[f64; 6]>,
}

impl EditableLayer {
    fn rectangle(name: String, width: f64, height: f64, fill: String, span: [u32; 2]) -> Self {
        Self {
            name,
            visible: true,
            origin: [0.0; 2],
            opacity: 1.0,
            span,
            geometry: json!({"kind":"rectangle","width":width,"height":height,"fill":fill}),
            png: None,
            keys: BTreeMap::new(),
            matrix: None,
        }
    }

    fn key(&mut self, frame: u32, property: &str, value: f64, easing: Option<&Value>) {
        let key = self.keys.entry(frame).or_insert_with(|| json!({}));
        key[property] = json!(value);
        if let Some(easing) = easing {
            key["easing"][property] = easing.clone();
        }
    }
}

impl Composition {
    fn validate(&self) -> Result<(), String> {
        Timeline {
            fps: self.fps,
            frames: self.frames,
        }
        .validate()?;
        if !(1..=MAX_DIMENSION).contains(&self.width) || !(1..=MAX_DIMENSION).contains(&self.height)
        {
            return Err(format!(
                "animation dimensions must be within 1–{MAX_DIMENSION} pixels"
            ));
        }
        if self.source_layers > MAX_LAYERS {
            return Err(format!(
                "animation exceeds {MAX_LAYERS} layers per composition"
            ));
        }
        if self
            .layers
            .iter()
            .map(|layer| layer.keys.len())
            .sum::<usize>()
            > MAX_KEYS
        {
            return Err(format!(
                "animation exceeds {MAX_KEYS} editable keys per composition"
            ));
        }
        Ok(())
    }

    fn document(&self) -> Result<Document, String> {
        let mut document = Document::new(self.width, self.height)?;
        let mut edits = vec![json!({"op":"set_timeline","fps":self.fps,"frames":self.frames})];
        let mut order = BTreeMap::new();
        for (index, layer) in self.layers.iter().rev().enumerate() {
            let id = format!("animation-{}", index + 1);
            order.insert(id.clone(), index);
            let [x, y] = layer.origin;
            if let Some(png) = &layer.png {
                document.apply_raster(crate::raster::Placement::new(png, &id, x, y)?)?;
            } else {
                let mut create = layer.geometry.clone();
                create["op"] = json!("create");
                create["id"] = json!(id);
                create["x"] = json!(x);
                create["y"] = json!(y);
                edits.push(create);
            }
            edits.push(json!({"op":"set","id":id,"name":layer.name,"visible":layer.visible,"opacity":layer.opacity}));
            if let Some(matrix) = layer.matrix {
                edits.push(json!({"op":"transform","id":id,"matrix":matrix}));
            }
            if layer.span != [0, self.frames] {
                edits.push(
                    json!({"op":"set_span","id":id,"start":layer.span[0],"end":layer.span[1]}),
                );
            }
            for (&frame, value) in &layer.keys {
                let mut key = value.clone();
                key["op"] = json!("set_key");
                key["id"] = json!(id);
                key["frame"] = json!(frame);
                edits.push(key);
            }
        }
        document.edit(&edits)?;
        document.layers.sort_by_key(|layer| order[&layer.id]);
        document.selection = None;
        Ok(document)
    }

    fn summary(&self) -> Value {
        let mut summary = json!(self);
        summary["editable_layers"] = json!(self.layers.len());
        summary["raster_layers"] = json!(
            self.layers
                .iter()
                .filter(|layer| layer.png.is_some())
                .count()
        );
        summary["editable_keys"] = json!(self.layers.iter().map(|l| l.keys.len()).sum::<usize>());
        summary
    }
}

impl AnimationImport {
    pub fn read(bytes: &[u8], format: AnimationImportFormat) -> Result<Self, String> {
        if bytes.is_empty() || bytes.len() > ANIMATION_IMPORT_MAX_BYTES {
            return Err(format!(
                "animation must contain 1–{ANIMATION_IMPORT_MAX_BYTES} bytes"
            ));
        }
        let compositions = match format {
            AnimationImportFormat::Aep => aep::binary(bytes)?,
            AnimationImportFormat::Aepx => aep::xml(bytes)?,
            AnimationImportFormat::Lottie => vec![lottie::read(bytes)?],
        };
        if compositions.is_empty() || compositions.len() > MAX_COMPOSITIONS {
            return Err(format!(
                "animation must contain 1–{MAX_COMPOSITIONS} supported compositions"
            ));
        }
        for composition in &compositions {
            composition.validate()?;
        }
        Ok(Self {
            format,
            compositions,
        })
    }

    pub fn report(&self) -> Value {
        json!({"format":self.format,"compositions":self.compositions.iter().map(Composition::summary).collect::<Vec<_>>()})
    }

    pub fn document(
        &self,
        id: Option<&str>,
        allow_loss: bool,
    ) -> Result<(Document, Value), String> {
        let composition = match id {
            Some(id) => self
                .compositions
                .iter()
                .find(|composition| composition.id == id)
                .ok_or_else(|| format!("unknown animation composition ID {id:?}"))?,
            None if self.compositions.len() == 1 => &self.compositions[0],
            None => return Err("select an animation composition by ID".into()),
        };
        if !allow_loss && !composition.losses.is_empty() {
            return Err(format!(
                "animation import has conversion losses: {}. Review inspection and opt in explicitly to omissions.",
                composition.losses.join("; ")
            ));
        }
        Ok((composition.document()?, composition.summary()))
    }
}

fn clean_name(raw: &str, fallback: &str) -> String {
    let name = raw
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect::<String>();
    if name.is_empty() {
        fallback.into()
    } else {
        name
    }
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 0.000_01
}

fn frame(value: f64, context: &str) -> Result<u32, String> {
    if !(0.0..=1_000_000.0).contains(&value) || !near(value, value.round()) {
        return Err(format!(
            "{context} is outside the supported whole-frame range"
        ));
    }
    Ok(value.round() as u32)
}

#[cfg(test)]
mod tests;
