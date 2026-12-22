//! Editable 2D drafting geometry with directed dimensions and associative snaps.

use std::{sync::Arc, sync::OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Document, present, presentation::validate_name, valid_layer_id};

mod arc;
mod boundary;
pub use boundary::{SketchBoundaryKind, SketchBoundaryRequest};
mod construct_arc;
mod corner;
pub(crate) use construct_arc::SketchArcRequest;
pub use corner::{SketchCornerRequest, SketchCornerTreatment};
mod detail;
pub(crate) mod dxf;
mod edit;
pub(crate) mod layer_states;
mod offset;
mod parallel;
pub use offset::SketchOffsetRequest;
mod solve;
mod svg;
mod window;
use detail::{Details, Scene};
pub(crate) use edit::SketchEdit;
use solve::ResolvedEntity;
pub use window::{SketchWindowMode, SketchWindowMoveRequest, SketchWindowRequest};

#[cfg(test)]
mod tests;

const MAX_LAYERS: usize = 64;
const MAX_DIMENSIONS: usize = 256;
const MAX_ENTITIES: usize = 512;
const MAX_DEPENDENCY_DEPTH: usize = 64;
const MAX_ID_BYTES: usize = 48;
const MAX_MM: f64 = 100_000_000.0;
const MIN_LENGTH_MM: f64 = 0.000_001;
const DEFAULT_LAYER_ID: &str = "drawing";
const DEFAULT_COLOR: &str = "#345477";

/// The unit for coordinates and dimensions entered and reported by Sketch.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub enum SketchUnit {
    #[serde(rename = "mm")]
    #[default]
    Millimetres,
    #[serde(rename = "cm")]
    Centimetres,
    #[serde(rename = "in")]
    Inches,
}

