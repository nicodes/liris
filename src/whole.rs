//! One ID is one object. A shape that holds content is its outline and a clipped group. Its ID
//! stands for both, except in commands that change the paint, the points or the size.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use super::{
    Change, Document, Matrix,
    batch::Step,
    bounds::node_extent,
    draw_appearance::effects::LiveEffect,
    groups::{Group, Hierarchy, Node},
    presentation::Blend,
    timeline::{expression::ExpressionEdit, motion_scene::MotionEdit},
};

/// The end of the name of the group that holds the content of a shape.
const INSIDE: &str = "-inside";

/// The name of the group for the content of a shape. `used` knows the names that are taken.
pub(crate) fn content_name(shape: &str, used: impl Fn(&str) -> bool) -> String {
    free_name(format!("{shape}{INSIDE}"), used)
}

fn free_name(name: String, used: impl Fn(&str) -> bool) -> String {
    let mut free = name.clone();
    let mut suffix = 2;
    while used(&free) {
        free = format!("{name}-{suffix}");
        suffix += 1;
    }
    free
}

impl Group {
    /// The shape whose content this group holds. A group that somebody clipped by hand has a
    /// name of its own, and its mask stays a separate object.
    pub(crate) fn outline(&self) -> Option<&str> {
        let shape = self.clip.as_deref()?;
        let end = self.id.strip_prefix(shape)?.strip_prefix(INSIDE)?;
        let number = end.strip_prefix('-').unwrap_or_default();
        (end.is_empty() || !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()))
            .then_some(shape)
    }
}

impl Change {
    /// Names the whole object where a command places, copies, removes or shows it. Commands for
    /// paint, points and size keep the ID of the outline.
    pub(crate) fn name_whole_objects(&mut self, document: &Document) {
        let whole = |id: &mut String| {
            if let Some(index) = document.content_group(id) {
                id.clone_from(&document.groups[index].id);
            }
        };
        match self {
            Self::Transform { id, .. }
            | Self::Delete { id }
            | Self::Ungroup { id }
            | Self::Unclip { id }
            | Self::ClearFrameItem { id }
            | Self::SetFrameItem(super::frame::SetFrameItem { id, .. })
            | Self::FitBoard {
                target: Some(id), ..
            } => whole(id),
            Self::Group { members, .. } => members.iter_mut().for_each(whole),
            Self::Align(options) | Self::Distribute(options) => {
                options
                    .ids
                    .iter_mut()
                    .chain(&mut options.key)
                    .for_each(whole);
            }
            Self::EditExpression {
                edit:
                    ExpressionEdit::Set { layer, .. }
                    | ExpressionEdit::Remove { layer, .. }
                    | ExpressionEdit::Blur { layer, .. },
            } => whole(layer),
            Self::EditMotion { edit } => match edit {
                MotionEdit::SetMatte { layer, matte } => {
                    whole(layer);
                    if let Some(matte) = matte {
                        whole(&mut matte.source);
                    }
                }
                MotionEdit::SetMaskKey { layer, .. }
                | MotionEdit::SetMaskStack { layer, .. }
                | MotionEdit::SetDepthKey { layer, .. }
                | MotionEdit::ClearLayer { layer }
                | MotionEdit::RemoveKey {
                    layer: Some(layer), ..
                } => whole(layer),
                _ => {}
            },
            _ => {}
        }
    }
}

impl Document {
    /// The group with the content of a shape.
    pub(crate) fn content_group(&self, shape: &str) -> Option<usize> {
        self.groups
            .iter()
            .position(|group| group.outline() == Some(shape))
    }

    /// The ID of the node that is the whole object: the group of a shape with content, or the
    /// layer or group itself.
    pub(crate) fn whole_id<'a>(&'a self, id: &'a str) -> &'a str {
        self.content_group(id)
            .map_or(id, |index| self.groups[index].id.as_str())
    }

