use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    Document, draw_similar,
    groups::{Hierarchy, Node},
    valid_layer_id,
};

const MAX_SETS: usize = 32;
const MAX_MEMBERS: usize = 64;
const MAX_NAME: usize = 80;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(transparent)]
pub(super) struct Library(BTreeMap<String, Vec<Member>>);

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Member {
    id: String,
    kind: Kind,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    missing: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Layer,
    Group,
}

impl Kind {
    fn of(node: &Node) -> Self {
        match node {
            Node::Layer(_) => Self::Layer,
            Node::Group(_) => Self::Group,
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Edit {
    Save { name: String, ids: Vec<String> },
    Rename { name: String, to: String },
    Delete { name: String },
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.trim() != name
        || name.chars().count() > MAX_NAME
        || name.chars().any(char::is_control)
    {
        return Err(format!(
            "Use a selection set name of 1–{MAX_NAME} characters with no surrounding whitespace or control characters"
        ));
    }
    Ok(())
}

impl Library {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn mentions_layer(&self, id: &str) -> bool {
        self.0
            .values()
            .flatten()
            .any(|member| member.kind == Kind::Layer && member.id == id && !member.missing)
    }

    fn validate(&self, tree: &Hierarchy<'_>) -> Result<(), String> {
        if self.0.len() > MAX_SETS {
            return Err(format!(
                "Draw projects support up to {MAX_SETS} selection sets"
            ));
        }
        for (name, members) in &self.0 {
            validate_name(name)?;
            if !(1..=MAX_MEMBERS).contains(&members.len()) {
                return Err(format!("A selection set needs 1–{MAX_MEMBERS} members"));
            }
            let mut seen = BTreeSet::new();
            for member in members {
                if !valid_layer_id(&member.id) || !seen.insert(&member.id) {
                    return Err("A selection set needs distinct valid object IDs".into());
                }
                if !member.missing
                    && tree.nodes.get(member.id.as_str()).map(Kind::of) != Some(member.kind)
                {
                    return Err(format!(
                        "Live selection set member {:?} is absent or has changed kind",
                        member.id
                    ));
                }
            }
        }
        Ok(())
    }
}

fn eligibility(
    document: &Document,
    tree: &Hierarchy<'_>,
    id: &str,
    node: &Node,
) -> Option<&'static str> {
    match *node {
        Node::Layer(index) => {
            let layer = &document.layers[index];
            if let Some(reason) = draw_similar::private_layer(document, tree, layer)
                .or_else(|| draw_similar::ineligible_layer(document, tree, layer))
            {
                return Some(reason);
            }
        }
        Node::Group(index) => {
            if !document.groups[index].visible {
                return Some("hidden");
            }
            if document.component_incompatible_compound_node(id) {
                return Some("compound");
            }
        }
    }
    let mut child = id;
    while let Some(&index) = tree.parents.get(child) {
        let group = &document.groups[index];
        if !group.visible {
            return Some("hidden_ancestor");
        }
        if group.object_blend.is_some() {
            return Some("blend_member");
        }
        child = &group.id;
    }
    None
}

impl Document {
    pub(super) fn validate_draw_selection_sets(&self) -> Result<(), String> {
        if self.draw_selection_sets.is_empty() {
            return Ok(());
        }
        self.draw_selection_sets.validate(&Hierarchy::new(self)?)
    }

    // Record disappearances at each edit boundary, including within a batch. A
    // replacement with a recycled ID never clears an existing missing marker.
    pub(super) fn reconcile_draw_selection_sets(&mut self) {
        if self.draw_selection_sets.is_empty() {
            return;
        }
        let current: BTreeMap<_, _> = self
            .layers
            .iter()
            .map(|item| (item.id.as_str(), Kind::Layer))
            .chain(
                self.groups
                    .iter()
                    .map(|item| (item.id.as_str(), Kind::Group)),
            )
            .collect();
        let absent = |member: &Member| {
            !member.missing && current.get(member.id.as_str()).copied() != Some(member.kind)
        };
        if self.draw_selection_sets.0.values().flatten().any(absent) {
            for member in Arc::make_mut(&mut self.draw_selection_sets)
                .0
                .values_mut()
                .flatten()
            {
                member.missing |= absent(member);
            }
        }
    }

    pub(super) fn edit_draw_selection_sets(&mut self, edit: Edit) -> Result<(), String> {
        let sets = &self.draw_selection_sets.0;
        match edit {
            Edit::Save { name, ids } => {
                validate_name(&name)?;
                if sets.contains_key(&name) {
                    return Err("That selection set name already exists".into());
                }
                if sets.len() == MAX_SETS || !(1..=MAX_MEMBERS).contains(&ids.len()) {
                    return Err(format!(
                        "Save 1–{MAX_MEMBERS} objects in each of up to {MAX_SETS} sets"
                    ));
                }
                let tree = Hierarchy::new(self)?;
                let mut seen = BTreeSet::new();
                let mut members = Vec::with_capacity(ids.len());
                for id in &ids {
                    if !seen.insert(id) {
                        return Err("Choose each object once".into());
                    }
                    let node = tree
                        .nodes
                        .get(id.as_str())
                        .ok_or_else(|| format!("Unknown Draw object {id:?}"))?;
                    if let Some(reason) = eligibility(self, &tree, id, node) {
                        return Err(format!(
                            "Draw object {id:?} cannot be saved in a set ({reason})"
                        ));
                    }
                    members.push(Member {
                        id: id.clone(),
                        kind: Kind::of(node),
                        missing: false,
                    });
                }
                Arc::make_mut(&mut self.draw_selection_sets)
                    .0
                    .insert(name, members);
            }
            Edit::Rename { name, to } => {
                validate_name(&to)?;
                if sets.contains_key(&to) {
                    return Err("That selection set name already exists".into());
                }
                let sets = &mut Arc::make_mut(&mut self.draw_selection_sets).0;
                let members = sets.remove(&name).ok_or("Unknown Draw selection set")?;
                sets.insert(to, members);
            }
            Edit::Delete { name } => {
                Arc::make_mut(&mut self.draw_selection_sets)
                    .0
                    .remove(&name)
                    .ok_or("Unknown Draw selection set")?;
            }
        }
        Ok(())
    }

    pub(super) fn read_draw_selection_sets(&self, name: Option<&str>) -> Result<Value, String> {
        let sets = &self.draw_selection_sets.0;
        let Some(name) = name else {
            let sets = sets
                .iter()
                .map(|(name, members)| {
                    json!({
                        "name":name, "members":members, "count":members.len(),
                    })
                })
                .collect::<Vec<_>>();
            return Ok(json!({"sets":sets}));
        };
        let members = sets.get(name).ok_or("Unknown Draw selection set")?;
        let tree = Hierarchy::new(self)?;
        let mut ids = Vec::new();
        let mut skipped = Vec::new();
        for member in members {
            let reason = match tree.nodes.get(member.id.as_str()) {
                Some(node) if !member.missing && Kind::of(node) == member.kind => {
                    eligibility(self, &tree, &member.id, node)
                }
                _ => Some("missing"),
            };
            if let Some(reason) = reason {
                skipped.push(json!({"id":member.id,"reason":reason}));
            } else {
                ids.push(&member.id);
            }
        }
        Ok(
            json!({"name":name,"ids":ids,"skipped":skipped,"count":ids.len(),"saved_count":members.len()}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(id: &str) -> Value {
        json!({"op":"create","id":id,"kind":"rectangle","x":2,"y":4,"width":10,"height":12})
    }

    fn save(name: &str, ids: &[&str]) -> Value {
        json!({"op":"draw_selection_set","edit":{"action":"save","name":name,"ids":ids}})
    }

    #[test]
    fn save_order_metadata_and_tombstones_round_trip() {
        let mut doc = Document::new(100, 80).unwrap();
        doc.edit(&[
            rect("a"),
            rect("b"),
            rect("c"),
            save("Trim marks", &["b", "a", "c"]),
        ])
        .unwrap();
        doc.edit(&[
            json!({"op":"set","id":"b","name":"New label"}),
            json!({"op":"set","id":"a","locked":true}),
            json!({"op":"delete","id":"c"}),
            rect("c"),
        ])
        .unwrap();
        let bytes = serde_json::to_vec(&doc).unwrap();
        let doc: Document = serde_json::from_slice(&bytes).unwrap();
        let result = doc.read_draw_selection_sets(Some("Trim marks")).unwrap();
        assert_eq!(result["ids"], json!(["b"]));
        assert_eq!(
            result["skipped"],
            json!([{"id":"a","reason":"locked"},{"id":"c","reason":"missing"}])
        );
    }

    #[test]
    fn hidden_group_is_skipped_and_ungroup_does_not_rebind() {
        let mut doc = Document::new(100, 80).unwrap();
        doc.edit(&[
            rect("a"),
            rect("b"),
            json!({"op":"group","id":"pair","members":["a","b"]}),
            save("Review", &["pair", "a"]),
        ])
        .unwrap();
        assert!(doc.edit(&[save("Review", &["b"])]).is_err());
        doc.edit(&[json!({"op":"set","id":"pair","visible":false})])
            .unwrap();
        let result = doc.read_draw_selection_sets(Some("Review")).unwrap();
        assert_eq!(result["ids"], json!([]));
        assert_eq!(
            result["skipped"],
            json!([{"id":"pair","reason":"hidden"},{"id":"a","reason":"hidden_ancestor"}])
        );
        doc.edit(&[
            json!({"op":"set","id":"pair","visible":true}),
            json!({"op":"ungroup","id":"pair"}),
            rect("pair"),
        ])
        .unwrap();
        let result = doc.read_draw_selection_sets(Some("Review")).unwrap();
        assert_eq!(result["ids"], json!(["a"]));
        assert_eq!(result["skipped"], json!([{"id":"pair","reason":"missing"}]));
    }

    #[test]
    fn invalid_sets_and_failed_mutations_leave_document_unchanged() {
        let mut doc = Document::new(100, 80).unwrap();
        doc.edit(&[rect("a"), save("First", &["a"])]).unwrap();
        let before = serde_json::to_vec(&doc).unwrap();
        for bad in [
            save("Bad", &[]),
            save("Bad", &["a", "a"]),
            save("Bad", &["missing"]),
            save(" trailing ", &["a"]),
            save("Too many", &["a"; 65]),
            json!({"op":"draw_selection_set","edit":{"action":"rename","name":"First","to":"First"}}),
        ] {
            assert!(doc.edit(&[bad]).is_err());
            assert_eq!(serde_json::to_vec(&doc).unwrap(), before);
        }
        let mut tampered = serde_json::to_value(&doc).unwrap();
        tampered["draw_selection_sets"]["First"][0]["id"] = json!("missing");
        assert!(serde_json::from_value::<Document>(tampered).is_err());
    }
}
