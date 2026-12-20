use std::{collections::BTreeMap, fmt};

use serde::{Deserialize, Deserializer, Serialize, de};

use super::{
    Align, Document, Frame, Hierarchy, MAX_DIMENSION, Matrix, Node,
    pins::{ResizeRule, resize_target},
};
use crate::{Shape, present};

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FrameItem {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    fill_width: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    fill_height: bool,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    min_width: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    max_width: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    min_height: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    max_height: Option<f64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) absolute: bool,
    #[serde(default, skip_serializing_if = "ResizeRule::is_fixed")]
    resize_x: ResizeRule,
    #[serde(default, skip_serializing_if = "ResizeRule::is_fixed")]
    resize_y: ResizeRule,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) column: Option<u8>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) row: Option<u8>,
    #[serde(
        default,
        deserialize_with = "present_span",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) column_span: Option<u8>,
    #[serde(
        default,
        deserialize_with = "present_span",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) row_span: Option<u8>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) horizontal: Option<Align>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) vertical: Option<Align>,
}

fn present_span<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<u8>, D::Error> {
    let value = u8::deserialize(deserializer)?;
    Ok((value != 1).then_some(value))
}

impl FrameItem {
    pub(super) fn resize_rules(self) -> [ResizeRule; 2] {
        [self.resize_x, self.resize_y]
    }

    pub(crate) fn has_resize_rules(self) -> bool {
        self.resize_rules().into_iter().any(|rule| !rule.is_fixed())
    }

    pub(crate) fn fill(self, axis: usize) -> bool {
        [self.fill_width, self.fill_height][axis]
    }

    pub(super) fn limits(self, axis: usize) -> (f64, f64) {
        let (min, max) = self.options(axis);
        (min.unwrap_or(0.0), max.unwrap_or(MAX_DIMENSION))
    }

    pub(super) fn has_limits(self, axis: usize) -> bool {
        let (min, max) = self.options(axis);
        min.is_some() || max.is_some()
    }

    fn options(self, axis: usize) -> (Option<f64>, Option<f64>) {
        [
            (self.min_width, self.max_width),
            (self.min_height, self.max_height),
        ][axis]
    }

    fn validate(self) -> Result<(), String> {
        if [self.column, self.row]
            .into_iter()
            .flatten()
            .any(|index| index > 127)
            || [self.column_span, self.row_span]
                .into_iter()
                .flatten()
                .any(|span| !(1..=128).contains(&span))
        {
            return Err("grid item indices must be 0–127 and spans must be 1–128".into());
        }
        if self.has_resize_rules() && !self.absolute {
            return Err("frame resize rules require an absolute child".into());
        }
        if self.absolute && (self.fill_width || self.fill_height) {
            return Err("an absolute frame item cannot fill an axis".into());
        }
        for axis in 0..2 {
            let (min, max) = self.options(axis);
            if !self.fill(axis) && (min.is_some() || max.is_some()) {
                return Err("frame item limits require fill on the same axis".into());
            }
            let (min, max) = self.limits(axis);
            if !((0.0..=MAX_DIMENSION).contains(&min)
                && max > 0.0
                && max <= MAX_DIMENSION
                && min <= max)
            {
                return Err("frame item minimum and maximum must be ordered and within the pixel dimension limit".into());
            }
        }
        Ok(())
    }