    /// The group with the content of a shape, as its ID.
    pub fn content_group_id(&self, shape: &str) -> Option<&str> {
        self.content_group(shape)
            .map(|index| self.groups[index].id.as_str())
    }

    /// Names the shape in an error about the group with its content, because the group has a name
    /// that Liris gave. An operation that names the group itself keeps that name.
    pub(crate) fn name_shape(&self, error: String, step: &Step) -> String {
        self.groups
            .iter()
            .filter(|group| step.own().all(|id| id != group.id))
            .find_map(|group| {
                let rest = error.strip_prefix(&format!("group {:?}", group.id))?;
                Some(format!("layer {:?}{rest}", group.outline()?))
            })
            .unwrap_or(error)
    }

    /// The list that has the live effects of an object. Effects see the whole silhouette, so the
    /// group of a shape with content has them.
    pub(crate) fn effect_owner<'a>(&'a self, id: &'a str) -> &'a str {
        let own = |effects: &[LiveEffect]| !effects.is_empty();
        if self
            .layers
            .iter()
            .any(|layer| layer.id == id && own(&layer.effects))
        {
            return id;
        }
        self.whole_id(id)
    }

    /// A node and everything in it, each group before its members.
    fn subtree<'a>(&'a self, tree: &Hierarchy<'a>, id: &'a str, nodes: &mut Vec<&'a str>) {
        nodes.push(id);
        if let Node::Group(index) = tree.nodes[id] {
            for member in &self.groups[index].members {
                self.subtree(tree, member, nodes);
            }
        }
    }

    /// Refuses to add or remove a member where a blend or a compound owns the list of members.
    pub(crate) fn require_free_member(&self, tree: &Hierarchy<'_>, id: &str) -> Result<(), String> {
        let parent = tree.parents.get(id).map(|&index| &self.groups[index]);
        let managed = |group: &Group| {
            group.object_blend.is_some() || self.component_incompatible_compound_node(&group.id)
        };
        if parent.is_some_and(managed)
            || !self.compounds.contains_key(id) && self.component_incompatible_compound_node(id)
        {
            return Err(format!(
                "{id:?} is managed by a blend or a compound; release it first"
            ));
        }
        Ok(())
    }

    /// Moves the top left corner of a layer or a group. The content of a shape moves with it.
    pub(crate) fn move_object(&mut self, id: &str, x: f64, y: f64) -> Result<(), String> {
        let tree = Hierarchy::new(self)?;
        tree.unlocked(self, self.whole_id(id))?;
        let shift = match tree.nodes[id] {
            Node::Group(index) => {
                let bent = self.with_bent_groups()?;
                let drawn = bent.as_ref().unwrap_or(self);
                let place = node_extent(
                    drawn,
                    &Hierarchy::new(drawn)?,
                    Node::Group(index),
                    Matrix::IDENTITY,
                )?;
                let [left, top] = place.min;
                if ![left, top].into_iter().all(f64::is_finite) {
                    return Err(format!("group {id:?} has no artwork to move"));
                }
                let shift = Matrix([1.0, 0.0, 0.0, 1.0, x - left, y - top]);
                return self.transform_node(Node::Group(index), shift);
            }
            Node::Layer(index) => {
                let layer = &self.layers[index];
                let [a, b, c, d, ..] = layer.transform.unwrap_or(Matrix::IDENTITY).0;
                let (right, down) = (x - layer.x, y - layer.y);
                Matrix([
                    1.0,
                    0.0,
                    0.0,
                    1.0,
                    a * right + c * down,
                    b * right + d * down,
                ])
            }
        };
        let content = self.content_nodes(&tree, id);
        let index = self.layer_index(id)?;
        let layer = &mut self.layers[index];
        layer.x = x;
        layer.y = y;
        layer.validate()?;
        content
            .into_iter()
            .try_for_each(|node| self.transform_node(node, shift))
    }

    /// The objects in a shape, without its outline.
    fn content_nodes(&self, tree: &Hierarchy<'_>, shape: &str) -> Vec<Node> {
        self.content_group(shape).map_or_else(Vec::new, |index| {
            self.groups[index]
                .members
                .iter()
                .filter(|member| *member != shape)
                .map(|member| tree.nodes[member.as_str()])
                .collect()
        })
    }

    /// Opacity, blend and visibility of a shape with content belong to its group. An older
    /// project can have them on the outline, so the outline gets the neutral value.
    pub(crate) fn set_content_presentation(
        &mut self,
        shape: &str,
        blend: &mut Option<Blend>,
        opacity: &mut Option<f64>,
        visible: &mut Option<bool>,
    ) -> Result<(), String> {
        if blend.is_none() && opacity.is_none() && visible.is_none() {
            return Ok(());
        }
        let Some(index) = self.content_group(shape) else {
            return Ok(());
        };
        self.set_group_presentation(index, None, *blend, *opacity, *visible)?;
        *blend = blend.map(|_| Blend::Normal);
        *opacity = opacity.map(|_| 1.0);
        *visible = visible.map(|_| true);
        Ok(())
    }

    /// Deletes a layer or a group with everything in it, at any depth.
    pub(crate) fn delete_object(&mut self, id: &str) -> Result<(), String> {
        let tree = Hierarchy::new(self)?;
        tree.unlocked(self, id)?;
        self.require_free_member(&tree, id)?;
        let mut nodes = Vec::new();
        self.subtree(&tree, id, &mut nodes);
        for node in &nodes {
            if self.motion_controlled_layer(node) {
                return Err(format!(
                    "Detach the layer {node:?} from its motion controller before deleting it."
                ));
            }
            if self.has_linked_audio(node) {
                return Err(format!("layer {node:?} has linked audio; unlink it first"));
            }
        }
        let nodes: BTreeSet<String> = nodes.into_iter().map(str::to_owned).collect();
        self.layers.retain(|layer| !nodes.contains(&layer.id));
        self.groups.retain(|group| !nodes.contains(&group.id));
        nodes.iter().for_each(|node| self.forget(node));
        self.leave_parent(id);
        Ok(())
    }

    /// Takes an ID out of its group. A group without members goes too.
    pub(crate) fn leave_parent(&mut self, id: &str) {
        let mut gone = id.to_owned();
        while let Some(index) = self
            .groups
            .iter()
            .position(|group| group.members.contains(&gone))
        {
            let group = &mut self.groups[index];
            group.members.retain(|member| *member != gone);
            group.frame_items.remove(&gone);
            if group.clip.as_ref() == Some(&gone) {
                group.clip = None;
            }
            if !group.members.is_empty() {
                return;
            }
            gone = self.groups.remove(index).id;
            self.forget(&gone);
        }
    }

    /// Removes a group without members, and each parent that is empty without it.
    pub(crate) fn drop_group(&mut self, id: &str) {
        self.groups.retain(|group| group.id != id);
        self.forget(id);
        self.leave_parent(id);
    }

    /// Removes what the document keeps for an ID outside of its layer or group.
    fn forget(&mut self, id: &str) {
        if self.expressions.contains_key(id) {
            Arc::make_mut(&mut self.expressions).remove(id);
        }
        self.compounds.remove(id);
        self.forget_motion(id);
        self.remove_draw_attachment(id);
        self.interactions.retain(|interaction| interaction.id != id);
        if self.selection.as_deref() == Some(id) {
            self.selection = None;
        }
    }

    /// Copies a layer or a group with everything in it, to the front of the same group. A member
    /// `cup-shade` of `cup` becomes `mug-shade` in the copy `mug`, and `dot` becomes `mug-dot`.
    pub(crate) fn duplicate_object(&mut self, id: &str, new_id: &str) -> Result<(), String> {
        let tree = Hierarchy::new(self)?;
        // The internal name of a content group stands for its shape.
        let (id, new_id) = match tree.nodes.get(id) {
            Some(Node::Group(index)) => match self.groups[*index].outline() {
                Some(shape) => (shape, new_id.strip_suffix(INSIDE).unwrap_or(new_id)),
                None => (id, new_id),
            },
            _ => (id, new_id),
        };
        let root = self.whole_id(id);
        tree.unlocked(self, root)?;
        self.require_free_member(&tree, root)?;
        self.guard_component_duplicate(root)?;
        self.guard_compound_duplicate(root)?;
        let mut nodes = Vec::new();
        self.subtree(&tree, root, &mut nodes);

        let mut names = BTreeMap::new();
        let mut taken: BTreeSet<String> = tree.nodes.keys().map(|&id| id.to_owned()).collect();
        if !taken.insert(new_id.to_owned()) {
            return Err(format!("duplicate layer or group ID {new_id:?}"));
        }
        names.insert(id, new_id.to_owned());
        // A layer first: the name of a content group follows its shape.
        let (groups, layers): (Vec<&str>, Vec<&str>) = nodes
            .iter()
            .partition(|node| matches!(tree.nodes[**node], Node::Group(_)));
        for node in layers.into_iter().chain(groups) {
            if names.contains_key(node) {
                continue;
            }
            let used = |name: &str| taken.contains(name);
            let shape = match tree.nodes[node] {
                Node::Group(index) => self.groups[index].outline(),
                Node::Layer(_) => None,
            };
            let name = match shape {
                Some(shape) => content_name(&names[shape], used),
                None => {
                    let own = node
                        .strip_prefix(id)
                        .filter(|rest| rest.starts_with(['-', '_', '.']));
                    free_name(
                        own.map_or_else(
                            || format!("{new_id}-{node}"),
                            |rest| format!("{new_id}{rest}"),
                        ),
                        used,
                    )
                }
            };
            taken.insert(name.clone());
            names.insert(node, name);
        }

        let mut layers = Vec::new();
        let mut groups = Vec::new();
        for &node in &nodes {
            match tree.nodes[node] {
                Node::Layer(index) => {
                    let mut layer = self.layers[index].clone();
                    layer.id.clone_from(&names[node]);
                    layer.validate()?;
                    layers.push(layer);
                }
                Node::Group(index) => {
                    let mut group = self.groups[index].clone();
                    if group.object_blend.is_some() {
                        return Err(format!(
                            "expand or release the blend {node:?} before you duplicate it"
                        ));
                    }
                    group.id.clone_from(&names[node]);
                    for member in group.members.iter_mut().chain(&mut group.clip) {
                        *member = names[member.as_str()].clone();
                    }
                    group.frame_items = group
                        .frame_items
                        .into_iter()
                        .map(|(member, rule)| (names[member.as_str()].clone(), rule))
                        .collect();
                    groups.push(group);
                }
            }
        }
        let copy = names[root].clone();
        let names: Vec<(String, String)> = names
            .into_iter()
            .map(|(old, new)| (old.to_owned(), new))
            .collect();
        let mut roots: Vec<String> = tree.roots(self)?.into_iter().map(str::to_owned).collect();
        let (root, parent) = (root.to_owned(), tree.parents.get(root).copied());
        match parent {
            Some(parent) => {
                let parent = &mut self.groups[parent];
                parent.members.push(copy.clone());
                if let Some(rule) = parent.frame_items.get(&root).cloned() {
                    parent.frame_items.insert(copy, rule);
                }
            }
            None => roots.push(copy),
        }
        self.layers.extend(layers);
        self.groups.extend(groups);
        for (old, new) in &names {
            self.copy_linked_level_state(old, new);
            self.copy_motion_controller_link(old, new);
        }
        self.reorder_leaves(&roots)
    }

    /// The new ID of each object in a copy that `duplicate` made, by the ID of its original.
    pub fn copied_ids(&self, id: &str, new_id: &str) -> Result<BTreeMap<String, String>, String> {
        let tree = Hierarchy::new(self)?;
        let list = |id: &str| -> Vec<String> {
            let mut nodes = Vec::new();
            if let Some((&id, _)) = tree.nodes.get_key_value(self.whole_id(id)) {
                self.subtree(&tree, id, &mut nodes);
            }
            nodes.into_iter().map(str::to_owned).collect()
        };
        Ok(list(self.resolve_selection(id)?)
            .into_iter()
            .zip(list(new_id))
            .collect())
    }

    /// Keys belong to the outline of a shape. In each frame its content follows them.
    pub(crate) fn carry_content(&self, frame: &mut Self) -> Result<(), String> {
        if self.groups.iter().all(|group| group.outline().is_none()) {
            return Ok(());
        }
        let tree = Hierarchy::new(self)?;
        for (index, group) in self.groups.iter().enumerate() {
            let Some(shape) = group.outline() else {
                continue;
            };
            let Node::Layer(outline) = tree.nodes[shape] else {
                continue;
            };
            let place = |layer: &super::Layer| {
                layer
                    .transform
                    .unwrap_or(Matrix::IDENTITY)
                    .compose(Matrix([1.0, 0.0, 0.0, 1.0, layer.x, layer.y]))
            };
            let saved = &self.layers[outline];
            let (before, after) = (place(saved)?, place(&frame.layers[outline])?);
            if before != after {
                let shift = after
                    .compose(before.inverse()?)
                    .map_err(|error| format!("content of {shape:?}: {error}"))?;
                for node in self.content_nodes(&tree, shape) {
                    frame.transform_node(node, shift)?;
                }
            }
            if saved.keyframes.iter().any(|key| key.opacity.is_some()) {
                let opacity = std::mem::replace(&mut frame.layers[outline].opacity, 1.0);
                if group.keyframes.iter().all(|key| key.opacity.is_none()) {
                    frame.groups[index].opacity = opacity;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn bar(id: &str, x: u32, fill: &str) -> Value {
        json!({"op":"create","kind":"rectangle","id":id,"x":x,"y":0,"width":20,"height":40,"fill":fill})
    }

    /// A red cup with a blue shade in it that is larger than the cup.
    fn cup() -> Document {
        let mut document = Document::new(200, 100).unwrap();
        let mut shade = bar("shade", 10, "#0000ff");
        shade["width"] = json!(80);
        shade["inside"] = json!("cup");
        document
            .edit(&[
                bar("back", 180, "#cccccc"),
                bar("cup", 0, "#ff0000"),
                shade,
                bar("front", 150, "#00ff00"),
            ])
            .unwrap();
        document
    }

    fn colors(document: &Document, places: &[u32]) -> String {
        let png = document.render_png(None, 1, None).unwrap();
        named(&png, places)
    }

    fn named(png: &[u8], places: &[u32]) -> String {
        let image = resvg::tiny_skia::Pixmap::decode_png(png).unwrap();
        places
            .iter()
            .map(|x| {
                let pixel = image.pixel(*x, 20).unwrap();
                match (pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()) {
                    (255, 0, 0, 255) => 'R',
                    (0, 0, 255, 255) => 'B',
                    (0, 255, 0, 255) => 'G',
                    (_, _, _, 0) => '.',
                    _ => '?',
                }
            })
            .collect()
    }

    fn ids(document: &Document) -> Vec<String> {
        document
            .layers
            .iter()
            .map(|layer| layer.id.clone())
            .collect()
    }

    #[test]
    fn the_id_of_a_shape_moves_the_shape_and_its_content() {
        for (change, left) in [
            (json!({"op":"move","id":"cup","x":60,"y":0}), 60),
            (
                json!({"op":"transform","id":"cup","matrix":[1,0,0,1,60,0]}),
                60,
            ),
            (
                json!({"op":"align","ids":["cup"],"horizontal":"center","board":"main"}),
                90,
            ),
        ] {
            let mut document = cup();
            assert_eq!(colors(&document, &[5, 15, 25]), "RB.");
            document.edit(std::slice::from_ref(&change)).unwrap();
            assert_eq!(
                colors(&document, &[5, 15, left + 5, left + 15, left + 25]),
                "..RB.",
                "{change}"
            );
            assert_eq!(document.bounds("cup").unwrap().x, f64::from(left));
        }
        // A move to the same place changes nothing, also in a turned shape.
        let mut document = cup();
        let step = json!({"op":"move","id":"cup","x":60,"y":0});
        document
            .edit(&[
                json!({"op":"transform","id":"cup","matrix":[0,1,-1,0,60,0]}),
                step.clone(),
            ])
            .unwrap();
        let once = document.inspect();
        document.edit(&[step]).unwrap();
        assert_eq!(document.inspect(), once);
    }

    #[test]
    fn opacity_and_visibility_belong_to_the_whole_shape() {
        let mut document = cup();
        document
            .edit(&[json!({"op":"set","id":"cup","visible":false})])
            .unwrap();
        assert_eq!(colors(&document, &[5, 15]), "..");
        document
            .edit(&[json!({"op":"set","id":"cup","visible":true,"opacity":0.5,"fill":"#ff0000"})])
            .unwrap();
        assert_eq!(colors(&document, &[5, 15]), "??");
        assert_eq!(document.inspect()["groups"][0]["opacity"], 0.5);

        // A shape that is half transparent stays so when it gets content.
        let mut document = Document::new(200, 100).unwrap();
        let mut glass = bar("glass", 0, "#ff0000");
        glass["opacity"] = json!(0.5);
        let mut drop = bar("drop", 10, "#0000ff");
        drop["inside"] = json!("glass");
        document.edit(&[glass, drop]).unwrap();
        assert_eq!(colors(&document, &[5, 15]), "??");
        assert_eq!(document.inspect()["layers"][0]["opacity"], 1.0);
    }

    #[test]
    fn content_follows_the_keys_of_its_shape() {
        let mut document = cup();
        document
            .edit(&[
                json!({"op":"set_timeline","fps":10,"frames":11}),
                json!({"op":"set_key","id":"cup","frame":0,"x":0,"opacity":1}),
                json!({"op":"set_key","id":"cup","frame":10,"x":100,"opacity":0}),
            ])
            .unwrap();
        let frame = |frame| {
            let picture = document.at_frame(frame).unwrap();
            colors(&picture, &[5, 15, 55, 65, 75])
        };
        assert_eq!(frame(0), "RB...");
        assert_eq!(frame(5), "..??.");
        assert_eq!(frame(10), ".....");
    }

    #[test]
    fn a_group_takes_a_shape_with_content_and_a_single_member() {
        let mut document = cup();
        document
            .edit(&[
                json!({"op":"group","id":"kitchen","members":["cup","front"]}),
                json!({"op":"group","id":"alone","members":["back"]}),
                json!({"op":"group","id":"again","members":["alone"]}),
                json!({"op":"transform","id":"kitchen","matrix":[1,0,0,1,20,0]}),
            ])
            .unwrap();
        assert_eq!(colors(&document, &[5, 25, 35, 45, 175]), ".RB.G");
        let error = document
            .edit(&[json!({"op":"group","id":"mixed","members":["shade","back"]})])
            .unwrap_err();
        assert!(
            error.contains(r#""shade" is in the group "cup-inside""#)
                && error.contains(r#""back" is in the group "alone""#),
            "{error}"
        );
        for members in [json!([]), json!(["back", "back"])] {
            document
                .edit(&[json!({"op":"group","id":"no","members":members})])
                .unwrap_err();
        }
    }

    #[test]
    fn delete_takes_layers_and_groups_at_any_depth() {
        let mut document = cup();
        document
            .edit(&[
                json!({"op":"group","id":"kitchen","members":["cup","front"]}),
                json!({"op":"group","id":"outer","members":["kitchen"]}),
                json!({"op":"delete","id":"shade"}),
            ])
            .unwrap();
        assert_eq!(colors(&document, &[5, 15, 155]), "RRG");
        document.edit(&[json!({"op":"delete","id":"cup"})]).unwrap();
        assert_eq!(ids(&document), ["back", "front"]);
        document
            .edit(&[json!({"op":"delete","id":"front"})])
            .unwrap();
        assert!(document.groups.is_empty(), "empty groups go");

        let mut document = cup();
        document
            .edit(&[
                json!({"op":"group","id":"kitchen","members":["cup","front"]}),
                json!({"op":"select","id":"shade"}),
                json!({"op":"delete","id":"kitchen"}),
            ])
            .unwrap();
        assert_eq!(ids(&document), ["back"]);
        assert_eq!(document.inspect()["selection"], Value::Null);
        // Without its mask, a clipped group shows all of its artwork.
        document
            .edit(&[
                bar("window", 0, "none"),
                json!({"op":"group","id":"view","members":["back","window"]}),
                json!({"op":"clip","id":"view","mask":"window"}),
                json!({"op":"move","id":"window","x":4,"y":0}),
                json!({"op":"delete","id":"window"}),
            ])
            .unwrap();
        assert_eq!(document.inspect()["groups"][0]["clip"], Value::Null);
    }

    #[test]
    fn a_copy_has_everything_in_it_and_names_that_follow_the_new_id() {
        let mut document = cup();
        document
            .edit(&[
                json!({"op":"create","kind":"ellipse","id":"cup-shine","x":2,"y":2,"width":4,"height":4,"fill":"#ffffff","inside":"cup"}),
                json!({"op":"duplicate","id":"cup","new_id":"mug","below":"front"}),
                json!({"op":"move","id":"mug","x":100,"y":0}),
            ])
            .unwrap();
        assert_eq!(colors(&document, &[8, 15, 25, 108, 115, 125]), "RB.RB.");
        assert_eq!(
            ids(&document),
            [
                "back",
                "cup",
                "shade",
                "cup-shine",
                "mug",
                "mug-shade",
                "mug-shine",
                "front"
            ]
        );
        assert_eq!(document.content_group_id("mug"), Some("mug-inside"));
        let names = document.copied_ids("cup", "mug").unwrap();
        assert_eq!(names["shade"], "mug-shade");
        assert_eq!(names.len(), 4);

        // A copy of a member stays in its group. A taken name gets a number.
        document
            .edit(&[
                json!({"op":"group","id":"kitchen","members":["cup","front"]}),
                bar("pot-front", 0, "none"),
                json!({"op":"duplicate","id":"kitchen","new_id":"pot"}),
                json!({"op":"duplicate","id":"front","new_id":"side"}),
            ])
            .unwrap();
        assert_eq!(document.content_group_id("pot-cup"), Some("pot-cup-inside"));
        assert!(ids(&document).contains(&"pot-front-2".to_owned()));
        let tree = Hierarchy::new(&document).unwrap();
        assert_eq!(document.groups[tree.parents["side"]].id, "kitchen");
    }

    #[test]
    fn a_mask_that_somebody_clipped_by_hand_stays_a_separate_object() {
        let mut document = Document::new(200, 100).unwrap();
        let mut art = bar("art", 0, "#0000ff");
        art["width"] = json!(200);
        document
            .edit(&[
                art,
                bar("window", 0, "none"),
                json!({"op":"group","id":"view","members":["art","window"]}),
                json!({"op":"clip","id":"view","mask":"window"}),
                json!({"op":"move","id":"window","x":100,"y":0}),
            ])
            .unwrap();
        assert_eq!(colors(&document, &[5, 105]), ".B");
        assert_eq!(document.inspect()["layers"][1]["transform"], Value::Null);
        document
            .edit(&[json!({"op":"move","id":"view","x":20,"y":10})])
            .unwrap();
        let place = document.bounds("view").unwrap();
        assert_eq!((place.x, place.y), (20.0, 10.0));
    }
}
