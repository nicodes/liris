//! Editable Penpot 2.x ZIP interchange for the Canvas artwork model.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::Document;

mod export;
mod import;
mod package;
mod place;
mod refresh;
pub use place::PreparedPenpot;
pub(super) use refresh::LibraryOrigins;
pub use refresh::LibraryRefreshReport;
mod tokens;

pub const PENPOT_MAX_BYTES: usize = 16 * 1024 * 1024;
const ROOT: &str = "00000000-0000-0000-0000-000000000000";
const MAX_SHAPES: usize = 1200;
const MAX_DEPTH: usize = 20;
const MAX_PAGES: usize = 24;

#[derive(Clone, Debug, Default, Serialize)]
pub struct PenpotReport {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_file: Option<String>,
    pub pages: usize,
    pub boards: usize,
    pub shapes: usize,
    pub components: usize,
    pub variants: usize,
    pub instances: usize,
    pub tokens: usize,
    pub bindings: usize,
    pub interactions: usize,
    pub warnings: BTreeSet<String>,
}

impl PenpotReport {
    fn warn(&mut self, message: impl Into<String>) {
        if self.warnings.len() < 100 {
            self.warnings.insert(message.into());
        } else {
            self.warnings
                .insert("Additional unsupported content was found".into());
        }
    }

    pub(crate) fn require_consent(&self, allow_loss: bool) -> Result<(), String> {
        if self.warnings.is_empty() || allow_loss {
            return Ok(());
        }
        Err(format!(
            "Penpot exchange requires loss review. {}",
            self.warnings.iter().cloned().collect::<Vec<_>>().join(". ")
        ))
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl Rect {
    fn checked(self) -> Result<Self, String> {
        if [self.x, self.y, self.width, self.height]
            .into_iter()
            .any(|n| !n.is_finite() || n.abs() > 1_000_000.0)
            || self.width < 0.0
            || self.height < 0.0
        {
            return Err("invalid or excessive Penpot geometry".into());
        }
        Ok(self)
    }

    fn right(self) -> f64 {
        self.x + self.width
    }

    fn bottom(self) -> f64 {
        self.y + self.height
    }

    fn write(self, value: &mut Value) {
        let Self {
            x,
            y,
            width,
            height,
        } = self;
        value["x"] = json!(x);
        value["y"] = json!(y);
        value["width"] = json!(width);
        value["height"] = json!(height);
        value["points"] = json!([
            {"x":x,"y":y},{"x":self.right(),"y":y},
            {"x":self.right(),"y":self.bottom()},{"x":x,"y":self.bottom()}
        ]);
        value["selrect"] = json!({
            "x":x,"y":y,"width":width,"height":height,
            "x1":x,"y1":y,"x2":self.right(),"y2":self.bottom()
        });
    }
}

fn uid(kind: &str, id: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(b"Liris Canvas Penpot exchange\0");
    hash.update(kind.as_bytes());
    hash.update(b"\0");
    hash.update(id.as_bytes());
    let mut bytes: [u8; 16] = hash.finalize()[..16].try_into().expect("16 hash bytes");
    bytes[6] = (bytes[6] & 0x0f) | 0x80;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    uuid::Uuid::from_bytes(bytes).to_string()
}

fn valid_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok_and(|parsed| parsed.hyphenated().to_string() == id)
}

fn label(input: &str) -> Result<String, String> {
    crate::presentation::validate_name(input)?;
    if input.trim().is_empty() {
        return Err("Penpot display name must not be empty".into());
    }
    Ok(input.to_owned())
}

impl Document {
    pub fn import_penpot(bytes: &[u8], allow_loss: bool) -> Result<(Self, PenpotReport), String> {
        let (document, report) = import::parse(bytes)?;
        report.require_consent(allow_loss)?;
        Ok((document, report))
    }

    pub fn inspect_penpot(bytes: &[u8]) -> Result<PenpotReport, String> {
        import::parse(bytes).map(|(_, report)| report)
    }

    pub fn penpot_report(&self) -> Result<PenpotReport, String> {
        export::prepare(self).map(|(_, report)| report)
    }

    pub fn export_penpot(&self, allow_loss: bool) -> Result<(Vec<u8>, PenpotReport), String> {
        let (output, report) = export::prepare(self)?;
        report.require_consent(allow_loss)?;
        Ok((output.finish()?, report))
    }
}
