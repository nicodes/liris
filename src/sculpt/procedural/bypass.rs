//! Bypass is an editable alias of a connected, same-signal input.
use super::{MaterialGraph, MaterialNode, Node};

impl MaterialNode {
    pub(super) fn supports_bypass(&self) -> bool {
        matches!(self, Self::Levels { .. } | Self::Invert)
    }
}

impl MaterialGraph {
    pub(super) fn set_node_bypass(&mut self, id: &str, bypassed: bool) -> Result<(), String> {
        let node = self
            .nodes
            .iter_mut()
            .find(|node| node.id == id)
            .ok_or_else(|| format!("unknown material node {id:?}"))?;
        if !node.spec.supports_bypass() {
            return Err("Only Levels and Invert material nodes support bypass".into());
        }
        if bypassed
            && !self
                .links
                .iter()
                .any(|link| link.node == id && link.port == "source")
        {
            return Err(format!(
                "Connect the scalar source on node {id:?} before bypassing"
            ));
        }
        if node.bypassed == bypassed {
            return Err(format!(
                "Node {id:?} already has the requested bypass state"
            ));
        }
        node.bypassed = bypassed;
        Ok(())
    }
}

pub(super) fn representatives(
    nodes: &[Node],
    inputs: &[[Option<usize>; 3]],
    order: &[usize],
) -> Result<Vec<usize>, String> {
    let mut representatives = (0..nodes.len()).collect::<Vec<_>>();
    for &index in order {
        let node = &nodes[index];
        if !node.bypassed {
            continue;
        }
        if !node.spec.supports_bypass() {
            return Err(format!("Node {:?} cannot bypass its signal type", node.id));
        }
        let source = inputs[index][0]
            .ok_or_else(|| format!("Bypassed node {:?} needs a connected scalar source; enable it before disconnecting", node.id))?;
        representatives[index] = representatives[source];
    }
    Ok(representatives)
}
