//! Bound and inspect the explicitly requested expansion of ordinary Draw groups.
use std::collections::HashSet;

use serde::Serialize;

use crate::{
    Document,
    groups::{Hierarchy, Node},
};

const MAX_EXPANSION_NODES: usize = 256;

#[derive(Serialize)]
pub(in crate::draw_color_edits) struct GroupReview {
    id: String,
    requested: bool,
    status: &'static str,
}

pub(in crate::draw_color_edits) struct Targets {
    pub(in crate::draw_color_edits) leaves: Vec<String>,
    pub(in crate::draw_color_edits) groups: Vec<GroupReview>,
}

pub(in crate::draw_color_edits) fn expand(
    document: &Document,
    tree: &Hierarchy<'_>,
    component_nodes: &HashSet<&str>,
    requested: &[&str],
) -> Result<Targets, String> {
    let mut result = Targets {
        leaves: Vec::new(),
        groups: Vec::new(),
    };
    let mut visited = HashSet::new();
    for &id in requested {
        include(
            document,
            tree,
            component_nodes,
            requested,
            id,
            &mut visited,
            &mut result,
        )?;
    }
    Ok(result)
}

fn include(
    document: &Document,
    tree: &Hierarchy<'_>,
    component_nodes: &HashSet<&str>,
    requested: &[&str],
    id: &str,
    visited: &mut HashSet<String>,
    targets: &mut Targets,
) -> Result<(), String> {
    if !visited.insert(id.to_owned()) {
        return Ok(());
    }
    if visited.len() > MAX_EXPANSION_NODES {
        return Err("Blend group expansion supports at most 256 visited objects".into());
    }
    let node = tree
        .nodes
        .get(id)
        .ok_or_else(|| format!("Unknown Draw object {id:?}"))?;
    match *node {
        Node::Layer(_) => {
            if targets.leaves.len() == super::super::MAX_TARGETS {
                return Err(
                    "Blend group expansion supports at most 128 distinct leaf objects".into(),
                );
            }
            targets.leaves.push(id.to_owned());
        }
        Node::Group(index) => {
            let mut reason = None;
            let mut group_index = index;
            loop {
                let group = &document.groups[group_index];
                reason = group_exclusion(document, component_nodes, group).or(reason);
                let Some(&parent) = tree.parents.get(group.id.as_str()) else {
                    break;
                };
                group_index = parent;
            }
            targets.groups.push(GroupReview {
                id: id.into(),
                requested: requested.contains(&id),
                status: reason.unwrap_or("expanded"),
            });
            if reason.is_none() {
                for member in &document.groups[index].members {
                    include(
                        document,
                        tree,
                        component_nodes,
                        requested,
                        member,
                        visited,
                        targets,
                    )?;
                }
            }
        }
    }
    Ok(())
}

fn group_exclusion(
    document: &Document,
    component_nodes: &HashSet<&str>,
    group: &crate::groups::Group,
) -> Option<&'static str> {
    if !group.visible {
        Some("hidden-group")
    } else if group.object_blend.is_some() {
        Some("live-blend")
    } else if document.component_incompatible_compound_node(&group.id) {
        Some("compound")
    } else if component_nodes.contains(group.id.as_str()) {
        Some("component")
    } else if group.clip.is_some() {
        Some("clip-group")
    } else if group.frame.is_some() {
        Some("layout-frame")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn scene() -> Document {
        let mut doc = Document::new(120, 80).unwrap();
        let mut changes = ["left", "near", "far", "locked", "right"]
            .into_iter()
            .enumerate()
            .map(|(i, id)| {
                json!({"op":"create","kind":"rectangle","id":id,"x":i*20,"y":8,
                "width":12,"height":15,"fill":if i==4 {"#ddd"} else {"#111"},"locked":id=="locked"})
            })
            .collect::<Vec<_>>();
        // The editor refuses creating groups from locked leaves, so lock the
        // member after authoring the stable nested hierarchy.
        changes[3]["locked"] = json!(false);
        changes.extend([
            json!({"op":"group","id":"inner","members":["near","far"]}),
            json!({"op":"group","id":"outer","members":["inner","locked"]}),
            json!({"op":"set","id":"locked","locked":true}),
        ]);
        doc.edit(&changes).unwrap();
        doc
    }

    #[test]
    fn expanded_ordinary_groups_deduplicate_leaves_and_keep_ancestry_and_protection() {
        let mut doc = scene();
        let before = serde_json::to_value(&doc.groups).unwrap();
        let request = json!({"op":"edit_draw_colors","edit":{"ids":["right","outer","near","left"],
            "fill":true,"stroke":false,"operation":{"kind":"blend","direction":"horizontal","expand_groups":true}}});
        let review = doc.preview_edit(request.clone()).unwrap();
        assert_eq!(review["changed_paints"], 2);
        assert_eq!(review["expanded_groups"][0]["id"], "outer");
        assert_eq!(review["expanded_groups"][1]["id"], "inner");
        assert_eq!(review["expanded_groups"][1]["requested"], false);
        assert_eq!(
            review["blend"]["ordered"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["left", "near", "far", "right"]
        );
        assert_eq!(
            review["rows"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| r["id"] == "near")
                .count(),
            1
        );
        doc.edit(&[request]).unwrap();
        assert_eq!(serde_json::to_value(&doc.groups).unwrap(), before);
        assert_eq!(doc.layers[doc.layer_index("near").unwrap()].fill, "#555555");
        assert_eq!(doc.layers[doc.layer_index("far").unwrap()].fill, "#999999");
        assert_eq!(doc.layers[doc.layer_index("locked").unwrap()].fill, "#111");
    }

    #[test]
    fn default_does_not_expand_and_hidden_subtree_is_not_walked() {
        let mut doc = scene();
        let mut request = json!({"op":"edit_draw_colors","edit":{"ids":["left","outer","right"],
            "fill":true,"stroke":false,"operation":{"kind":"blend","direction":"front-to-back"}}});
        let default = doc.preview_edit(request.clone()).unwrap();
        assert!(default.get("expanded_groups").is_none());
        assert_eq!(default["rows"][1]["status"], "group");
        doc.groups
            .iter_mut()
            .find(|group| group.id == "inner")
            .unwrap()
            .visible = false;
        request["edit"]["operation"]["expand_groups"] = json!(true);
        let refused = doc.preview_edit(request).unwrap();
        assert_eq!(refused["changed_paints"], 0);
        assert_eq!(refused["expanded_groups"][1]["status"], "hidden-group");
        assert_eq!(refused["rows"].as_array().unwrap().len(), 3);
        assert!(
            refused["blend"]["reason"]
                .as_str()
                .unwrap()
                .contains("at least three")
        );
    }
}