impl SketchUnit {
    fn mm(self) -> f64 {
        match self {
            Self::Millimetres => 1.0,
            Self::Centimetres => 10.0,
            Self::Inches => 25.4,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Sketch {
    unit: SketchUnit,
    layers: Vec<Layer>,
    #[serde(default, skip_serializing_if = "layer_states::LayerStates::is_empty")]
    layer_states: layer_states::LayerStates,
    dimensions: Vec<Dimension>,
    entities: Vec<Entity>,
    #[serde(default, skip_serializing_if = "Details::is_empty")]
    details: Details,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    parallel_constraints: Vec<parallel::ParallelConstraint>,
    #[serde(skip)]
    detail_scene: OnceLock<Result<Arc<Scene>, String>>,
    #[serde(skip)]
    solved: OnceLock<Result<Arc<Vec<ResolvedEntity>>, String>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Layer {
    id: String,
    name: String,
    color: String,
    visible: bool,
    locked: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Dimension {
    id: String,
    name: String,
    value_mm: f64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entity {
    id: String,
    layer: String,
    geometry: Geometry,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Geometry {
    Line {
        from: Position,
        to: Position,
    },
    Rectangle {
        origin: Position,
        width: Measure,
        height: Measure,
    },
    Circle {
        center: Position,
        radius: Measure,
    },
    Arc {
        center: Position,
        radius: Measure,
        start_angle: f64,
        sweep_angle: f64,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub(super) enum Position {
    XY([Measure; 2]),
    Snap(SnapRef),
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SnapRef {
    entity: String,
    feature: Feature,
    #[serde(default = "zero_offset", skip_serializing_if = "is_zero_offset")]
    offset: [Measure; 2],
}

fn zero_offset() -> [Measure; 2] {
    [Measure::Literal(0.0), Measure::Literal(0.0)]
}

fn is_zero_offset(offset: &[Measure; 2]) -> bool {
    offset
        .iter()
        .all(|measure| matches!(measure, Measure::Literal(0.0)))
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Feature {
    Start,
    End,
    Midpoint,
    BottomLeft,
    BottomRight,
    TopLeft,
    TopRight,
    Center,
    North,
    South,
    East,
    West,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub(super) enum Measure {
    Literal(f64),
    Driven(Driven),
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Driven {
    dimension: String,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    scale: f64,
}

fn one() -> f64 {
    1.0
}

fn is_one(value: &f64) -> bool {
    *value == 1.0
}

impl Geometry {
    fn convert_to_mm(&mut self, unit: SketchUnit) -> Result<(), String> {
        match self {
            Self::Line { from, to } => {
                from.convert_to_mm(unit)?;
                to.convert_to_mm(unit)
            }
            Self::Rectangle {
                origin,
                width,
                height,
            } => {
                origin.convert_to_mm(unit)?;
                width.convert_to_mm(unit)?;
                height.convert_to_mm(unit)
            }
            Self::Circle { center, radius } | Self::Arc { center, radius, .. } => {
                center.convert_to_mm(unit)?;
                radius.convert_to_mm(unit)
            }
        }
    }
}

impl Position {
    fn convert_to_mm(&mut self, unit: SketchUnit) -> Result<(), String> {
        let coordinates = match self {
            Self::XY(coordinates) => coordinates,
            Self::Snap(reference) => &mut reference.offset,
        };
        for coordinate in coordinates {
            coordinate.convert_to_mm(unit)?;
        }
        Ok(())
    }
}

impl Measure {
    fn convert_to_mm(&mut self, unit: SketchUnit) -> Result<(), String> {
        if let Self::Literal(value) = self {
            *value = coordinate(*value * unit.mm())?;
        }
        Ok(())
    }
}

fn checked_id(id: &str) -> Result<(), String> {
    if id.len() > MAX_ID_BYTES || !valid_layer_id(id) {
        return Err(format!(
            "invalid sketch ID {id:?}; use a letter or underscore followed by letters, digits, dots, dashes or underscores, up to {MAX_ID_BYTES} bytes"
        ));
    }
    Ok(())
}

fn checked_name(name: &str) -> Result<(), String> {
    validate_name(name)?;
    if name.trim().is_empty() {
        return Err("sketch display name cannot be blank".into());
    }
    Ok(())
}

fn checked_color(color: &str) -> Result<(), String> {
    if color.len() != 7 || !crate::valid_hex_paint(color) {
        return Err("sketch layer color must be #RRGGBB".into());
    }
    Ok(())
}

fn coordinate(value: f64) -> Result<f64, String> {
    if !(-MAX_MM..=MAX_MM).contains(&value) {
        return Err(format!("sketch coordinate exceeds ±{MAX_MM} mm"));
    }
    Ok(if value == 0.0 { 0.0 } else { value })
}

fn positive(value: f64) -> Result<f64, String> {
    if !(MIN_LENGTH_MM..=MAX_MM).contains(&value) {
        return Err(format!(
            "sketch length must be from {MIN_LENGTH_MM} to {MAX_MM} mm"
        ));
    }
    Ok(value)
}

impl Sketch {
    fn new(unit: SketchUnit) -> Self {
        Self {
            unit,
            layers: vec![Layer {
                id: DEFAULT_LAYER_ID.into(),
                name: "Drawing".into(),
                color: DEFAULT_COLOR.into(),
                visible: true,
                locked: false,
            }],
            layer_states: layer_states::LayerStates::default(),
            dimensions: Vec::new(),
            entities: Vec::new(),
            details: Details::default(),
            parallel_constraints: Vec::new(),
            detail_scene: OnceLock::new(),
            solved: OnceLock::new(),
        }
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        self.layer_states.validate(&self.layers)?;
        self.detail_scene().map(|_| ())
    }

    fn layer(&self, id: &str) -> Result<&Layer, String> {
        self.layers
            .iter()
            .find(|layer| layer.id == id)
            .ok_or_else(|| format!("unknown sketch layer {id:?}"))
    }

    fn resolve(&self) -> Result<&[ResolvedEntity], String> {
        self.solved
            .get_or_init(|| solve::resolve(self).map(Arc::new))
            .as_ref()
            .map(|resolved| resolved.as_slice())
            .map_err(Clone::clone)
    }

    fn detail_scene(&self) -> Result<&Scene, String> {
        self.detail_scene
            .get_or_init(|| Scene::resolve(self, self.resolve()?).map(Arc::new))
            .as_deref()
            .map_err(Clone::clone)
    }

    fn state(&self) -> Result<Value, String> {
        let resolved = self.resolve()?;
        let details = self.detail_scene()?;
        let marks = details.marks(1.0);
        let viewport = svg::viewport(self, resolved, &marks);
        let mut state = json!({
            "unit":self.unit,
            "millimetres_per_unit":self.unit.mm(),
            "layers":self.layers,
            "dimensions":self.dimensions,
            "entities":self.entities,
            "resolved":resolved,
            "view_box_mm":viewport
        });
        if !self.layer_states.is_empty() {
            state["layer_states"] = self.layer_states.summary();
        }
        if !self.parallel_constraints.is_empty() {
            state["parallel_constraints"] = json!(self.parallel_constraints);
        }
        if !self.details.is_empty() {
            state["details"] = json!(self.details);
            state["resolved_details"] = json!(marks);
            if !self.details.radial_measurements.is_empty() {
                state["radial_values_mm"] = json!(
                    details
                        .radial_values()
                        .collect::<std::collections::BTreeMap<_, _>>()
                );
            }
        }
        Ok(state)
    }
}

impl Document {
    /// Creates a shared project with an empty, editable Sculpt sketch.
    pub fn new_sketch(unit: SketchUnit) -> Result<Self, String> {
        let mut document = Self::new(960, 540)?;
        document.sketch = Some(Arc::new(Sketch::new(unit)));
        Ok(document)
    }

    fn sketch(&self) -> Result<&Sketch, String> {
        self.sketch
            .as_deref()
            .ok_or_else(|| "this project has no Sculpt sketch".into())
    }

    /// Returns whether this document contains editable Sculpt drafting geometry.
    pub fn has_sketch(&self) -> bool {
        self.sketch.is_some()
    }

    /// Returns the editable sketch and its solved geometry in millimetres.
    pub fn sketch_state(&self) -> Result<Value, String> {
        self.sketch()?.state()
    }

    /// Finds the nearest visible object snap in the sketch's display units.
    pub fn sketch_snap(&self, x: f64, y: f64, tolerance: f64) -> Result<Value, String> {
        let sketch = self.sketch()?;
        let unit = sketch.unit.mm();
        let point = [coordinate(x * unit)?, coordinate(y * unit)?];
        let tolerance_mm = tolerance * unit;
        if !(0.0..=MAX_MM).contains(&tolerance_mm) {
            return Err(
                "sketch snap tolerance must be finite, nonnegative and at most 100000000 mm".into(),
            );
        }
        Ok(json!({"unit":sketch.unit,"snap":solve::nearest(sketch, point, tolerance_mm)?}))
    }

    /// Returns the saved paper, exact scale and the placement of the visible sketch.
    pub fn sketch_plot_info(&self) -> Result<Value, String> {
        detail::plot::info(self.sketch()?)
    }

    /// Writes the saved Sketch sheet as physical-size SVG.
    pub fn export_sketch_plot_svg(&self) -> Result<String, String> {
        detail::plot::svg(self.sketch()?)
    }

    /// Writes the saved Sketch sheet as single-page vector PDF.
    pub fn export_sketch_plot_pdf(&self) -> Result<Vec<u8>, String> {
        detail::plot::pdf(self.sketch()?)
    }

    /// Writes the saved Sketch sheet as a 300 DPI PNG.
    pub fn export_sketch_plot_png(&self) -> Result<Vec<u8>, String> {
        detail::plot::png(self.sketch()?)
    }

    /// Renders the sketch as a physical-size SVG with editable geometry and layer groups.
    pub fn export_sketch_svg(&self) -> Result<String, String> {
        let sketch = self.sketch()?;
        Ok(svg::export(
            sketch,
            sketch.resolve()?,
            &sketch.detail_scene()?.marks(1.0),
        ))
    }
}
