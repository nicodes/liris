//! Live group layout in the group's local coordinate space.

use std::{collections::HashSet, ops::Range};

use serde::{Deserialize, Serialize};

use crate::{
    Change, Document,
    bounds::{Extent, layer_extent, rectangle_extent},
    groups::{Hierarchy, Matrix, Node},
};

mod grid;
mod item;
mod pins;
use pins::PinBasis;
mod suggest;
pub(crate) use item::{FrameItem, SetFrameItem, deserialize_items};
use item::{filled, shared_size};
pub(crate) use suggest::LayoutSuggestion;

const MAX_DIMENSION: f64 = u32::MAX as f64;
const MAX_WORK: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Direction {
    #[default]
    Row,
    Column,
    Grid,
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Align {
    #[default]
    Start,
    Center,
    End,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Lines {
    #[default]
    Packed,
    Between,
}

impl Lines {
    fn is_packed(&self) -> bool {
        matches!(self, Self::Packed)
    }
}

fn is_zero(value: &f64) -> bool {
    *value == 0.0
}

#[derive(Clone, Debug, Deserialize, Serialize)]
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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    wrap: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    line_gap: f64,
    #[serde(default, skip_serializing_if = "Lines::is_packed")]
    lines: Lines,
    #[serde(
        default = "grid::default_count",
        skip_serializing_if = "grid::is_default_count"
    )]
    columns: u16,
    #[serde(
        default = "grid::default_count",
        skip_serializing_if = "grid::is_default_count"
    )]
    rows: u16,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    column_tracks: Vec<grid::Track>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    row_tracks: Vec<grid::Track>,
}

impl Frame {
    pub(super) fn validate(&self) -> Result<(), String> {
        let valid_origin = |value: f64| value.abs() <= MAX_DIMENSION;
        if !valid_origin(self.x)
            || !valid_origin(self.y)
            || !valid_origin(self.gap)
            || !valid_origin(self.line_gap)
            || self
                .padding
                .iter()
                .any(|&edge| !(0.0..=MAX_DIMENSION).contains(&edge))
        {
            return Err("frame origin, gaps and padding must be within the coordinate limit, and padding must be nonnegative".into());
        }
        for (origin, size) in [(self.x, self.width), (self.y, self.height)] {
            if !(size > 0.0 && size <= MAX_DIMENSION && origin + size > origin) {
                return Err(
                    "frame width and height must be positive and representable pixel dimensions"
                        .into(),
                );
            }
        }
        grid::validate(self)
    }

    pub(super) fn extent(&self, matrix: Matrix) -> Result<Extent, String> {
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
            Self::Component { .. }
                | Self::Compound { .. }
                | Self::Envelope { .. }
                | Self::SetFrame(_)
                | Self::ApplyLayoutSuggestion(_)
                | Self::ClearFrame { .. }
                | Self::SetFrameItem(_)
                | Self::ClearFrameItem { .. }
                | Self::Set { .. }
                | Self::Move { .. }
                | Self::MovePoint { .. }
                | Self::SetText(_)
                | Self::TextOnPath(_)
                | Self::OutlineText { .. }
                | Self::Delete { .. }
                | Self::Duplicate { .. }
                | Self::Reorder { .. }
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
        self.groups[index].frame_items.clear();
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
        let previous = self.frame_pin_basis();
        self.reflow_resized_frames(work, previous)
    }

    pub(crate) fn reflow_resized_frames(
        &mut self,
        work: &mut usize,
        previous: PinBasis,
    ) -> Result<bool, String> {
        if self.groups.iter().all(|group| group.frame.is_none()) {
            return Ok(false);
        }
        let tree = LayoutTree::new(self)?;
        let coupled = self.groups.iter().any(|group| {
            group
                .frame
                .as_ref()
                .is_some_and(|frame| frame.wrap || frame.is_grid())
        });
        let mut changed = coupled && self.settle_nested_sizes(&tree, work)?;
        for &index in &tree.order {
            if let Some(frame) = tree.hugged_frame(self, index, work)? {
                self.groups[index].frame = Some(frame);
                changed = true;
            }
        }
        for &index in tree.order.iter().rev() {
            for item in tree.plan(self, index, work)? {
                if item.correct(self, item.extent) {
                    continue;
                }
                tree.unlocked(self, item.node)?;
                if item.rule.fill(0) || item.rule.fill(1) {
                    self.resize_frame_item(item.node, item.rule, item.dimensions)?;
                }
                let [dx, dy] =
                    std::array::from_fn(|axis| item.target.min[axis] - item.extent.min[axis]);
                self.transform_node(item.node, Matrix([1.0, 0.0, 0.0, 1.0, dx, dy]))?;
                let actual = tree
                    .extent(self, item.node, Matrix::IDENTITY, work)?
                    .ok_or("frame placement unexpectedly hid a member")?;
                if !item.correct(self, actual) {
                    return Err("frame placement loses precision in local coordinates".into());
                }
                changed = true;
            }
        }
        changed |= self.apply_resize_pins(previous, work)?;
        if coupled {
            tree.validate_layout(self, work)?;
        }
        Ok(changed)
    }

