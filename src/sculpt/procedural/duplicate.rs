//! Duplicate a selected set of nodes while preserving the active material outputs.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{Document, Link, MAX_LINKS, MAX_NODES, MaterialGraph, MaterialOutput, Node};
use crate::valid_layer_id;

pub(super) const MAX_ID: usize = 48;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Incoming {
    #[default]
    Keep,
    Omit,
}

fn default_offset() -> [i32; 2] {
    [40, 40]
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Duplicate {
    nodes: Vec<String>,
    #[serde(default)]
    incoming: Incoming,
    #[serde(default = "default_offset")]
    offset: [i32; 2],
    #[serde(default)]
    ids: BTreeMap<String, String>,
}

#[derive(Serialize)]
struct Copy {
    source: String,
    id: String,
    label: String,
    at: [i32; 2],
    bypassed: bool,
    resolved_exposed_values: bool,
}

#[derive(Serialize)]
struct Review {
    incoming: Incoming,
    offset: [i32; 2],
    nodes: Vec<Copy>,
    internal: Vec<Link>,
    shared_inputs: Vec<Link>,
    omitted_inputs: Vec<Link>,
    unchanged_downstream: Vec<Link>,
    unchanged_outputs: BTreeMap<MaterialOutput, String>,
}

pub(super) fn fresh_id(source: &str, used: &mut BTreeSet<String>) -> String {
    for attempt in 1..=MAX_NODES + 1 {
        let suffix = if attempt == 1 {
            "-copy".into()
        } else {
            format!("-copy-{attempt}")
        };
        // Saved material IDs are ASCII and already bounded by graph validation.
        let prefix = &source[..source.len().min(MAX_ID - suffix.len())];
        let id = format!("{prefix}{suffix}");
        if used.insert(id.clone()) {
            return id;
        }
    }
    unreachable!("the number of occupied IDs is bounded by the material graph limit")
}

impl MaterialGraph {
    fn plan_duplicate(&self, edit: &Duplicate) -> Result<(Self, Review), String> {
        let Duplicate {
            nodes,
            incoming,
            offset,
            ids,
        } = edit;
        if nodes.is_empty() || nodes.len() > MAX_NODES || self.nodes.len() + nodes.len() > MAX_NODES
        {
            return Err(format!(
                "Select nodes that fit the material graph limit of {MAX_NODES}"
            ));
        }
        if offset.iter().any(|value| !(-8192..=8192).contains(value)) {
            return Err("Material duplication offset must be between -8192 and 8192".into());
        }
        let originals: BTreeSet<_> = self.nodes.iter().map(|node| node.id.clone()).collect();
        let mut selected = BTreeSet::new();
        for id in nodes {
            if !originals.contains(id) {
                return Err(format!("Unknown material node {id:?}"));
            }
            if !selected.insert(id.as_str()) {
                return Err(format!("Material node {id:?} appears more than once"));
            }
        }
        let mut used = originals;
        for (source, target) in ids {
            if !selected.contains(source.as_str()) {
                return Err(format!(
                    "No selected material node {source:?} to rename in the copy"
                ));
            }
            if target.len() > MAX_ID || !valid_layer_id(target) {
                return Err(format!("Invalid material copy ID {target:?}"));
            }
            if !used.insert(target.clone()) {
                return Err(format!("Material copy ID {target:?} is already occupied"));
            }
        }

        let effective = self.resolve_specs()?;
        let mut copies = Vec::<Node>::with_capacity(nodes.len());
        let mut rows = Vec::with_capacity(nodes.len());
        let mut map = BTreeMap::new();
        for (source, spec) in self.nodes.iter().zip(effective) {
            if !selected.contains(source.id.as_str()) {
                continue;
            }
            let id = ids
                .get(&source.id)
                .cloned()
                .unwrap_or_else(|| fresh_id(&source.id, &mut used));
            let at = [source.at[0] + offset[0], source.at[1] + offset[1]];
            if at.iter().any(|value| !(-4096..=4096).contains(value)) {
                return Err(format!(
                    "Offset places copy of {:?} outside the material graph coordinates",
                    source.id
                ));
            }
            rows.push(Copy {
                source: source.id.clone(),
                id: id.clone(),
                label: source.label.clone(),
                at,
                bypassed: source.bypassed,
                resolved_exposed_values: matches!(&spec, std::borrow::Cow::Owned(_)),
            });
            map.insert(source.id.as_str(), id.clone());
            copies.push(Node {
                id,
                at,
                label: source.label.clone(),
                spec: spec.into_owned(),
                bypassed: source.bypassed,
            });
        }

        let mut review = Review {
            incoming: *incoming,
            offset: *offset,
            nodes: rows,
            internal: Vec::new(),
            shared_inputs: Vec::new(),
            omitted_inputs: Vec::new(),
            unchanged_downstream: Vec::new(),
            unchanged_outputs: self.outputs.clone(),
        };
        for link in &self.links {
            match (map.get(link.source.as_str()), map.get(link.node.as_str())) {
                (Some(source), Some(node)) => review.internal.push(Link {
                    source: source.clone(),
                    node: node.clone(),
                    port: link.port.clone(),
                }),
                (None, Some(node)) => {
                    let input = Link {
                        source: link.source.clone(),
                        node: node.clone(),
                        port: link.port.clone(),
                    };
                    match incoming {
                        Incoming::Keep => review.shared_inputs.push(input),
                        Incoming::Omit => review.omitted_inputs.push(input),
                    }
                }
                (Some(_), None) => review.unchanged_downstream.push(link.clone()),
                (None, None) => {}
            }
        }
        if self.links.len() + review.internal.len() + review.shared_inputs.len() > MAX_LINKS {
            return Err(format!(
                "Material copies exceed the graph limit of {MAX_LINKS} links"
            ));
        }

        let mut result = self.clone();
        result.nodes.extend(copies);
        result
            .links
            .extend(review.internal.iter().chain(&review.shared_inputs).cloned());
        result.validate()?;
        Ok((result, review))
    }

    pub(super) fn duplicate_nodes(&mut self, edit: &Duplicate) -> Result<(), String> {
        *self = self.plan_duplicate(edit)?.0;
        Ok(())
    }
}

impl Document {
    pub(crate) fn preview_material_duplicate(
        &self,
        edit: &Duplicate,
    ) -> Result<serde_json::Value, String> {
        let graph = self
            .material_graph
            .as_ref()
            .ok_or("This project has no material graph")?;
        let (_, review) = graph.plan_duplicate(edit)?;
        serde_json::to_value(review).map_err(|error| error.to_string())
    }
}
