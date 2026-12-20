use std::{collections::BTreeMap, fmt::Write};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    Document, Group, Layer, PathData, Shape,
    groups::{Hierarchy, Matrix},
    path::Segment,
    valid_layer_id,
};

pub const MAX_OBJECT_BLEND_STEPS: u8 = 32;
const MAX_BLENDS: usize = 12;
const MAX_TOTAL_STEPS: usize = 128;
const MAX_PATH_COMMANDS: usize = 64;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct ObjectBlend {
    pub(super) keys: [String; 2],
    steps: u8,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum ObjectBlendEdit {
    Create {
        id: String,
        members: [String; 2],
        steps: u8,
    },
    SetSteps {
        id: String,
        steps: u8,
    },
    Release {
        id: String,
    },
    Expand {
        id: String,
    },
}

impl ObjectBlendEdit {
    pub(super) fn resolve_initial(&mut self, doc: &Document) -> Result<(), String> {
        match self {
            Self::Create { members, .. } => doc.resolve_member_selections(members),
            Self::SetSteps { id, .. } | Self::Release { id } | Self::Expand { id } => {
                if id == "@selection" {
                    *id = doc.blend_id(id)?.to_owned();
                }
                Ok(())
            }
        }
    }
}

/// Geometry already evaluated in the endpoints' common parent coordinates.
struct Pair<'a> {
    keys: [&'a Layer; 2],
    colors: [[u8; 3]; 2],
    offset: [[f64; 2]; 2],
    paths: [Option<Vec<Segment>>; 2],
}

fn color(fill: &str) -> Result<[u8; 3], String> {
    if !crate::valid_hex_paint(fill) {
        return Err("Object blend endpoints require solid RGB fills".into());
    }
    let hex = &fill[1..];
    let value = u32::from_str_radix(hex, 16).expect("validated hex paint");
    if hex.len() == 3 {
        Ok([
            ((value >> 8) & 15) as u8 * 17,
            ((value >> 4) & 15) as u8 * 17,
            (value & 15) as u8 * 17,
        ])
    } else {
        Ok([(value >> 16) as u8, (value >> 8) as u8, value as u8])
    }
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a * (1.0 - t) + b * t
}

impl Pair<'_> {
    fn new<'a>(keys: [&'a Layer; 2]) -> Result<Pair<'a>, String> {
        let [a, b] = keys;
        if !matches!(
            (&a.kind, &b.kind),
            (Shape::Rectangle, Shape::Rectangle)
                | (Shape::Ellipse, Shape::Ellipse)
                | (Shape::Path, Shape::Path)
        ) {
            return Err(
                "Blend two rectangles, two ellipses, or two paths with matching commands".into(),
            );
        }
        let mut offset = [[0.0; 2]; 2];
        let mut paths = [None, None];
        for (i, key) in keys.iter().enumerate() {
            if !key.visible
                || key.locked
                || key.track_locked
                || key.guide
                || key.opacity != 1.0
                || !key.blend.is_normal()
                || key.stroke != "none"
                || key.gradient.is_some()
                || key.pattern.is_some()
                || key.fill_token.is_some()
                || key.stroke_token.is_some()
                || !key.effects.is_empty()
                || key.raster.is_some()
                || key.typography.is_some()
                || key.envelope.is_some()
                || key.instance.is_some()
                || key.adjustment.is_some()
                || !key.keyframes.is_empty()
                || key.span.is_some()
            {
                return Err("Object blends require ordinary visible, unlocked, opaque, solid-filled shapes without strokes or effects".into());
            }
            let [a, b, c, d, x, y] = key.transform.unwrap_or(Matrix::IDENTITY).0;
            if [a, b, c, d] != [1.0, 0.0, 0.0, 1.0] {
                return Err("Object blend endpoints may be translated but not rotated, skewed, or scaled by transforms".into());
            }
            offset[i] = [x + key.x, y + key.y];
            paths[i] = key
                .d
                .as_ref()
                .map(|path| path.bounded_segments(MAX_PATH_COMMANDS))
                .transpose()
                .map_err(|_| {
                    format!("Object blend paths are limited to {MAX_PATH_COMMANDS} commands")
                })?;
        }
        if let [Some(a), Some(b)] = &paths
            && (a.len() != b.len()
                || a.iter().zip(b).any(|(a, b)| a.command != b.command)
                || std::mem::discriminant(&keys[0].fill_rule)
                    != std::mem::discriminant(&keys[1].fill_rule))
        {
            return Err("Object blend paths need the same command sequence and fill rule".into());
        }
        Ok(Pair {
            keys,
            colors: [color(a.fill.as_str())?, color(b.fill.as_str())?],
            offset,
            paths,
        })
    }

    fn step(&self, id: String, t: f64) -> Result<Layer, String> {
        let [a, b] = self.keys;
        let mut next = a.clone();
        next.id = id;
        next.name = None;
        next.transform = None;
        next.locked = true;
        next.x = lerp(self.offset[0][0], self.offset[1][0], t);
        next.y = lerp(self.offset[0][1], self.offset[1][1], t);
        next.width = lerp(a.width, b.width, t);
        next.height = lerp(a.height, b.height, t);
        let rgb = [0, 1, 2].map(|channel| {
            lerp(
                f64::from(self.colors[0][channel]),
                f64::from(self.colors[1][channel]),
                t,
            )
            .round() as u8
        });
        next.fill = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
        if let [Some(left), Some(right)] = &self.paths {
            let widths = [
                a.width / a.view_width.unwrap(),
                b.width / b.view_width.unwrap(),
            ];
            let heights = [
                a.height / a.view_height.unwrap(),
                b.height / b.view_height.unwrap(),
            ];
            let mut path = String::new();
            for (left, right) in left.iter().zip(right) {
                write!(path, "{}", char::from(left.command)).expect("writing to String");
                for (index, (first, second)) in
                    left.coordinates.iter().zip(&right.coordinates).enumerate()
                {
                    let scale = if index % 2 == 0 { widths } else { heights };
                    let position = lerp(first.value * scale[0], second.value * scale[1], t);
                    write!(path, " {position}").expect("writing to String");
                }
                path.push(' ');
            }
            next.view_width = Some(next.width);
            next.view_height = Some(next.height);
            next.d = Some(PathData::try_from(path)?);
        }
        Ok(next)
    }
}

