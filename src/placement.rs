//! Order and containment by name: the place of a layer or group among the other objects.

use serde::Deserialize;

use super::{
    Document, Matrix, Shape,
    bounds::parent_transform,
    groups::{Group, Hierarchy, Node},
    presentation::Blend,
};

/// The operations that add one object and accept a [`Placement`] in the same call.
const ADDING: [(&str, &str); 9] = [
    ("create", "id"),
    ("add_text", "id"),
    ("text_on_path", "id"),
    ("group", "id"),
    ("duplicate", "new_id"),
    ("place_symbol", "id"),
    ("place_composition", "id"),
    ("boolean", "id"),
    ("place_image", "id"),
];
const WORDS: [&str; 4] = ["above", "below", "to", "inside"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum End {
    Front,
    Back,
}

#[derive(Debug, Default)]
pub(crate) struct Placement<'a> {
    pub(crate) index: Option<usize>,
    pub(crate) above: Option<&'a str>,
    pub(crate) below: Option<&'a str>,
    pub(crate) to: Option<End>,
    pub(crate) inside: Option<&'a str>,
}

/// Splits an operation that adds an object and places it into the plain operation and a
/// `reorder` of the new object.
pub(crate) fn split(value: &serde_json::Value) -> Option<[serde_json::Value; 2]> {
    let fields = value.as_object()?;
    let name = fields.get("op")?.as_str()?;
    let (_, id) = ADDING.iter().find(|(op, _)| *op == name)?;
    if !WORDS.iter().any(|word| fields.contains_key(*word)) {
        return None;
    }
    let mut add = fields.clone();
    let mut place = serde_json::Map::new();
    place.insert("op".into(), "reorder".into());
    place.insert("id".into(), fields.get(*id)?.clone());
    for word in WORDS {
        if let Some(target) = add.remove(word) {
            place.insert(word.into(), target);
        }
    }
    Some([add.into(), place.into()])
}

impl Document {
    /// Moves a layer or group to another place in the paint order. It can enter or leave a group
    /// and stays where it is on the page.
    pub(crate) fn place_node(&mut self, id: &str, place: &Placement<'_>) -> Result<(), String> {
        let spots = usize::from(place.index.is_some())
            + usize::from(place.above.is_some())
            + usize::from(place.below.is_some())
            + usize::from(place.to.is_some());
        if spots > 1 || spots == 0 && place.inside.is_none() {
            return Err("give one place: above, below, to or index; or inside".into());
        }
        if place.inside.is_some() && (place.above.is_some() || place.below.is_some()) {
            return Err(
                "above and below already select the group of that object; leave out inside".into(),
            );
        }
        if let Some(target) = place.inside {
            self.open_shape(target)?;
        }
        let hierarchy = Hierarchy::new(self)?;
        hierarchy.unlocked(self, id)?;
        let id = self.whole(&hierarchy, id)?;
        let anchor = match place.above.or(place.below) {
            Some(target) => Some(self.whole(&hierarchy, target)?),
            None => None,
        };
        if anchor.as_deref() == Some(id.as_str()) {
            return Err(format!("{id:?} cannot be placed next to itself"));
        }
        let from = hierarchy.parents.get(id.as_str()).copied();
        let into = match (place.inside, &anchor) {
            (Some("page"), _) if !hierarchy.nodes.contains_key("page") => None,
            (Some(target), _) => Some(match hierarchy.nodes.get(target) {
                Some(Node::Group(index)) => *index,
                Some(Node::Layer(_)) => *hierarchy
                    .parents
                    .get(target)
                    .ok_or("the shape has no group for its content")?,
                None => return Err(format!("unknown layer or group {target:?}")),
            }),
            (None, Some(anchor)) => hierarchy.parents.get(anchor.as_str()).copied(),
            (None, None) => from,
        };
        let mut ancestor = into;
        while let Some(index) = ancestor {
            if self.groups[index].id == id {
                return Err(format!("{id:?} cannot be placed inside itself"));
            }
            ancestor = hierarchy
                .parents
                .get(self.groups[index].id.as_str())
                .copied();
        }
        for group in [from, into].into_iter().flatten() {
            let group = &self.groups[group];
            if group.object_blend.is_some() || self.component_incompatible_compound_node(&group.id)
            {
                return Err(format!(
                    "group {:?} is managed by a blend or a compound; release it first",
                    group.id
                ));
            }
        }
        if from != into {
            if let Some(index) = into {
                hierarchy.unlocked(self, &self.groups[index].id)?;
            }
        }
        let world = |group: Option<usize>| match group {
            Some(index) => {
                let group = &self.groups[index];
                parent_transform(self, &hierarchy, &group.id)?.compose(group.transform)
            }
            None => Ok(Matrix::IDENTITY),
        };
        let (before, after) = (world(from)?, world(into)?);
        let node = hierarchy.nodes[id.as_str()];
        let mut roots: Vec<String> = hierarchy
            .roots(self)?
            .into_iter()
            .map(str::to_owned)
            .collect();
        if before != after {
            self.transform_node(node, after.inverse()?.compose(before)?)?;
        }

        match from {
            Some(index) => {
                self.groups[index].members.retain(|member| *member != id);
                if from != into {
                    self.groups[index].frame_items.remove(&id);
                }
            }
            None => roots.retain(|root| *root != id),
        }
        // The outline of a clipped group stays behind its content.
        let clipped = into.is_some_and(|index| self.groups[index].clip.is_some());
        let first = usize::from(clipped);
        let siblings = match into {
            Some(index) => &mut self.groups[index].members,
            None => &mut roots,
        };
        let beside = || {
            siblings
                .iter()
                .position(|sibling| Some(sibling) == anchor.as_ref())
                .expect("the anchor is in the group")
        };
        let position = if place.above.is_some() {
            beside() + 1
        } else if place.below.is_some() {
            beside()
        } else if let Some(index) = place.index {
            if index > siblings.len() - first {
                return Err(format!(
                    "index {index} is too high; from back to front the other objects are {}",
                    siblings[first..].join(", ")
                ));
            }
            index + first
        } else if place.to == Some(End::Back) {
            first
        } else {
            siblings.len()
        };
        siblings.insert(position.max(first), id);
        // A group without members goes, and so does a parent that is empty without it.
        if let Some(index) = from
            && self.groups[index].members.is_empty()
        {
            let empty = self.groups[index].id.clone();
            self.drop_group(&empty);
            roots.retain(|root| {
                self.layers.iter().any(|layer| layer.id == *root)
                    || self.groups.iter().any(|group| group.id == *root)
            });
        }
        self.reorder_leaves(&roots)
    }

