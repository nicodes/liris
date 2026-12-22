//! Portable material branches with explicit local wiring on paste.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::duplicate::{MAX_ID, fresh_id};
use super::{Document, Link, MAX_LINKS, MAX_NODES, MaterialGraph, MaterialNode, Node, Signal};
use crate::valid_layer_id;

pub const MATERIAL_BRANCH_MAX_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct External {
    source: String,
    signal: Signal,
    node: String,
    port: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Branch {
    version: u32,
    source_seed: u32,
    nodes: Vec<Node>,
    internal: Vec<Link>,
    external: Vec<External>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum LinkMode {
    #[default]
    Internal,
    Detached,
}

fn default_offset() -> [i32; 2] {
    [40, 40]
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Paste {
    branch_json: String,
    #[serde(default)]
    mode: LinkMode,
    #[serde(default = "default_offset")]
    offset: [i32; 2],
    #[serde(default)]
    ids: BTreeMap<String, String>,
    #[serde(default)]
    bindings: BTreeMap<String, String>,
}

fn valid_id(id: &str) -> bool {
    id.len() <= MAX_ID && valid_layer_id(id)
}

impl Branch {
    fn parse(bytes: &str) -> Result<Self, String> {
        if bytes.len() > MATERIAL_BRANCH_MAX_BYTES {
            return Err("Material branch exceeds 64 KiB".into());
        }
        let branch: Self = serde_json::from_str(bytes)
            .map_err(|error| format!("Invalid material branch: {error}"))?;
        branch.validate()?;
        Ok(branch)
    }

    fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err("Material branch requires version 1".into());
        }
        if self.nodes.is_empty()
            || self.nodes.len() > MAX_NODES
            || self.internal.len().saturating_add(self.external.len()) > MAX_LINKS
        {
            return Err(format!(
                "Material branch requires 1–{MAX_NODES} nodes and at most {MAX_LINKS} wires"
            ));
        }
        let mut graph = MaterialGraph::empty("Material branch".into(), self.source_seed);
        graph.nodes = self.nodes.clone();
        // A bypass can depend on a wire that is local only at the paste destination.
        for node in &mut graph.nodes {
            node.bypassed = false;
        }
        graph.links = self.internal.clone();
        graph.validate()?;
        let nodes: BTreeMap<_, _> = self
            .nodes
            .iter()
            .map(|node| (node.id.as_str(), node))
            .collect();
        let mut used: BTreeSet<_> = self
            .internal
            .iter()
            .map(|link| (link.node.as_str(), link.port.as_str()))
            .collect();
        let mut types = BTreeMap::new();
        for link in &self.external {
            let target = nodes.get(link.node.as_str()).ok_or_else(|| {
                format!(
                    "External wire targets unknown material node {:?}",
                    link.node
                )
            })?;
            if !valid_id(&link.source)
                || nodes.contains_key(link.source.as_str())
                || !target
                    .spec
                    .ports()
                    .iter()
                    .any(|(port, signal, _)| *port == link.port && *signal == link.signal)
            {
                return Err(format!(
                    "Invalid external material input {}.{}",
                    link.node, link.port
                ));
            }
            if !used.insert((link.node.as_str(), link.port.as_str())) {
                return Err(format!(
                    "More than one source for material input {}.{}",
                    link.node, link.port
                ));
            }
            if types
                .insert(link.source.as_str(), link.signal)
                .is_some_and(|previous| previous != link.signal)
            {
                return Err(format!(
                    "Foreign material dependency {:?} has conflicting types",
                    link.source
                ));
            }
        }
        Ok(())
    }

    fn capture(graph: &MaterialGraph, selected: &[String]) -> Result<Self, String> {
        if selected.is_empty() || selected.len() > MAX_NODES {
            return Err(format!("Choose 1 to {MAX_NODES} material node IDs"));
        }
        let ids: BTreeSet<_> = selected.iter().map(String::as_str).collect();
        if ids.len() != selected.len() {
            return Err("Material branch selection contains duplicate node IDs".into());
        }
        let specs = graph.resolve_specs()?;
        let mut branch = Self {
            version: 1,
            source_seed: graph.seed,
            nodes: Vec::new(),
            internal: Vec::new(),
            external: Vec::new(),
        };
        for (node, spec) in graph.nodes.iter().zip(specs) {
            if ids.contains(node.id.as_str()) {
                let mut selected = node.clone();
                selected.spec = spec.into_owned();
                branch.nodes.push(selected);
            }
        }
        if branch.nodes.len() != selected.len() {
            return Err("Material branch selection contains an unknown node ID".into());
        }
        let by_id: BTreeMap<_, _> = graph
            .nodes
            .iter()
            .map(|node| (node.id.as_str(), node))
            .collect();
        for link in graph
            .links
            .iter()
            .filter(|link| ids.contains(link.node.as_str()))
        {
            if ids.contains(link.source.as_str()) {
                branch.internal.push(link.clone());
            } else {
                branch.external.push(External {
                    source: link.source.clone(),
                    node: link.node.clone(),
                    port: link.port.clone(),
                    signal: by_id[link.source.as_str()].spec.signal(),
                });
            }
        }
        branch.validate()?;
        Ok(branch)
    }
}

impl MaterialGraph {
    fn plan_paste(&self, edit: &Paste) -> Result<(Self, Value), String> {
        let branch = Branch::parse(&edit.branch_json)?;
        if self.nodes.len() + branch.nodes.len() > MAX_NODES {
            return Err(format!(
                "Material paste exceeds the {MAX_NODES}-node graph limit"
            ));
        }
        if edit
            .offset
            .iter()
            .any(|position| !(-8192..=8192).contains(position))
        {
            return Err("Material paste offset must be between -8192 and 8192".into());
        }
        if edit.mode == LinkMode::Detached && !edit.bindings.is_empty() {
            return Err("Detached material paste cannot rebind external wires".into());
        }
        let mut used: BTreeSet<_> = self.nodes.iter().map(|node| node.id.clone()).collect();
        for (source, target) in &edit.ids {
            if !branch.nodes.iter().any(|node| node.id == *source) {
                return Err(format!("No material branch node {source:?} to rename"));
            }
            if !valid_id(target) || !used.insert(target.clone()) {
                return Err(format!("Invalid or occupied pasted material ID {target:?}"));
            }
        }
        let mut map = BTreeMap::new();
        let mut rows = Vec::with_capacity(branch.nodes.len());
        let mut result = self.clone();
        for node in &branch.nodes {
            let id = edit
                .ids
                .get(&node.id)
                .cloned()
                .unwrap_or_else(|| fresh_id(&node.id, &mut used));
            let at = [node.at[0] + edit.offset[0], node.at[1] + edit.offset[1]];
            if at.iter().any(|value| !(-4096..=4096).contains(value)) {
                return Err(format!(
                    "Offset places pasted node {:?} outside material graph coordinates",
                    node.id
                ));
            }
            map.insert(node.id.as_str(), id.clone());
            rows.push(json!({"source":node.id,"id":id,"label":node.label,"at":at,"bypassed":node.bypassed}));
            result.nodes.push(Node {
                id,
                at,
                ..node.clone()
            });
        }
        let attached = edit.mode == LinkMode::Internal;
        let mut planned = Vec::new();
        let mut omitted = Vec::new();
        for link in &branch.internal {
            let copy = Link {
                source: map[link.source.as_str()].clone(),
                node: map[link.node.as_str()].clone(),
                port: link.port.clone(),
            };
            if attached {
                planned.push(copy);
            } else {
                omitted.push(copy);
            }
        }
        for (foreign, id) in &edit.bindings {
            let source = branch
                .external
                .iter()
                .find(|link| link.source == *foreign)
                .ok_or_else(|| format!("Unknown foreign material dependency {foreign:?}"))?;
            let target = self
                .nodes
                .iter()
                .find(|node| node.id == *id)
                .ok_or_else(|| format!("No destination material node {id:?}"))?;
            if target.spec.signal() != source.signal {
                return Err(format!(
                    "Destination material node {id:?} cannot supply {:?}",
                    source.signal
                ));
            }
        }
        let mut external = Vec::with_capacity(branch.external.len());
        for input in &branch.external {
            let node = &map[input.node.as_str()];
            let target = edit.bindings.get(&input.source);
            if let Some(target) = target {
                planned.push(Link {
                    source: target.clone(),
                    node: node.clone(),
                    port: input.port.clone(),
                });
            }
            external.push(
                json!({"source":input.source,"signal":input.signal,"node":node,
                                  "port":input.port,"bound_to":target}),
            );
        }
        if self.links.len() + planned.len() > MAX_LINKS {
            return Err(format!(
                "Material paste exceeds the {MAX_LINKS}-wire graph limit"
            ));
        }
        let mut missing = Vec::new();
        for node in &result.nodes[self.nodes.len()..] {
            for &(port, signal, required) in node.spec.ports() {
                if required
                    && !planned
                        .iter()
                        .any(|link| link.node == node.id && link.port == port)
                {
                    missing.push(json!({"node":node.id,"port":port,"signal":signal}));
                }
            }
        }
        let uses_seed = branch.nodes.iter().any(|node| {
            matches!(
                &node.spec,
                MaterialNode::Noise { .. } | MaterialNode::Random { .. }
            )
        });
        result.links.extend(planned.iter().cloned());
        let blocker = result.validate().err();
        let review = json!({
            "mode":edit.mode,"offset":edit.offset,"nodes":rows,
            "links":planned,"omitted_internal":omitted,"external_inputs":external,"missing_required_inputs":missing,
            "source_seed":branch.source_seed,"destination_seed":self.seed,"seed_can_change_pixels":uses_seed && branch.source_seed!=self.seed,
            "unchanged_outputs":self.outputs,"can_apply":blocker.is_none(),"blocker":blocker,
        });
        Ok((result, review))
    }

    pub(super) fn paste_branch(&mut self, edit: &Paste) -> Result<(), String> {
        let (result, review) = self.plan_paste(edit)?;
        if let Some(blocker) = review["blocker"].as_str() {
            return Err(blocker.to_owned());
        }
        *self = result;
        Ok(())
    }
}

impl Document {
    /// Captures selected procedural nodes with evaluated control values and no project asset payloads.
    pub fn export_material_branch(&self, selected: &[String]) -> Result<Value, String> {
        let graph = self
            .material_graph
            .as_ref()
            .ok_or("This project has no material graph")?;
        let branch = Branch::capture(graph, selected)?;
        let output = serde_json::to_value(branch).map_err(|error| error.to_string())?;
        if serde_json::to_vec_pretty(&output)
            .map_err(|error| error.to_string())?
            .len()
            + 1
            > MATERIAL_BRANCH_MAX_BYTES
        {
            return Err("Selected material branch exceeds 64 KiB".into());
        }
        Ok(output)
    }

    pub(crate) fn preview_material_paste(&self, edit: &Paste) -> Result<Value, String> {
        let graph = self
            .material_graph
            .as_ref()
            .ok_or("This project has no material graph")?;
        Ok(graph.plan_paste(edit)?.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(seed: u32) -> Document {
        let mut doc = Document::new(64, 48).unwrap();
        doc.edit(&[json!({"op":"edit_material","edit":{
            "action":"new","preset":"sbs","name":"Test glaze","seed":seed
        }})])
        .unwrap();
        doc
    }

    fn donor() -> (Document, Value) {
        let mut doc = graph(13);
        doc.edit(&[json!({"op":"edit_material","edit":{
            "action":"connect","node":"normal","port":"source","source":"roughness"
        }})])
        .unwrap();
        let branch = doc
            .export_material_branch(&["roughness".into(), "normal".into()])
            .unwrap();
        (doc, branch)
    }

    fn edit(branch: &Value, options: Value) -> Value {
        let mut input = options;
        input["branch_json"] = json!(branch.to_string());
        json!({"op":"edit_material","edit":{"action":"paste_branch","edit":input}})
    }

    #[test]
    fn branch_transfer_only_connects_reviewed_inputs_and_preserves_outputs() {
        let (source, branch) = donor();
        let original_source = source.material_graph_state().unwrap();
        let mut target = graph(99);
        let original_target = target.material_graph_state().unwrap();
        let internal = edit(&branch, json!({"offset":[12,-10]}));
        let report = target.preview_edit(internal.clone()).unwrap();
        assert_eq!(report["can_apply"], true);
        assert_eq!(report["links"].as_array().unwrap().len(), 1);
        assert_eq!(report["links"][0]["source"], "roughness-copy");
        assert_eq!(report["external_inputs"][0]["bound_to"], Value::Null);
        assert_eq!(
            report["missing_required_inputs"].as_array().unwrap().len(),
            1
        );
        assert_eq!(target.material_graph_state().unwrap(), original_target);

        let detached = target
            .preview_edit(edit(&branch, json!({"mode":"detached"})))
            .unwrap();
        assert_eq!(detached["links"], json!([]));
        assert_eq!(detached["omitted_internal"].as_array().unwrap().len(), 1);
        assert_eq!(
            detached["missing_required_inputs"]
                .as_array()
                .unwrap()
                .len(),
            2
        );

        let bound = edit(
            &branch,
            json!({"ids":{"normal":"detail"},"bindings":{"gradient":"gradient"}}),
        );
        let report = target.preview_edit(bound.clone()).unwrap();
        assert_eq!(report["external_inputs"][0]["bound_to"], "gradient");
        assert_eq!(report["missing_required_inputs"], json!([]));
        assert_eq!(report["nodes"][1]["id"], "detail");
        target.edit(&[bound]).unwrap();
        let saved = target.material_graph_state().unwrap();
        assert_eq!(saved["outputs"], original_target["outputs"]);
        assert_eq!(source.material_graph_state().unwrap(), original_source);
    }

    #[test]
    fn branch_transfer_refuses_bad_version_dependency_id_and_coordinates_atomically() {
        let (_, branch) = donor();
        let mut target = graph(99);
        let before = target.material_graph_state().unwrap();
        let mut wrong = branch.clone();
        wrong["version"] = json!(2);
        let edits = [
            edit(&wrong, json!({})),
            edit(&branch, json!({"ids":{"normal":"gradient"}})),
            edit(&branch, json!({"bindings":{"gradient":"normal"}})),
            edit(
                &branch,
                json!({"mode":"detached","bindings":{"gradient":"gradient"}}),
            ),
            edit(&branch, json!({"offset":[8192,0]})),
        ];
        for edit in edits {
            assert!(target.preview_edit(edit.clone()).is_err());
            assert!(target.edit(&[edit]).is_err());
            assert_eq!(target.material_graph_state().unwrap(), before);
        }
    }
}