fn step_id(id: &str, index: u8) -> String {
    format!("{id}-step-{index}")
}

fn member_ids(id: &str, blend: &ObjectBlend) -> Vec<String> {
    std::iter::once(blend.keys[0].clone())
        .chain((1..=blend.steps).map(|index| step_id(id, index)))
        .chain(std::iter::once(blend.keys[1].clone()))
        .collect()
}

fn serialize(layer: &Layer) -> Result<Vec<u8>, String> {
    serde_json::to_vec(layer).map_err(|error| error.to_string())
}

pub(super) type Guard = BTreeMap<String, (ObjectBlend, Vec<Vec<u8>>)>;

impl Document {
    fn require_blend_workspace(&self) -> Result<(), String> {
        if self.timeline.is_some() || self.symbols.is_some() || self.publication.is_some() {
            return Err("Live object blends are supported in ordinary static Draw artwork".into());
        }
        Ok(())
    }

    fn blend_pair(&self, blend: &ObjectBlend) -> Result<Pair<'_>, String> {
        Pair::new([
            &self.layers[self.layer_index(&blend.keys[0])?],
            &self.layers[self.layer_index(&blend.keys[1])?],
        ])
    }

    fn blend_steps(&self, id: &str, blend: &ObjectBlend) -> Result<Vec<Layer>, String> {
        let pair = self.blend_pair(blend)?;
        (1..=blend.steps)
            .map(|index| {
                pair.step(
                    step_id(id, index),
                    f64::from(index) / f64::from(blend.steps + 1),
                )
            })
            .collect()
    }

    fn validate_blend_group(&self, group: &Group, blend: &ObjectBlend) -> Result<(), String> {
        if group.id.len() > 64
            || !(1..=MAX_OBJECT_BLEND_STEPS).contains(&blend.steps)
            || blend.keys[0] == blend.keys[1]
            || group.members != member_ids(&group.id, blend)
            || !group.blend.is_pass_through()
            || !group.visible
            || group.opacity != 1.0
            || group.frame.is_some()
            || group.clip.is_some()
            || self
                .groups
                .iter()
                .any(|parent| parent.members.contains(&group.id))
        {
            return Err("Live object blend structure changed; release or expand before editing its group membership or presentation".into());
        }
        Ok(())
    }

    pub(super) fn object_blend_guard(&self) -> Result<Guard, String> {
        let mut guard = Guard::new();
        for group in &self.groups {
            let Some(blend) = &group.object_blend else {
                continue;
            };
            self.validate_blend_group(group, blend)?;
            let actual = (1..=blend.steps)
                .map(|index| {
                    let member = self.layer_index(&step_id(&group.id, index))?;
                    serialize(&self.layers[member])
                })
                .collect::<Result<_, String>>()?;
            guard.insert(group.id.clone(), (blend.clone(), actual));
        }
        Ok(guard)
    }

    pub(super) fn settle_object_blends(&mut self, previous: &Guard) -> Result<(), String> {
        if &self.object_blend_guard()? != previous {
            return Err("Generated object blend steps cannot be changed or removed; release or expand the blend first".into());
        }
        if previous.is_empty() {
            return Ok(());
        }
        self.require_blend_workspace()?;
        for (id, (blend, _)) in previous {
            for step in self.blend_steps(id, blend)? {
                let index = self.layer_index(&step.id)?;
                self.layers[index] = step;
            }
        }
        Ok(())
    }

    pub(super) fn validate_object_blends(&self) -> Result<(), String> {
        let guard = self.object_blend_guard()?;
        if guard.is_empty() {
            return Ok(());
        }
        self.require_blend_workspace()?;
        if guard.len() > MAX_BLENDS
            || guard
                .values()
                .map(|(blend, _)| usize::from(blend.steps))
                .sum::<usize>()
                > MAX_TOTAL_STEPS
        {
            return Err("Live object blend project budget exceeded".into());
        }
        for (id, (blend, actual)) in guard {
            let expected = self
                .blend_steps(&id, &blend)?
                .iter()
                .map(serialize)
                .collect::<Result<Vec<_>, _>>()?;
            if actual != expected {
                return Err(
                    "Saved object blend steps do not match their editable endpoints".into(),
                );
            }
        }
        Ok(())
    }

    // Selection is always a leaf. Blend actions can address its live parent.
    fn blend_id<'a>(&'a self, id: &'a str) -> Result<&'a str, String> {
        if id != "@selection" {
            return Ok(id);
        }
        let selected = self.resolve_selection(id)?;
        self.groups
            .iter()
            .find(|g| g.object_blend.is_some() && g.members.iter().any(|key| key == selected))
            .map(|g| g.id.as_str())
            .ok_or_else(|| "Select an editable object blend member".to_owned())
    }

    fn resize_object_blend(&mut self, id: &str, steps: u8) -> Result<(), String> {
        if !(1..=MAX_OBJECT_BLEND_STEPS).contains(&steps) {
            return Err(format!(
                "Object blends require 1 to {MAX_OBJECT_BLEND_STEPS} intermediate steps"
            ));
        }
        let group_index = Hierarchy::new(self)?.group_index(id)?;
        let old = self.groups[group_index]
            .object_blend
            .clone()
            .ok_or("Select an editable object blend")?;
        if old.steps == steps {
            return Ok(());
        }
        let total = self
            .groups
            .iter()
            .filter(|group| group.id != id)
            .filter_map(|group| group.object_blend.as_ref())
            .map(|blend| usize::from(blend.steps))
            .sum::<usize>();
        if total + usize::from(steps) > MAX_TOTAL_STEPS {
            return Err("Live object blend step budget exceeded".into());
        }
        let tree = Hierarchy::new(self)?;
        let roots = tree
            .roots(self)?
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        for index in old.steps + 1..=steps {
            if tree.nodes.contains_key(step_id(id, index).as_str()) {
                return Err("An existing object ID collides with a generated blend step".into());
            }
        }
        let updated = ObjectBlend {
            keys: old.keys,
            steps,
        };
        let derived = self.blend_steps(id, &updated)?;
        self.layers
            .retain(|layer| !(1..=old.steps).any(|index| layer.id == step_id(id, index)));
        self.layers.extend(derived);
        if self.selection.as_ref().is_some_and(|selected| {
            (steps + 1..=old.steps).any(|index| step_id(id, index) == *selected)
        }) {
            self.selection = Some(updated.keys[0].clone());
        }
        self.groups[group_index].members = member_ids(id, &updated);
        self.groups[group_index].object_blend = Some(updated);
        self.reorder_leaves(&roots)
    }

    pub(super) fn edit_object_blend(&mut self, edit: ObjectBlendEdit) -> Result<(), String> {
        match edit {
            ObjectBlendEdit::Create { id, members, steps } => {
                self.require_blend_workspace()?;
                if id.len() > 64
                    || !valid_layer_id(&id)
                    || self
                        .groups
                        .iter()
                        .filter(|group| group.object_blend.is_some())
                        .count()
                        >= MAX_BLENDS
                {
                    return Err(format!(
                        "Use a valid blend ID of at most 64 bytes and at most {MAX_BLENDS} live blends"
                    ));
                }
                let tree = Hierarchy::new(self)?;
                let roots = tree.roots(self)?;
                let [first, second] = members
                    .each_ref()
                    .map(|member| roots.iter().position(|&root| root == member.as_str()));
                if !matches!((first,second),(Some(a),Some(b)) if a.abs_diff(b)==1) {
                    return Err(
                        "Choose two adjacent, ungrouped endpoint shapes in paint order".into(),
                    );
                }
                self.blend_pair(&ObjectBlend {
                    keys: members.clone(),
                    steps,
                })?;
                self.group(id.clone(), members.to_vec())?;
                let index = Hierarchy::new(self)?.group_index(&id)?;
                let keys: [String; 2] = self.groups[index]
                    .members
                    .clone()
                    .try_into()
                    .expect("two validated keys");
                self.selection = Some(keys[0].clone());
                self.groups[index].object_blend = Some(ObjectBlend { keys, steps: 0 });
                self.resize_object_blend(&id, steps)?;
            }
            ObjectBlendEdit::SetSteps { id, steps } => self.resize_object_blend(&id, steps)?,
            ObjectBlendEdit::Release { id } => {
                let index = Hierarchy::new(self)?.group_index(&id)?;
                let blend = self.groups[index]
                    .object_blend
                    .take()
                    .ok_or("Select an editable object blend")?;
                self.layers
                    .retain(|layer| !(1..=blend.steps).any(|i| layer.id == step_id(&id, i)));
                self.groups[index].members = blend.keys.to_vec();
                self.ungroup(&id)?;
                self.selection = Some(blend.keys[0].clone());
            }
            ObjectBlendEdit::Expand { id } => {
                let index = Hierarchy::new(self)?.group_index(&id)?;
                let blend = self.groups[index]
                    .object_blend
                    .take()
                    .ok_or("Select an editable object blend")?;
                for step in 1..=blend.steps {
                    let index = self.layer_index(&step_id(&id, step))?;
                    self.layers[index].locked = false;
                }
            }
        }
        Ok(())
    }

    /// Render a read-only create or step-count preview through the ordinary Draw exporters.
    pub fn preview_draw_object_blend(
        &self,
        edit: Value,
        board: Option<&str>,
    ) -> Result<Value, String> {
        let action = edit["action"]
            .as_str()
            .ok_or("Select an object blend preview action")?;
        if !matches!(action, "create" | "set_steps") {
            return Err(
                "Object blend preview supports creating a blend or changing its step count".into(),
            );
        }
        let id = edit["id"].as_str().ok_or("Select an object blend ID")?;
        let id = self.blend_id(id)?;
        let mut preview = self.clone();
        preview.edit(&[json!({"op":"object_blend","edit":edit})])?;
        let mut report = preview.read_draw_object_blends(Some(id))?;
        report["svg"] = json!(match board {
            Some(board) => preview.svg_for_board(board)?,
            None => preview.svg()?,
        });
        Ok(report)
    }

    /// Inspect the saved blend group and its derived geometry in paint order.
    pub fn read_draw_object_blends(&self, id: Option<&str>) -> Result<Value, String> {
        let mut result = Vec::new();
        let target = id.map(|id| self.blend_id(id)).transpose()?;
        for group in &self.groups {
            let Some(blend) = &group.object_blend else {
                continue;
            };
            if target.is_some_and(|id| id != group.id) {
                continue;
            }
            let geometry=group.members.iter().map(|id|{
                let layer=&self.layers[self.layer_index(id)?];
                Ok(json!({"id":id,"kind":layer.kind,"fill":layer.fill,"x":layer.x,"y":layer.y,
                          "width":layer.width,"height":layer.height,"transform":layer.transform,"locked":layer.locked}))
            }).collect::<Result<Vec<_>,String>>()?;
            result.push(json!({"id":group.id,"steps":blend.steps,"keys":blend.keys,"transform":group.transform,"geometry":geometry}));
        }
        if target.is_some() && result.is_empty() {
            return Err("Unknown editable object blend".into());
        }
        Ok(json!({"blends":result}))
    }
}