    fn settle_nested_sizes(&mut self, tree: &LayoutTree, work: &mut usize) -> Result<bool, String> {
        let mut first_sizes = Vec::new();
        let mut seen = HashSet::new();
        let mut changed = false;
        // Each pass propagates intrinsic heights upward, then assigned
        // widths downward. Apply positions once the size dependencies settle.
        for _ in 0..128 {
            let mut pass = false;
            for &index in &tree.order {
                if let Some(frame) = tree.hugged_frame(self, index, work)? {
                    self.groups[index].frame = Some(frame);
                    pass = true;
                }
            }
            for &index in tree.order.iter().rev() {
                for item in tree.plan(self, index, work)? {
                    if item.needs_resize(self) {
                        if seen.insert(item.node) {
                            first_sizes.push((item.node, item.raw_dimensions(self)));
                        }
                        self.resize_frame_item(item.node, item.rule, item.dimensions)?;
                        pass = true;
                    }
                }
            }
            if !pass {
                for (node, initial) in first_sizes {
                    if !std::iter::zip(initial, raw_dimensions(self, node))
                        .all(|(a, b)| same_dimension(a, b))
                    {
                        tree.unlocked(self, node)?;
                    }
                }
                return Ok(changed);
            }
            changed = true;
        }
        Err("frame layout did not converge; check nested fill and hug dependencies".into())
    }

    fn resize_frame_item(
        &mut self,
        node: Node,
        rule: FrameItem,
        dimensions: [f64; 2],
    ) -> Result<(), String> {
        let apply = |width: &mut f64, height: &mut f64| {
            for (axis, size) in [width, height].into_iter().enumerate() {
                if rule.fill(axis) {
                    *size = dimensions[axis];
                }
            }
        };
        match node {
            Node::Layer(index) => {
                let layer = &mut self.layers[index];
                apply(&mut layer.width, &mut layer.height);
                for (axis, (origin, size)) in [(layer.x, layer.width), (layer.y, layer.height)]
                    .into_iter()
                    .enumerate()
                {
                    if rule.fill(axis) && origin + size <= origin {
                        return Err(
                            "frame fill dimensions cannot be represented at the layer's origin"
                                .into(),
                        );
                    }
                }
                layer.validate()
            }
            Node::Group(index) => {
                let frame = self.groups[index]
                    .frame
                    .as_mut()
                    .ok_or("filled child group has no frame")?;
                apply(&mut frame.width, &mut frame.height);
                frame.validate()
            }
        }
    }

    pub(super) fn validate_frame_layout(&self) -> Result<(), String> {
        if self.groups.iter().all(|group| group.frame.is_none()) {
            return Ok(());
        }
        let tree = LayoutTree::new(self)?;
        tree.validate_layout(self, &mut 0)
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
    dimensions: [f64; 2],
    rule: FrameItem,
}

impl Placement {
    fn correct(&self, document: &Document, extent: Extent) -> bool {
        same_position(extent, self.target)
            && !self.needs_resize(document)
            && (0..2).all(|axis| !self.rule.fill(axis) || size(extent)[axis] > 0.0)
    }

    fn raw_dimensions(&self, document: &Document) -> [f64; 2] {
        raw_dimensions(document, self.node)
    }

