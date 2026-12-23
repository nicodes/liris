//! Portable recipes for a bounded set of native editing operations.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Change, Document, EditBatch, ProjectEdit, ProjectError, ProjectFile, Snapshot};

mod artwork;

pub const ACTION_MAX_BYTES: usize = 256 * 1024;
const MAX_STEPS: usize = 64;
const VERSION: u32 = 1;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActionRecipe {
    version: u32,
    name: String,
    steps: Vec<Value>,
}

#[derive(Serialize)]
pub struct ActionRecipeInfo {
    pub name: String,
    pub targets: Vec<String>,
    pub outputs: Vec<String>,
    pub operations: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steps: Option<Vec<Value>>,
}

#[derive(Serialize)]
pub struct ActionPreview {
    pub revision: u64,
    pub action: ActionRecipeInfo,
    pub mapping: BTreeMap<String, String>,
    pub layers: Vec<ActionLayer>,
}

#[derive(Serialize)]
pub struct ActionLayer {
    pub id: String,
    pub name: Option<String>,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub fill: String,
    pub visible: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
}

#[derive(Serialize)]
pub struct CapturedAction {
    pub revision: u64,
    pub recipe: ActionRecipe,
}

#[derive(Clone, Copy)]
struct Step<'a> {
    operation: &'a str,
    target: Option<&'a str>,
    output: Option<(&'static str, &'a str)>,
}

fn invalid(error: impl Into<String>) -> ProjectError {
    ProjectError::InvalidEdit(error.into())
}

fn numbered(index: usize, error: impl std::fmt::Display) -> ProjectError {
    invalid(format!("action step {}: {error}", index + 1))
}

fn checked_symbol(id: &str) -> Result<&str, ProjectError> {
    if id.len() > 64 || !crate::valid_layer_id(id) {
        return Err(invalid(
            "action IDs require a layer identifier of at most 64 bytes",
        ));
    }
    Ok(id)
}

fn parse_step(value: &Value) -> Result<Step<'_>, ProjectError> {
    let operation = value
        .get("op")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("expected an operation"))?;
    let id = || {
        value
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("expected a layer ID"))
            .and_then(checked_symbol)
    };
    let (target, output) = match operation {
        "create" => {
            if !value
                .get("kind")
                .and_then(Value::as_str)
                .is_some_and(|kind| matches!(kind, "rectangle" | "ellipse" | "path"))
            {
                return Err(invalid("recipes create rectangles, ellipses and paths"));
            }
            (None, Some(("id", id()?)))
        }
        "duplicate" => {
            let new = value
                .get("new_id")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("expected a new layer ID"))?;
            (Some(id()?), Some(("new_id", checked_symbol(new)?)))
        }
        "reorder"
            if ["above", "below", "inside"]
                .iter()
                .any(|word| value.get(word).is_some()) =>
        {
            return Err(invalid(
                "a recipe reorders with index or to; other names need a target role",
            ));
        }
        "move" | "move_point" | "set" | "reorder" => (Some(id()?), None),
        _ => {
            return Err(invalid(format!(
                "{operation:?} has no portable recipe operation"
            )));
        }
    };
    Change::parse(value).map_err(|error| invalid(error.to_string()))?;
    Ok(Step {
        operation,
        target,
        output,
    })
}

impl ActionRecipe {
    /// Reads a bounded portable JSON recipe and checks its steps before execution.
    pub fn read(bytes: &[u8]) -> Result<Self, ProjectError> {
        if bytes.len() > ACTION_MAX_BYTES {
            return Err(invalid("action recipe exceeds 256 KiB"));
        }
        let recipe: Self = serde_json::from_slice(bytes).map_err(ProjectError::InvalidProject)?;
        recipe.info()?;
        Ok(recipe)
    }

