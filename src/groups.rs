use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt::Write,
};

use serde::{Deserialize, Serialize};

use super::{
    Blend, Document, Layer, Shape, SvgGeometryPaint,
    gradient::{GradientIds, SvgPaintIds},
    png_render::RasterGrid,
    presentation, valid_layer_id,
};

pub(crate) struct SvgRender<'a> {
    blur_prefix: String,
    viewport: &'a crate::Artboard,
    motion: Option<&'a crate::timeline::motion_scene::svg::MotionSvg<'a>>,
    paints: &'a SvgPaintIds,
    pub(crate) visible: &'a HashSet<&'a str>,
    raster_grid: Option<RasterGrid>,
}

const MAX_GROUP_DEPTH: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(transparent)]
pub(super) struct Matrix(pub(super) [f64; 6]);

impl Matrix {
    pub(super) const IDENTITY: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    pub(super) fn validate(self) -> Result<(), String> {
        let [a, b, c, d, ..] = self.0;
        if !self.0.into_iter().all(f64::is_finite) {
            return Err("affine matrix values must be finite".into());
        }
        // Normalize columns separately so determinant range alone cannot
        // reject a well-conditioned transform with very large or small scales.
        let x = a.abs().max(b.abs());
        let y = c.abs().max(d.abs());
        if x == 0.0 || y == 0.0 || (a / x) * (d / y) == (b / x) * (c / y) {
            return Err("affine matrix must be invertible".into());
        }
        Ok(())
    }

    pub(super) fn compose(self, local: Self) -> Result<Self, String> {
        if self == Self::IDENTITY {
            local.validate()?;
            return Ok(local);
        }
        if local == Self::IDENTITY {
            self.validate()?;
            return Ok(self);
        }
        let [a, b, c, d, e, f] = self.0;
        let [g, h, i, j, k, l] = local.0;
        let matrix = Self([
            a * g + c * h,
            b * g + d * h,
            a * i + c * j,
            b * i + d * j,
            a * k + c * l + e,
            b * k + d * l + f,
        ]);
        matrix.validate()?;
        Ok(matrix)
    }

    pub(super) fn inverse(self) -> Result<Self, String> {
        self.validate()?;
        let [a, b, c, d, e, f] = self.0;
        let determinant = a * d - b * c;
        let inverse = Self([
            d / determinant,
            -b / determinant,
            -c / determinant,
            a / determinant,
            (c * f - d * e) / determinant,
            (b * e - a * f) / determinant,
        ]);
        inverse.validate()?;
        Ok(inverse)
    }

    pub(super) fn write_svg(self, output: &mut String) {
        let [a, b, c, d, e, f] = self.0;
        write!(output, "matrix({a} {b} {c} {d} {e} {f})")
            .expect("writing to a String is infallible");
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Group {
    pub(super) id: String,
    pub(super) members: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) object_blend: Option<crate::object_blend::ObjectBlend>,
    pub(super) transform: Matrix,
    pub(super) clip: Option<String>,
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) frame: Option<crate::frame::Frame>,
    #[serde(
        default,
        deserialize_with = "crate::frame::deserialize_items",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub(super) frame_items: BTreeMap<String, crate::frame::FrameItem>,
    #[serde(
        default,
        deserialize_with = "presentation::deserialize_name",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) name: Option<String>,
    #[serde(
        default = "Blend::pass_through",
        skip_serializing_if = "Blend::is_pass_through"
    )]
    pub(super) blend: Blend,
    #[serde(
        default = "super::default_opacity",
        skip_serializing_if = "full_opacity"
    )]
    pub(super) opacity: f64,
    #[serde(
        default = "super::default_visibility",
        skip_serializing_if = "is_visible"
    )]
    pub(super) visible: bool,
    /// Keys move the whole group on top of its saved transform.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) keyframes: Vec<crate::timeline::Keyframe>,
    /// Live effects of the drawn group, in the coordinates of its parent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) effects: Vec<crate::draw_appearance::effects::LiveEffect>,
    /// One mesh that bends all members.
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) envelope: Option<crate::envelope::GroupEnvelope>,
}

fn full_opacity(opacity: &f64) -> bool {
    *opacity == 1.0
}
fn is_visible(visible: &bool) -> bool {
    *visible
}