    pub(crate) fn validate_target(self, document: &Document, node: Node) -> Result<(), String> {
        self.validate()?;
        if self.has_resize_rules() {
            resize_target(document, node, self.resize_rules())?;
        }
        if !self.fill_width && !self.fill_height {
            return Ok(());
        }
        let transform = match node {
            Node::Layer(index)
                if matches!(
                    document.layers[index].kind,
                    Shape::Rectangle | Shape::Ellipse
                ) =>
            {
                document.layers[index].transform.unwrap_or(Matrix::IDENTITY)
            }
            Node::Group(index) => {
                let frame = document.groups[index]
                    .frame
                    .as_ref()
                    .ok_or("frame fill requires a rectangle, ellipse, or nested frame")?;
                if (0..2).any(|axis| self.fill(axis) && frame.hug(axis)) {
                    return Err("a filled child frame cannot hug the same axis".into());
                }
                document.groups[index].transform
            }
            _ => return Err("frame fill requires a rectangle, ellipse, or nested frame".into()),
        };
        if transform.0[..4] != Matrix::IDENTITY.0[..4] {
            return Err("a filled frame item requires a translation-only transform".into());
        }
        Ok(())
    }
}

pub(crate) fn deserialize_items<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, FrameItem>, D::Error> {
    struct Items;
    impl<'de> de::Visitor<'de> for Items {
        type Value = BTreeMap<String, FrameItem>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a map of nondefault frame item rules by member ID")
        }

        fn visit_map<A: de::MapAccess<'de>>(self, mut entries: A) -> Result<Self::Value, A::Error> {
            let mut items = BTreeMap::new();
            while let Some((id, rule)) = entries.next_entry::<String, FrameItem>()? {
                rule.validate().map_err(de::Error::custom)?;
                if rule == FrameItem::default() {
                    return Err(de::Error::custom(
                        "stored frame item rules must be nondefault",
                    ));
                }
                if items.insert(id, rule).is_some() {
                    return Err(de::Error::custom("duplicate frame item rule"));
                }
            }
            Ok(items)
        }
    }
    deserializer.deserialize_map(Items)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetFrameItem {
    pub(crate) id: String,
    #[serde(flatten)]
    pub(super) rule: FrameItem,
}

pub(crate) struct AbsoluteAnchor {
    id: String,
    position: [f64; 2],
}

impl SetFrameItem {
    pub(crate) fn absolute_anchor(
        &self,
        document: &Document,
    ) -> Result<Option<AbsoluteAnchor>, String> {
        if !self.rule.absolute {
            return Ok(None);
        }
        let hierarchy = Hierarchy::new(document)?;
        let parent = frame_parent(document, &hierarchy, &self.id)?;
        if document.groups[parent]
            .frame_items
            .get(&self.id)
            .is_some_and(|rule| rule.absolute)
        {
            return Ok(None);
        }
        let (_, position) = world_position(document, &hierarchy, &self.id)?;
        Ok(Some(AbsoluteAnchor {
            id: self.id.clone(),
            position,
        }))
    }
}

fn world_position(
    document: &Document,
    hierarchy: &Hierarchy<'_>,
    id: &str,
) -> Result<(Matrix, [f64; 2]), String> {
    let parent = crate::bounds::parent_transform(document, hierarchy, id)?;
    let local = match hierarchy.nodes[id] {
        Node::Layer(index) => document.layers[index].transform.unwrap_or(Matrix::IDENTITY),
        Node::Group(index) => document.groups[index].transform,
    };
    let [_, _, _, _, x, y] = parent.compose(local)?.0;
    Ok((parent, [x, y]))
}

impl AbsoluteAnchor {
    pub(crate) fn restore(self, document: &mut Document) -> Result<bool, String> {
        let hierarchy = Hierarchy::new(document)?;
        let (parent, position) = world_position(document, &hierarchy, &self.id)?;
        if self.position == position {
            return Ok(false);
        }
        let node = hierarchy.nodes[self.id.as_str()];
        let delta = std::array::from_fn(|axis| self.position[axis] - position[axis]);
        let [dx, dy] = crate::arrange::parent_offset(parent, delta)?;
        document.transform_node(node, Matrix([1.0, 0.0, 0.0, 1.0, dx, dy]))?;
        let hierarchy = Hierarchy::new(document)?;
        let (_, actual) = world_position(document, &hierarchy, &self.id)?;
        if !(0..2).all(|axis| super::near(actual[axis], self.position[axis])) {
            return Err(
                "absolute frame item placement loses precision in world coordinates".into(),
            );
        }
        Ok(true)
    }
}

