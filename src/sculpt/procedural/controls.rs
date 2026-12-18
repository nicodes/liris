use std::{
    borrow::Cow,
    collections::{BTreeMap, HashSet},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{MaterialGraph, MaterialNode, check_label, color_rgb, valid_layer_id};

const MAX_CONTROLS: usize = 64;
const MAX_BINDINGS: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Float,
    Integer,
    Color,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum ControlValue {
    Number(f64),
    Color(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Binding {
    node: String,
    parameter: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Control {
    id: String,
    label: String,
    kind: Kind,
    default: ControlValue,
    value: ControlValue,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    range: Option<[f64; 2]>,
    bindings: Vec<Binding>,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Edit {
    Expose {
        id: String,
        label: Option<String>,
        node: String,
        parameter: String,
        default: Option<ControlValue>,
        range: Option<[f64; 2]>,
    },
    Set {
        id: String,
        value: ControlValue,
        label: Option<String>,
    },
    Reset {
        id: String,
    },
    Bind {
        id: String,
        node: String,
        parameter: String,
    },
    Unbind {
        node: String,
        parameter: String,
    },
    Remove {
        id: String,
    },
}

enum Field<'a> {
    Float(&'a mut f32, [f64; 2]),
    Uint8(&'a mut u8, [f64; 2]),
    Uint16(&'a mut u16, [f64; 2]),
    Uint32(&'a mut u32, [f64; 2]),
    Color(&'a mut String),
}

impl Field<'_> {
    fn kind(&self) -> Kind {
        match self {
            Self::Float(..) => Kind::Float,
            Self::Uint8(..) | Self::Uint16(..) | Self::Uint32(..) => Kind::Integer,
            Self::Color(..) => Kind::Color,
        }
    }

    fn range(&self) -> Option<[f64; 2]> {
        match self {
            Self::Float(_, range)
            | Self::Uint8(_, range)
            | Self::Uint16(_, range)
            | Self::Uint32(_, range) => Some(*range),
            Self::Color(..) => None,
        }
    }

    fn value(&self) -> ControlValue {
        let number = match self {
            Self::Float(value, _) => f64::from(**value),
            Self::Uint8(value, _) => f64::from(**value),
            Self::Uint16(value, _) => f64::from(**value),
            Self::Uint32(value, _) => f64::from(**value),
            Self::Color(value) => return ControlValue::Color((**value).clone()),
        };
        ControlValue::Number(number)
    }

    fn apply(self, control: &Control) -> Result<(), String> {
        if self.kind() != control.kind {
            return Err(format!(
                "control {:?} has the wrong type for this parameter",
                control.id
            ));
        }
        if let (Some([min, max]), Some([field_min, field_max])) = (control.range, self.range())
            && (min < field_min || max > field_max)
        {
            return Err(format!(
                "control {:?} range exceeds this parameter's bounds",
                control.id
            ));
        }
        match (self, &control.value) {
            (Self::Float(value, _), ControlValue::Number(number)) => *value = *number as f32,
            (Self::Uint8(value, _), ControlValue::Number(number)) => *value = *number as u8,
            (Self::Uint16(value, _), ControlValue::Number(number)) => *value = *number as u16,
            (Self::Uint32(value, _), ControlValue::Number(number)) => *value = *number as u32,
            (Self::Color(value), ControlValue::Color(color)) => value.clone_from(color),
            _ => unreachable!("validated control type"),
        }
        Ok(())
    }
}

fn fields(spec: &mut MaterialNode) -> Vec<(&'static str, Field<'_>)> {
    let unit = [0.0, 1.0];
    let count = [1.0, 128.0];
    use Field::{Color, Float, Uint8, Uint16, Uint32};
    use MaterialNode as Node;
    match spec {
        Node::Value { value } => vec![("value", Float(value, unit))],
        Node::Color { color } => vec![("color", Color(color))],
        Node::Random { limit } => vec![("limit", Float(limit, unit))],
        Node::Noise {
            scale,
            octaves,
            persistence,
            salt,
        } => vec![
            ("scale", Uint16(scale, count)),
            ("octaves", Uint8(octaves, [1.0, 6.0])),
            ("persistence", Float(persistence, unit)),
            ("salt", Uint32(salt, [0.0, f64::from(u32::MAX)])),
        ],
        Node::Checker { cells, low, high } => vec![
            ("cells", Uint16(cells, count)),
            ("low", Float(low, unit)),
            ("high", Float(high, unit)),
        ],
        Node::Levels {
            input_low,
            input_high,
            output_low,
            output_high,
            gamma,
        } => vec![
            ("input_low", Float(input_low, unit)),
            ("input_high", Float(input_high, unit)),
            ("output_low", Float(output_low, unit)),
            ("output_high", Float(output_high, unit)),
            ("gamma", Float(gamma, [0.1, 10.0])),
        ],
        Node::Mix { amount, .. } => vec![("amount", Float(amount, unit))],
        Node::Ramp { low, high, .. } => vec![("low", Color(low)), ("high", Color(high))],
        Node::Normal { strength, .. } => vec![("strength", Float(strength, [0.0, 16.0]))],
        Node::Gradient { .. } | Node::Invert | Node::Multiply => Vec::new(),
    }
}

fn field<'a>(spec: &'a mut MaterialNode, parameter: &str) -> Result<Field<'a>, String> {
    fields(spec)
        .into_iter()
        .find_map(|(key, field)| (key == parameter).then_some(field))
        .ok_or_else(|| format!("material node has no exposable parameter {parameter:?}"))
}

impl Control {
    fn validate(&self) -> Result<(), String> {
        if self.id.len() > 48 || !valid_layer_id(&self.id) {
            return Err(format!("invalid material control ID {:?}", self.id));
        }
        check_label(&self.label)?;
        match (self.kind, self.range) {
            (Kind::Color, None) => {}
            (Kind::Float | Kind::Integer, Some([min, max]))
                if min.is_finite()
                    && max.is_finite()
                    && min <= max
                    && (self.kind != Kind::Integer || min.fract() == 0.0 && max.fract() == 0.0) => {
            }
            _ => return Err("invalid range for this material control type".into()),
        }
        for value in [&self.default, &self.value] {
            match (self.kind, self.range, value) {
                (Kind::Color, None, ControlValue::Color(color)) if color_rgb(color).is_some() => {}
                (Kind::Float | Kind::Integer, Some([min, max]), ControlValue::Number(number))
                    if (min..=max).contains(number)
                        && (self.kind != Kind::Integer || number.fract() == 0.0) => {}
                _ => {
                    return Err(format!(
                        "control {:?} value has the wrong type or is outside its range",
                        self.id
                    ));
                }
            }
        }
        Ok(())
    }
}

impl MaterialGraph {
    fn control_index(&self, id: &str) -> Result<usize, String> {
        self.controls
            .iter()
            .position(|control| control.id == id)
            .ok_or_else(|| format!("unknown material control {id:?}"))
    }

    pub(super) fn remove_control_bindings(&mut self, node: &str) {
        for control in &mut self.controls {
            control.bindings.retain(|binding| binding.node != node);
        }
    }

    pub(super) fn edit_controls(&mut self, edit: Edit) -> Result<(), String> {
        match edit {
            Edit::Expose {
                id,
                label,
                node,
                parameter,
                default,
                range,
            } => {
                let mut spec = self
                    .nodes
                    .iter()
                    .find(|entry| entry.id == node)
                    .ok_or_else(|| format!("unknown material node {node:?}"))?
                    .spec
                    .clone();
                let field = field(&mut spec, &parameter)?;
                let value = default.unwrap_or_else(|| field.value());
                self.controls.push(Control {
                    id,
                    label: label.unwrap_or_else(|| parameter.clone()),
                    kind: field.kind(),
                    default: value.clone(),
                    value,
                    range: range.or_else(|| field.range()),
                    bindings: vec![Binding { node, parameter }],
                });
            }
            Edit::Set { id, value, label } => {
                let index = self.control_index(&id)?;
                let control = &mut self.controls[index];
                control.value = value;
                if let Some(label) = label {
                    control.label = label;
                }
            }
            Edit::Reset { id } => {
                let index = self.control_index(&id)?;
                let control = &mut self.controls[index];
                control.value = control.default.clone();
            }
            Edit::Bind {
                id,
                node,
                parameter,
            } => {
                let index = self.control_index(&id)?;
                self.controls[index]
                    .bindings
                    .push(Binding { node, parameter });
            }
            Edit::Unbind { node, parameter } => {
                let target = Binding { node, parameter };
                let control = self
                    .controls
                    .iter_mut()
                    .find(|control| control.bindings.contains(&target))
                    .ok_or("the material parameter is not bound to a control")?;
                control.bindings.retain(|binding| binding != &target);
            }
            Edit::Remove { id } => {
                let index = self.control_index(&id)?;
                self.controls.remove(index);
            }
        }
        Ok(())
    }

    pub(super) fn resolve_specs(&self) -> Result<Vec<Cow<'_, MaterialNode>>, String> {
        let mut specs = self
            .nodes
            .iter()
            .map(|node| Cow::Borrowed(&node.spec))
            .collect::<Vec<_>>();
        if self.controls.is_empty() {
            return Ok(specs);
        }
        if self.controls.len() > MAX_CONTROLS
            || self
                .controls
                .iter()
                .map(|c| c.bindings.len())
                .sum::<usize>()
                > MAX_BINDINGS
        {
            return Err(format!(
                "material graphs support at most {MAX_CONTROLS} controls and {MAX_BINDINGS} bindings"
            ));
        }
        let mut ids = HashSet::new();
        let mut targets = HashSet::new();
        let nodes = self
            .nodes
            .iter()
            .enumerate()
            .map(|(i, node)| (node.id.as_str(), i))
            .collect::<BTreeMap<_, _>>();
        for control in &self.controls {
            control.validate()?;
            if !ids.insert(control.id.as_str()) {
                return Err(format!("duplicate material control {:?}", control.id));
            }
            for target in &control.bindings {
                if !targets.insert(target) {
                    return Err(format!(
                        "material parameter {}.{} is already bound",
                        target.node, target.parameter
                    ));
                }
                let index = *nodes
                    .get(target.node.as_str())
                    .ok_or_else(|| format!("unknown material node {:?}", target.node))?;
                field(specs[index].to_mut(), &target.parameter)?.apply(control)?;
            }
        }
        for (node, spec) in self.nodes.iter().zip(&specs) {
            if let Cow::Owned(spec) = spec {
                spec.validate()
                    .map_err(|error| format!("{}: {error}", node.id))?;
            }
        }
        Ok(specs)
    }

    pub(super) fn flattened_controls(&self) -> Result<Cow<'_, Self>, String> {
        if self.controls.is_empty() {
            return Ok(Cow::Borrowed(self));
        }
        let mut graph = self.clone();
        for (node, spec) in graph.nodes.iter_mut().zip(self.resolve_specs()?) {
            node.spec = spec.into_owned();
        }
        graph.controls.clear();
        Ok(Cow::Owned(graph))
    }

    pub(super) fn control_fields(&self) -> BTreeMap<&str, BTreeMap<&str, Value>> {
        self.nodes
            .iter()
            .map(|node| {
                let mut spec = node.spec.clone();
                (node.id.as_str(), fields(&mut spec).into_iter().map(|(key, field)| {
                (key, json!({"kind":field.kind(),"fallback":field.value(),"range":field.range()}))
            }).collect())
            })
            .collect()
    }
}
