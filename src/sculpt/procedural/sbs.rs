//! Bounded interchange for self-contained, editable SBS material graphs.

use super::*;

mod input;
mod output;

#[cfg(test)]
mod tests;

/// Maximum length of an SBS XML package accepted by Sculpt.
pub const MAX_SBS_BYTES: usize = 4 * 1024 * 1024;

#[derive(Default, Serialize)]
struct Diagnostics {
    warnings: Vec<String>,
    losses: Vec<String>,
}

const BYPASS_MARKER: &str = "materialcraftDisabled";
const BYPASS_PORTABILITY: &str = "Bypass uses the materialcraftDisabled SBS extension. Readers that ignore this extension may evaluate the enabled node.";

const RANDOM_WARNING: &str = "Random pixels use the graph seed. Other renderers can produce a different noise pattern for the same seed.";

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
            "SBS exchange requires explicit loss acceptance: {}",
            self.losses.join("; ")
        ))
    }
}

/// An editable material graph parsed from a supported SBS package.
pub struct MaterialSbsImport {
    graph: MaterialGraph,
    diagnostics: Diagnostics,
}

impl MaterialSbsImport {
    /// Validates one self-contained SBS XML package without resolving external resources.
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        input::read(bytes)
    }

    /// Describes the imported graph and any fidelity changes before applying it.
    pub fn report(&self) -> Value {
        report(&self.graph, &self.diagnostics)
    }

    /// Creates a native project containing the editable graph.
    pub fn into_document(self, allow_loss: bool) -> Result<Document, String> {
        let mut document = Document::new(960, 540)?;
        self.attach(&mut document, allow_loss)?;
        Ok(document)
    }

    pub(crate) fn attach(self, document: &mut Document, allow_loss: bool) -> Result<(), String> {
        self.diagnostics.enforce(allow_loss)?;
        if document.material_graph.is_some() {
            return Err(
                "this project already has a material graph; open SBS in a different project".into(),
            );
        }
        document.material_graph = Some(Arc::new(self.graph));
        Ok(())
    }
}

impl Document {
    /// Inspects whether the saved native graph can be exchanged as editable SBS.
    pub fn material_sbs_report(&self) -> Result<Value, String> {
        let graph = self.material_graph()?;
        let (_, diagnostics) = export_graph(graph)?;
        Ok(report(graph, &diagnostics))
    }

    /// Writes the saved graph to an editable, self-contained SBS XML package.
    pub fn material_sbs(&self, allow_loss: bool) -> Result<Vec<u8>, String> {
        let graph = self.material_graph()?;
        let (flat, diagnostics) = export_graph(graph)?;
        diagnostics.enforce(allow_loss)?;
        output::write(&flat)
    }
}

fn export_graph(graph: &MaterialGraph) -> Result<(Cow<'_, MaterialGraph>, Diagnostics), String> {
    let flat = graph.flattened_controls()?;
    let mut diagnostics = output::diagnostics(&flat)?;
    if !graph.controls.is_empty() {
        diagnostics.loss("SBS writes current exposed-control values as node literals and omits the controls and bindings.");
    }
    if !graph.control_presets.is_empty() {
        diagnostics.loss("SBS omits saved material control presets.");
    }
    if !graph.comments.is_empty() {
        diagnostics.loss("SBS export omits saved material graph comments.");
    }
    Ok((flat, diagnostics))
}

fn report(graph: &MaterialGraph, diagnostics: &Diagnostics) -> Value {
    json!({
        "format":"sbs",
        "name":graph.name,"seed":graph.seed,"nodes":graph.nodes.len(),
        "links":graph.links.len(),"outputs":graph.outputs.keys().collect::<Vec<_>>(),
        "warnings":diagnostics.warnings,"losses":diagnostics.losses,
        "requires_allow_loss":!diagnostics.losses.is_empty(),
    })
}

fn usage(output: MaterialOutput) -> &'static str {
    match output {
        MaterialOutput::BaseColor => "baseColor",
        MaterialOutput::Height => "height",
        MaterialOutput::Normal => "normal",
        MaterialOutput::Roughness => "roughness",
        MaterialOutput::Metallic => "metallic",
    }
}

fn output_kind(value: &str) -> Result<MaterialOutput, String> {
    match value {
        "baseColor" => Ok(MaterialOutput::BaseColor),
        "height" => Ok(MaterialOutput::Height),
        "normal" => Ok(MaterialOutput::Normal),
        "roughness" => Ok(MaterialOutput::Roughness),
        "metallic" => Ok(MaterialOutput::Metallic),
        _ => Err(format!("unsupported SBS output usage {value:?}")),
    }
}

fn comp_type(signal: Signal) -> u8 {
    if signal == Signal::Scalar { 2 } else { 1 }
}
