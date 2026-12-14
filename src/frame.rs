//! Live group layout in the group's local coordinate space.

use serde::{Deserialize, Serialize};

use crate::{
    Change, Document,
    bounds::{Extent, layer_extent, rectangle_extent},
    groups::{Hierarchy, Matrix, Node},
};

const MAX_DIMENSION: f64 = u32::MAX as f64;
const MAX_WORK: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Direction {
    #[default]
    Row,
    Column,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Justify {
    #[default]
    Start,
    Center,
    End,
    Between,
    Around,
    Evenly,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Align {
    #[default]
    Start,
    Center,
    End,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Frame {
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) width: f64,
    pub(super) height: f64,
    #[serde(default)]
    direction: Direction,
    #[serde(default)]
    gap: f64,
    #[serde(default)]
    padding: [f64; 4],
    #[serde(default)]
    justify: Justify,
    #[serde(default)]
    align: Align,
    #[serde(default)]
    hug_width: bool,
    #[serde(default)]
    hug_height: bool,
}

impl Frame {
    pub(super) fn validate(self) -> Result<(), String> {
        let valid_origin = |value: f64| value.abs() <= MAX_DIMENSION;
        if !valid_origin(self.x)
            || !valid_origin(self.y)
            || !valid_origin(self.gap)
            || self
                .padding
                .iter()
                .any(|&edge| !(0.0..=MAX_DIMENSION).contains(&edge))
        {
            return Err("frame origin, gap and padding must be within the coordinate limit, and padding must be nonnegative".into());
        }
        for (origin, size) in [(self.x, self.width), (self.y, self.height)] {
            if !(size > 0.0 && size <= MAX_DIMENSION && origin + size > origin) {
                return Err(
                    "frame width and height must be positive and representable pixel dimensions"
                        .into(),
                );
            }
        }
        Ok(())
    }

    pub(super) fn extent(self, matrix: Matrix) -> Result<Extent, String> {
        let extent = rectangle_extent(matrix, self.x, self.y, self.width, self.height)?;
        if size(extent)
            .into_iter()
            .any(|value| !value.is_finite() || value <= 0.0)
        {
            return Err("transformed frame exceeds the numeric range".into());
        }
        Ok(extent)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SetFrame {
    pub(super) id: String,
    #[serde(flatten)]
    frame: Frame,
}

impl Change {
    pub(super) fn affects_frames(&self) -> bool {
        matches!(
            self,
            Self::SetFrame(_)
                | Self::ClearFrame { .. }
                | Self::Set { .. }
                | Self::Move { .. }
                | Self::MovePoint { .. }
                | Self::SetText(_)
                | Self::TextOnPath(_)
                | Self::OutlineText { .. }
                | Self::Delete { .. }
                | Self::Group { .. }
                | Self::Ungroup { .. }
                | Self::Transform { .. }
                | Self::Clip { .. }
                | Self::Unclip { .. }
                | Self::Align(_)
                | Self::Distribute(_)
                | Self::Boolean { .. }
        )
    }
}

impl Document {
    pub(super) fn set_frame(&mut self, args: SetFrame) -> Result<(), String> {
        args.frame.validate()?;
        let index = self.frame_group(&args.id)?;
        self.groups[index].frame = Some(args.frame);
        Ok(())
    }

    pub(super) fn clear_frame(&mut self, id: &str) -> Result<(), String> {
        let index = self.frame_group(id)?;
        if self.groups[index].frame.take().is_none() {
            return Err(format!("group {id:?} has no frame"));
        }
        Ok(())
    }

    fn frame_group(&self, id: &str) -> Result<usize, String> {
        let hierarchy = Hierarchy::new(self)?;
        let index = if id == "@selection" {
            let leaf = self.resolve_selection(id)?;
            *hierarchy
                .parents
                .get(leaf)
                .ok_or("selected layer has no parent group")?
        } else {
            hierarchy.group_index(id)?
        };
        hierarchy.unlocked(self, &self.groups[index].id)?;
        Ok(index)
    }

    pub(super) fn reflow_frames(&mut self, work: &mut usize) -> Result<bool, String> {
        if self.groups.iter().all(|group| group.frame.is_none()) {
            return Ok(false);
        }
        let tree = LayoutTree::new(self)?;
        let mut changed = false;
        for &index in &tree.order {
            if let Some(plan) = tree.plan(self, index, work)? {
                if let Some(frame) = plan.resized {
                    self.groups[index].frame = Some(frame);
                    changed = true;
                }
                for item in plan.placements {
                    if same_position(item.extent, item.target) {
                        continue;
                    }
                    tree.unlocked(self, item.node)?;
                    let [dx, dy] =
                        std::array::from_fn(|axis| item.target.min[axis] - item.extent.min[axis]);
                    self.transform_node(item.node, Matrix([1.0, 0.0, 0.0, 1.0, dx, dy]))?;
                    let actual = tree
                        .extent(self, item.node, Matrix::IDENTITY, work)?
                        .ok_or("frame placement unexpectedly hid a member")?;
                    if !same_position(actual, item.target) {
                        return Err("frame placement loses precision in local coordinates".into());
                    }
                    changed = true;
                }
            }
        }
        Ok(changed)
    }

    pub(super) fn validate_frame_layout(&self) -> Result<(), String> {
        if self.groups.iter().all(|group| group.frame.is_none()) {
            return Ok(());
        }
        let tree = LayoutTree::new(self)?;
        let mut work = 0;
        for &index in &tree.order {
            if let Some(plan) = tree.plan(self, index, &mut work)?
                && (plan.resized.is_some()
                    || plan
                        .placements
                        .iter()
                        .any(|item| !same_position(item.extent, item.target)))
            {
                return Err(format!(
                    "stored frame {:?} has stale layout geometry",
                    self.groups[index].id
                ));
            }
        }
        Ok(())
    }
}

struct LayoutTree {
    members: Vec<Vec<Node>>,
    masks: Vec<Option<Node>>,
    order: Vec<usize>,
}

struct Placement {
    node: Node,
    extent: Extent,
    target: Extent,
}

struct Plan {
    resized: Option<Frame>,
    placements: Vec<Placement>,
}

impl LayoutTree {
    fn new(document: &Document) -> Result<Self, String> {
        let hierarchy = Hierarchy::new(document)?;
        let members = document
            .groups
            .iter()
            .map(|group| {
                group
                    .members
                    .iter()
                    .map(|id| hierarchy.nodes[id.as_str()])
                    .collect()
            })
            .collect::<Vec<Vec<_>>>();
        let masks = document
            .groups
            .iter()
            .map(|group| group.clip.as_ref().map(|id| hierarchy.nodes[id.as_str()]))
            .collect();
        let mut seen = vec![false; members.len()];
        let mut order = Vec::new();
        for start in 0..members.len() {
            Self::postorder(start, &members, &mut seen, &mut order);
        }
        Ok(Self {
            members,
            masks,
            order,
        })
    }

    fn postorder(index: usize, members: &[Vec<Node>], seen: &mut [bool], order: &mut Vec<usize>) {
        if std::mem::replace(&mut seen[index], true) {
            return;
        }
        for node in &members[index] {
            if let Node::Group(child) = *node {
                Self::postorder(child, members, seen, order);
            }
        }
        order.push(index);
    }

    fn unlocked(&self, document: &Document, node: Node) -> Result<(), String> {
        match node {
            Node::Layer(index) => document.layers[index].require_unlocked(),
            Node::Group(index) => self.members[index]
                .iter()
                .try_for_each(|&node| self.unlocked(document, node)),
        }
    }

    fn extent(
        &self,
        document: &Document,
        node: Node,
        parent: Matrix,
        work: &mut usize,
    ) -> Result<Option<Extent>, String> {
        *work += 1;
        if *work > MAX_WORK {
            return Err("frame layout exceeds its geometry work budget".into());
        }
        match node {
            Node::Layer(index) => {
                let layer = &document.layers[index];
                if !layer.visible {
                    return Ok(None);
                }
                Self::leaf(layer, parent, work).map(Some)
            }
            Node::Group(index) => {
                let group = &document.groups[index];
                if !group.visible {
                    return Ok(None);
                }
                let world = parent.compose(group.transform)?;
                if let Some(frame) = group.frame {
                    return frame.extent(world).map(Some);
                }
                if let Some(Node::Layer(mask)) = self.masks[index] {
                    return Self::leaf(&document.layers[mask], world, work).map(Some);
                }
                let mut bounds = None;
                for &member in &self.members[index] {
                    if let Some(extent) = self.extent(document, member, world, work)? {
                        let included = bounds.get_or_insert(extent);
                        included.include(extent.min)?;
                        included.include(extent.max)?;
                    }
                }
                Ok(bounds)
            }
        }
    }

    fn leaf(layer: &crate::Layer, parent: Matrix, work: &mut usize) -> Result<Extent, String> {
        *work += layer.d.as_ref().map_or(0, |path| path.as_str().len());
        if *work > MAX_WORK {
            return Err("frame layout exceeds its geometry work budget".into());
        }
        layer_extent(layer, parent)
    }

    fn plan(
        &self,
        document: &Document,
        index: usize,
        work: &mut usize,
    ) -> Result<Option<Plan>, String> {
        let Some(mut frame) = document.groups[index].frame else {
            return Ok(None);
        };
        let mut children = Vec::new();
        for &node in &self.members[index] {
            if self.masks[index] != Some(node)
                && let Some(extent) = self.extent(document, node, Matrix::IDENTITY, work)?
            {
                children.push((node, extent));
            }
        }
        let main = usize::from(matches!(frame.direction, Direction::Column));
        let cross = 1 - main;
        let starts = [frame.padding[3], frame.padding[0]];
        let ends = [frame.padding[1], frame.padding[2]];
        let mut total = 0.0;
        let mut widest = 0.0_f64;
        for (_, extent) in &children {
            let [w, h] = size(*extent);
            let dimensions = [w, h];
            total += dimensions[main];
            widest = widest.max(dimensions[cross]);
        }
        let gaps = children.len().saturating_sub(1) as f64;
        let content = total + frame.gap * gaps;
        let mut hugs = [0.0; 2];
        hugs[main] = content;
        hugs[cross] = widest;
        let current = [frame.width, frame.height];
        let mut dimensions = current;
        for (axis, hug) in [frame.hug_width, frame.hug_height].into_iter().enumerate() {
            if hug {
                let value = hugs[axis] + starts[axis] + ends[axis];
                dimensions[axis] = if value <= 0.0 { 1.0 } else { value };
            }
        }
        let resized = if near(dimensions[0], current[0]) && near(dimensions[1], current[1]) {
            None
        } else {
            [frame.width, frame.height] = dimensions;
            frame.validate()?;
            Some(frame)
        };
        let [width, height] = [frame.width, frame.height];
        let available = [width - starts[0] - ends[0], height - starts[1] - ends[1]];
        let extra = (available[main] - total).max(0.0);
        let count = children.len().max(1) as f64;
        let (offset, gap) = match frame.justify {
            Justify::Start => (0.0, frame.gap),
            Justify::Center => ((available[main] - content) * 0.5, frame.gap),
            Justify::End => (available[main] - content, frame.gap),
            Justify::Between => (0.0, if gaps > 0.0 { extra / gaps } else { 0.0 }),
            Justify::Around => (extra / (2.0 * count), extra / count),
            Justify::Evenly => (extra / (count + 1.0), extra / (count + 1.0)),
        };
        let origin = [frame.x + starts[0], frame.y + starts[1]];
        let mut cursor = origin[main] + offset;
        let mut placements = Vec::with_capacity(children.len());
        for (node, extent) in children {
            let dimensions = size(extent);
            let free = available[cross] - dimensions[cross];
            let offset = match frame.align {
                Align::Start => 0.0,
                Align::Center => free / 2.0,
                Align::End => free,
            };
            let mut min = origin;
            min[main] = cursor;
            min[cross] += offset;
            let max = std::array::from_fn(|axis| min[axis] + dimensions[axis]);
            if (0..2).any(|axis| {
                !min[axis].is_finite()
                    || !max[axis].is_finite()
                    || (dimensions[axis] > 0.0 && min[axis] >= max[axis])
            }) {
                return Err("frame layout exceeds the numeric range".into());
            }
            placements.push(Placement {
                node,
                extent,
                target: Extent { min, max },
            });
            cursor += dimensions[main] + gap;
        }
        Ok(Some(Plan {
            resized,
            placements,
        }))
    }
}

fn size(extent: Extent) -> [f64; 2] {
    std::array::from_fn(|axis| extent.max[axis] - extent.min[axis])
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9_f64.max(a.abs().max(b.abs()) * 8.0 * f64::EPSILON)
}

fn same_position(a: Extent, b: Extent) -> bool {
    (0..2).all(|axis| near(a.min[axis], b.min[axis]) && near(a.max[axis], b.max[axis]))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn rect(id: &str, x: f64, y: f64, width: f64, height: f64) -> Value {
        json!({"op":"create","kind":"rectangle","id":id,"x":x,"y":y,"width":width,"height":height,"fill":"#008080"})
    }

    fn scene() -> Document {
        let mut doc = Document::new(100, 80).unwrap();
        doc.edit(&[
            rect("a", 20.0, 12.0, 10.0, 8.0),
            rect("b", 40.0, 12.0, 6.0, 4.0),
            json!({"op":"select","id":"a"}),
            json!({"op":"group","id":"g","members":["a","b"]}),
        ])
        .unwrap();
        doc
    }

    fn saved_frame(doc: &Document, id: &str) -> Value {
        doc.inspect()["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|group| group["id"] == id)
            .unwrap()["frame"]
            .clone()
    }

    fn position(doc: &Document, id: &str) -> [f64; 2] {
        let bound = doc.bounds(id).unwrap();
        [bound.x, bound.y]
    }

    #[test]
    fn row_defaults_padding_justify_and_clear_keep_geometric_positions() {
        for (justify, a, b) in [
            ("start", 15.0, 29.0),
            ("center", 30.0, 44.0),
            ("end", 45.0, 59.0),
            ("between", 15.0, 59.0),
            ("around", 23.5, 50.5),
        ] {
            let mut doc = scene();
            doc.edit(&[
                json!({"op":"set_frame","id":"@selection","x":10,"y":20,"width":60,"height":18,
                "padding":[2,5,2,5],"gap":4,"justify":justify,"align":"center"}),
            ])
            .unwrap();
            assert_eq!(position(&doc, "a"), [a, 25.0]);
            assert_eq!(position(&doc, "b"), [b, 27.0]);
            assert_eq!(doc.bounds("g").unwrap().width, 60.0);
            assert_eq!(saved_frame(&doc, "g")["direction"], "row");
            let svg = doc.svg().unwrap();
            assert!(!svg.contains("<clipPath"));
            doc.edit(&[json!({"op":"clear_frame","id":"@selection"})])
                .unwrap();
            assert_eq!(position(&doc, "a"), [a, 25.0]);
            assert_eq!(position(&doc, "b"), [b, 27.0]);
            assert_eq!(doc.svg().unwrap(), svg);
        }
    }

    #[test]
    fn nested_hug_growth_and_visibility_reflow_without_drift() {
        let mut doc = scene();
        doc.edit(&[
            rect("c",72.0,42.0,13.0,6.0),
            json!({"op":"group","id":"parent","members":["g","c"]}),
            json!({"op":"set_frame","id":"g","x":-2,"y":3,"width":20,"height":12,"padding":[1,2,3,4],"gap":-2,"hug_width":true,"hug_height":true}),
            json!({"op":"set_frame","id":"parent","x":10,"y":12,"width":90,"height":80,"direction":"column",
                "padding":[5,4,3,2],"gap":7,"align":"end","hug_width":true,"hug_height":true}),
        ]).unwrap();
        assert_eq!(saved_frame(&doc, "g")["width"], 20.0);
        assert_eq!(saved_frame(&doc, "g")["height"], 12.0);
        let parent = saved_frame(&doc, "parent");
        assert_eq!(parent["width"], 26.0);
        assert_eq!(parent["height"], 33.0);
        assert_eq!(position(&doc, "g"), [12.0, 17.0]);
        assert_eq!(position(&doc, "c"), [19.0, 36.0]);
        doc.edit(&[json!({"op":"set","id":"a","width":25})])
            .unwrap();
        assert_eq!(saved_frame(&doc, "g")["width"], 35.0);
        assert_eq!(saved_frame(&doc, "parent")["width"], 41.0);
        assert_eq!(position(&doc, "c"), [34.0, 36.0]);
        doc.edit(&[
            json!({"op":"set","id":"a","visible":false}),
            json!({"op":"set","id":"b","visible":false}),
        ])
        .unwrap();
        assert_eq!(saved_frame(&doc, "g")["width"], 6.0);
        assert_eq!(saved_frame(&doc, "g")["height"], 4.0);
        assert_eq!(doc.bounds("g").unwrap().width, 6.0);
        let settled = doc.inspect();
        doc.edit(&[
            json!({"op":"set","id":"c","fill":"#ff0000"}),
            json!({"op":"select","id":"b"}),
        ])
        .unwrap();
        assert_eq!(doc.inspect()["groups"], settled["groups"]);
        assert_eq!(
            doc.inspect()["layers"][1]["transform"],
            settled["layers"][1]["transform"]
        );
        let saved = serde_json::to_value(&doc).unwrap();
        let reopened: Document = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(doc.inspect(), reopened.inspect());
        let mut stale = saved;
        stale["groups"][0]["frame"]["width"] = json!(20);
        assert!(
            serde_json::from_value::<Document>(stale)
                .unwrap_err()
                .to_string()
                .contains("stale layout")
        );
    }

    #[test]
    fn distributed_singletons_and_fixed_overflow_follow_available_space() {
        let mut doc = scene();
        doc.edit(&[json!({"op":"set","id":"b","visible":false})])
            .unwrap();
        for (justify, x) in [("between", 10.0), ("around", 25.0), ("evenly", 25.0)] {
            doc.edit(&[json!({"op":"set_frame","id":"g","x":10,"y":10,"width":40,"height":12,"gap":99,"justify":justify})]).unwrap();
            assert_eq!(position(&doc, "a"), [x, 10.0]);
        }
        for (justify, x) in [
            ("start", 10.0),
            ("center", 7.5),
            ("end", 5.0),
            ("between", 10.0),
            ("around", 10.0),
            ("evenly", 10.0),
        ] {
            doc.edit(&[json!({"op":"set_frame","id":"g","x":10,"y":10,"width":5,"height":12,"gap":99,"justify":justify})]).unwrap();
            assert_eq!(position(&doc, "a"), [x, 10.0]);
        }
    }

    #[test]
    fn layout_masks_are_independent_and_locked_moves_roll_back() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"clip","id":"g","mask":"a"}),
            json!({"op":"set_frame","id":"g","x":10,"y":12,"width":20,"height":10,"hug_width":true}),
        ]).unwrap();
        assert_eq!(position(&doc, "a"), [20.0, 12.0]);
        assert_eq!(position(&doc, "b"), [10.0, 12.0]);
        assert_eq!(saved_frame(&doc, "g")["width"], 6.0);
        doc.edit(&[
            json!({"op":"unclip","id":"g"}),
            json!({"op":"set","id":"b","locked":true}),
        ])
        .unwrap();
        let before = doc.inspect();
        let invalid = json!({"op":"set","id":"a","width":25});
        assert!(
            doc.edit(std::slice::from_ref(&invalid))
                .unwrap_err()
                .contains("locked")
        );
        assert!(doc.edit(&[json!({"op":"clear_frame","id":"g"})]).is_err());
        assert_eq!(doc.inspect(), before);
    }

    #[test]
    fn validated_storage_rejects_noncanonical_child_positions_and_allows_sampled_animation() {
        let mut doc = scene();
        let valid = json!({"op":"set_frame","id":"g","x":2,"y":3,"width":40,"height":15});
        let original = doc.inspect();
        for invalid in [
            json!({"op":"set_frame","id":"g","x":2,"y":3,"width":0,"height":15}),
            json!({"op":"set_frame","id":"g","x":2,"y":3,"width":40,"height":15,"padding":[0,0,-1,0]}),
            json!({"op":"set_frame","id":"g","x":2,"y":3,"width":40,"height":15,"unknown":true}),
            json!({"op":"set_frame","id":"g","x":2,"y":3,"width":40,"height":15,"justify":null}),
        ] {
            assert!(
                doc.edit(&[valid.clone(), invalid.clone()]).is_err(),
                "{invalid}"
            );
            assert_eq!(doc.inspect(), original);
        }
        doc.edit(&[
            valid,
            json!({"op":"set_timeline","fps":12,"frames":8}),
            json!({"op":"set_key","id":"a","frame":2,"x":29}),
        ])
        .unwrap();
        assert_eq!(position(&doc, "a"), [2.0, 3.0]);
        let sampled = doc.at_frame(2).unwrap();
        assert_eq!(position(&sampled, "a"), [11.0, 3.0]);
        assert!(sampled.render_png(None, 1, None).is_ok());
        let mut bad = serde_json::to_value(&doc).unwrap();
        bad["layers"][0]["x"] = json!(21);
        assert!(serde_json::from_value::<Document>(bad).is_err());
    }
}