    /// Lists the recipe operations and the IDs that require an explicit mapping.
    pub fn info(&self) -> Result<ActionRecipeInfo, ProjectError> {
        if !matches!(self.version, VERSION | artwork::VERSION) {
            return Err(invalid("unsupported action recipe version"));
        }
        if self.name.trim() != self.name
            || self.name.is_empty()
            || self.name.chars().count() > 100
            || self.name.chars().any(char::is_control)
        {
            return Err(invalid("action name must contain 1 to 100 characters"));
        }
        if !(1..=MAX_STEPS).contains(&self.steps.len()) {
            return Err(invalid("action recipe requires 1 to 64 steps"));
        }
        if self.version == artwork::VERSION {
            let steps = artwork::Step::read_all(&self.steps)?;
            return Ok(ActionRecipeInfo {
                name: self.name.clone(),
                targets: artwork::Step::targets(&steps),
                outputs: Vec::new(),
                operations: steps.iter().map(artwork::Step::operation).collect(),
                version: Some(self.version),
                steps: Some(self.steps.clone()),
            });
        }
        let steps = self
            .steps
            .iter()
            .enumerate()
            .map(|(index, value)| parse_step(value).map_err(|error| numbered(index, error)))
            .collect::<Result<Vec<_>, _>>()?;
        let mut definitions = BTreeSet::new();
        for (index, step) in steps.iter().enumerate() {
            if let Some((_, id)) = step.output
                && !definitions.insert(id)
            {
                return Err(numbered(index, format!("output {id:?} is already defined")));
            }
        }
        let mut targets = BTreeSet::new();
        let mut outputs = BTreeSet::new();
        for (index, step) in steps.iter().enumerate() {
            if let Some(id) = step.target {
                if definitions.contains(id) && !outputs.contains(id) {
                    return Err(numbered(
                        index,
                        format!("output {id:?} has not been created"),
                    ));
                }
                if !definitions.contains(id) {
                    targets.insert(id);
                }
            }
            if let Some((_, id)) = step.output {
                outputs.insert(id);
            }
        }
        Ok(ActionRecipeInfo {
            name: self.name.clone(),
            targets: targets.into_iter().map(str::to_owned).collect(),
            outputs: outputs.into_iter().map(str::to_owned).collect(),
            operations: steps
                .into_iter()
                .map(|step| step.operation.to_owned())
                .collect(),
            version: None,
            steps: None,
        })
    }

    /// Whether this is a typed artwork recipe rather than a captured version-one edit.
    pub fn is_artwork(&self) -> bool {
        self.version == artwork::VERSION
    }

    fn capture(snapshot: &Snapshot, name: &str, changes: &[Value]) -> Result<Self, ProjectError> {
        if !(1..=MAX_STEPS).contains(&changes.len()) {
            return Err(invalid("action capture requires 1 to 64 steps"));
        }
        let bytes = serde_json::to_vec(changes).map_err(ProjectError::InvalidProject)?;
        if bytes.len() > ACTION_MAX_BYTES {
            return Err(invalid("action batch exceeds 256 KiB"));
        }
        let mut steps = changes.to_vec();
        for (index, step) in steps.iter_mut().enumerate() {
            if step.get("id").and_then(Value::as_str) == Some("@selection")
                && step["op"] != "create"
            {
                let id = snapshot
                    .document
                    .selection
                    .as_ref()
                    .ok_or_else(|| numbered(index, "no layer selected at capture"))?;
                step["id"] = Value::from(id.clone());
            }
        }
        let recipe = ActionRecipe {
            version: VERSION,
            name: name.trim().into(),
            steps,
        };
        let info = recipe.info()?;
        for id in &info.targets {
            if !snapshot.document.layers.iter().any(|layer| &layer.id == id) {
                return Err(invalid(format!(
                    "capture target {id:?} must be an existing layer"
                )));
            }
        }
        if serde_json::to_vec(&recipe)
            .map_err(ProjectError::InvalidProject)?
            .len()
            > ACTION_MAX_BYTES
        {
            return Err(invalid("action recipe exceeds 256 KiB"));
        }
        Ok(recipe)
    }

    fn prepare(
        &self,
        snapshot: &Snapshot,
        targets: &BTreeMap<String, String>,
    ) -> Result<(ActionPreview, EditBatch, Document), ProjectError> {
        let action = self.info()?;
        if targets.len() != action.targets.len()
            || action.targets.iter().any(|key| !targets.contains_key(key))
        {
            return Err(invalid(format!(
                "map each required target exactly once: {}",
                action.targets.join(", ")
            )));
        }
        let document = &snapshot.document;
        let layers = document
            .layers
            .iter()
            .map(|layer| layer.id.as_str())
            .collect::<BTreeSet<_>>();
        let mut mapped = BTreeSet::new();
        for (source, target) in targets {
            checked_symbol(target)?;
            if !layers.contains(target.as_str()) {
                return Err(invalid(format!(
                    "target {source:?} refers to unknown layer {target:?}"
                )));
            }
            if !mapped.insert(target.as_str()) {
                return Err(invalid("action target mappings must use distinct layers"));
            }
        }
        let mut occupied = layers
            .into_iter()
            .chain(document.groups.iter().map(|group| group.id.as_str()))
            .map(str::to_owned)
            .collect::<BTreeSet<_>>();
        let mut mapping = targets.clone();
        for alias in &action.outputs {
            let stem = &alias[..alias.len().min(48)];
            let id = (1..=4096)
                .map(|index| format!("action-{stem}-{index}"))
                .find(|id| !occupied.contains(id))
                .ok_or_else(|| invalid(format!("no free layer ID for action output {alias:?}")))?;
            occupied.insert(id.clone());
            mapping.insert(alias.clone(), id);
        }
        let changes = if self.is_artwork() {
            artwork::Step::changes(&artwork::Step::read_all(&self.steps)?, document, targets)?
        } else {
            self.steps
                .iter()
                .map(|value| {
                    let step = parse_step(value)?;
                    let mut resolved = value.clone();
                    if let Some(symbol) = step.target {
                        resolved["id"] = Value::from(mapping[symbol].clone());
                    }
                    if let Some((field, symbol)) = step.output {
                        resolved[field] = Value::from(mapping[symbol].clone());
                    }
                    Ok(resolved)
                })
                .collect::<Result<Vec<_>, ProjectError>>()?
        };
        let candidate = document
            .edited_changes(
                changes
                    .iter()
                    .map(|change| Change::parse(change).map_err(|error| error.to_string())),
            )
            .map_err(ProjectError::InvalidEdit)?;
        let layers = action_layers(&candidate, &mapping, self.is_artwork());
        let batch = EditBatch::try_from(changes)?;
        Ok((
            ActionPreview {
                revision: snapshot.revision,
                action,
                mapping,
                layers,
            },
            batch,
            candidate,
        ))
    }
}

