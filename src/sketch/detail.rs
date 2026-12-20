//! Associative measurement, block, hatch and plotting data for Sculpt sketches.

use super::*;

mod array;
mod hatch;
use array::{Array, MAX_ARRAYS};
pub(super) mod plot;
mod radial;
use radial::RadialMeasurement;
mod scene;

pub(super) use scene::{Context, Graphic, Mark, MarkKind, Scene};

const MAX_MEASUREMENTS: usize = 128;
const MAX_BLOCKS: usize = 64;
const MAX_INSTANCES: usize = 128;
const MAX_BLOCK_MEMBERS: usize = 64;
const MAX_BLOCK_GEOMETRY: usize = 1024;
const MAX_HATCHES: usize = 32;
const MAX_CUTOUTS: usize = 64;
const MAX_HATCH_LINES: usize = 4096;

type Point = [f64; 2];

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Details {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(in crate::sketch) measurements: Vec<Record<Measurement>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(in crate::sketch) radial_measurements: Vec<Record<RadialMeasurement>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(in crate::sketch) blocks: Vec<Record<Block>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(in crate::sketch) instances: Vec<Record<Instance>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(in crate::sketch) arrays: Vec<Record<Array>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(in crate::sketch) hatches: Vec<Record<Hatch>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(in crate::sketch) sheet: Option<Sheet>,
}

impl Details {
    pub(super) fn references_corner_lines(&self, ids: [&str; 2]) -> bool {
        let position = |value: &Position| value.references_either(ids);
        let outline = |value: &OutlineRef| matches!(value, OutlineRef::Entity(id) if ids.contains(&id.as_str()));
        self.measurements
            .iter()
            .any(|item| position(&item.spec.from) || position(&item.spec.to))
            || self.blocks.iter().any(|item| {
                position(&item.spec.base)
                    || item
                        .spec
                        .members
                        .iter()
                        .any(|id| ids.contains(&id.as_str()))
            })
            || self.instances.iter().any(|item| position(&item.spec.at))
            || self
                .arrays
                .iter()
                .any(|item| item.spec.references_corner_lines(ids))
            || self
                .hatches
                .iter()
                .any(|item| outline(&item.spec.boundary) || item.spec.cutouts.iter().any(outline))
    }

