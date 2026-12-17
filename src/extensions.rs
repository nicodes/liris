//! Reviewed local extension commands compiled into portable native recipes.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{ActionRecipe, ActionRecipeInfo, ProjectError};

mod registry;
pub use registry::{ExtensionRegistry, ExtensionResult, ExtensionRun, RegistryView};

pub const EXTENSION_MAX_BYTES: usize = 256 * 1024;
const MAX_COMMANDS: usize = 12;
const MAX_PARAMETERS: usize = 16;
type Inputs = BTreeMap<String, Value>;

#[derive(Debug)]
pub enum ExtensionError {
    Invalid(String),
    RegistryConflict { current_revision: u64 },
    Project(ProjectError),
    Io(std::io::Error),
}

impl fmt::Display for ExtensionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(message) => f.write_str(message),
            Self::RegistryConflict { current_revision } => write!(
                f,
                "Extension registry changed. Current registry revision is {current_revision}"
            ),
            Self::Project(error) => error.fmt(f),
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ExtensionError {}

impl From<ProjectError> for ExtensionError {
    fn from(error: ProjectError) -> Self {
        Self::Project(error)
    }
}

impl From<std::io::Error> for ExtensionError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

fn invalid(error: impl ToString) -> ExtensionError {
    ExtensionError::Invalid(error.to_string())
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExtensionManifest {
    version: u32,
    id: String,
    name: String,
    release: String,
    permissions: Vec<String>,
    commands: BTreeMap<String, ExtensionCommand>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ExtensionCommand {
    label: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    parameters: BTreeMap<String, Parameter>,
    steps: Vec<Value>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Parameter {
    #[serde(rename = "type")]
    kind: ParameterType,
    default: Value,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum ParameterType {
    Number,
    Color,
    Boolean,
    Text,
}

#[derive(Serialize)]
pub struct ExtensionInfo {
    pub id: String,
    pub name: String,
    pub release: String,
    pub digest: String,
    pub permissions: Vec<String>,
    pub commands: Vec<CommandInfo>,
}

#[derive(Serialize)]
pub struct CommandInfo {
    pub id: String,
    pub label: String,
    pub parameters: BTreeMap<String, Parameter>,
    pub recipe: ActionRecipeInfo,
}

fn identifier(value: &str) -> bool {
    value.len() <= 48 && crate::valid_layer_id(value)
}

fn short_text(value: &str, limit: usize) -> bool {
    !value.is_empty()
        && value.trim() == value
        && value.chars().count() <= limit
        && !value.chars().any(char::is_control)
}

fn field_type(field: &str) -> Option<ParameterType> {
    match field {
        "x" | "y" | "width" | "height" | "opacity" | "stroke_width" => Some(ParameterType::Number),
        "fill" | "stroke" => Some(ParameterType::Color),
        "visible" => Some(ParameterType::Boolean),
        "name" => Some(ParameterType::Text),
        _ => None,
    }
}

impl Parameter {
    fn accepts(&self, value: &Value) -> bool {
        match self.kind {
            ParameterType::Number => value
                .as_f64()
                .is_some_and(|n| n.is_finite() && n.abs() <= 1_000_000.0),
            ParameterType::Color => value.as_str().is_some_and(|color| {
                color.strip_prefix('#').is_some_and(|hex| {
                    matches!(hex.len(), 3 | 6) && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
            }),
            ParameterType::Boolean => value.is_boolean(),
            ParameterType::Text => value.as_str().is_some_and(|text| short_text(text, 128)),
        }
    }
}

impl ExtensionCommand {
    fn recipe(&self, inputs: &Inputs) -> Result<ActionRecipe, ExtensionError> {
        if inputs
            .keys()
            .any(|input| !self.parameters.contains_key(input))
        {
            return Err(invalid("unexpected extension parameter"));
        }
        for (name, parameter) in &self.parameters {
            if !identifier(name)
                || !parameter.accepts(&parameter.default)
                || inputs
                    .get(name)
                    .is_some_and(|value| !parameter.accepts(value))
            {
                return Err(invalid(format!(
                    "invalid value for extension parameter {name:?}"
                )));
            }
        }
        let mut steps = self.steps.clone();
        let mut used = BTreeSet::new();
        for (index, step) in steps.iter_mut().enumerate() {
            let object = step
                .as_object_mut()
                .ok_or_else(|| invalid("expected a native edit object"))?;
            for (field, value) in object {
                let Some(marker) = value.get("$input") else {
                    continue;
                };
                let binding = || {
                    invalid(format!(
                        "invalid parameter binding for step {} field {field:?}",
                        index + 1
                    ))
                };
                let input = marker.as_str().ok_or_else(binding)?;
                let parameter = self.parameters.get(input).ok_or_else(binding)?;
                if value.as_object().is_none_or(|object| object.len() != 1)
                    || field_type(field) != Some(parameter.kind)
                {
                    return Err(binding());
                }
                used.insert(input.to_owned());
                *value = inputs.get(input).unwrap_or(&parameter.default).clone();
            }
        }
        if used.len() != self.parameters.len() {
            return Err(invalid(
                "every extension parameter must bind a supported edit property",
            ));
        }
        let source = serde_json::to_vec(&json!({"version":1,"name":self.label,"steps":steps}))
            .map_err(invalid)?;
        Ok(ActionRecipe::read(&source)?)
    }
}

impl ExtensionManifest {
    pub fn read(bytes: &[u8]) -> Result<Self, ExtensionError> {
        if bytes.len() > EXTENSION_MAX_BYTES {
            return Err(invalid("extension manifest exceeds 256 KiB"));
        }
        let manifest: Self = serde_json::from_slice(bytes).map_err(|error| {
            invalid(format!(
                "expected a declarative extension manifest: {error}"
            ))
        })?;
        manifest.describe()?;
        Ok(manifest)
    }

    pub fn describe(&self) -> Result<ExtensionInfo, ExtensionError> {
        if self.version != 1
            || !identifier(&self.id)
            || !short_text(&self.name, 100)
            || !short_text(&self.release, 32)
            || !(1..=MAX_COMMANDS).contains(&self.commands.len())
        {
            return Err(invalid(
                "expected a version 1 extension with an ID, name, release and 1 to 12 commands",
            ));
        }
        if self.permissions != ["edit-artwork"] {
            return Err(invalid(
                "extension permissions must be exactly edit-artwork; host files, network and scripts are unavailable",
            ));
        }
        let bytes = serde_json::to_vec(self).map_err(invalid)?;
        if bytes.len() > EXTENSION_MAX_BYTES {
            return Err(invalid("extension manifest exceeds 256 KiB"));
        }
        let commands = self
            .commands
            .iter()
            .map(|(id, command)| {
                if !identifier(id)
                    || !short_text(&command.label, 100)
                    || command.parameters.len() > MAX_PARAMETERS
                {
                    return Err(invalid(format!("invalid extension command {id:?}")));
                }
                Ok(CommandInfo {
                    id: id.clone(),
                    label: command.label.clone(),
                    parameters: command.parameters.clone(),
                    recipe: command.recipe(&Inputs::new())?.info()?,
                })
            })
            .collect::<Result<Vec<_>, ExtensionError>>()?;
        Ok(ExtensionInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            release: self.release.clone(),
            digest: crate::raster::digest(&bytes),
            permissions: self.permissions.clone(),
            commands,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions_reject_host_permissions_and_bindings_outside_approved_properties() {
        let manifest = |permissions, steps| {
            serde_json::to_vec(&json!({
            "version":1,"id":"original","name":"Original","release":"1","permissions":permissions,
            "commands":{"mark":{"label":"Mark","parameters":{"label":{"type":"text","default":"Test"}},
            "steps":steps}}
        })).unwrap()
        };
        let denied = manifest(
            json!(["edit-artwork", "network"]),
            json!([{"op":"set","id":"a","name":{"$input":"label"}}]),
        );
        assert!(
            ExtensionManifest::read(&denied)
                .unwrap_err()
                .to_string()
                .contains("permissions")
        );
        let invalid_id = manifest(
            json!(["edit-artwork"]),
            json!([{"op":"set","id":{"$input":"label"},"name":"Test"}]),
        );
        assert!(
            ExtensionManifest::read(&invalid_id)
                .unwrap_err()
                .to_string()
                .contains("invalid parameter binding")
        );
        let executable = manifest(
            json!(["edit-artwork"]),
            json!([{"op":"file.open","path":"ignored","name":{"$input":"label"}}]),
        );
        assert!(
            ExtensionManifest::read(&executable)
                .unwrap_err()
                .to_string()
                .contains("no portable recipe operation")
        );
    }
}