    /// A shape with content is its outline and a clipped group. The name of the shape stands for
    /// both in the order of objects.
    fn whole(&self, hierarchy: &Hierarchy<'_>, id: &str) -> Result<String, String> {
        if !hierarchy.nodes.contains_key(id) {
            return Err(format!("unknown layer or group {id:?}"));
        }
        let group = hierarchy.parents.get(id).map(|&index| &self.groups[index]);
        Ok(match group {
            Some(group) if group.clip.as_deref() == Some(id) => group.id.clone(),
            _ => id.to_owned(),
        })
    }

    /// Prepares a shape to hold other objects. The shape keeps its fill below them and its stroke
    /// above them, and a new group cuts them to its outline.
    fn open_shape(&mut self, id: &str) -> Result<(), String> {
        let hierarchy = Hierarchy::new(self)?;
        let Some(&Node::Layer(index)) = hierarchy.nodes.get(id) else {
            return Ok(());
        };
        let parent = hierarchy.parents.get(id).copied();
        if parent.is_some_and(|parent| self.groups[parent].clip.as_deref() == Some(id)) {
            return Ok(());
        }
        let layer = &self.layers[index];
        if matches!(layer.kind, Shape::Raster)
            || layer.instance.is_some()
            || layer.adjustment.is_some()
        {
            return Err(format!(
                "{id:?} has no outline that can cut other objects; group them with it"
            ));
        }
        layer.require_unlocked()?;
        if self.component_incompatible_compound_node(id)
            || parent.is_some_and(|parent| self.groups[parent].object_blend.is_some())
        {
            return Err(format!(
                "{id:?} is managed by a blend or a compound; release it first"
            ));
        }
        let name = crate::whole::content_name(id, |name| hierarchy.nodes.contains_key(name));
        if let Some(parent) = parent {
            let parent = &mut self.groups[parent];
            for member in &mut parent.members {
                if member == id {
                    member.clone_from(&name);
                }
            }
            if let Some(rule) = parent.frame_items.remove(id) {
                parent.frame_items.insert(name.clone(), rule);
            }
        }
        // The object keeps its look: what applies to all of it moves to the group. Effects see
        // the silhouette of the shape, which its content does not change.
        let layer = &mut self.layers[index];
        let effects = std::mem::take(&mut layer.effects);
        let opacity = std::mem::replace(&mut layer.opacity, 1.0);
        let visible = std::mem::replace(&mut layer.visible, true);
        let blend = match std::mem::replace(&mut layer.blend, Blend::Normal) {
            Blend::Normal => Blend::PassThrough,
            blend => blend,
        };
        self.groups.push(Group {
            keyframes: Vec::new(),
            effects,
            object_blend: None,
            envelope: None,
            id: name,
            members: vec![id.to_owned()],
            transform: Matrix::IDENTITY,
            clip: Some(id.to_owned()),
            frame: None,
            frame_items: Default::default(),
            name: None,
            blend,
            opacity,
            visible,
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn square(id: &str, x: u32) -> Value {
        json!({"op":"create","kind":"rectangle","id":id,"x":x,"y":20,"width":40,"height":40,"fill":"#c63"})
    }

    fn drawing() -> Document {
        let mut document = Document::new(200, 100).unwrap();
        document
            .edit(&[
                square("a", 0),
                square("b", 20),
                square("c", 40),
                square("d", 60),
                json!({"op":"group","id":"pair","members":["b","c"]}),
                json!({"op":"transform","id":"pair","matrix":[2,0,0,2,0,-20]}),
            ])
            .unwrap();
        document
    }

    fn order(document: &Document) -> String {
        let hierarchy = Hierarchy::new(document).unwrap();
        let mut text = String::new();
        for root in hierarchy.roots(document).unwrap() {
            write(document, &hierarchy, root, &mut text);
        }
        return text.trim().into();

        fn write(document: &Document, tree: &Hierarchy<'_>, id: &str, text: &mut String) {
            match tree.nodes[id] {
                Node::Layer(_) => *text += &format!(" {id}"),
                Node::Group(index) => {
                    *text += &format!(" {id}(");
                    for member in &document.groups[index].members {
                        write(document, tree, member, text);
                    }
                    *text += " )";
                }
            }
        }
    }

    #[test]
    fn objects_move_by_name_and_stay_in_place_on_the_page() {
        let mut document = drawing();
        assert_eq!(order(&document), "a pair( b c ) d");
        let place = |id: &str, field: &str, value: Value| {
            let mut change = json!({"op":"reorder","id":id});
            change[field] = value;
            change
        };
        for (change, expected) in [
            (place("d", "below", json!("pair")), "a d pair( b c )"),
            (place("pair", "to", json!("back")), "pair( b c ) a d"),
            (place("a", "above", json!("b")), "pair( b a c ) d"),
            (place("pair", "index", json!(1)), "d pair( b a c )"),
            (place("d", "inside", json!("pair")), "pair( b a c d )"),
            (place("a", "inside", json!("page")), "pair( b c d ) a"),
        ] {
            let before = document.bounds(change["id"].as_str().unwrap()).unwrap();
            document.edit(std::slice::from_ref(&change)).unwrap();
            assert_eq!(order(&document), expected, "{change}");
            let after = document.bounds(change["id"].as_str().unwrap()).unwrap();
            for (left, right) in [(before.x, after.x), (before.width, after.width)] {
                assert!((left - right).abs() < 1e-9, "{change}");
            }
        }
        let saved = document.inspect();
        for (change, part) in [
            (place("pair", "inside", json!("pair")), "inside itself"),
            (place("pair", "above", json!("b")), "inside itself"),
            (place("a", "above", json!("a")), "next to itself"),
            (
                place("a", "above", json!("zebra")),
                "unknown layer or group",
            ),
            (place("a", "index", json!(7)), "the other objects are pair"),
            (json!({"op":"reorder","id":"a"}), "give one place"),
            (
                json!({"op":"reorder","id":"a","to":"back","index":0}),
                "give one place",
            ),
        ] {
            let error = document.edit(std::slice::from_ref(&change)).unwrap_err();
            assert!(error.contains(part), "{change}: {error}");
            assert_eq!(document.inspect(), saved);
        }
    }

    #[test]
    fn a_shape_holds_objects_between_its_fill_and_its_stroke() {
        let mut document = Document::new(100, 100).unwrap();
        document
            .edit(&[
                json!({"op":"create","kind":"rectangle","id":"back","x":0,"y":0,"width":100,"height":100,"fill":"#ffffff"}),
                json!({"op":"create","kind":"rectangle","id":"arm","x":20,"y":20,"width":60,"height":60,"fill":"#00ff00","stroke":"#000000","stroke_width":8}),
                json!({"op":"create","kind":"rectangle","id":"front","x":0,"y":90,"width":100,"height":10,"fill":"#ffff00"}),
                json!({"op":"create","kind":"rectangle","id":"shade","x":50,"y":0,"width":50,"height":100,"fill":"#0000ff","inside":"arm"}),
                json!({"op":"create","kind":"rectangle","id":"light","x":0,"y":0,"width":35,"height":100,"fill":"#ff0000","inside":"arm","to":"back"}),
            ])
            .unwrap();
        assert_eq!(order(&document), "back arm-inside( arm light shade ) front");
        let png = document.render_png(None, 1, None).unwrap();
        let image = resvg::tiny_skia::Pixmap::decode_png(&png).unwrap();
        let color = |x, y| {
            let pixel = image.pixel(x, y).unwrap();
            [pixel.red(), pixel.green(), pixel.blue()]
        };
        assert_eq!(color(45, 50), [0, 255, 0], "own fill");
        assert_eq!(color(65, 50), [0, 0, 255], "content");
        assert_eq!(color(30, 50), [255, 0, 0], "content at the back");
        assert_eq!(color(78, 50), [0, 0, 0], "the stroke is above the content");
        assert_eq!(
            color(90, 50),
            [255, 255, 255],
            "the outline cuts the content"
        );

        // One outline to change, and the shape moves in the order with its content.
        document
            .edit(&[
                json!({"op":"set","id":"arm","width":20}),
                json!({"op":"reorder","id":"arm","above":"front"}),
            ])
            .unwrap();
        assert_eq!(order(&document), "back front arm-inside( arm light shade )");
        let error = document
            .edit(&[json!({"op":"create","kind":"ellipse","id":"dot","x":0,"y":0,"width":9,"height":9,"inside":"nothing"})])
            .unwrap_err();
        assert!(
            error.starts_with("change 1:") && error.contains("unknown layer"),
            "{error}"
        );
    }
}
