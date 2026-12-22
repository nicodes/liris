//! Editable, deterministic procedural surfaces for Sculpt.

use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::Document;
use crate::{presentation::validate_name, valid_layer_id};

pub(crate) mod bypass;
pub(crate) mod comments;
pub(crate) mod controls;
pub(crate) mod duplicate;
mod evaluate;
pub(crate) mod layout;
mod preview;
pub(crate) mod sbs;
pub(crate) mod transfer;

pub use preview::{MaterialApply, MaterialPreview, PreviewMesh};
pub use transfer::MATERIAL_BRANCH_MAX_BYTES;

#[cfg(test)]
mod tests;

const MAX_NODES: usize = 64;
const MAX_LINKS: usize = 128;
const MAX_DEPTH: usize = 32;
const MAX_SIDE: u32 = 1024;
const MAX_SAMPLES: u64 = 16_777_216;
const MAX_WORK: u64 = 82_000_000;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum MaterialOutput {
    BaseColor,
    Height,
    Normal,
    Roughness,
    Metallic,
}

impl MaterialOutput {
    fn kind(self) -> Signal {
        match self {
            Self::BaseColor => Signal::Color,
            Self::Normal => Signal::Normal,
            Self::Height | Self::Roughness | Self::Metallic => Signal::Scalar,
        }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        serde_json::from_value(json!(text))
            .map_err(|_| "expected base-color, height, normal, roughness, or metallic".into())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Signal {
    Scalar,
    Color,
    Normal,
}

impl Signal {
    fn channels(self) -> usize {
        if self == Self::Scalar { 1 } else { 3 }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MaterialGraph {
    name: String,
    seed: u32,
    nodes: Vec<Node>,
    links: Vec<Link>,
    outputs: BTreeMap<MaterialOutput, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    controls: Vec<controls::Control>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    control_presets: controls::Presets,
    #[serde(
        default,
        deserialize_with = "comments::deserialize",
        skip_serializing_if = "Vec::is_empty"
    )]
    comments: Vec<comments::Comment>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Node {
    id: String,
    at: [i32; 2],
    label: String,
    spec: MaterialNode,
    #[serde(default, skip_serializing_if = "is_false")]
    bypassed: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Link {
    source: String,
    node: String,
    port: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum MaterialNode {
    Value {
        value: f32,
    },
    Color {
        color: String,
    },
    Gradient {
        axis: GradientAxis,
    },
    Random {
        limit: f32,
    },
    Noise {
        scale: u16,
        octaves: u8,
        persistence: f32,
        salt: u32,
    },
    Checker {
        cells: u16,
        low: f32,
        high: f32,
    },
    Levels {
        input_low: f32,
        input_high: f32,
        output_low: f32,
        output_high: f32,
        gamma: f32,
    },
    Invert,
    Multiply,
    Mix {
        space: MixSpace,
        amount: f32,
    },
    Ramp {
        low: String,
        high: String,
        #[serde(default)]
        method: RampMethod,
    },
    Normal {
        strength: f32,
        #[serde(default)]
        method: NormalMethod,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MixSpace {
    Scalar,
    Color,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GradientAxis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NormalMethod {
    #[default]
    Central,
    Sbs,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RampMethod {
    #[default]
    Linear,
    Sbs,
}

impl MaterialNode {
    fn signal(&self) -> Signal {
        match self {
            Self::Color { .. }
            | Self::Ramp { .. }
            | Self::Mix {
                space: MixSpace::Color,
                ..
            } => Signal::Color,
            Self::Normal { .. } => Signal::Normal,
            _ => Signal::Scalar,
        }
    }

    fn ports(&self) -> &'static [(&'static str, Signal, bool)] {
        use Signal::{Color, Scalar};
        const SOURCE: &[(&str, Signal, bool)] = &[("source", Scalar, true)];
        match self {
            Self::Levels { .. } | Self::Invert | Self::Ramp { .. } | Self::Normal { .. } => SOURCE,
            Self::Multiply => &[("a", Scalar, true), ("b", Scalar, true)],
            Self::Mix {
                space: MixSpace::Scalar,
                ..
            } => &[
                ("a", Scalar, true),
                ("b", Scalar, true),
                ("mask", Scalar, false),
            ],
            Self::Mix {
                space: MixSpace::Color,
                ..
            } => &[
                ("a", Color, true),
                ("b", Color, true),
                ("mask", Scalar, false),
            ],
            _ => &[],
        }
    }

    fn cost(&self) -> u64 {
        match self {
            Self::Noise { octaves, .. } => 8 * u64::from(*octaves),
            Self::Normal { .. } => 12,
            Self::Levels { .. } => 6,
            _ => self.signal().channels() as u64,
        }
    }

    fn validate(&self) -> Result<(), String> {
        let norm = |n: &f32| (0.0..=1.0).contains(n);
        let valid = match self {
            Self::Value { value } | Self::Random { limit: value } => norm(value),
            Self::Color { color } => color_rgb(color).is_some(),
            Self::Noise {
                scale,
                octaves,
                persistence,
                ..
            } => (1..=128).contains(scale) && (1..=6).contains(octaves) && norm(persistence),
            Self::Checker { cells, low, high } => {
                (1..=128).contains(cells) && norm(low) && norm(high)
            }
            Self::Levels {
                input_low,
                input_high,
                output_low,
                output_high,
                gamma,
            } => {
                norm(input_low)
                    && norm(input_high)
                    && input_high - input_low >= 1e-5
                    && norm(output_low)
                    && norm(output_high)
                    && (0.1..=10.0).contains(gamma)
            }
            Self::Mix { amount, .. } => norm(amount),
            Self::Ramp { low, high, .. } => color_rgb(low).is_some() && color_rgb(high).is_some(),
            Self::Normal { strength, .. } => (0.0..=16.0).contains(strength),
            Self::Invert | Self::Multiply | Self::Gradient { .. } => true,
        };
        if valid {
            Ok(())
        } else {
            Err("material node parameter is outside its supported range".into())
        }
    }
}

fn color_rgb(color: &str) -> Option<[u8; 3]> {
    let hex = color.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(hex, 16).ok()?;
    let [_, r, g, b] = value.to_be_bytes();
    Some([r, g, b])
}

fn check_label(label: &str) -> Result<(), String> {
    validate_name(label)?;
    if label.trim().is_empty() || label.len() > 80 {
        return Err("material labels must contain 1 to 80 UTF-8 bytes".into());
    }
    Ok(())
}

impl MaterialGraph {
    fn empty(name: String, seed: u32) -> Self {
        Self {
            name,
            seed,
            nodes: Vec::new(),
            links: Vec::new(),
            outputs: BTreeMap::new(),
            controls: Vec::new(),
            control_presets: BTreeMap::new(),
            comments: Vec::new(),
        }
    }

    fn slate(name: String, seed: u32) -> Self {
        let mut graph = Self::empty(name, seed);
        use MaterialNode::*;
        for (id, label, at, spec) in [
            (
                "grain",
                "Stone grain",
                [30, 42],
                Noise {
                    scale: 10,
                    octaves: 4,
                    persistence: 0.55,
                    salt: 0,
                },
            ),
            (
                "relief",
                "Relief",
                [260, 42],
                Levels {
                    input_low: 0.15,
                    input_high: 0.85,
                    output_low: 0.25,
                    output_high: 0.75,
                    gamma: 1.25,
                },
            ),
            (
                "color",
                "Slate colors",
                [490, 24],
                Ramp {
                    low: "#172b36".into(),
                    high: "#799392".into(),
                    method: RampMethod::Linear,
                },
            ),
            (
                "normal",
                "Surface normals",
                [490, 198],
                Normal {
                    strength: 0.14,
                    method: NormalMethod::Central,
                },
            ),
            (
                "rough",
                "Roughness range",
                [490, 365],
                Levels {
                    input_low: 0.0,
                    input_high: 1.0,
                    output_low: 0.48,
                    output_high: 0.82,
                    gamma: 1.0,
                },
            ),
            ("metal", "Dielectric", [260, 230], Value { value: 0.0 }),
        ] {
            graph.nodes.push(Node {
                id: id.into(),
                label: label.into(),
                at,
                spec,
                bypassed: false,
            });
        }
        graph.links = [
            ("grain", "relief"),
            ("relief", "color"),
            ("relief", "normal"),
            ("grain", "rough"),
        ]
        .into_iter()
        .map(|(source, node)| Link {
            source: source.into(),
            node: node.into(),
            port: "source".into(),
        })
        .collect();
        graph.outputs = [
            (MaterialOutput::BaseColor, "color"),
            (MaterialOutput::Height, "relief"),
            (MaterialOutput::Normal, "normal"),
            (MaterialOutput::Roughness, "rough"),
            (MaterialOutput::Metallic, "metal"),
        ]
        .into_iter()
        .map(|(output, id)| (output, id.into()))
        .collect();
        graph
    }

    fn exchange_gradient(name: String, seed: u32) -> Self {
        let mut graph = Self::empty(name, seed);
        use MaterialNode::*;
        for (id, label, at, spec) in [
            (
                "gradient",
                "Horizontal gradient",
                [30, 140],
                Gradient {
                    axis: GradientAxis::Horizontal,
                },
            ),
            (
                "color",
                "Glaze colors",
                [280, 32],
                Ramp {
                    low: "#274852".into(),
                    high: "#8faea0".into(),
                    method: RampMethod::Sbs,
                },
            ),
            (
                "roughness",
                "Glaze roughness",
                [280, 190],
                Levels {
                    input_low: 0.0,
                    input_high: 1.0,
                    output_low: 0.32,
                    output_high: 0.73,
                    gamma: 1.0,
                },
            ),
            (
                "normal",
                "Surface normals",
                [280, 347],
                Normal {
                    strength: 0.65,
                    method: NormalMethod::Sbs,
                },
            ),
        ] {
            graph.nodes.push(Node {
                id: id.into(),
                label: label.into(),
                at,
                spec,
                bypassed: false,
            });
        }
        graph.links = ["color", "roughness", "normal"]
            .into_iter()
            .map(|node| Link {
                source: "gradient".into(),
                node: node.into(),
                port: "source".into(),
            })
            .collect();
        graph.outputs = [
            (MaterialOutput::BaseColor, "color"),
            (MaterialOutput::Height, "gradient"),
            (MaterialOutput::Roughness, "roughness"),
            (MaterialOutput::Normal, "normal"),
        ]
        .into_iter()
        .map(|(channel, id)| (channel, id.into()))
        .collect();
        graph
    }

    // Leave room for three input sockets, a title and an output on every card.
    fn free_position(&self) -> Result<[i32; 2], String> {
        // A card blocks at most four grid points. The first group of three
        // columns fits a typical viewport.
        for band in 0..6 {
            for row in 0..16 {
                for col in 0..3 {
                    let x = 30 + 220 * (band * 3 + col);
                    let y = 42 + 180 * row;
                    if self
                        .nodes
                        .iter()
                        .all(|n| n.at[0].abs_diff(x) >= 192 || n.at[1].abs_diff(y) >= 172)
                    {
                        return Ok([x, y]);
                    }
                }
            }
        }
        Err("no free position for a material node".into())
    }

    fn arrange(&mut self) -> Result<(), String> {
        let plan = self.plan()?;
        let mut depths = vec![0; self.nodes.len()];
        for &i in &plan.order {
            depths[i] = plan.inputs[i]
                .iter()
                .flatten()
                .map(|&source| depths[source] + 1)
                .max()
                .unwrap_or(0);
        }
        let mut columns = vec![Vec::new(); MAX_DEPTH + 1];
        for (i, depth) in depths.into_iter().enumerate() {
            columns[depth].push(i);
        }
        let mut x = 30;
        for group in &columns {
            for column in group.chunks(12) {
                for (row, &i) in column.iter().enumerate() {
                    self.nodes[i].at = [x, 42 + 180 * row as i32];
                }
                x += 220;
            }
        }
        // A deep chain can exceed the positive half of the board.
        let shift = (x - 220 - 4096).max(0);
        for node in &mut self.nodes {
            node.at[0] -= shift;
        }
        Ok(())
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        self.plan()?;
        self.validate_comments()?;
        self.validate_control_presets()
    }

    fn plan(&self) -> Result<Plan<'_>, String> {
        check_label(&self.name)?;
        if self.nodes.len() > MAX_NODES || self.links.len() > MAX_LINKS {
            return Err(format!(
                "material graph supports at most {MAX_NODES} nodes and {MAX_LINKS} links"
            ));
        }
        let mut index = HashMap::new();
        for node in &self.nodes {
            if node.id.len() > 48 || !valid_layer_id(&node.id) {
                return Err(format!("invalid material node ID {:?}", node.id));
            }
            if node
                .at
                .iter()
                .any(|position| !(-4096..=4096).contains(position))
            {
                return Err("material node position must fall between -4096 and 4096".into());
            }
            check_label(&node.label)?;
            node.spec
                .validate()
                .map_err(|error| format!("{}: {error}", node.id))?;
            let next = index.len();
            if index.insert(node.id.as_str(), next).is_some() {
                return Err(format!("duplicate material node {:?}", node.id));
            }
        }
        let lookup = |id: &str| {
            index
                .get(id)
                .copied()
                .ok_or_else(|| format!("unknown material node {id:?}"))
        };
        let mut inputs = vec![[None; 3]; self.nodes.len()];
        for link in &self.links {
            let from = lookup(&link.source)?;
            let to = lookup(&link.node)?;
            let ports = self.nodes[to].spec.ports();
            let position = ports
                .iter()
                .position(|(port, _, _)| *port == link.port)
                .ok_or_else(|| format!("node {:?} has no {:?} port", link.node, link.port))?;
            let expected = ports[position].1;
            if self.nodes[from].spec.signal() != expected {
                return Err(format!(
                    "port {}.{} requires {expected:?}",
                    link.node, link.port
                ));
            }
            if inputs[to][position].replace(from).is_some() {
                return Err(format!(
                    "port {}.{} has more than one source",
                    link.node, link.port
                ));
            }
        }
        for (&output, id) in &self.outputs {
            if self.nodes[lookup(id)?].spec.signal() != output.kind() {
                return Err(format!(
                    "material output {output:?} requires {:?}",
                    output.kind()
                ));
            }
        }
        let mut order = Vec::with_capacity(self.nodes.len());
        let mut marks = vec![Visit::Fresh; self.nodes.len()];
        for item in 0..self.nodes.len() {
            visit(item, &inputs, &mut marks, &mut order, 0)?;
        }
        let representatives = bypass::representatives(&self.nodes, &inputs, &order)?;
        Ok(Plan {
            graph: self,
            specs: self.resolve_specs()?,
            order,
            index,
            inputs,
            representatives,
        })
    }
}

#[derive(Clone, Copy)]
enum Visit {
    Fresh,
    Pending,
    Done(usize),
}

fn visit(
    node: usize,
    inputs: &[[Option<usize>; 3]],
    marks: &mut [Visit],
    order: &mut Vec<usize>,
    depth: usize,
) -> Result<usize, String> {
    match marks[node] {
        Visit::Pending => return Err("material graph contains a cycle".into()),
        Visit::Done(distance) => {
            return if depth + distance <= MAX_DEPTH {
                Ok(distance)
            } else {
                Err("material graph depth exceeds 32 connections".into())
            };
        }
        Visit::Fresh if depth > MAX_DEPTH => {
            return Err("material graph depth exceeds 32 connections".into());
        }
        _ => {}
    }
    marks[node] = Visit::Pending;
    let mut distance = 0;
    for source in inputs[node].iter().flatten() {
        distance = distance.max(visit(*source, inputs, marks, order, depth + 1)? + 1);
    }
    if depth + distance > MAX_DEPTH {
        return Err("material graph depth exceeds 32 connections".into());
    }
    marks[node] = Visit::Done(distance);
    order.push(node);
    Ok(distance)
}

struct Plan<'a> {
    graph: &'a MaterialGraph,
    specs: Vec<Cow<'a, MaterialNode>>,
    order: Vec<usize>,
    index: HashMap<&'a str, usize>,
    inputs: Vec<[Option<usize>; 3]>,
    representatives: Vec<usize>,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum MaterialEdit {
    New {
        name: String,
        #[serde(default)]
        seed: u32,
        #[serde(default)]
        preset: Preset,
    },
    SetGraph {
        name: Option<String>,
        seed: Option<u32>,
    },
    Arrange {},
    Layout {
        layout: layout::Layout,
    },
    Duplicate {
        edit: duplicate::Duplicate,
    },
    PasteBranch {
        edit: transfer::Paste,
    },
    Controls {
        edit: controls::Edit,
    },
    Comments {
        edit: comments::Edit,
    },
    AddNode {
        id: String,
        label: String,
        at: Option<[i32; 2]>,
        spec: MaterialNode,
    },
    SetNode {
        id: String,
        label: Option<String>,
        at: Option<[i32; 2]>,
        spec: Option<MaterialNode>,
    },
    SetNodeBypass {
        id: String,
        bypassed: bool,
    },
    RemoveNode {
        id: String,
    },
    Connect {
        node: String,
        port: String,
        source: Option<String>,
    },
    Assign {
        output: MaterialOutput,
        source: Option<String>,
    },
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Preset {
    #[default]
    Empty,
    Slate,
    Sbs,
}

impl Document {
    pub(crate) fn edit_material(&mut self, edit: MaterialEdit) -> Result<(), String> {
        use MaterialEdit::*;
        if let New { name, seed, preset } = edit {
            if self.material_graph.is_some() {
                return Err("this project already has a material graph".into());
            }
            self.material_graph = Some(Arc::new(match preset {
                Preset::Empty => MaterialGraph::empty(name, seed),
                Preset::Slate => MaterialGraph::slate(name, seed),
                Preset::Sbs => MaterialGraph::exchange_gradient(name, seed),
            }));
            return Ok(());
        }
        let graph = self
            .material_graph
            .as_mut()
            .ok_or("this project has no material graph")?;
        let graph = Arc::make_mut(graph);
        match edit {
            New { .. } => unreachable!(),
            SetGraph { name, seed } => {
                if let Some(name) = name {
                    graph.name = name;
                }
                if let Some(seed) = seed {
                    graph.seed = seed;
                }
            }
            Arrange {} => graph.arrange()?,
            Layout { layout } => graph.edit_layout(&layout)?,
            Duplicate { edit } => graph.duplicate_nodes(&edit)?,
            PasteBranch { edit } => graph.paste_branch(&edit)?,
            Controls { edit } => graph.edit_controls(edit)?,
            Comments { edit } => graph.edit_comments(edit)?,
            AddNode {
                id,
                label,
                at,
                spec,
            } => {
                if graph.nodes.len() >= MAX_NODES {
                    return Err("material graph node limit reached".into());
                }
                let at = match at {
                    Some(at) => at,
                    None => graph.free_position()?,
                };
                graph.nodes.push(Node {
                    id,
                    label,
                    at,
                    spec,
                    bypassed: false,
                });
            }
            SetNode {
                id,
                label,
                at,
                spec,
            } => {
                let node = graph
                    .nodes
                    .iter_mut()
                    .find(|node| node.id == id)
                    .ok_or_else(|| format!("unknown material node {id:?}"))?;
                if let Some(label) = label {
                    node.label = label;
                }
                if let Some(at) = at {
                    node.at = at;
                }
                if let Some(spec) = spec {
                    node.spec = spec;
                }
            }
            SetNodeBypass { id, bypassed } => graph.set_node_bypass(&id, bypassed)?,
            RemoveNode { id } => {
                let index = graph
                    .nodes
                    .iter()
                    .position(|node| node.id == id)
                    .ok_or_else(|| format!("unknown material node {id:?}"))?;
                graph.nodes.remove(index);
                graph.remove_control_bindings(&id);
                graph
                    .links
                    .retain(|link| link.source != id && link.node != id);
                graph.outputs.retain(|_, source| source != &id);
            }
            Connect { node, port, source } => {
                let owner = graph
                    .nodes
                    .iter()
                    .find(|item| item.id == node)
                    .ok_or_else(|| format!("unknown material node {node:?}"))?;
                if !owner.spec.ports().iter().any(|(name, _, _)| *name == port) {
                    return Err(format!("node {node:?} has no {port:?} port"));
                }
                graph
                    .links
                    .retain(|link| link.node != node || link.port != port);
                if let Some(source) = source {
                    if graph.links.len() >= MAX_LINKS {
                        return Err("material graph link limit reached".into());
                    }
                    graph.links.push(Link { node, port, source });
                }
            }
            Assign { output, source } => {
                if let Some(source) = source {
                    graph.outputs.insert(output, source);
                } else {
                    graph.outputs.remove(&output);
                }
            }
        }
        Ok(())
    }

    /// Reads the saved procedural material and node connection metadata.
    pub fn material_graph_state(&self) -> Result<Value, String> {
        let graph = self.material_graph()?;
        let mut state = serde_json::to_value(graph).map_err(|error| error.to_string())?;
        state["control_fields"] = json!(graph.control_fields());
        state["ports"] = json!(graph.nodes.iter().map(|node| {
            let ports = node.spec.ports().iter().map(|(name,kind,required)| json!({"name":name,"type":kind,"required":required})).collect::<Vec<_>>();
            let can_bypass = node.spec.supports_bypass() && graph.links.iter().any(|link|
                link.node == node.id && link.port == "source"
            );
            (&node.id,json!({"inputs":ports,"output":node.spec.signal(),"can_bypass":can_bypass}))
        }).collect::<BTreeMap<_,_>>());
        Ok(state)
    }

    /// Resolves a named control preset into a temporary document for read-only rendering.
    pub fn with_material_control_preset(&self, name: &str) -> Result<Self, String> {
        let mut graph = self.material_graph()?.clone();
        graph.apply_control_preset(name)?;
        graph.validate()?;
        let mut document = self.clone();
        document.material_graph = Some(Arc::new(graph));
        Ok(document)
    }

    fn material_graph(&self) -> Result<&MaterialGraph, String> {
        self.material_graph
            .as_deref()
            .ok_or_else(|| "this project has no material graph".into())
    }
}