impl Document {
    pub(crate) fn set_frame_item(&mut self, args: SetFrameItem) -> Result<(), String> {
        let hierarchy = Hierarchy::new(self)?;
        let index = frame_parent(self, &hierarchy, &args.id)?;
        hierarchy.unlocked(self, &args.id)?;
        args.rule
            .validate_target(self, hierarchy.nodes[args.id.as_str()])?;
        let group = &mut self.groups[index];
        if args.rule == FrameItem::default() {
            group.frame_items.remove(&args.id);
        } else {
            let frame = group.frame.as_mut().expect("checked layout frame");
            for axis in 0..2 {
                if args.rule.fill(axis) && frame.blocks_hug_fill(axis) {
                    frame.set_hug(axis, false);
                }
            }
            group.frame_items.insert(args.id, args.rule);
        }
        Ok(())
    }

    pub(crate) fn clear_frame_item(&mut self, id: &str) -> Result<(), String> {
        let hierarchy = Hierarchy::new(self)?;
        let index = frame_parent(self, &hierarchy, id)?;
        hierarchy.unlocked(self, id)?;
        if self.groups[index].frame_items.remove(id).is_none() {
            return Err(format!("item {id:?} has no frame sizing rule"));
        }
        Ok(())
    }
}

fn frame_parent(document: &Document, hierarchy: &Hierarchy<'_>, id: &str) -> Result<usize, String> {
    let parent = *hierarchy
        .parents
        .get(id)
        .ok_or_else(|| format!("item {id:?} must be a direct child of a frame"))?;
    let group = &document.groups[parent];
    if group.frame.is_none() {
        return Err(format!("item {id:?} must be a direct child of a frame"));
    }
    if group.clip.as_deref() == Some(id) {
        return Err("a dedicated clip mask cannot have a frame item rule".into());
    }
    Ok(parent)
}

impl Frame {
    pub(crate) fn main(&self) -> usize {
        usize::from(matches!(self.direction, super::Direction::Column))
    }

    pub(crate) fn hug(&self, axis: usize) -> bool {
        [self.hug_width, self.hug_height][axis]
    }

    pub(crate) fn is_grid(&self) -> bool {
        matches!(self.direction, super::Direction::Grid)
    }

    pub(crate) fn blocks_hug_fill(&self, axis: usize) -> bool {
        self.is_grid() || self.main() == axis
    }

    pub(super) fn set_hug(&mut self, axis: usize, hug: bool) {
        if axis == 0 {
            self.hug_width = hug;
        } else {
            self.hug_height = hug;
        }
    }
}

// Allocate a common size, redistributing whenever minima or maxima fix
// some members. Sweep clamping breakpoints in sorted order to stay bounded.
pub(super) fn shared_size(available: f64, limits: &[(f64, f64)]) -> f64 {
    let mut used = limits.iter().map(|&(min, _)| min).sum::<f64>();
    if available <= used {
        return 0.0;
    }
    let mut changes = Vec::with_capacity(2 * limits.len());
    for &(min, max) in limits {
        changes.push((min, 1i32));
        changes.push((max, -1i32));
    }
    changes.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let (mut level, mut active) = (0.0, 0i32);
    for (next, delta) in changes {
        let pending = used + (next - level) * f64::from(active);
        if active > 0 && available <= pending {
            return level + (available - used) / f64::from(active);
        }
        used = pending;
        level = next;
        active += delta;
    }
    level
}

pub(super) fn filled(value: f64, limits: (f64, f64)) -> Result<f64, String> {
    let size = value.clamp(limits.0, limits.1);
    if size <= 0.0 || !size.is_finite() {
        return Err(
            "frame fill has no positive space; enlarge the frame or supply a positive minimum"
                .into(),
        );
    }
    Ok(size)
}