    fn needs_resize(&self, document: &Document) -> bool {
        let current = self.raw_dimensions(document);
        (0..2).any(|axis| {
            self.rule.fill(axis) && !same_dimension(current[axis], self.dimensions[axis])
        })
    }
}

fn raw_dimensions(document: &Document, node: Node) -> [f64; 2] {
    match node {
        Node::Layer(index) => [document.layers[index].width, document.layers[index].height],
        Node::Group(index) => document.groups[index]
            .frame
            .as_ref()
            .map_or([0.0; 2], |frame| [frame.width, frame.height]),
    }
}

fn same_dimension(a: f64, b: f64) -> bool {
    (a - b).abs() <= a.abs().max(b.abs()) * (8.0 * f64::EPSILON)
}

struct Child {
    node: Node,
    extent: Extent,
    dimensions: [f64; 2],
    rule: FrameItem,
}

impl LayoutTree {
    fn validate_layout(&self, document: &Document, work: &mut usize) -> Result<(), String> {
        for &index in &self.order {
            if self.hugged_frame(document, index, work)?.is_some()
                || self
                    .plan(document, index, work)?
                    .iter()
                    .any(|item| !item.correct(document, item.extent))
            {
                return Err(format!(
                    "stored frame {:?} has stale layout geometry",
                    document.groups[index].id
                ));
            }
        }
        Ok(())
    }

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
                if let Some(frame) = &group.frame {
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

    fn children(
        &self,
        document: &Document,
        index: usize,
        work: &mut usize,
    ) -> Result<Vec<Child>, String> {
        let group = &document.groups[index];
        let mut children = Vec::new();
        for (member, &node) in group.members.iter().zip(&self.members[index]) {
            let rule = group.frame_items.get(member).copied().unwrap_or_default();
            if !rule.absolute
                && self.masks[index] != Some(node)
                && let Some(extent) = self.extent(document, node, Matrix::IDENTITY, work)?
            {
                children.push(Child {
                    node,
                    extent,
                    dimensions: size(extent),
                    rule,
                });
            }
        }
        Ok(children)
    }

    fn hugged_frame(
        &self,
        document: &Document,
        index: usize,
        work: &mut usize,
    ) -> Result<Option<Frame>, String> {
        let Some(frame) = &document.groups[index].frame else {
            return Ok(None);
        };
        if !frame.hug_width && !frame.hug_height {
            return Ok(None);
        }
        let children = self.children(document, index, work)?;
        let mut content = [0.0_f64; 2];
        if frame.is_grid() {
            let tracks = grid::sizes(frame, &children, work)?;
            for (axis, sizes) in tracks.iter().enumerate() {
                content[axis] = sizes.iter().sum::<f64>() + grid::gap_sum(frame, axis, sizes.len());
            }
        } else {
            let main = frame.main();
            let cross = 1 - main;
            if frame.hug(main) {
                content[main] = children
                    .iter()
                    .map(|child| child.dimensions[main])
                    .sum::<f64>()
                    + frame.gap * children.len().saturating_sub(1) as f64;
            }
            if frame.hug(cross) {
                let lines = frame.ranges(&children);
                content[cross] = if lines.len() > 1 {
                    lines
                        .iter()
                        .map(|line| line_cross(&children[line.clone()], cross))
                        .sum::<f64>()
                        + frame.line_gap * (lines.len() - 1) as f64
                } else {
                    children
                        .iter()
                        .filter(|child| !child.rule.fill(cross))
                        .map(|child| child.dimensions[cross])
                        .fold(0.0, f64::max)
                };
            }
        }
        let padding = [
            frame.padding[1] + frame.padding[3],
            frame.padding[0] + frame.padding[2],
        ];
        let current = [frame.width, frame.height];
        let dimensions = std::array::from_fn::<_, 2, _>(|axis| {
            if frame.hug(axis) {
                let value = content[axis] + padding[axis];
                if value <= 0.0 { 1.0 } else { value }
            } else {
                current[axis]
            }
        });
        if near(dimensions[0], current[0]) && near(dimensions[1], current[1]) {
            return Ok(None);
        }
        let mut resized = frame.clone();
        [resized.width, resized.height] = dimensions;
        resized.validate()?;
        Ok(Some(resized))
    }

    fn plan(
        &self,
        document: &Document,
        index: usize,
        work: &mut usize,
    ) -> Result<Vec<Placement>, String> {
        let Some(frame) = &document.groups[index].frame else {
            return Ok(Vec::new());
        };
        let mut children = self.children(document, index, work)?;
        if frame.is_grid() {
            return grid::plan(frame, &children, work);
        }
        let ranges = frame.ranges(&children);
        let mut placements = Vec::with_capacity(children.len());
        let (origin, available) = frame.space();
        if ranges.len() <= 1 {
            layout_line(
                frame,
                &mut children,
                origin,
                available,
                &mut placements,
                work,
            )?;
        } else {
            let cross = 1 - frame.main();
            let mut line_sizes = ranges
                .iter()
                .map(|range| line_cross(&children[range.clone()], cross))
                .collect::<Vec<_>>();
            let intervals = (ranges.len() - 1) as f64;
            let mut sum = line_sizes.iter().sum::<f64>();
            if matches!(frame.lines, Lines::Packed)
                && !frame.hug(cross)
                && children
                    .iter()
                    .all(|child| child.rule.fill(cross) && !child.rule.has_limits(cross))
            {
                let packed = sum + frame.line_gap * intervals;
                if available[cross] > packed && !same_dimension(available[cross], packed) {
                    let share = (available[cross] - packed) / line_sizes.len() as f64;
                    for height in &mut line_sizes {
                        *height += share;
                    }
                    sum = line_sizes.iter().sum();
                }
            }
            let gap = match frame.lines {
                Lines::Packed => frame.line_gap,
                Lines::Between => ((available[cross] - sum) / intervals).max(0.0),
            };
            let mut cursor =
                origin[cross] + cross_offset(frame.align, available[cross] - sum - gap * intervals);
            for (range, line_size) in ranges.into_iter().zip(line_sizes) {
                let mut line_origin = origin;
                let mut line_available = available;
                line_origin[cross] = cursor;
                line_available[cross] = line_size;
                layout_line(
                    frame,
                    &mut children[range],
                    line_origin,
                    line_available,
                    &mut placements,
                    work,
                )?;
                cursor += line_size + gap;
            }
        }
        Ok(placements)
    }
}

impl Frame {
    fn space(&self) -> ([f64; 2], [f64; 2]) {
        let [top, right, bottom, left] = self.padding;
        (
            [self.x + left, self.y + top],
            [self.width - left - right, self.height - top - bottom],
        )
    }

