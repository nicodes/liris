//! Bounded exchange of editable planar model-space drawings using text DXF.

use std::sync::Arc;

use serde::Serialize;
use serde_json::{Value, json};

use super::*;

mod dwg_bounds;
mod input;
mod output;
mod pairs;

#[cfg(test)]
mod tests;

pub const MAX_DXF_BYTES: usize = 8 * 1024 * 1024;
const MAX_PAIRS: usize = 160_000;

type Point = [f64; 2];

#[derive(Default, Serialize)]
struct Diagnostics {
    warnings: Vec<String>,
    losses: Vec<String>,
}

impl Diagnostics {
    fn warn(&mut self, message: impl Into<String>) {
        let message = message.into();
        if !self.warnings.contains(&message) {
            self.warnings.push(message);
        }
    }

    fn loss(&mut self, message: impl Into<String>) {
        let message = message.into();
        if !self.losses.contains(&message) {
            self.losses.push(message);
        }
    }

    fn enforce(&self, format: &str, allow_loss: bool) -> Result<(), String> {
        if allow_loss || self.losses.is_empty() {
            return Ok(());
        }
        Err(format!(
            "{format} exchange requires --allow-loss true: {}",
            self.losses.join("; ")
        ))
    }
}

/// A checked DXF drawing ready to be installed in a project or opened on its own.
pub struct SketchDxfImport {
    sketch: Sketch,
    diagnostics: Diagnostics,
    version: Option<String>,
}

impl SketchDxfImport {
    /// Parses bounded text DXF and validates the resulting native sketch.
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        input::read(bytes)
    }

    /// Decodes a supported binary DWG into the same guarded planar model as DXF.
    pub fn read_dwg(bytes: &[u8]) -> Result<Self, String> {
        use cadx::{CadVersion, FileFormat, Severity};
        dwg_bounds::check(bytes)?;
        let result = decode(bytes)?;
        let mut diagnostics = Diagnostics::default();
        for finding in result.diagnostics {
            match (finding.severity, finding.code.as_str()) {
                (Severity::Error, _)
                | (
                    _,
                    "DWG_MISSING_PAGE" | "DWG_OBJ_OOB" | "DWG_OBJ_PEEK" | "DWG_OBJ_FRAME"
                    | "DWG_ENT_DECODE" | "DWG_TABLE_FRAME" | "DWG_TABLE_DECODE",
                ) => {
                    return Err(format!(
                        "Cannot safely read DWG model data ({})",
                        finding.code
                    ));
                }
                (_, "DWG_NONGFX_DECODE" | "DWG_CLASSES_WARN") => diagnostics
                    .loss("Some DWG non-graphical records could not be decoded and are omitted"),
                (_, "DWG_R18_HDR_CRC" | "DWG_SYS_PAGE_CRC") => diagnostics
                    .warn("The DWG header or page map checksum differs from the codec calculation"),
                (_, _) => diagnostics.warn(format!("DWG codec warning: {}", finding.code)),
            }
        }
        let dxf = cadx::write_bytes(&result.document, FileFormat::DxfAscii(CadVersion::R2018))
            .map_err(|error| format!("Cannot read DWG model: {error}"))?;
        let mut drawing = Self::read(&dxf)?;
        drawing.version = Some(String::from_utf8_lossy(&bytes[..6]).into_owned());
        for warning in diagnostics.warnings {
            drawing.diagnostics.warn(warning);
        }
        for loss in diagnostics.losses {
            drawing.diagnostics.loss(loss);
        }
        Ok(drawing)
    }

    fn label(&self) -> &str {
        if self.version.is_some() { "DWG" } else { "DXF" }
    }

    /// Summarizes the checked result and lists any normalization or fidelity changes.
    pub fn report(&self) -> Value {
        let mut value = report(&self.sketch, &self.diagnostics);
        if let Some(version) = &self.version {
            value["format"] = json!("dwg");
            value["version"] = json!(version);
        }
        value
    }

    /// Creates a new native project from the checked editable sketch.
    pub fn into_document(self, allow_loss: bool) -> Result<Document, String> {
        self.diagnostics.enforce(self.label(), allow_loss)?;
        let mut doc = Document::new(960, 540)?;
        doc.sketch = Some(Arc::new(self.sketch));
        Ok(doc)
    }

    pub(crate) fn attach(self, doc: &mut Document, allow_loss: bool) -> Result<(), String> {
        self.diagnostics.enforce(self.label(), allow_loss)?;
        if doc.sketch.is_some() {
            return Err(
                "this project already has a Sculpt sketch; import into a different project".into(),
            );
        }
        doc.sketch = Some(Arc::new(self.sketch));
        Ok(())
    }
}