impl Group {
    fn validate_presentation(&self) -> Result<(), String> {
        if let Some(name) = &self.name {
            presentation::validate_name(name)?;
        }
        if !(0.0..=1.0).contains(&self.opacity) {
            return Err(format!(
                "group {:?} opacity must be between 0 and 1",
                self.id
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Node {
    Layer(usize),
    Group(usize),
}

pub(super) struct Hierarchy<'a> {
    pub(super) nodes: HashMap<&'a str, Node>,
    pub(super) parents: HashMap<&'a str, usize>,
}

impl<'a> Hierarchy<'a> {
    pub(super) fn new(document: &'a Document) -> Result<Self, String> {
        let mut nodes = HashMap::new();
        for (index, layer) in document.layers.iter().enumerate() {
            if nodes
                .insert(layer.id.as_str(), Node::Layer(index))
                .is_some()
            {
                return Err(format!("duplicate layer ID {:?}", layer.id));
            }
        }
        for (index, group) in document.groups.iter().enumerate() {
            if !valid_layer_id(&group.id) {
                return Err(format!("invalid group ID {:?}", group.id));
            }
            if nodes
                .insert(group.id.as_str(), Node::Group(index))
                .is_some()
            {
                return Err(format!("duplicate layer or group ID {:?}", group.id));
            }
        }

        let mut parents = HashMap::new();
        for (index, group) in document.groups.iter().enumerate() {
            if group.members.is_empty() {
                return Err(format!("group {:?} requires at least one member", group.id));
            }
            group.transform.validate()?;
            group.validate_presentation()?;
            if let Some(frame) = &group.frame {
                frame.validate()?;
            }
            for member in &group.members {
                if !nodes.contains_key(member.as_str()) {
                    return Err(format!(
                        "group {:?} refers to unknown member {member:?}",
                        group.id
                    ));
                }
                if parents.insert(member.as_str(), index).is_some() {
                    return Err(format!("duplicate group membership for {member:?}"));
                }
            }
            if !group.frame_items.is_empty() {
                let frame = group
                    .frame
                    .as_ref()
                    .ok_or("frame item rules require a parent frame")?;
                for (member, rule) in &group.frame_items {
                    if parents.get(member.as_str()) != Some(&index)
                        || group.clip.as_ref() == Some(member)
                    {
                        return Err(format!(
                            "frame item rule must refer to a direct non-mask child: {member:?}"
                        ));
                    }
                    if (0..2).any(|axis| {
                        rule.fill(axis) && frame.hug(axis) && frame.blocks_hug_fill(axis)
                    }) {
                        return Err("a frame cannot hug an axis while a child fills it".into());
                    }
                    rule.validate_target(document, nodes[member.as_str()])?;
                }
            }
            if let Some(clip) = &group.clip
                && (!matches!(nodes.get(clip.as_str()), Some(Node::Layer(index)) if !matches!(document.layers[*index].kind, Shape::Raster))
                    || !group.members.contains(clip))
            {
                return Err(format!(
                    "group {:?} requires a direct leaf as its clip mask",
                    group.id
                ));
            }
        }
        Ok(Self { nodes, parents })
    }

    pub(super) fn roots(&self, document: &'a Document) -> Result<Vec<&'a str>, String> {
        let mut roots = Vec::new();
        let mut seen = HashSet::new();
        for layer in &document.layers {
            let mut root = layer.id.as_str();
            let mut depth = 0;
            while let Some(&parent) = self.parents.get(root) {
                depth += 1;
                if depth > MAX_GROUP_DEPTH {
                    return Err(format!(
                        "group cycle or nesting beyond {MAX_GROUP_DEPTH} levels"
                    ));
                }
                root = &document.groups[parent].id;
            }
            if seen.insert(root) {
                roots.push(root);
            }
        }
        Ok(roots)
    }

    pub(super) fn unlocked(&self, document: &Document, id: &str) -> Result<(), String> {
        match self.nodes.get(id) {
            Some(Node::Layer(index)) => document.layers[*index].require_unlocked(),
            Some(Node::Group(index)) => {
                let group = &document.groups[*index];
                let sources = group
                    .object_blend
                    .as_ref()
                    .map_or(group.members.as_slice(), |blend| &blend.keys);
                for member in sources {
                    self.unlocked(document, member)?;
                }
                Ok(())
            }
            None => Err(format!("unknown layer or group {id:?}")),
        }
    }

    pub(super) fn group_index(&self, id: &str) -> Result<usize, String> {
        match self.nodes.get(id) {
            Some(Node::Group(index)) => Ok(*index),
            Some(Node::Layer(_)) => Err(format!("{id:?} is a layer; this command needs a group")),
            None => Err(format!("unknown layer or group {id:?}")),
        }
    }
}

impl Document {
    pub(super) fn validate_hierarchy(&self) -> Result<(), String> {
        if self.groups.is_empty() {
            for layer in self
                .layers
                .iter()
                .filter(|layer| layer.transform.is_some() || layer.raster.is_some())
            {
                layer.validate_world_transform(Matrix::IDENTITY)?;
            }
            return Ok(());
        }
        let hierarchy = Hierarchy::new(self)?;
        let mut next_leaf = 0;
        let mut groups_seen = 0;
        for root in hierarchy.roots(self)? {
            self.validate_tree(
                &hierarchy,
                root,
                Matrix::IDENTITY,
                &mut next_leaf,
                &mut groups_seen,
            )?;
        }
        if groups_seen != self.groups.len() {
            return Err("group hierarchy contains a cycle".into());
        }
        Ok(())
    }

    fn validate_tree(
        &self,
        hierarchy: &Hierarchy<'_>,
        id: &str,
        ancestor: Matrix,
        next_leaf: &mut usize,
        groups_seen: &mut usize,
    ) -> Result<(), String> {
        match hierarchy.nodes[id] {
            Node::Layer(index) => {
                if index != *next_leaf {
                    return Err(format!(
                        "group members must occupy contiguous layers in paint order (at {id:?})"
                    ));
                }
                *next_leaf += 1;
                self.layers[index].validate_world_transform(ancestor)
            }
            Node::Group(index) => {
                *groups_seen += 1;
                let group = &self.groups[index];
                let world = ancestor
                    .compose(group.transform)
                    .map_err(|error| format!("group {:?}: {error}", group.id))?;
                if let Some(frame) = &group.frame {
                    frame.extent(world)?;
                }
                for member in &group.members {
                    self.validate_tree(hierarchy, member, world, next_leaf, groups_seen)?;
                }
                Ok(())
            }
        }
    }

    pub(super) fn require_root_layer(&self, id: &str, operation: &str) -> Result<(), String> {
        if self
            .groups
            .iter()
            .any(|group| group.members.iter().any(|member| member == id))
        {
            return Err(format!(
                "cannot {operation} grouped layer {id:?}; ungroup it first"
            ));
        }
        Ok(())
    }

    pub(super) fn group(&mut self, id: String, requested: Vec<String>) -> Result<(), String> {
        if !valid_layer_id(&id) {
            return Err(format!("invalid group ID {id:?}"));
        }
        let hierarchy = Hierarchy::new(self)?;
        if hierarchy.nodes.contains_key(id.as_str()) {
            return Err(format!("duplicate layer or group ID {id:?}"));
        }
        let requested_set: HashSet<_> = requested.iter().map(String::as_str).collect();
        if requested.is_empty() {
            return Err("a group needs at least one member".into());
        }
        if requested_set.len() != requested.len() {
            return Err("a member of the group is given twice".into());
        }
        let parent = hierarchy.parents.get(requested[0].as_str()).copied();
        for member in &requested {
            hierarchy.unlocked(self, member)?;
            if hierarchy.parents.get(member.as_str()).copied() != parent {
                let place = |member: &String| match hierarchy.parents.get(member.as_str()) {
                    Some(&index) => format!("in the group {:?}", self.groups[index].id),
                    None => "not in a group".into(),
                };
                return Err(format!(
                    "group members must be in the same place, but {:?} is {} and {member:?} is {}",
                    requested[0],
                    place(&requested[0]),
                    place(member)
                ));
            }
        }
        if let Some(parent) = parent {
            let parent = &self.groups[parent];
            if parent
                .clip
                .as_deref()
                .is_some_and(|mask| requested_set.contains(mask))
            {
                return Err("unclip the parent group before grouping its clip mask".into());
            }
        }
        let mut roots: Vec<_> = hierarchy
            .roots(self)?
            .into_iter()
            .map(str::to_owned)
            .collect();
        let siblings = parent.map_or(&mut roots, |parent| &mut self.groups[parent].members);
        let last = siblings
            .iter()
            .rposition(|member| requested_set.contains(member.as_str()))
            .expect("all requested nodes are siblings");
        let mut members = Vec::new();
        let mut new_siblings = Vec::new();
        for (index, member) in siblings.drain(..).enumerate() {
            if requested_set.contains(member.as_str()) {
                members.push(member);
            } else {
                new_siblings.push(member);
            }
            if index == last {
                new_siblings.push(id.clone());
            }
        }
        *siblings = new_siblings;
        if let Some(parent) = parent {
            for member in &members {
                self.groups[parent].frame_items.remove(member);
            }
        }
        self.groups.push(Group {
            keyframes: Vec::new(),
            effects: Vec::new(),
            envelope: None,
            object_blend: None,
            id,
            members,
            transform: Matrix::IDENTITY,
            clip: None,
            frame: None,
            frame_items: BTreeMap::new(),
            name: None,
            blend: Blend::PassThrough,
            opacity: 1.0,
            visible: true,
        });
        self.reorder_leaves(&roots)
    }

    pub(super) fn reorder_leaves(&mut self, roots: &[String]) -> Result<(), String> {
        let hierarchy = Hierarchy::new(self)?;
        let mut order = Vec::new();
        for root in roots {
            self.flatten(&hierarchy, root, 0, &mut order)?;
        }
        let mut leaves: Vec<_> = std::mem::take(&mut self.layers)
            .into_iter()
            .map(Some)
            .collect();
        self.layers = order
            .into_iter()
            .map(|index| leaves[index].take().expect("unique layer index"))
            .collect();
        Ok(())
    }

    fn flatten(
        &self,
        hierarchy: &Hierarchy<'_>,
        id: &str,
        depth: usize,
        output: &mut Vec<usize>,
    ) -> Result<(), String> {
        if depth > MAX_GROUP_DEPTH {
            return Err(format!("group nesting exceeds {MAX_GROUP_DEPTH} levels"));
        }
        match hierarchy.nodes[id] {
            Node::Layer(index) => output.push(index),
            Node::Group(index) => {
                for member in &self.groups[index].members {
                    self.flatten(hierarchy, member, depth + 1, output)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn ungroup(&mut self, id: &str) -> Result<(), String> {
        let hierarchy = Hierarchy::new(self)?;
        let index = hierarchy.group_index(id)?;
        let group = &self.groups[index];
        if group.clip.is_some() {
            return Err("unclip the group before ungrouping it".into());
        }
        if group.blend != Blend::PassThrough || group.opacity != 1.0 || !group.visible {
            return Err("reset the group's blend, opacity and visibility before ungrouping".into());
        }
        if !group.keyframes.is_empty() {
            return Err("remove the group's keys before ungrouping it".into());
        }
        if group.envelope.is_some() {
            return Err("release or expand the group's envelope before ungrouping it".into());
        }
        hierarchy.unlocked(self, id)?;
        let parent = hierarchy.parents.get(id).copied();
        let members: Vec<_> = group
            .members
            .iter()
            .map(|member| hierarchy.nodes[member.as_str()])
            .collect();
        let matrix = group.transform;
        for member in members {
            self.transform_node(member, matrix)?;
        }
        let members = std::mem::take(&mut self.groups[index].members);
        if let Some(parent) = parent {
            let siblings = &mut self.groups[parent].members;
            let position = siblings
                .iter()
                .position(|member| member == id)
                .expect("group belongs to its parent");
            siblings.splice(position..=position, members);
            self.groups[parent].frame_items.remove(id);
        }
        self.groups.remove(index);
        Ok(())
    }

    pub(super) fn transform(&mut self, id: &str, matrix: Matrix) -> Result<(), String> {
        let hierarchy = Hierarchy::new(self)?;
        hierarchy.unlocked(self, id)?;
        self.transform_node(hierarchy.nodes[id], matrix)
    }

    pub(super) fn transform_node(&mut self, node: Node, matrix: Matrix) -> Result<(), String> {
        matrix.validate()?;
        match node {
            Node::Layer(index) => {
                let layer = &mut self.layers[index];
                let composed = matrix.compose(layer.transform.unwrap_or(Matrix::IDENTITY))?;
                layer.transform = (composed != Matrix::IDENTITY).then_some(composed);
            }
            Node::Group(index) => {
                let group = &mut self.groups[index];
                group.transform = matrix.compose(group.transform)?;
            }
        }
        Ok(())
    }

    pub(super) fn set_clip(&mut self, id: &str, mask: Option<String>) -> Result<(), String> {
        let hierarchy = Hierarchy::new(self)?;
        let index = hierarchy.group_index(id)?;
        hierarchy.unlocked(self, id)?;
        if let Some(mask) = mask {
            let members = &self.groups[index].members;
            let Some(position) = members.iter().position(|member| member == &mask) else {
                return Err("a clip mask must be a direct leaf member of the group".into());
            };
            let Node::Layer(layer_index) = hierarchy.nodes[mask.as_str()] else {
                return Err("a clip mask must be a direct leaf member of the group".into());
            };
            if matches!(self.layers[layer_index].kind, Shape::Raster) {
                return Err("raster layers cannot be vector clip masks".into());
            }
            if self.groups[index].clip.as_ref() != Some(&mask) {
                let mut first = hierarchy.nodes[members[0].as_str()];
                while let Node::Group(child) = first {
                    first = hierarchy.nodes[self.groups[child].members[0].as_str()];
                }
                let Node::Layer(back) = first else {
                    unreachable!()
                };
                let mut layer = self.layers.remove(layer_index);
                layer.write_solid_paint(crate::PaintField::Fill, "none".into());
                layer.gradient = None;
                layer.write_solid_paint(crate::PaintField::Stroke, "none".into());
                self.layers.insert(back, layer);
                let group = &mut self.groups[index];
                group.members.remove(position);
                group.members.insert(0, mask.clone());
                group.clip = Some(mask);
            }
        } else {
            self.groups[index].clip = None;
        }
        Ok(())
    }

    pub(super) fn set_group_presentation(
        &mut self,
        index: usize,
        name: Option<String>,
        blend: Option<Blend>,
        opacity: Option<f64>,
        visible: Option<bool>,
    ) -> Result<(), String> {
        let hierarchy = Hierarchy::new(self)?;
        hierarchy.unlocked(self, &self.groups[index].id)?;
        let group = &mut self.groups[index];
        if let Some(name) = name {
            group.name = presentation::parse_name(&name)?;
        }
        if let Some(blend) = blend {
            group.blend = blend;
        }
        if let Some(opacity) = opacity {
            group.opacity = opacity;
        }
        if let Some(visible) = visible {
            group.visible = visible;
        }
        group.validate_presentation()
    }

    pub(super) fn nonrendering_group_members(&self) -> HashSet<&str> {
        let mut pending: Vec<_> = self
            .groups
            .iter()
            .filter(|group| !group.visible)
            .flat_map(|group| group.members.iter().map(String::as_str))
            .collect();
        if pending.is_empty() {
            return HashSet::new();
        }
        let groups: HashMap<_, _> = self
            .groups
            .iter()
            .map(|group| (group.id.as_str(), group))
            .collect();
        let mut hidden = HashSet::new();
        while let Some(id) = pending.pop() {
            if hidden.insert(id)
                && let Some(group) = groups.get(id)
            {
                pending.extend(group.members.iter().map(String::as_str));
            }
        }
        hidden
    }

    pub(super) fn svg_visible_nodes(&self) -> Result<HashSet<&str>, String> {
        if self.groups.is_empty() {
            return Ok(self
                .layers
                .iter()
                .filter(|layer| layer.visible && !layer.guide && !layer.empty_path_text())
                .map(|layer| layer.id.as_str())
                .collect());
        }
        let hierarchy = Hierarchy::new(self)?;
        let mut visible = HashSet::new();
        for root in hierarchy.roots(self)? {
            self.collect_svg_nodes(&hierarchy, root, &mut visible);
        }
        Ok(visible)
    }

    fn collect_svg_nodes<'a>(
        &'a self,
        hierarchy: &Hierarchy<'a>,
        id: &'a str,
        visible: &mut HashSet<&'a str>,
    ) -> bool {
        let exports = match hierarchy.nodes[id] {
            Node::Layer(index) => {
                self.layers[index].visible
                    && !self.layers[index].guide
                    && !self.layers[index].empty_path_text()
            }
            Node::Group(index) => {
                let group = &self.groups[index];
                if !group.visible || group.clip.as_deref().is_some_and(|id| {
                    matches!(hierarchy.nodes[id], Node::Layer(index) if self.layers[index].empty_path_text())
                }) {
                    return false;
                }
                let mut exports = self.painted_svg_mask(hierarchy, group).is_some();
                for member in group
                    .members
                    .iter()
                    .filter(|member| Some(*member) != group.clip.as_ref())
                {
                    exports |= self.collect_svg_nodes(hierarchy, member, visible);
                }
                exports
            }
        };
        if exports {
            visible.insert(id);
        }
        exports
    }

    fn painted_svg_mask<'a>(
        &'a self,
        hierarchy: &Hierarchy<'a>,
        group: &Group,
    ) -> Option<&'a Layer> {
        group.clip.as_deref().and_then(|id| {
            let Node::Layer(index) = hierarchy.nodes[id] else {
                unreachable!("validated clip mask")
            };
            let mask = &self.layers[index];
            (mask.visible && mask.opacity != 0.0 && (mask.fill != "none" || mask.stroke != "none"))
                .then_some(mask)
        })
    }

    pub(super) fn write_svg_layers(
        &self,
        output: &mut String,
        paints: &SvgPaintIds,
        visible: &HashSet<&str>,
        raster_grid: Option<RasterGrid>,
        viewport: &crate::Artboard,
    ) -> Result<(), String> {
        let motion = self.motion_svg(viewport);
        if self.groups.is_empty() && motion.is_none() && self.expression_blur.is_empty() {
            for layer in self
                .layers
                .iter()
                .filter(|layer| layer.visible && !layer.guide && !layer.empty_path_text())
            {
                if self.write_adjustment_marker(layer, output, raster_grid.is_some()) {
                    continue;
                }
                layer.write_svg_rendered(output, paints, raster_grid, Matrix::IDENTITY)?;
            }
            return Ok(());
        }
        let hierarchy = Hierarchy::new(self)?;
        let mut clip_index = 1;
        let render = SvgRender {
            motion: motion.as_ref(),
            blur_prefix: self.unused_svg_prefix("_liris_expression_blur_"),
            viewport,
            paints,
            visible,
            raster_grid,
        };
        if let Some(motion) = &motion {
            motion.write_shared(self, &hierarchy, output, &mut clip_index, &render)?;
        }
        for root in hierarchy.roots(self)? {
            self.write_svg_node(
                output,
                &hierarchy,
                root,
                &mut clip_index,
                &render,
                Matrix::IDENTITY,
                false,
            )?;
        }
        Ok(())
    }

    fn write_adjustment_marker(&self, layer: &Layer, output: &mut String, native: bool) -> bool {
        if layer.adjustment.is_none() {
            return false;
        }
        if native
            && layer
                .active_video_tint(self.symbol_frame.unwrap_or(0))
                .is_some()
        {
            // Only the native compositor interprets this ordered marker. It is
            // never painted by itself or included in editable SVG.
            writeln!(
                output,
                "  <rect id=\"{}\" width=\"1\" height=\"1\"/>",
                layer.id
            )
            .expect("writing to a String is infallible");
        }
        true
    }

    /// Adds underscores until no layer or group ID starts with the prefix.
    pub(crate) fn unused_svg_prefix(&self, prefix: &str) -> String {
        let mut prefix = prefix.to_owned();
        while self
            .layers
            .iter()
            .map(|layer| &layer.id)
            .chain(self.groups.iter().map(|group| &group.id))
            .any(|id| id.starts_with(&prefix))
        {
            prefix.push('_');
        }
        prefix
    }

    /// Opens the blur of one picture. The filter covers the artboard and what blurs into it.
    fn open_expression_blur(
        &self,
        id: &str,
        output: &mut String,
        render: &SvgRender<'_>,
        parent: Matrix,
    ) -> Result<bool, String> {
        let Some(radius) = self.expression_blur.get(id) else {
            return Ok(false);
        };
        let [left, top, right, bottom] =
            crate::timeline::motion_scene::svg::region(render.viewport, parent)?;
        let (x, y) = (left - 128.0, top - 128.0);
        let (width, height) = (right - left + 256.0, bottom - top + 256.0);
        let prefix = &render.blur_prefix;
        writeln!(output, "<defs><filter id=\"{prefix}{id}\" filterUnits=\"userSpaceOnUse\" x=\"{x}\" y=\"{y}\" width=\"{width}\" height=\"{height}\"><feGaussianBlur stdDeviation=\"{radius}\"/></filter></defs>\n<g filter=\"url(#{prefix}{id})\">")
            .expect("write blur to String");
        Ok(true)
    }

    /// Paints a layer or a group with all its effects. Each effect works on the whole picture.
    /// A matte source paints only when `as_source` is set.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn write_svg_node(
        &self,
        output: &mut String,
        hierarchy: &Hierarchy<'_>,
        id: &str,
        clip_index: &mut usize,
        render: &SvgRender<'_>,
        parent: Matrix,
        as_source: bool,
    ) -> Result<(), String> {
        if !render.visible.contains(id)
            || (!as_source && render.motion.is_some_and(|motion| motion.is_source(id)))
        {
            return Ok(());
        }
        let node = hierarchy.nodes[id];
        if let Node::Layer(index) = node {
            let layer = &self.layers[index];
            if !layer.visible
                || self.write_adjustment_marker(layer, output, render.raster_grid.is_some())
            {
                return Ok(());
            }
        }
        let blurred = self.open_expression_blur(id, output, render, parent)?;
        let (opened, parent) = match render.motion {
            Some(motion) => motion.open(self, node, output, render.visible, parent, as_source)?,
            None => (0, parent),
        };
        self.write_svg_picture(output, hierarchy, id, clip_index, render, parent)?;
        for _ in 0..opened + usize::from(blurred) {
            output.push_str("</g>\n");
        }
        Ok(())
    }

    fn write_svg_picture(
        &self,
        output: &mut String,
        hierarchy: &Hierarchy<'_>,
        id: &str,
        clip_index: &mut usize,
        render: &SvgRender<'_>,
        parent: Matrix,
    ) -> Result<(), String> {
        let paints = render.paints;
        let node = hierarchy.nodes[id];
        if let Node::Group(index) = node {
            paints.open_effects(output, id, &self.groups[index].blend);
        }
        match node {
            Node::Layer(index) => {
                self.layers[index].write_svg_rendered(
                    output,
                    paints,
                    render.raster_grid,
                    parent,
                )?;
            }
            Node::Group(index) => {
                let group = &self.groups[index];
                let world = parent.compose(group.transform)?;
                write!(output, "  <g id=\"{id}\"").expect("writing to a String is infallible");
                presentation::write_name(group.name.as_deref(), output);
                group.blend.write_group(output);
                if group.opacity != 1.0 {
                    let _ = write!(output, " opacity=\"{}\"", group.opacity);
                }
                if group.transform != Matrix::IDENTITY {
                    output.push_str(" transform=\"");
                    group.transform.write_svg(output);
                    output.push('"');
                }
                let mask = group.clip.as_deref().map(|mask| {
                    let Node::Layer(index) = hierarchy.nodes[mask] else {
                        unreachable!()
                    };
                    &self.layers[index]
                });
                let painted_mask = self.painted_svg_mask(hierarchy, group);
                if let Some(mask) = mask {
                    let clip_id = loop {
                        let generated = format!("_liris_clip_{}", *clip_index);
                        *clip_index += 1;
                        if !hierarchy.nodes.contains_key(generated.as_str()) {
                            break generated;
                        }
                    };
                    if painted_mask.is_none() {
                        write!(output, " clip-path=\"url(#{clip_id})\"")
                            .expect("writing to a String is infallible");
                    }
                    writeln!(
                        output,
                        ">\n  <defs><clipPath id=\"{clip_id}\" clipPathUnits=\"userSpaceOnUse\">"
                    )
                    .expect("writing to a String is infallible");
                    mask.write_svg_geometry(output, paints, SvgGeometryPaint::Clip, world)?;
                    output.push_str("  </clipPath></defs>\n");
                    if painted_mask.is_some() {
                        mask.write_mask_paint(output, false, &paints.gradients, world)?;
                        writeln!(output, "  <g clip-path=\"url(#{clip_id})\">")
                            .expect("writing to a String is infallible");
                    }
                } else {
                    output.push_str(">\n");
                }
                for member in &group.members {
                    if Some(member) != group.clip.as_ref() {
                        self.write_svg_node(
                            output, hierarchy, member, clip_index, render, world, false,
                        )?;
                    }
                }
                if let Some(mask) = painted_mask {
                    output.push_str("  </g>\n");
                    if render.raster_grid.is_some() && mask.uses_document_stroke() {
                        mask.write_fixed_stroke(output, world, true)?;
                    } else {
                        mask.write_mask_paint(output, true, &paints.gradients, world)?;
                    }
                }
                output.push_str("  </g>\n");
                paints.close_effects(output, id);
            }
        }
        Ok(())
    }
}

impl Layer {
    pub(crate) fn write_svg_rendered(
        &self,
        output: &mut String,
        paints: &SvgPaintIds,
        raster_grid: Option<RasterGrid>,
        parent: Matrix,
    ) -> Result<(), String> {
        paints.open_effects(output, &self.id, &self.blend);
        let fixed_stroke = raster_grid.is_some() && self.uses_document_stroke();
        if let Some(fill) = raster_grid.and_then(|grid| grid.thin_rectangle(self, parent)) {
            let _ = write!(
                output,
                "  <g id=\"{}\" opacity=\"{}\"",
                self.id, self.opacity
            );
            self.blend.write_layer(output);
            output.push_str(">\n");
            fill.write_svg(output, &self.fill);
            if fixed_stroke {
                self.write_fixed_stroke(output, parent, false)?;
            } else if self.stroke != "none" {
                self.write_svg_geometry(output, paints, SvgGeometryPaint::Stroke, parent)?;
            }
            output.push_str("  </g>\n");
        } else if !fixed_stroke {
            self.write_svg_geometry(output, paints, SvgGeometryPaint::Layer, parent)?;
        } else if self.fill == "none" && self.pattern.is_none() {
            self.write_fixed_stroke(output, parent, true)?;
        } else {
            let _ = write!(output, "  <g opacity=\"{}\"", self.opacity);
            self.blend.write_layer(output);
            output.push_str(">\n");
            self.write_svg_geometry(output, paints, SvgGeometryPaint::Fill, parent)?;
            self.write_fixed_stroke(output, parent, false)?;
            output.push_str("  </g>\n");
        }
        paints.close_effects(output, &self.id);
        Ok(())
    }

    fn validate_world_transform(&self, ancestor: Matrix) -> Result<(), String> {
        let result = || {
            let local = self.transform.unwrap_or(Matrix::IDENTITY);
            local.validate()?;
            let world = ancestor.compose(local)?;
            if world != Matrix::IDENTITY && matches!(self.kind, Shape::Path) {
                let sx = self.width / self.view_width.expect("validated width");
                let sy = self.height / self.view_height.expect("validated height");
                world.compose(Matrix([sx, 0.0, 0.0, sy, self.x, self.y]))?;
            }
            if let Some(raster) = &self.raster {
                let sx = self.width / f64::from(raster.width);
                let sy = self.height / f64::from(raster.height);
                world.compose(Matrix([sx, 0.0, 0.0, sy, self.x, self.y]))?;
            }
            Ok::<_, String>(())
        };
        result().map_err(|error| format!("layer {:?}: {error}", self.id))
    }

    fn write_mask_paint(
        &self,
        output: &mut String,
        stroke: bool,
        gradients: &GradientIds,
        parent: Matrix,
    ) -> Result<(), String> {
        if stroke && self.has_ink() {
            self.write_ink_mask(output)?;
        } else if stroke && self.stroke != "none" {
            let stroke = self.resolved_stroke(parent)?;
            write!(
                output,
                "  <use href=\"#{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{}\" opacity=\"{}\"",
                self.id, self.stroke, stroke.width, self.opacity
            ).expect("writing to a String is infallible");
            stroke.write_svg_style(output, true);
            self.blend.write_layer(output);
            output.push_str("/>\n");
        } else if !stroke && self.fill != "none" {
            let rule = if matches!(self.fill_rule, super::FillRule::Evenodd) {
                " fill-rule=\"evenodd\""
            } else {
                ""
            };
            let _ = write!(output, "  <use href=\"#{}\"", self.id);
            self.write_svg_fill(output, gradients, &BTreeMap::new());
            let _ = write!(output, "{rule} opacity=\"{}\"", self.opacity);
            self.blend.write_layer(output);
            output.push_str("/>\n");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn rectangle(id: &str) -> Value {
        json!({
            "op": "create", "kind": "rectangle", "id": id,
            "x": 10, "y": 10, "width": 20, "height": 12, "fill": "#135"
        })
    }

    fn document(ids: &[&str]) -> Document {
        let mut doc = Document::new(120, 96).unwrap();
        let adds: Vec<_> = ids.iter().map(|id| rectangle(id)).collect();
        doc.edit(&adds).unwrap();
        doc
    }

    fn leaf_ids(doc: &Document) -> Vec<&str> {
        doc.layers.iter().map(|layer| layer.id.as_str()).collect()
    }

    #[test]
    fn grouping_gathers_siblings_at_the_frontmost_old_position() {
        let mut doc = document(&["one", "two", "three", "four", "five"]);
        doc.edit(&[
            json!({"op":"select", "id":"three"}),
            json!({"op":"group", "id":"inner", "members":["four","two"]}),
            json!({"op":"group", "id":"outer", "members":["inner","one"]}),
        ])
        .unwrap();
        assert_eq!(leaf_ids(&doc), ["three", "one", "two", "four", "five"]);
        assert_eq!(
            doc.inspect()["groups"][0]["members"],
            json!(["two", "four"])
        );
        assert_eq!(
            doc.inspect()["groups"][1]["members"],
            json!(["one", "inner"])
        );
        assert_eq!(doc.inspect()["selection"], "three");
        let saved = serde_json::to_string(&doc).unwrap();
        let reopened: Document = serde_json::from_str(&saved).unwrap();
        assert_eq!(reopened.inspect(), doc.inspect());
        let svg = reopened.svg().unwrap();
        for (earlier, later) in [
            ("three", "outer"),
            ("outer", "one"),
            ("one", "inner"),
            ("inner", "two"),
            ("two", "four"),
            ("four", "five"),
        ] {
            assert!(
                svg.find(&format!("id=\"{earlier}\"")).unwrap()
                    < svg.find(&format!("id=\"{later}\"")).unwrap()
            );
        }
    }

    #[test]
    fn transforms_use_parent_coordinates_and_ungroup_keeps_nested_appearance() {
        let mut doc = document(&["base", "first", "second"]);
        doc.edit(&[
            json!({"op":"group", "id":"pair", "members":["first","second"]}),
            json!({"op":"group", "id":"top", "members":["base","pair"]}),
            json!({"op":"transform", "id":"pair", "matrix":[2,0,0,3,4,5]}),
            json!({"op":"transform", "id":"second", "matrix":[1,0,0,1,2,-1]}),
            json!({"op":"transform", "id":"top", "matrix":[0,1,-1,0,80,0]}),
            json!({"op":"transform", "id":"top", "matrix":[1,0,0,1,1,2]}),
        ])
        .unwrap();
        let svg = doc.svg().unwrap();
        assert!(svg.contains("id=\"top\" transform=\"matrix(0 1 -1 0 81 2)\""));
        assert!(svg.contains("id=\"pair\" transform=\"matrix(2 0 0 3 4 5)\""));
        doc.edit(&[json!({"op":"ungroup", "id":"top"})]).unwrap();
        assert_eq!(
            doc.inspect()["groups"][0]["transform"],
            json!([0.0, 2.0, -3.0, 0.0, 76.0, 6.0])
        );
        doc.edit(&[json!({"op":"ungroup", "id":"pair"})]).unwrap();
        assert_eq!(
            doc.inspect()["layers"][2]["transform"],
            json!([0.0, 2.0, -3.0, 0.0, 79.0, 10.0])
        );
        assert!(doc.inspect().get("groups").is_none());
        let reopened: Document = serde_json::from_value(doc.inspect()).unwrap();
        assert_eq!(reopened.svg().unwrap(), doc.svg().unwrap());
    }

    #[test]
    fn clipping_moves_mask_to_back_keeps_its_transform_and_releases_current_paint() {
        let mut doc = document(&["art", "_liris_clip_1", "outside"]);
        doc.edit(&[
            json!({"op":"create","kind":"path","id":"mask","x":3,"y":4,"width":40,"height":32,
                "d":"M0 0 L40 0 L40 32 L0 32 Z M10 10 L30 10 L30 20 L10 20 Z",
                "fill":"#e11","stroke":"#2ca","stroke_width":3,"fill_rule":"evenodd"}),
            json!({"op":"select","id":"mask"}),
        ])
        .unwrap();
        doc.edit(&[
            json!({"op":"select","id":"art"}),
            json!({"op":"group","id":"clip_group","members":["art","@selection","_liris_clip_1"]}),
            json!({"op":"group","id":"outer","members":["outside","clip_group"]}),
            json!({"op":"transform","id":"mask","matrix":[1,0.125,0,1,2,5]}),
            json!({"op":"clip","id":"clip_group","mask":"@selection"}),
        ])
        .unwrap();
        assert_eq!(doc.inspect()["selection"], "art");
        assert_eq!(
            doc.inspect()["groups"][0]["members"],
            json!(["mask", "art", "_liris_clip_1"])
        );
        assert_eq!(doc.inspect()["layers"][1]["id"], "mask");
        assert_eq!(doc.inspect()["layers"][1]["fill"], "none");
        assert_eq!(doc.inspect()["layers"][1]["stroke"], "none");
        let svg = doc.svg().unwrap();
        assert!(svg.contains("id=\"clip_group\" clip-path=\"url(#_liris_clip_2)\""));
        assert!(
            svg.contains(
                "matrix(1 0.125 0 1 2 5) translate(3 4) scale(1 1)\" clip-rule=\"evenodd\""
            )
        );
        assert_eq!(svg.matches("id=\"mask\"").count(), 1);
        assert!(!svg.contains("#e11"));
        assert!(
            doc.edit(&[json!({"op":"ungroup","id":"clip_group"})])
                .unwrap_err()
                .contains("unclip")
        );
        doc.edit(&[json!({"op":"set","id":"mask","fill":"#f80","stroke":"#5f0"})])
            .unwrap();
        let reopened: Document = serde_json::from_value(doc.inspect()).unwrap();
        let painted = reopened.svg().unwrap();
        assert!(painted.find("fill=\"#f80\"").unwrap() < painted.find("id=\"art\"").unwrap());
        assert!(painted.find("stroke=\"#5f0\"").unwrap() > painted.find("id=\"art\"").unwrap());
        assert_eq!(painted, doc.svg().unwrap());
        doc.edit(&[json!({"op":"unclip","id":"clip_group"})])
            .unwrap();
        assert_eq!(doc.inspect()["groups"][0]["clip"], Value::Null);
        let released = doc.svg().unwrap();
        assert!(!released.contains("<clipPath"));
        assert!(released.find("fill=\"#f80\"").unwrap() < released.find("id=\"art\"").unwrap());
        assert!(released.find("stroke=\"#5f0\"").unwrap() < released.find("id=\"art\"").unwrap());
    }

    #[test]
    fn protects_locked_descendants_and_rejects_invalid_group_edits_atomically() {
        let mut doc = document(&["one", "two", "three", "four"]);
        doc.edit(&[
            json!({"op":"group","id":"g","members":["one","two"]}),
            json!({"op":"set","id":"one","locked":true}),
        ])
        .unwrap();
        let prior = doc.inspect();
        for invalid in [
            json!({"op":"transform","id":"g","matrix":[1,0,0,1,4,5]}),
            json!({"op":"group","id":"outer","members":["g","three"]}),
            json!({"op":"ungroup","id":"g"}),
            json!({"op":"clip","id":"g","mask":"two"}),
            json!({"op":"delete","id":"one"}),
            json!({"op":"delete","id":"g"}),
            json!({"op":"reorder","id":"three","inside":"g"}),
            json!({"op":"duplicate","id":"g","new_id":"another"}),
            json!({"op":"group","id":"g","members":["three","four"]}),
            json!({"op":"group","id":"outer","members":["one","three"]}),
            json!({"op":"transform","id":"three","matrix":[1,2,2,4,4,5]}),
            json!({"op":"transform","id":"three","matrix":[1,0,0,1,4]}),
        ] {
            assert!(
                doc.edit(&[json!({"op":"move","id":"four","x":50,"y":20}), invalid])
                    .is_err()
            );
            assert_eq!(doc.inspect(), prior);
        }
        doc.edit(&[json!({"op":"transform","id":"three","matrix":[1e300,0,0,1e300,0,0]})])
            .unwrap();
        let prior = doc.inspect();
        let error = doc
            .edit(&[json!({"op":"transform","id":"three","matrix":[1e300,0,0,1e300,0,0]})])
            .unwrap_err();
        assert!(error.contains("finite"));
        assert_eq!(doc.inspect(), prior);
    }

    #[test]
    fn rejects_corrupt_saved_hierarchies() {
        let doc = document(&["one", "two", "three", "four"]);
        let group = |id, members, clip| json!({"id":id,"members":members,"clip":clip,"transform":[1,0,0,1,0,0]});
        for groups in [
            json!([group("g", vec!["one", "three"], None::<&str>)]),
            json!([group("g", vec!["two", "one"], None)]),
            json!([group("g", vec!["one", "missing"], None)]),
            json!([group("g", Vec::new(), None)]),
            json!([group("g", vec!["one", "two"], Some("three"))]),
            json!([
                group("g", vec!["one", "two"], None),
                group("h", vec!["two", "three"], None)
            ]),
            json!([
                group("g", vec!["one", "two"], None),
                group("g", vec!["three", "four"], None)
            ]),
            json!([group("one", vec!["three", "four"], None)]),
            json!([
                group("g", vec!["h", "one"], None),
                group("h", vec!["g", "two"], None)
            ]),
        ] {
            let mut state = doc.inspect();
            state["groups"] = groups;
            assert!(
                serde_json::from_value::<Document>(state.clone()).is_err(),
                "accepted {state}"
            );
        }
        let mut state = doc.inspect();
        state["layers"][1]["transform"] = json!([0, 0, 0, 0, 1, 2]);
        assert!(serde_json::from_value::<Document>(state).is_err());
    }

    #[test]
    fn rejects_composition_overflow_and_limits_nesting() {
        let mut doc = document(&["one", "two", "three"]);
        doc.edit(&[
            json!({"op":"group","id":"g","members":["one","two"]}),
            json!({"op":"transform","id":"one","matrix":[1,0,0,1,1e300,0]}),
        ])
        .unwrap();
        let prior = doc.inspect();
        assert!(
            doc.edit(&[json!({"op":"transform","id":"g","matrix":[1e300,0,0,1,0,0]})])
                .is_err()
        );
        assert_eq!(doc.inspect(), prior);

        let mut deep = doc.inspect();
        let layers = deep["layers"].as_array_mut().unwrap();
        let template = layers[1].clone();
        for index in 0..MAX_GROUP_DEPTH {
            let mut layer = template.clone();
            layer["id"] = json!(format!("extra{index}"));
            layers.insert(index + 2, layer);
        }
        let groups = deep["groups"].as_array_mut().unwrap();
        let mut inner = "g".to_string();
        for index in 0..MAX_GROUP_DEPTH {
            let id = format!("parent{index}");
            groups.push(json!({"id":id,"members":[inner,format!("extra{index}")],
                "clip":null,"transform":[1,0,0,1,0,0]}));
            inner = id;
        }
        let error = serde_json::from_value::<Document>(deep).unwrap_err();
        assert!(error.to_string().contains("nesting"));
    }
}
