//! Bounded exchange of editable planar model-space drawings using text DXF.

use std::sync::Arc;

use serde::Serialize;
use serde_json::{Value, json};

use super::*;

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

    fn enforce(&self, allow_loss: bool) -> Result<(), String> {
        if allow_loss || self.losses.is_empty() {
            return Ok(());
        }
        Err(format!(
            "DXF exchange requires --allow-loss true: {}",
            self.losses.join("; ")
        ))
    }
}

/// A checked DXF drawing ready to be installed in a project or opened on its own.
pub struct SketchDxfImport {
    sketch: Sketch,
    diagnostics: Diagnostics,
}

impl SketchDxfImport {
    /// Parses bounded text DXF and validates the resulting native sketch.
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        input::read(bytes)
    }

    /// Summarizes the checked result and lists any normalization or fidelity changes.
    pub fn report(&self) -> Value {
        report(&self.sketch, &self.diagnostics)
    }

    /// Creates a new native project from the checked editable sketch.
    pub fn into_document(self, allow_loss: bool) -> Result<Document, String> {
        self.diagnostics.enforce(allow_loss)?;
        let mut doc = Document::new(960, 540)?;
        doc.sketch = Some(Arc::new(self.sketch));
        Ok(doc)
    }

    pub(crate) fn attach(self, doc: &mut Document, allow_loss: bool) -> Result<(), String> {
        self.diagnostics.enforce(allow_loss)?;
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
        Ok(report(sketch, &output::diagnostics(sketch)?))
    }

    /// Encodes the native sketch using editable planar model-space DXF records.
    pub fn export_sketch_dxf(&self, allow_loss: bool) -> Result<Vec<u8>, String> {
        let sketch = self.sketch()?;
        output::diagnostics(sketch)?.enforce(allow_loss)?;
        output::write(sketch)
    }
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
