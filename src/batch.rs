//! The errors of a batch say which operation is wrong, and on which object.

use std::collections::HashSet;

use serde_json::Value;

use crate::{Change, raster::Image};

/// The most errors that one answer lists.
const MAX_ERRORS: usize = 10;

/// One written operation of a batch, kept to explain an error.
pub(crate) struct Step {
    source: Value,
    pub(crate) label: String,
    /// The picture that `place_image` read.
    pub(crate) image: Option<Image>,
}

impl Step {
    pub(crate) fn new(label: String, source: Value) -> Self {
        Self {
            source,
            label,
            image: None,
        }
    }

    /// Reads the operation again, for a second pass that looks for more errors.
    pub(crate) fn changes(&self) -> impl Iterator<Item = Result<Change, String>> {
        Change::parse_all(&self.source).map(|change| {
            let mut change = change.map_err(|error| error.to_string())?;
            if let Change::PlaceImage(place) = &mut change {
                place.set_image(self.image.clone());
            }
            Ok(change)
        })
    }

    /// The object that the operation makes or changes.
    pub(crate) fn own(&self) -> impl Iterator<Item = &str> {
        ["id", "new_id"]
            .into_iter()
            .filter_map(|name| self.source[name].as_str())
    }

    /// Whether the operation uses an object that an earlier error left out.
    pub(crate) fn needs(&self, missing: &HashSet<String>) -> bool {
        mentions(&self.source, missing)
    }
}

/// Every text in an operation can be the name of an object.
fn mentions(value: &Value, names: &HashSet<String>) -> bool {
    match value {
        Value::String(text) => names.contains(text),
        Value::Array(values) => values.iter().any(|value| mentions(value, names)),
        Value::Object(fields) => fields.values().any(|value| mentions(value, names)),
        _ => false,
    }
}

/// Names an operation for an error, such as `change 847 (group "hero")`. The first is number 1.
/// A batch of one operation needs no name.
pub fn change_label(index: usize, count: usize, value: &Value) -> String {
    if count == 1 {
        return String::new();
    }
    let edit = &value["edit"];
    let name = edit["action"]
        .as_str()
        .or_else(|| value["op"].as_str())
        .unwrap_or("no op");
    let id = value["id"].as_str().or_else(|| edit["id"].as_str());
    match id {
        Some(id) => format!("change {} ({name} {id:?})", index + 1),
        None => format!("change {} ({name})", index + 1),
    }
}

/// The errors of a batch that do not depend on each other.
#[derive(Debug, Default)]
pub struct BatchErrors {
    lines: Vec<String>,
    skipped: usize,
}

impl BatchErrors {
    pub fn add(&mut self, label: &str, error: &str) {
        self.lines.push(if label.is_empty() {
            error.to_owned()
        } else {
            format!("{label}: {error}")
        });
    }

    /// Counts an operation that nobody can check, because it uses an object with an error.
    pub(crate) fn skip(&mut self) {
        self.skipped += 1;
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn is_full(&self) -> bool {
        self.lines.len() >= MAX_ERRORS
    }

    /// One line for each error. Nothing of the batch is saved.
    pub fn into_result(self) -> Result<(), String> {
        if self.is_empty() {
            return Ok(());
        }
        let mut lines = self.lines;
        if lines.len() == MAX_ERRORS {
            lines.push("There can be more errors after these.".into());
        }
        if self.skipped > 0 {
            let plural = if self.skipped == 1 { "" } else { "s" };
            lines.push(format!(
                "Not checked: {} later change{plural} with an object from these errors.",
                self.skipped
            ));
        }
        Err(lines.join("\n"))
    }
}