fn action_layers(
    document: &Document,
    mapping: &BTreeMap<String, String>,
    artwork: bool,
) -> Vec<ActionLayer> {
    let ids = mapping
        .values()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    document
        .layers
        .iter()
        .filter(|layer| ids.contains(layer.id.as_str()))
        .map(|layer| ActionLayer {
            id: layer.id.clone(),
            name: layer.name.clone(),
            x: layer.x,
            y: layer.y,
            width: layer.width,
            height: layer.height,
            fill: layer.fill.clone(),
            visible: layer.visible,
            stroke: artwork.then(|| layer.stroke.clone()),
            opacity: artwork.then_some(layer.opacity),
        })
        .collect()
}

impl ProjectFile {
    fn action_snapshot(&self, revision: u64) -> Result<Snapshot, ProjectError> {
        let snapshot = self.read()?;
        if snapshot.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        Ok(snapshot)
    }

    /// Captures an eligible edit only after the native batch commits successfully.
    pub fn capture_action(
        &self,
        revision: u64,
        name: &str,
        changes: Vec<Value>,
    ) -> Result<CapturedAction, ProjectError> {
        let snapshot = self.action_snapshot(revision)?;
        let recipe = ActionRecipe::capture(&snapshot, name, &changes)?;
        let saved = self.update(
            Some(revision),
            ProjectEdit::Batch(EditBatch::try_from(changes)?),
        )?;
        Ok(CapturedAction {
            revision: saved.revision,
            recipe,
        })
    }

    /// Prepares an optional editor capture before the normal guarded apply.
    pub fn prepare_action_capture(
        &self,
        revision: u64,
        name: &str,
        changes: &[Value],
    ) -> Result<ActionRecipe, ProjectError> {
        ActionRecipe::capture(&self.action_snapshot(revision)?, name, changes)
    }

    /// Resolves a recipe and edits a throwaway copy without writing the project.
    pub fn preview_action(
        &self,
        revision: u64,
        recipe: &ActionRecipe,
        targets: &BTreeMap<String, String>,
    ) -> Result<ActionPreview, ProjectError> {
        recipe
            .prepare(&self.action_snapshot(revision)?, targets)
            .map(|(preview, _, _)| preview)
    }

    /// Reviews a typed action and renders before/after PNGs of one explicit or first artboard.
    pub fn preview_artwork_action(
        &self,
        revision: u64,
        recipe: &ActionRecipe,
        targets: &BTreeMap<String, String>,
        board: Option<&str>,
    ) -> Result<(ActionPreview, Vec<u8>, Vec<u8>), ProjectError> {
        if !recipe.is_artwork() {
            return Err(invalid(
                "Rendered action proof requires an authored version-two recipe",
            ));
        }
        let snapshot = self.action_snapshot(revision)?;
        let boards = snapshot.document.artboards();
        let page = match board {
            Some(id) => boards.iter().find(|board| board.id == id),
            None => boards.first(),
        }
        .ok_or_else(|| invalid("Unknown action proof artboard"))?;
        if page.width.ceil() * page.height.ceil() > 2_000_000.0 {
            return Err(invalid(
                "Action proof supports artboards up to two million pixels",
            ));
        }
        let (review, _, candidate) = recipe.prepare(&snapshot, targets)?;
        let render = |document: &Document| {
            document
                .render_png(Some(&page.id), 1, None)
                .map_err(invalid)
        };
        Ok((review, render(&snapshot.document)?, render(&candidate)?))
    }

