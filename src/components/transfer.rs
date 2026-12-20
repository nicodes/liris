//! Scoped reset and promotion of saved instance role overrides.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{ComponentEdit, Document, Field, Fields, Hierarchy, MAX_ROLES, Node, locate, values};
use crate::{Change, present, typography::SetText};

const MAX_FIELD_IMPACTS: usize = 2048;
const FIELDS: [Field; 5] = [
    Field::Text,
    Field::Fill,
    Field::Stroke,
    Field::Visible,
    Field::Opacity,
];

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Mode {
    Reset,
    Promote,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RoleTransfer {
    id: String,
    mode: Mode,
    #[serde(default, deserialize_with = "present")]
    roles: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present")]
    fields: Option<Vec<Field>>,
}

struct Entry {
    role: String,
    source: String,
    fields: Vec<Field>,
}

pub(crate) struct TransferPlan {
    entries: Vec<Entry>,
    component: String,
    variant: String,
    affected: Vec<String>,
    pub(crate) changes: Vec<Change>,
}

impl Field {
    fn name(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Fill => "fill",
            Self::Stroke => "stroke",
            Self::Visible => "visible",
            Self::Opacity => "opacity",
        }
    }

    fn saved(self, fields: &Fields) -> Option<Value> {
        Some(match self {
            Self::Text => json!(fields.text.as_ref()?),
            Self::Fill => json!(fields.fill.as_ref()?),
            Self::Stroke => json!(fields.stroke.as_ref()?),
            Self::Visible => json!(fields.visible?),
            Self::Opacity => json!(fields.opacity?),
        })
    }
}

impl Document {
    pub(crate) fn plan_role_transfer(&self, edit: &RoleTransfer) -> Result<TransferPlan, String> {
        let hierarchy = Hierarchy::new(self)?;
        let instance = self.components.instance(&edit.id)?;
        let variant = self.components.effective_variant(instance)?;
        hierarchy.unlocked(self, &edit.id)?;
        if edit.mode == Mode::Promote && self.penpot_libraries.tracks_component(&instance.component)
        {
            return Err("cannot promote overrides into a tracked Penpot library source".into());
        }
        let selected_roles: BTreeSet<&str> = if let Some(roles) = &edit.roles {
            let selected = roles.iter().map(String::as_str).collect::<BTreeSet<_>>();
            if roles.len() > MAX_ROLES || selected.is_empty() || selected.len() != roles.len() {
                return Err("provide distinct component role IDs or omit the role filter".into());
            }
            selected
        } else {
            instance.overrides.keys().map(String::as_str).collect()
        };
        let requested: BTreeSet<Field> = if let Some(fields) = &edit.fields {
            let selected = fields.iter().copied().collect::<BTreeSet<_>>();
            if selected.is_empty() || selected.len() != fields.len() {
                return Err("provide distinct override fields or omit the field filter".into());
            }
            selected
        } else {
            FIELDS.into_iter().collect()
        };
        let mut entries = Vec::new();
        let mut changes = Vec::new();
        let mut seen = BTreeSet::new();
        let mut clear = BTreeMap::new();
        for role in selected_roles {
            let source = variant
                .nodes
                .get(role)
                .ok_or_else(|| format!("unknown component role {role:?}"))?;
            let Some(overrides) = instance.overrides.get(role) else {
                return Err(format!("component role {role:?} has no local overrides"));
            };
            let mut selected = Vec::new();
            let mut presentation = json!({"op":"set","id":source});
            for field in requested.iter().copied() {
                let Some(value) = field.saved(overrides) else {
                    continue;
                };
                selected.push(field);
                seen.insert(field);
                if edit.mode == Mode::Promote {
                    validate_source(self, &hierarchy, source, field)?;
                    if field == Field::Text {
                        changes.push(Change::SetText(SetText::content(
                            source.clone(),
                            overrides.text.clone().expect("selected text override"),
                        )));
                    } else {
                        presentation[field.name()] = value;
                    }
                }
            }
            if selected.is_empty() {
                if edit.roles.is_some() {
                    return Err(format!(
                        "component role {role:?} has none of the selected fields"
                    ));
                }
                continue;
            }
            if presentation.as_object().expect("source edit").len() > 2 {
                changes.push(Change::parse(&presentation).map_err(|error| error.to_string())?);
            }
            clear.insert(role.to_owned(), selected.clone());
            entries.push(Entry {
                role: role.to_owned(),
                source: source.clone(),
                fields: selected,
            });
        }
        if entries.is_empty() || (edit.fields.is_some() && seen != requested) {
            return Err(
                "selected scope does not contain all requested saved override fields".into(),
            );
        }
        let affected = match edit.mode {
            Mode::Reset => vec![edit.id.clone()],
            Mode::Promote => self
                .components
                .instances
                .iter()
                .filter(|(_, sibling)| {
                    sibling.component == instance.component && sibling.variant == instance.variant
                })
                .map(|(id, _)| id.clone())
                .collect(),
        };
        let count: usize = entries.iter().map(|entry| entry.fields.len()).sum();
        if count.saturating_mul(affected.len()) > MAX_FIELD_IMPACTS {
            return Err("component override transfer exceeds 2048 field impacts; choose fewer roles or fields".into());
        }
        changes.push(Change::Component {
            edit: ComponentEdit::ClearTransfer {
                id: edit.id.clone(),
                fields: clear,
            },
        });
        Ok(TransferPlan {
            entries,
            component: instance.component.clone(),
            variant: instance.variant.clone(),
            affected,
            changes,
        })
    }