    fn ranges(&self, children: &[Child]) -> Vec<Range<usize>> {
        let mut lines = Vec::new();
        if children.is_empty() {
            return lines;
        }
        let main = self.main();
        if !self.wrap || self.hug(main) {
            lines.push(0..children.len());
            return lines;
        }
        let (_, available) = self.space();
        let gap = self.gap.max(0.0);
        let (mut first, mut used) = (0, 0.0);
        for (index, child) in children.iter().enumerate() {
            let width = if child.rule.fill(main) {
                child.rule.limits(main).0
            } else {
                child.dimensions[main]
            };
            let candidate = if index == first {
                width
            } else {
                used + gap + width
            };
            if index > first
                && candidate > available[main]
                && !same_dimension(candidate, available[main])
            {
                lines.push(first..index);
                first = index;
                used = width;
            } else {
                used = candidate;
            }
        }
        lines.push(first..children.len());
        lines
    }
}

fn line_cross(line: &[Child], axis: usize) -> f64 {
    line.iter()
        .filter(|child| !child.rule.fill(axis))
        .map(|child| child.dimensions[axis])
        .reduce(f64::max)
        .unwrap_or_else(|| {
            line.iter()
                .map(|child| child.dimensions[axis])
                .fold(0.0, f64::max)
        })
}

fn cross_offset(align: Align, free: f64) -> f64 {
    match align {
        Align::Start => 0.0,
        Align::Center => free / 2.0,
        Align::End => free,
    }
}

fn layout_line(
    frame: &Frame,
    children: &mut [Child],
    origin: [f64; 2],
    available: [f64; 2],
    placements: &mut Vec<Placement>,
    work: &mut usize,
) -> Result<(), String> {
    let main = frame.main();
    let cross = 1 - main;
    let gaps = children.len().saturating_sub(1) as f64;
    let fixed = children
        .iter()
        .filter(|child| !child.rule.fill(main))
        .map(|child| child.dimensions[main])
        .sum::<f64>();
    let limits = children
        .iter()
        .filter(|child| child.rule.fill(main))
        .map(|child| child.rule.limits(main))
        .collect::<Vec<_>>();
    if !limits.is_empty() {
        *work += limits.len() * (1 + limits.len().ilog2() as usize);
        if *work > MAX_WORK {
            return Err("frame layout exceeds its geometry work budget".into());
        }
    }
    let configured_gap = if matches!(
        frame.justify,
        Justify::Start | Justify::Center | Justify::End
    ) {
        frame.gap
    } else {
        0.0
    };
    let level = shared_size(available[main] - fixed - configured_gap * gaps, &limits);
    for child in children.iter_mut() {
        for axis in [main, cross] {
            if child.rule.fill(axis) {
                let amount = if axis == main { level } else { available[axis] };
                child.dimensions[axis] = filled(amount, child.rule.limits(axis))?;
            }
        }
    }
    let total = children
        .iter()
        .map(|child| child.dimensions[main])
        .sum::<f64>();
    let content = total + frame.gap * gaps;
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
    let mut cursor = origin[main] + offset;
    for &Child {
        node,
        extent,
        dimensions,
        rule,
    } in children.iter()
    {
        let offset = cross_offset(frame.align, available[cross] - dimensions[cross]);
        let mut min = origin;
        min[main] = cursor;
        min[cross] += offset;
        let target = target_extent(min, dimensions)?;
        placements.push(Placement {
            node,
            extent,
            target,
            dimensions,
            rule,
        });
        cursor += dimensions[main] + gap;
    }
    Ok(())
}

fn target_extent(min: [f64; 2], dimensions: [f64; 2]) -> Result<Extent, String> {
    let max = std::array::from_fn(|axis| min[axis] + dimensions[axis]);
    if (0..2).any(|axis| {
        !min[axis].is_finite()
            || !max[axis].is_finite()
            || (dimensions[axis] > 0.0 && min[axis] >= max[axis])
    }) {
        return Err("frame layout exceeds the numeric range".into());
    }
    Ok(Extent { min, max })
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
    fn grid_spans_reserve_anchors_before_auto_without_backfilling() {
        let mut doc = scene();
        doc.edit(&[
            rect("c", 0.0, 0.0, 5.0, 6.0),
            rect("d", 0.0, 0.0, 4.0, 4.0),
            rect("e", 0.0, 0.0, 4.0, 4.0),
            rect("f", 0.0, 0.0, 4.0, 4.0),
            json!({"op":"ungroup","id":"g"}),
            json!({"op":"group","id":"g","members":["a","b","c","d","e","f"]}),
            json!({"op":"set_frame","id":"g","direction":"grid","x":0,"y":0,"width":60,
                "height":60,"columns":3,"rows":3,"gap":2,"line_gap":3,
                "column_tracks":[10,10,10],"row_tracks":[10,10,10]}),
            json!({"op":"set_frame_item","id":"a","column_span":2}),
            json!({"op":"set_frame_item","id":"c","column":1,"row":0,"column_span":2,
                "horizontal":"end","vertical":"center"}),
            json!({"op":"set_frame_item","id":"d","column":2,"row":0}),
            json!({"op":"set_frame_item","id":"e","column":0}),
            json!({"op":"set_frame_item","id":"f","row":0}),
        ])
        .unwrap();
        assert_eq!(position(&doc, "a"), [0.0, 13.0]);
        assert_eq!(position(&doc, "b"), [24.0, 13.0]);
        assert_eq!(position(&doc, "c"), [29.0, 2.0]);
        assert_eq!(position(&doc, "d"), [24.0, 0.0]);
        assert_eq!(position(&doc, "e"), [0.0, 0.0]);
        assert_eq!(position(&doc, "f"), [0.0, 0.0]);
        let reopened: Document =
            serde_json::from_value(serde_json::to_value(&doc).unwrap()).unwrap();
        assert_eq!(reopened.inspect(), doc.inspect());
        let before = doc.inspect();
        for item in [
            json!({"op":"set_frame_item","id":"a","column":128}),
            json!({"op":"set_frame_item","id":"a","row_span":0}),
            json!({"op":"set_frame_item","id":"a","row":null}),
            json!({"op":"set_frame_item","id":"a","vertical":"stretch"}),
        ] {
            assert!(doc.edit(&[item]).is_err());
            assert_eq!(doc.inspect(), before);
        }
    }

    #[test]
    fn grid_spanning_intrinsics_and_fill_include_internal_gaps() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"set_frame","id":"g","direction":"grid","x":0,"y":0,"width":60,
                "height":40,"columns":2,"column_tracks":[2,"auto"],"gap":2}),
            json!({"op":"set_frame_item","id":"a","column":127,"row":0,"column_span":128}),
            json!({"op":"set_frame_item","id":"b","column":1,"row":1}),
        ])
        .unwrap();
        assert_eq!(position(&doc, "b"), [4.0, 20.0]);
        doc.edit(&[
            json!({"op":"set_frame_item","id":"a","column":127,"row":0,"column_span":128,
                "fill_width":true,"min_width":12,"max_width":15}),
            json!({"op":"set_frame_item","id":"b","column":1,"row":1,"horizontal":"end"}),
        ])
        .unwrap();
        assert_eq!(doc.bounds("a").unwrap().width, 12.0);
        assert_eq!(position(&doc, "b"), [6.0, 20.0]);
    }

    #[test]
    fn grid_places_mixed_tracks_and_implicit_rows() {
        let mut doc = scene();
        doc.edit(&[
            rect("c", 0.0, 0.0, 5.0, 6.0),
            json!({"op":"ungroup","id":"g"}),
            json!({"op":"group","id":"g","members":["a","b","c"]}),
            json!({"op":"set_frame","id":"g","direction":"grid","x":10,"y":20,"width":100,
                "height":60,"columns":2,"rows":1,"column_tracks":["auto","2fr"],"row_tracks":[10],
                "gap":4,"line_gap":5,"justify":"center","align":"end","wrap":true,"lines":"between"}),
        ]).unwrap();
        assert_eq!(position(&doc, "a"), [10.0, 22.0]);
        assert_eq!(position(&doc, "b"), [64.0, 26.0]);
        assert_eq!(position(&doc, "c"), [12.5, 74.0]);
        let saved = serde_json::to_value(&doc).unwrap();
        let reopened: Document = serde_json::from_value(saved).unwrap();
        assert_eq!(doc.inspect(), reopened.inspect());
    }

    #[test]
    fn grid_auto_fill_uses_minimum_and_reflows_fixed_siblings() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"set_frame","id":"g","direction":"grid","x":0,"y":0,"width":60,
                "height":40,"columns":1,"column_tracks":["auto"],"hug_width":true}),
            json!({"op":"set_frame_item","id":"a","fill_width":true}),
        ])
        .unwrap();
        assert_eq!(saved_frame(&doc, "g")["hug_width"], false);
        assert_eq!(doc.bounds("a").unwrap().width, 6.0);
        doc.edit(&[json!({"op":"set_frame_item","id":"a","fill_width":true,"min_width":12})])
            .unwrap();
        assert_eq!(doc.bounds("a").unwrap().width, 12.0);
        let previous = doc.inspect();
        assert!(
            doc.edit(&[
                json!({"op":"set","id":"b","visible":false}),
                json!({"op":"set_frame_item","id":"a","fill_width":true})
            ])
            .is_err()
        );
        assert_eq!(doc.inspect(), previous);
    }

    #[test]
    fn grid_resize_settles_nested_wrap_and_updates_following_rows() {
        let mut doc = scene();
        doc.edit(&[
            rect("c", 0.0, 0.0, 10.0, 8.0),
            rect("footer", 0.0, 0.0, 6.0, 4.0),
            json!({"op":"ungroup","id":"g"}),
            json!({"op":"group","id":"inner","members":["a","b","c"]}),
            json!({"op":"group","id":"outer","members":["inner","footer"]}),
            json!({"op":"set_frame","id":"inner","x":0,"y":0,"width":50,"height":60,
                "gap":2,"line_gap":3,"wrap":true,"hug_height":true}),
            json!({"op":"set_frame","id":"outer","direction":"grid","x":0,"y":0,"width":50,
                "height":100,"columns":1,"row_tracks":["auto","auto"],"line_gap":4}),
            json!({"op":"set_frame_item","id":"inner","fill_width":true}),
        ])
        .unwrap();
        assert_eq!(position(&doc, "footer"), [0.0, 12.0]);
        doc.edit(&[
            json!({"op":"set_frame","id":"outer","direction":"grid","x":0,"y":0,
            "width":20,"height":100,"columns":1,"row_tracks":["auto","auto"],"line_gap":4}),
        ])
        .unwrap();
        assert_eq!(position(&doc, "footer"), [0.0, 23.0]);
        let saved = serde_json::to_value(&doc).unwrap();
        let mut reopened: Document = serde_json::from_value(saved).unwrap();
        reopened
            .edit(&[json!({"op":"set","id":"footer","fill":"#f00"})])
            .unwrap();
        assert_eq!(position(&reopened, "footer"), [0.0, 23.0]);
    }

    #[test]
    fn grid_checks_track_syntax_counts_and_preserves_legacy_defaults() {
        let mut doc = scene();
        let frame = json!({"op":"set_frame","id":"g","x":0,"y":0,"width":60,"height":40});
        doc.edit(std::slice::from_ref(&frame)).unwrap();
        assert!(saved_frame(&doc, "g").get("columns").is_none());
        let old = doc.inspect();
        for (key, value) in [
            ("columns", json!(0)),
            ("rows", json!(129)),
            ("rows", json!(1.5)),
            ("row_tracks", json!([13])),
            ("row_tracks", json!([0, "auto"])),
            ("row_tracks", json!(["1fr", "NaNfr"])),
            ("row_tracks", json!(null)),
        ] {
            let mut edit = frame.clone();
            edit["direction"] = json!("grid");
            edit[key] = value;
            assert!(doc.edit(&[edit]).is_err(), "{key}");
            assert_eq!(doc.inspect(), old);
        }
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

    #[test]
    fn frame_fill_redistributes_min_max_and_ignores_configured_auto_gap() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"ungroup","id":"g"}),
            rect("c",0.0,0.0,5.0,4.0),
            rect("d",0.0,0.0,10.0,4.0),
            json!({"op":"group","id":"g","members":["a","b","c","d"]}),
            json!({"op":"set_frame","id":"g","x":10,"y":20,"width":100,"height":20,"padding":[1,10,1,10],"gap":4,"align":"end"}),
            json!({"op":"set_frame_item","id":"@selection","fill_width":true,"max_width":10}),
            json!({"op":"set_frame_item","id":"b","fill_width":true,"min_width":26,"fill_height":true,"max_height":12}),
            json!({"op":"set_frame_item","id":"c","fill_width":true}),
        ]).unwrap();
        let width = |document: &Document, id: &str| document.bounds(id).unwrap().width;
        assert_eq!(
            [
                width(&doc, "a"),
                width(&doc, "b"),
                width(&doc, "c"),
                width(&doc, "d")
            ],
            [10.0, 26.0, 22.0, 10.0]
        );
        assert_eq!(position(&doc, "b"), [34.0, 27.0]);
        assert_eq!(position(&doc, "d"), [90.0, 35.0]);
        doc.edit(&[json!({"op":"set_frame","id":"g","x":10,"y":20,"width":100,"height":20,"padding":[1,10,1,10],"gap":4,"justify":"between","align":"end"})]).unwrap();
        assert_eq!(
            [width(&doc, "a"), width(&doc, "b"), width(&doc, "c")],
            [10.0, 30.0, 30.0]
        );
        assert_eq!(position(&doc, "b"), [30.0, 27.0]);
        assert_eq!(position(&doc, "d"), [90.0, 35.0]);
        let saved = serde_json::to_value(&doc).unwrap();
        let loaded: Document = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(loaded.inspect(), doc.inspect());
        let mut stale = saved;
        stale["layers"][1]["width"] = json!(29.0);
        assert!(
            serde_json::from_value::<Document>(stale)
                .unwrap_err()
                .to_string()
                .contains("stale layout")
        );
    }

    #[test]
    fn frame_fill_freezes_hugged_main_and_stretches_cross_from_unfilled_children() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"set_frame","id":"g","x":1,"y":2,"width":50,"height":40,"hug_width":true,"hug_height":true,"gap":4,"padding":[2,1,3,1]}),
            json!({"op":"set_frame_item","id":"b","fill_width":true,"fill_height":true}),
        ]).unwrap();
        let frame = saved_frame(&doc, "g");
        assert_eq!(frame["width"], 22.0);
        assert_eq!(frame["height"], 13.0);
        assert_eq!(frame["hug_width"], false);
        assert_eq!(frame["hug_height"], true);
        assert_eq!(doc.bounds("b").unwrap().height, 8.0);
        doc.edit(&[json!({"op":"set","id":"a","width":8,"height":3})])
            .unwrap();
        assert_eq!(doc.bounds("b").unwrap().width, 8.0);
        assert_eq!(doc.bounds("b").unwrap().height, 3.0);
        assert_eq!(saved_frame(&doc, "g")["height"], 8.0);
        let before = doc.inspect();
        assert!(doc.edit(&[json!({"op":"set_frame","id":"g","x":1,"y":2,"width":22,"height":8,"hug_width":true})]).is_err());
        assert_eq!(doc.inspect(), before);
    }

    #[test]
    fn nested_frame_fill_propagates_without_moving_a_new_absolute_child() {
        let mut doc = scene();
        doc.edit(&[
            rect("c",0.0,0.0,10.0,6.0),
            json!({"op":"group","id":"outer","members":["g","c"]}),
            json!({"op":"set_frame","id":"g","x":2,"y":2,"width":40,"height":10,"gap":2,"hug_height":true}),
            json!({"op":"set_frame","id":"outer","x":10,"y":12,"width":80,"height":40,"direction":"column","gap":5,"align":"end","justify":"center"}),
            json!({"op":"set_frame_item","id":"g","fill_width":true,"max_width":68}),
            json!({"op":"set_frame_item","id":"b","fill_width":true}),
        ]).unwrap();
        assert_eq!(doc.bounds("g").unwrap().width, 68.0);
        assert_eq!(doc.bounds("b").unwrap().width, 56.0);
        let before = position(&doc, "a");
        let frame_before = position(&doc, "g");
        doc.edit(&[json!({"op":"set_frame_item","id":"a","absolute":true})])
            .unwrap();
        assert_eq!(position(&doc, "a"), before);
        assert_ne!(position(&doc, "g"), frame_before);
        assert_eq!(doc.bounds("b").unwrap().width, 68.0);
        assert_eq!(saved_frame(&doc, "g")["height"], 4.0);
        let info = doc.inspect();
        let items = &info["groups"][0]["frame_items"];
        assert_eq!(items["a"], json!({"absolute":true}));
        let loaded: Document = serde_json::from_value(serde_json::to_value(&doc).unwrap()).unwrap();
        assert_eq!(loaded.inspect(), info);
    }

    #[test]
    fn frame_fill_rejects_unsafe_dimensions_constraints_and_member_operations() {
        let mut doc = scene();
        doc.edit(&[json!({"op":"set_frame","id":"g","x":0,"y":0,"width":30,"height":20})])
            .unwrap();
        let before = doc.inspect();
        for invalid in [
            json!({"op":"set_frame_item","id":"a","fill_width":true,"max_width":0}),
            json!({"op":"set_frame_item","id":"a","fill_height":true,"min_width":1}),
            json!({"op":"set_frame_item","id":"a","fill_width":true,"absolute":true}),
            json!({"op":"set_frame_item","id":"a","fill_width":true,"max_width":null}),
            json!({"op":"set_frame_item","id":"a","fill_width":true,"min_width":3,"max_width":2}),
            json!({"op":"set_frame_item","id":"g","fill_width":true}),
        ] {
            assert!(
                doc.edit(std::slice::from_ref(&invalid)).is_err(),
                "{invalid}"
            );
            assert_eq!(doc.inspect(), before);
        }
        doc.edit(&[json!({"op":"set_frame_item","id":"a","fill_width":true})])
            .unwrap();
        let state = doc.inspect();
        for invalid in [
            json!({"op":"set_frame","id":"g","x":0,"y":0,"width":6,"height":20}),
            json!({"op":"transform","id":"a","matrix":[0,1,-1,0,0,0]}),
            json!({"op":"clip","id":"g","mask":"a"}),
        ] {
            assert!(
                doc.edit(std::slice::from_ref(&invalid)).is_err(),
                "{invalid}"
            );
            assert_eq!(doc.inspect(), state);
        }
        doc.edit(&[json!({"op":"clear_frame","id":"g"})]).unwrap();
        assert!(doc.inspect()["groups"][0].get("frame_items").is_none());

        let mut doc = scene();
        doc.edit(&[
            json!({"op":"move","id":"a","x":1e15,"y":12}),
            json!({"op":"set_frame","id":"g","x":0,"y":0,"width":30,"height":20}),
        ])
        .unwrap();
        assert!(
            doc.edit(&[json!({"op":"set_frame_item","id":"a","fill_width":true,"max_width":0.01})])
                .unwrap_err()
                .contains("layer's origin")
        );
    }

    #[test]
    fn wrap_retains_exact_fit_and_distributes_each_row_and_cross_block() {
        let mut doc = Document::new(120, 80).unwrap();
        doc.edit(&[
            rect("a", 0.0, 0.0, 14.0, 8.0),
            rect("b", 0.0, 0.0, 11.0, 4.0),
            rect("c", 0.0, 0.0, 12.0, 6.0),
            rect("d", 0.0, 0.0, 7.0, 10.0),
            json!({"op":"group","id":"g","members":["a","b","c","d"]}),
        ])
        .unwrap();
        for (lines, gap, expected) in [
            (
                "packed",
                7.0,
                [[12.0, 17.5], [26.0, 19.5], [12.0, 34.5], [30.0, 32.5]],
            ),
            (
                "between",
                7.0,
                [[12.0, 11.0], [26.0, 13.0], [12.0, 41.0], [30.0, 39.0]],
            ),
            (
                "packed",
                -3.0,
                [[12.0, 22.5], [26.0, 24.5], [12.0, 29.5], [30.0, 27.5]],
            ),
        ] {
            doc.edit(&[json!({"op":"set_frame","id":"g","x":10,"y":8,"width":29,"height":45,
                "padding":[3,2,4,2],"wrap":true,"line_gap":gap,"lines":lines,"align":"center","justify":"between"})]).unwrap();
            assert_eq!(["a", "b", "c", "d"].map(|id| position(&doc, id)), expected);
        }
    }

    #[test]
    fn column_wrap_uses_signed_line_gap_and_keeps_oversized_singletons() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"ungroup","id":"g"}),
            rect("c",0.0,0.0,8.0,5.0),
            json!({"op":"group","id":"g","members":["a","b","c"]}),
            json!({"op":"set_frame","id":"g","x":4,"y":6,"width":30,"height":10,"direction":"column",
                   "gap":-1,"wrap":true,"line_gap":-2,"hug_width":true}),
        ]).unwrap();
        // The negative item gap does not pull b into a's line. It does
        // apply between b and c after that second column has been packed.
        assert_eq!(position(&doc, "a"), [4.0, 6.0]);
        assert_eq!(position(&doc, "b"), [12.0, 6.0]);
        assert_eq!(position(&doc, "c"), [12.0, 9.0]);
        assert_eq!(saved_frame(&doc, "g")["width"], 16.0);
        doc.edit(&[json!({"op":"set","id":"a","height":13})])
            .unwrap();
        assert_eq!(position(&doc, "a"), [4.0, 6.0]);
        assert_eq!(position(&doc, "b"), [12.0, 6.0]);
        assert_eq!(position(&doc, "c"), [12.0, 9.0]);
    }

    #[test]
    fn wrap_uses_fill_minima_and_configured_gap_for_line_breaks_with_auto_justify() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"ungroup","id":"g"}),
            rect("c",0.0,0.0,12.0,11.0),
            json!({"op":"group","id":"g","members":["a","b","c"]}),
            json!({"op":"set_frame","id":"g","x":0,"y":0,"width":30,"height":35,
                   "gap":4,"wrap":true,"line_gap":1,"justify":"between","align":"end"}),
            json!({"op":"set_frame_item","id":"a","fill_width":true,"min_width":14}),
            json!({"op":"set_frame_item","id":"b","fill_width":true,"min_width":14,"fill_height":true}),
        ]).unwrap();
        assert_eq!(doc.bounds("a").unwrap().width, 30.0);
        assert_eq!(doc.bounds("b").unwrap().width, 18.0);
        assert_eq!(doc.bounds("b").unwrap().height, 11.0);
        assert_eq!(position(&doc, "a"), [0.0, 15.0]);
        assert_eq!(position(&doc, "b"), [0.0, 24.0]);
        assert_eq!(position(&doc, "c"), [18.0, 24.0]);
    }

    #[test]
    fn wrapped_inner_frame_settles_hug_height_after_parent_assigns_width() {
        let mut doc = Document::new(120, 100).unwrap();
        doc.edit(&[
            rect("a", 0.0, 0.0, 10.0, 8.0),
            rect("b", 0.0, 0.0, 10.0, 8.0),
            rect("c", 0.0, 0.0, 10.0, 8.0),
            rect("footer", 0.0, 0.0, 10.0, 5.0),
            json!({"op":"group","id":"inner","members":["a","b","c"]}),
            json!({"op":"group","id":"outer","members":["inner","footer"]}),
            json!({"op":"set_frame","id":"inner","x":0,"y":0,"width":40,"height":10,
                "gap":2,"line_gap":3,"wrap":true,"hug_height":true}),
            json!({"op":"set_frame","id":"outer","x":10,"y":12,"width":50,"height":80,
                "direction":"column","gap":4,"padding":[0,1,0,1],"justify":"center"}),
            json!({"op":"set_frame_item","id":"inner","fill_width":true}),
        ])
        .unwrap();
        assert_eq!(saved_frame(&doc, "inner")["height"], 8.0);
        assert_eq!(position(&doc, "footer"), [11.0, 55.5]);
        doc.edit(&[
            json!({"op":"set_frame","id":"outer","x":10,"y":12,"width":24,"height":80,
                "direction":"column","gap":4,"padding":[0,1,0,1],"justify":"center"}),
        ])
        .unwrap();
        assert_eq!(saved_frame(&doc, "inner")["width"], 22.0);
        assert_eq!(saved_frame(&doc, "inner")["height"], 19.0);
        assert_eq!(position(&doc, "inner"), [11.0, 38.0]);
        assert_eq!(position(&doc, "c"), [11.0, 49.0]);
        assert_eq!(position(&doc, "footer"), [11.0, 61.0]);
        let native = serde_json::to_value(&doc).unwrap();
        let mut reopened: Document = serde_json::from_value(native).unwrap();
        assert_eq!(reopened.inspect(), doc.inspect());
        let layers_before = reopened.inspect()["layers"].clone();
        reopened
            .edit(&[json!({"op":"set","id":"footer","fill":"#008080"})])
            .unwrap();
        assert_eq!(reopened.inspect()["layers"], layers_before);
    }

    #[test]
    fn wrap_defaults_and_hugged_main_preserve_old_single_line_layout() {
        let mut doc = scene();
        doc.edit(&[json!({"op":"set_frame","id":"g","x":2,"y":4,"width":5,"height":8})])
            .unwrap();
        let base = saved_frame(&doc, "g");
        for key in ["wrap", "line_gap", "lines"] {
            assert!(base.get(key).is_none());
        }
        let reference = doc.inspect();
        for invalid in [
            json!({"op":"set_frame","id":"g","x":2,"y":4,"width":5,"height":8,"wrap":null}),
            json!({"op":"set_frame","id":"g","x":2,"y":4,"width":5,"height":8,"line_gap":4294967296_u64}),
            json!({"op":"set_frame","id":"g","x":2,"y":4,"width":5,"height":8,"lines":"center"}),
        ] {
            assert!(
                doc.edit(std::slice::from_ref(&invalid)).is_err(),
                "{invalid}"
            );
            assert_eq!(doc.inspect(), reference);
        }
        doc.edit(&[
            json!({"op":"set_frame","id":"g","x":2,"y":4,"width":5,"height":8,"gap":3,
            "wrap":true,"line_gap":100,"lines":"between","hug_width":true,"hug_height":true}),
        ])
        .unwrap();
        assert_eq!(doc.bounds("g").unwrap().width, 19.0);
        assert_eq!(doc.bounds("g").unwrap().height, 8.0);
        assert_eq!(position(&doc, "b"), [15.0, 4.0]);
    }

    #[test]
    fn packed_all_cross_fill_distributes_positive_cross_space_without_shrinking() {
        for (width, lines, expected) in [
            (55, "packed", [94.0 / 3.0, 124.0 / 3.0, 106.0 / 3.0]),
            (81, "packed", [59.5, 59.5, 53.5]),
            (55, "between", [10.0, 20.0, 14.0]),
        ] {
            let mut doc = Document::new(130, 160).unwrap();
            doc.edit(&[
                rect("a",0.0,0.0,30.0,10.0),rect("b",0.0,0.0,14.0,20.0),rect("c",0.0,0.0,23.0,14.0),
                json!({"op":"group","id":"g","members":["a","b","c"]}),
                json!({"op":"set_frame","id":"g","x":0,"y":0,"width":width,"height":130,
                    "padding":[4,6,8,10],"gap":7,"line_gap":5,"wrap":true,"lines":lines,"align":"center"}),
                json!({"op":"set_frame_item","id":"a","fill_height":true}),
                json!({"op":"set_frame_item","id":"b","fill_height":true}),
                json!({"op":"set_frame_item","id":"c","fill_height":true}),
            ]).unwrap();
            for (id, height) in ["a", "b", "c"].into_iter().zip(expected) {
                let actual = doc.bounds(id).unwrap().height;
                assert!(
                    (height - actual).abs() < 1e-8,
                    "{width} {lines} {id} {actual}"
                );
            }
            let loaded: Document =
                serde_json::from_value(serde_json::to_value(&doc).unwrap()).unwrap();
            assert_eq!(loaded.inspect(), doc.inspect());
            doc.edit(&[json!({"op":"set_frame","id":"g","x":0,"y":0,"width":width,"height":16,
                "padding":[4,6,8,10],"gap":7,"line_gap":5,"wrap":true,"lines":lines,"align":"center"})]).unwrap();
            for (id, height) in ["a", "b", "c"].into_iter().zip(expected) {
                assert!((height - doc.bounds(id).unwrap().height).abs() < 1e-8);
            }
        }
    }
}