    /// Replays a recipe as a guarded native edit batch and returns the actual IDs.
    pub fn replay_action(
        &self,
        revision: u64,
        recipe: &ActionRecipe,
        targets: &BTreeMap<String, String>,
    ) -> Result<ActionPreview, ProjectError> {
        let (mut preview, batch, _) = recipe.prepare(&self.action_snapshot(revision)?, targets)?;
        let saved = self.update(Some(revision), ProjectEdit::Batch(batch))?;
        preview.revision = saved.revision;
        preview.layers = action_layers(&saved.document, &preview.mapping, recipe.is_artwork());
        Ok(preview)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authored_steps_use_mapped_layers_in_order_and_skip_disabled_targets() {
        let mut document = Document::new(64, 48).unwrap();
        document.edit(&[serde_json::json!({
            "op":"create","kind":"rectangle","id":"badge","x":4,"y":5,"width":12,"height":10,"fill":"#123456"
        })]).unwrap();
        let snapshot = Snapshot {
            revision: 3,
            document,
        };
        let definition = br##"{"version":2,"name":"Proof","steps":[
            {"target":"subject","enabled":true,"edit":{"kind":"move","dx":6,"dy":2}},
            {"target":"missing","enabled":false,"edit":{"kind":"fill","color":"#aa0000"}},
            {"target":"subject","enabled":true,"edit":{"kind":"move","dx":-2,"dy":1}},
            {"target":"subject","enabled":true,"edit":{"kind":"opacity","value":0.5}},
            {"target":"subject","enabled":true,"edit":{"kind":"stroke","color":"#112233"}}
        ]}"##;
        let recipe = ActionRecipe::read(definition).unwrap();
        let targets = BTreeMap::from([("subject".into(), "badge".into())]);
        let (plan, _, candidate) = recipe.prepare(&snapshot, &targets).unwrap();
        assert_eq!(plan.action.targets, ["subject"]);
        assert_eq!(plan.action.operations[1], "fill (disabled)");
        assert_eq!(plan.layers[0].opacity, Some(0.5));
        assert_eq!(plan.layers[0].stroke.as_deref(), Some("#112233"));
        assert_eq!((plan.layers[0].x, plan.layers[0].y), (8.0, 8.0));
        assert_eq!(candidate.layers[0].fill, "#123456");
        assert_eq!(snapshot.document.layers[0].x, 4.0);

        let mut locked = snapshot;
        locked
            .document
            .edit(&[serde_json::json!({"op":"set","id":"badge","locked":true})])
            .unwrap();
        assert!(
            recipe
                .prepare(&locked, &targets)
                .err()
                .unwrap()
                .to_string()
                .contains("locked")
        );
        assert_eq!(locked.document.layers[0].x, 4.0);
    }

    #[test]
    fn authored_disabled_steps_still_reject_unknown_properties_and_host_ops() {
        for edit in [
            r#"{"kind":"move","dx":0,"dy":0,"command":"shell"}"#,
            r#"{"kind":"replay","file":"other.json"}"#,
            r#"{"kind":"opacity","value":1.5}"#,
        ] {
            let input = format!(
                r#"{{"version":2,"name":"Check","steps":[{{"target":"subject","enabled":false,"edit":{edit}}}]}}"#
            );
            assert!(
                ActionRecipe::read(input.as_bytes())
                    .unwrap_err()
                    .to_string()
                    .contains("action step 1")
            );
        }
    }

    #[test]
    fn action_recipe_rejects_forward_output_references_and_host_steps() {
        let recipe = |steps| {
            serde_json::to_vec(&serde_json::json!({
                "version":1,"name":"Mark","steps":steps
            }))
            .unwrap()
        };
        let forward = recipe(serde_json::json!([
            {"op":"move","id":"mark","x":2,"y":3},
            {"op":"create","id":"mark","kind":"rectangle","x":0,"y":0,"width":6,"height":7}
        ]));
        assert!(
            ActionRecipe::read(&forward)
                .unwrap_err()
                .to_string()
                .contains("has not been created")
        );
        let host = recipe(serde_json::json!([{"op":"file.open","path":"source.json"}]));
        assert!(
            ActionRecipe::read(&host)
                .unwrap_err()
                .to_string()
                .contains("no portable recipe operation")
        );
        assert!(
            ActionRecipe::read(&vec![0; ACTION_MAX_BYTES + 1])
                .unwrap_err()
                .to_string()
                .contains("256 KiB")
        );
    }
}