    pub(crate) fn preview_role_transfer(&self, edit: &RoleTransfer) -> Result<Value, String> {
        let TransferPlan {
            entries,
            component,
            variant,
            affected,
            changes,
        } = self.plan_role_transfer(edit)?;
        let after = self.edited_ordinary_changes(changes.into_iter().map(Ok))?;
        let old_tree = Hierarchy::new(self)?;
        let new_tree = Hierarchy::new(&after)?;
        let mut roles = Vec::new();
        for entry in entries {
            let original_source =
                projected_values(self, locate(&old_tree, &entry.source)?, &entry.fields);
            let updated_source =
                projected_values(&after, locate(&new_tree, &entry.source)?, &entry.fields);
            let mut impacts = Vec::new();
            for id in &affected {
                let node = &self.components.instances[id].nodes[&entry.role];
                let new_instance = &after.components.instances[id];
                let before = projected_values(self, locate(&old_tree, node)?, &entry.fields);
                let changed = projected_values(&after, locate(&new_tree, node)?, &entry.fields);
                let remaining = new_instance.overrides.get(&entry.role);
                let kept =
                    |field: Field| remaining.and_then(|fields| field.saved(fields)).is_some();
                impacts.push(json!({
                    "id":id,"node":node,
                    "before":before,
                    "after":changed,
                    "retained_overrides":FIELDS.into_iter().filter(|&field| kept(field)).collect::<Vec<_>>()
                }));
            }
            roles.push(json!({
                "role":entry.role,"source":entry.source,"fields":entry.fields,
                "source_before":original_source,
                "source_after":updated_source,
                "instances":impacts
            }));
        }
        let mut bounds_changes = Vec::new();
        for id in self.components.instances.keys() {
            let before =
                serde_json::to_value(self.bounds(id)?).map_err(|error| error.to_string())?;
            let changed =
                serde_json::to_value(after.bounds(id)?).map_err(|error| error.to_string())?;
            if before != changed {
                bounds_changes.push(json!({"id":id,"before":before,"after":changed}));
            }
        }
        Ok(json!({
            "mode":edit.mode,"instance":edit.id,"component":component,"variant":variant,
            "affected_instances":affected,"roles":roles,"bounds_changes":bounds_changes
        }))
    }
}

fn projected_values(document: &Document, node: Node, fields: &[Field]) -> Value {
    let (_, values) = values(document, node);
    let mut result = serde_json::Map::new();
    for &field in fields {
        if let Some(value) = values.get(field.name()) {
            result.insert(field.name().into(), value.clone());
        }
        let binding = match field {
            Field::Fill => Some("fill_token"),
            Field::Stroke => Some("stroke_token"),
            _ => None,
        };
        if let Some(binding) = binding
            && let Some(value) = values.get(binding).filter(|value| !value.is_null())
        {
            result.insert(binding.into(), value.clone());
        }
    }
    if fields.contains(&Field::Fill)
        && let Node::Layer(index) = node
    {
        let layer = &document.layers[index];
        if layer.gradient.is_some() {
            result.insert("fill_paint".into(), json!("gradient"));
        } else if layer.pattern.is_some() {
            result.insert("fill_paint".into(), json!("pattern"));
        }
    }
    Value::Object(result)
}

fn validate_source(
    document: &Document,
    hierarchy: &Hierarchy<'_>,
    id: &str,
    field: Field,
) -> Result<(), String> {
    hierarchy.unlocked(document, id)?;
    if let Node::Layer(index) = locate(hierarchy, id)? {
        let layer = &document.layers[index];
        let linked = match field {
            Field::Fill => {
                layer.fill_token.is_some() || layer.gradient.is_some() || layer.pattern.is_some()
            }
            Field::Stroke => layer.stroke_token.is_some(),
            _ => false,
        };
        if linked {
            return Err(format!(
                "cannot promote {} onto source {id:?} with linked or non-solid paint",
                field.name()
            ));
        }
    }
    Ok(())
}