impl Document {
    /// Reports the native sketch's text DXF exchange scope and losses.
    pub fn sketch_dxf_report(&self) -> Result<Value, String> {
        let sketch = self.sketch()?;
        Ok(report(sketch, &output::diagnostics(sketch, "DXF")?))
    }

    /// Encodes the native sketch using editable planar model-space DXF records.
    pub fn export_sketch_dxf(&self, allow_loss: bool) -> Result<Vec<u8>, String> {
        let sketch = self.sketch()?;
        output::diagnostics(sketch, "DXF")?.enforce("DXF", allow_loss)?;
        output::write(sketch)
    }

    /// Preflights genuine AutoCAD 2004 DWG serialization and lists exchange losses.
    pub fn sketch_dwg_report(&self) -> Result<Value, String> {
        let (_, report) = self.prepare_sketch_dwg()?;
        Ok(report)
    }

    /// Writes a binary AutoCAD 2004 DWG from supported planar sketch entities.
    pub fn export_sketch_dwg(&self, allow_loss: bool) -> Result<Vec<u8>, String> {
        let (bytes, report) = self.prepare_sketch_dwg()?;
        if !allow_loss && report["requires_allow_loss"] == true {
            return Err("DWG exchange requires --allow-loss true. Run read-sketch-dwg to inspect the losses".into());
        }
        Ok(bytes)
    }

    fn prepare_sketch_dwg(&self) -> Result<(Vec<u8>, Value), String> {
        use cadx::{CadVersion, FileFormat};
        let sketch = self.sketch()?;
        let mut diagnostics = output::diagnostics(sketch, "DWG")?;
        let dxf = output::write(sketch)?;
        let result = decode(&dxf)?;
        if !result.diagnostics.is_empty() {
            return Err("DWG writer could not cleanly prepare the sketch geometry".into());
        }
        let normalized = SketchDxfImport::read(&dxf)?;
        let dwg = cadx::write_bytes(&result.document, FileFormat::Dwg(CadVersion::R2004))
            .map_err(|error| format!("Cannot write binary DWG: {error}"))?;
        let check = SketchDxfImport::read_dwg(&dwg)?;
        if normalized.sketch.layers.iter().any(|expected| {
            !check
                .sketch
                .layers
                .iter()
                .any(|actual| actual.name == expected.name)
        }) {
            return Err("DWG writer could not retain all sketch layers".into());
        }
        if normalized.sketch.layers.len() != check.sketch.layers.len() {
            diagnostics.warn("The DWG writer adds standard CAD layers");
        }
        let expected = normalized.report();
        let actual = check.report();
        if sketch.unit != check.sketch.unit {
            return Err("DWG writer could not retain the sketch unit".into());
        }
        for field in ["entities", "blocks", "instances", "hatches", "measurements"] {
            if expected[field] != actual[field] {
                return Err(format!("DWG writer could not retain all sketch {field}"));
            }
        }
        for loss in check.diagnostics.losses {
            if !normalized.diagnostics.losses.contains(&loss) {
                diagnostics.loss(loss);
            }
        }
        for warning in check.diagnostics.warnings {
            if !normalized.diagnostics.warnings.contains(&warning) {
                diagnostics.warn(warning);
            }
        }
        let mut report = report(sketch, &diagnostics);
        report["format"] = json!("dwg");
        report["version"] = json!("AC1018");
        Ok((dwg, report))
    }
}

fn decode(bytes: &[u8]) -> Result<cadx::ReadResult, String> {
    let options = cadx::ReadOptions {
        max_file_size: MAX_DXF_BYTES,
        max_objects: 16_000,
        max_elements: 4096,
        ..cadx::ReadOptions::default()
    };
    std::panic::catch_unwind(|| cadx::read_bytes(bytes, &options))
        .map_err(|_| "Invalid CAD records".to_owned())?
        .map_err(|error| format!("Cannot decode CAD drawing: {error}"))
}

fn report(sketch: &Sketch, diagnostics: &Diagnostics) -> Value {
    json!({
        "format":"dxf", "unit":sketch.unit,
        "layers":sketch.layers.len(), "entities":sketch.entities.len(),
        "blocks":sketch.details.blocks.len(), "instances":sketch.details.instances.len(),
        "hatches":sketch.details.hatches.len(), "measurements":sketch.details.measurements.len(),
        "warnings":diagnostics.warnings, "losses":diagnostics.losses,
        "requires_allow_loss":!diagnostics.losses.is_empty(),
    })
}

fn literal(point: Point) -> Position {
    Position::XY(point.map(Measure::Literal))
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-8 + a.abs().max(b.abs()) * 1e-12
}

fn same_point(a: Point, b: Point) -> bool {
    close(a[0], b[0]) && close(a[1], b[1])
}