    pub(super) fn references_move_source(&self, id: &str) -> bool {
        self.references_corner_lines([id; 2])
            || self
                .radial_measurements
                .iter()
                .any(|record| record.spec.circle == id)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.measurements.is_empty()
            && self.radial_measurements.is_empty()
            && self.blocks.is_empty()
            && self.instances.is_empty()
            && self.arrays.is_empty()
            && self.hatches.is_empty()
            && self.sheet.is_none()
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::sketch) struct Record<T> {
    pub(in crate::sketch) id: String,
    pub(in crate::sketch) spec: T,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Measurement {
    pub(in crate::sketch) layer: String,
    pub(in crate::sketch) kind: MeasurementKind,
    pub(in crate::sketch) from: Position,
    pub(in crate::sketch) to: Position,
    pub(in crate::sketch) offset: f64,
    #[serde(default = "two")]
    pub(in crate::sketch) precision: u8,
}

fn two() -> u8 {
    2
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::sketch) enum MeasurementKind {
    Horizontal,
    Vertical,
    Aligned,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Block {
    pub(in crate::sketch) name: String,
    pub(in crate::sketch) base: Position,
    pub(in crate::sketch) members: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Instance {
    pub(in crate::sketch) block: String,
    pub(in crate::sketch) layer: String,
    pub(in crate::sketch) at: Position,
    #[serde(default)]
    pub(in crate::sketch) rotation: f64,
    #[serde(default = "one")]
    pub(in crate::sketch) scale: f64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Hatch {
    pub(in crate::sketch) layer: String,
    pub(in crate::sketch) boundary: OutlineRef,
    #[serde(default)]
    pub(in crate::sketch) cutouts: Vec<OutlineRef>,
    pub(in crate::sketch) spacing: f64,
    #[serde(default = "forty_five")]
    pub(in crate::sketch) angle: f64,
}

fn forty_five() -> f64 {
    45.0
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub(in crate::sketch) enum OutlineRef {
    Entity(String),
    Member(BlockMember),
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::sketch) struct BlockMember {
    pub(in crate::sketch) instance: String,
    pub(in crate::sketch) member: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Sheet {
    paper: Paper,
    #[serde(default)]
    landscape: bool,
    scale: f64,
    #[serde(default = "ten")]
    margin_mm: f64,
    #[serde(default = "sheet_title")]
    title: String,
}

fn ten() -> f64 {
    10.0
}
fn sheet_title() -> String {
    "Sculpt drawing".into()
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Paper {
    A4,
    A3,
    Letter,
}

impl Sheet {
    fn size(&self) -> Point {
        let [width, height] = match self.paper {
            Paper::A4 => [210.0, 297.0],
            Paper::A3 => [297.0, 420.0],
            Paper::Letter => [215.9, 279.4],
        };
        if self.landscape {
            [height, width]
        } else {
            [width, height]
        }
    }

    fn validate(&self) -> Result<(), String> {
        if !(1.0..=1000.0).contains(&self.scale) {
            return Err("plot scale denominator must be between 1 and 1000".into());
        }
        if !(5.0..=50.0).contains(&self.margin_mm) {
            return Err("plot margin must be between 5 and 50 millimetres".into());
        }
        if self.title.trim().is_empty()
            || self.title.len() > 80
            || !self.title.bytes().all(|byte| (32..127).contains(&byte))
        {
            return Err("plot title must contain 1 to 80 printable ASCII characters".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum DetailEdit {
    SetMeasurement { id: String, spec: Measurement },
    SetRadialMeasurement { id: String, spec: RadialMeasurement },
    SetBlock { id: String, spec: Block },
    SetBlockInstance { id: String, spec: Instance },
    SetArray { id: String, spec: Array },
    SetHatch { id: String, spec: Hatch },
    SetPlot { spec: Sheet },
    RemoveDetail { id: String, kind: DetailKind },
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DetailKind {
    Measurement,
    Radial,
    Block,
    Instance,
    Array,
    Hatch,
}

impl Details {
    pub(super) fn edit(
        &mut self,
        layers: &[Layer],
        unit: SketchUnit,
        change: DetailEdit,
    ) -> Result<(), String> {
        let unlocked = |id: &str| {
            let layer = layers
                .iter()
                .find(|layer| layer.id == id)
                .ok_or_else(|| format!("unknown sketch layer {id:?}"))?;
            if layer.locked {
                Err(format!("sketch layer {id:?} is locked"))
            } else {
                Ok(())
            }
        };
        match change {
            DetailEdit::SetMeasurement { id, mut spec } => {
                unlocked(&spec.layer)?;
                if let Some(old) = item(&self.measurements, &id) {
                    unlocked(&old.layer)?;
                }
                spec.from.convert_to_mm(unit)?;
                spec.to.convert_to_mm(unit)?;
                spec.offset = coordinate(spec.offset * unit.mm())?;
                place(&mut self.measurements, id, spec, MAX_MEASUREMENTS)
            }
            DetailEdit::SetRadialMeasurement { id, mut spec } => {
                unlocked(&spec.layer)?;
                if let Some(old) = item(&self.radial_measurements, &id) {
                    unlocked(&old.layer)?;
                }
                spec.convert_to_mm(unit)?;
                place(&mut self.radial_measurements, id, spec, MAX_MEASUREMENTS)
            }
            DetailEdit::SetBlock { id, mut spec } => {
                spec.base.convert_to_mm(unit)?;
                place(&mut self.blocks, id, spec, MAX_BLOCKS)
            }
            DetailEdit::SetBlockInstance { id, mut spec } => {
                unlocked(&spec.layer)?;
                if let Some(old) = item(&self.instances, &id) {
                    unlocked(&old.layer)?;
                }
                spec.at.convert_to_mm(unit)?;
                place(&mut self.instances, id, spec, MAX_INSTANCES)
            }
            DetailEdit::SetArray { id, mut spec } => {
                unlocked(&spec.layer)?;
                if let Some(old) = item(&self.arrays, &id) {
                    unlocked(&old.layer)?;
                }
                spec.convert_to_mm(unit)?;
                place(&mut self.arrays, id, spec, MAX_ARRAYS)
            }
            DetailEdit::SetHatch { id, mut spec } => {
                unlocked(&spec.layer)?;
                if let Some(old) = item(&self.hatches, &id) {
                    unlocked(&old.layer)?;
                }
                spec.spacing = positive(spec.spacing * unit.mm())?;
                place(&mut self.hatches, id, spec, MAX_HATCHES)
            }
            DetailEdit::SetPlot { spec } => {
                spec.validate()?;
                self.sheet = Some(spec);
                Ok(())
            }
            DetailEdit::RemoveDetail { id, kind } => match kind {
                DetailKind::Measurement => {
                    remove(&mut self.measurements, &id, |value| unlocked(&value.layer))
                }
                DetailKind::Radial => remove(&mut self.radial_measurements, &id, |value| {
                    unlocked(&value.layer)
                }),
                DetailKind::Block => remove(&mut self.blocks, &id, |_| Ok(())),
                DetailKind::Instance => {
                    remove(&mut self.instances, &id, |value| unlocked(&value.layer))
                }
                DetailKind::Array => remove(&mut self.arrays, &id, |value| unlocked(&value.layer)),
                DetailKind::Hatch => remove(&mut self.hatches, &id, |value| unlocked(&value.layer)),
            },
        }
    }
}

fn item<'a, T>(records: &'a [Record<T>], id: &str) -> Option<&'a T> {
    records
        .iter()
        .find(|record| record.id == id)
        .map(|record| &record.spec)
}

fn place<T>(records: &mut Vec<Record<T>>, id: String, spec: T, limit: usize) -> Result<(), String> {
    checked_id(&id)?;
    if let Some(record) = records.iter_mut().find(|record| record.id == id) {
        record.spec = spec;
    } else {
        if records.len() >= limit {
            return Err(format!("sketch detail count exceeds {limit}"));
        }
        records.push(Record { id, spec });
    }
    Ok(())
}

fn remove<T>(
    records: &mut Vec<Record<T>>,
    id: &str,
    check: impl FnOnce(&T) -> Result<(), String>,
) -> Result<(), String> {
    let index = records
        .iter()
        .position(|record| record.id == id)
        .ok_or_else(|| format!("unknown sketch detail {id:?}"))?;
    check(&records[index].spec)?;
    records.remove(index);
    Ok(())
}

fn validate_ids<T>(records: &[Record<T>], limit: usize) -> Result<(), String> {
    use std::collections::HashSet;
    if records.len() > limit {
        return Err(format!("sketch detail count exceeds {limit}"));
    }
    let mut ids = HashSet::new();
    for record in records {
        checked_id(&record.id)?;
        if !ids.insert(&record.id) {
            return Err(format!("duplicate sketch detail {:?}", record.id));
        }
    }
    Ok(())
}

pub(super) fn protect_locked(before: &Sketch, after: &Sketch) -> Result<(), String> {
    let locked = |id: &str| {
        before.layer(id).is_ok_and(|layer| layer.locked)
            && after.layer(id).is_ok_and(|layer| layer.locked)
    };
    if !before
        .layers
        .iter()
        .any(|layer| layer.locked && locked(&layer.id))
    {
        return Ok(());
    }
    let next = after.detail_scene()?.marks(1.0);
    for previous in before
        .detail_scene()?
        .marks(1.0)
        .iter()
        .filter(|mark| locked(&mark.layer))
    {
        let target = next
            .iter()
            .find(|mark| mark.kind == previous.kind && mark.id == previous.id);
        let geometry = |mark: &Mark| {
            mark.shapes
                .iter()
                .map(|shape| match shape {
                    Graphic::Text {
                        at,
                        height,
                        rotation,
                        ..
                    } => Graphic::Text {
                        at: *at,
                        text: String::new(),
                        height: *height,
                        rotation: *rotation,
                    },
                    other => other.clone(),
                })
                .collect::<Vec<_>>()
        };
        if target
            .is_none_or(|mark| mark.layer != previous.layer || geometry(mark) != geometry(previous))
        {
            return Err(format!(
                "sketch edit changes a detail on locked layer {:?}",
                previous.layer
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
