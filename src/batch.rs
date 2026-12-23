//! The errors of a batch say which operation is wrong, and on which object.

use std::collections::HashSet;

use serde_json::Value;

/// The most errors that one answer lists.
const MAX_ERRORS: usize = 10;

/// One written operation of a batch: its name for errors, and the names in it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Step {
    pub(crate) label: String,
    /// The object that it makes or changes.
    pub(crate) own: Vec<String>,
    /// All other names, such as the members of a group.
    pub(crate) names: Vec<String>,
}

impl Step {
    pub(crate) fn new(index: usize, count: usize, value: &Value) -> Self {
        let mut step = Self {
            label: change_label(index, count, value),
            ..Self::default()
        };
        for name in ["id", "new_id"] {
            if let Some(id) = value[name].as_str() {
                step.own.push(id.into());
            }
        }
        collect(value, &mut step.names);
        step
    }

    /// Whether the operation uses an object that an earlier error left out.
    pub(crate) fn needs(&self, missing: &HashSet<String>) -> bool {
        self.names.iter().any(|name| missing.contains(name))
    }
}

/// Every short text in an operation can be the name of an object.
fn collect(value: &Value, names: &mut Vec<String>) {
    match value {
        Value::String(text) if text.len() <= 128 => names.push(text.clone()),
        Value::Array(values) => values.iter().for_each(|value| collect(value, names)),
        Value::Object(fields) => fields.values().for_each(|value| collect(value, names)),
        _ => {}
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
