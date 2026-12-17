//! Bounded interchange for modern Sketch ZIP design documents.

use std::collections::BTreeSet;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::Document;

mod export;
mod import;
mod package;

pub const SKETCH_DESIGN_MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_PAGES: usize = 24;
const MAX_NODES: usize = 1000;
const MAX_DEPTH: usize = 20;
const COORDINATE_LIMIT: f64 = 1_000_000.0;

#[derive(Clone, Debug, Default, Serialize)]
pub struct SketchDesignReport {
    pub name: String,
    pub pages: usize,
    pub artboards: usize,
    pub groups: usize,
    pub shapes: usize,
    pub texts: usize,
    pub images: usize,
    pub warnings: BTreeSet<String>,
}

impl SketchDesignReport {
    fn warn(&mut self, message: impl Into<String>) {
        if self.warnings.len() < 100 {
            self.warnings.insert(message.into());
        } else {
            self.warnings
                .insert("Additional Sketch features were simplified".into());
        }
    }

    pub(crate) fn require_consent(&self, allow_loss: bool) -> Result<(), String> {
        if self.warnings.is_empty() || allow_loss {
            return Ok(());
        }
        Err(format!(
            "Sketch exchange requires --allow-loss true. {}",
            self.warnings.iter().cloned().collect::<Vec<_>>().join(". ")
        ))
    }
}

/// A checked Sketch input and its editable Canvas representation.
pub struct PreparedSketchDesign {
    document: Document,
    report: SketchDesignReport,
}

impl PreparedSketchDesign {
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        import::read(bytes)
    }

    pub fn report(&self) -> &SketchDesignReport {
        &self.report
    }

    pub fn into_document(self, allow_loss: bool) -> Result<Document, String> {
        self.report.require_consent(allow_loss)?;
        Ok(self.document)
    }
}

impl Document {
    pub fn sketch_design_report(&self) -> Result<SketchDesignReport, String> {
        export::prepare(self).map(|(_, report)| report)
    }

    pub fn export_sketch_design(
        &self,
        allow_loss: bool,
    ) -> Result<(Vec<u8>, SketchDesignReport), String> {
        let (package, report) = export::prepare(self)?;
        report.require_consent(allow_loss)?;
        Ok((package.finish()?, report))
    }
}

fn label(input: &str, fallback: &str) -> Result<String, String> {
    let input = if input.trim().is_empty() {
        fallback
    } else {
        input
    };
    crate::presentation::validate_name(input)?;
    Ok(input.into())
}

fn stable_id(kind: &str, id: &str) -> String {
    let mut sha = Sha256::new();
    sha.update(b"Liris Sketch design exchange\0");
    sha.update(kind.as_bytes());
    sha.update(b"\0");
    sha.update(id.as_bytes());
    let mut bytes: [u8; 16] = sha.finalize()[..16]
        .try_into()
        .expect("16 identifier bytes");
    bytes[6] = (bytes[6] & 0x0f) | 0x80;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    uuid::Uuid::from_bytes(bytes).hyphenated().to_string()
}
