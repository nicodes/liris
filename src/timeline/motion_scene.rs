//! Frame-exact picture masks, track mattes and a front-facing 2.5D rig.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Document;

pub(crate) mod stack;
mod stage_camera;
pub(crate) mod svg;

#[cfg(test)]
mod tests;

pub const MOTION_MAX_LAYERS: usize = 24;
pub const MOTION_MAX_KEYS: usize = 128;
pub const MOTION_MAX_PIXELS: u64 = 2_073_600;
const MAX_POSITION: f64 = 16_384.0;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Ease {
    #[default]
    Linear,
    Hold,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Key<T> {
    frame: u32,
    value: T,
    #[serde(default)]
    interpolation: Ease,
}

trait KeyValue: Copy {
    fn valid(self) -> bool;
    fn lerp(self, next: Self, time: f64) -> Self;
}

fn coordinate(value: f64) -> bool {
    (-MAX_POSITION..=MAX_POSITION).contains(&value)
}

fn interpolate(start: f64, end: f64, time: f64) -> f64 {
    start + (end - start) * time
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MaskPose {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    opacity: f64,
}

impl KeyValue for MaskPose {
    fn valid(self) -> bool {
        coordinate(self.x)
            && coordinate(self.y)
            && (0.0..=MAX_POSITION).contains(&self.width)
            && (0.0..=MAX_POSITION).contains(&self.height)
            && (0.0..=1.0).contains(&self.opacity)
    }

    fn lerp(self, next: Self, time: f64) -> Self {
        Self {
            x: interpolate(self.x, next.x, time),
            y: interpolate(self.y, next.y, time),
            width: interpolate(self.width, next.width, time),
            height: interpolate(self.height, next.height, time),
            opacity: interpolate(self.opacity, next.opacity, time),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CameraPose {
    x: f64,
    y: f64,
    zoom: f64,
    distance: f64,
}

impl KeyValue for CameraPose {
    fn valid(self) -> bool {
        coordinate(self.x)
            && coordinate(self.y)
            && (1.0..=8192.0).contains(&self.zoom)
            && (1.0..=8192.0).contains(&self.distance)
    }

    fn lerp(self, next: Self, time: f64) -> Self {
        Self {
            x: interpolate(self.x, next.x, time),
            y: interpolate(self.y, next.y, time),
            zoom: interpolate(self.zoom, next.zoom, time),
            distance: interpolate(self.distance, next.distance, time),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LightPose {
    intensity: f64,
    color: [f64; 3],
}

impl KeyValue for LightPose {
    fn valid(self) -> bool {
        (0.0..=4.0).contains(&self.intensity)
            && self.color.iter().all(|tone| (0.0..=1.0).contains(tone))
    }

    fn lerp(self, next: Self, time: f64) -> Self {
        Self {
            intensity: interpolate(self.intensity, next.intensity, time),
            color: std::array::from_fn(|index| {
                interpolate(self.color[index], next.color[index], time)
            }),
        }
    }
}

impl KeyValue for f64 {
    fn valid(self) -> bool {
        coordinate(self)
    }

    fn lerp(self, next: Self, time: f64) -> Self {
        interpolate(self, next, time)
    }
}

fn validate_keys<T: KeyValue>(keys: &[Key<T>], frames: u32, channel: &str) -> Result<(), String> {
    if keys.len() > MOTION_MAX_KEYS
        || keys.windows(2).any(|pair| pair[0].frame >= pair[1].frame)
        || keys.iter().any(|key| key.frame >= frames)
    {
        return Err(format!(
            "{channel} needs at most {MOTION_MAX_KEYS} ordered keys inside the timeline"
        ));
    }
    if keys.iter().any(|key| !key.value.valid()) {
        return Err(format!("{channel} key values are out of range"));
    }
    Ok(())
}

fn put_key<T: KeyValue>(keys: &mut Vec<Key<T>>, key: Key<T>) -> Result<(), String> {
    match keys.binary_search_by_key(&key.frame, |entry| entry.frame) {
        Ok(index) => keys[index] = key,
        Err(index) if keys.len() < MOTION_MAX_KEYS => keys.insert(index, key),
        Err(_) => {
            return Err(format!(
                "motion channels support up to {MOTION_MAX_KEYS} keys"
            ));
        }
    }
    Ok(())
}

fn remove_key<T>(keys: &mut Vec<Key<T>>, frame: u32) -> Result<(), String> {
    let index = keys
        .binary_search_by_key(&frame, |key| key.frame)
        .map_err(|_| "no motion key at that frame")?;
    keys.remove(index);
    Ok(())
}

fn at<T: KeyValue>(keys: &[Key<T>], frame: u32) -> Option<T> {
    let next = keys.partition_point(|key| key.frame <= frame);
    if next == 0 {
        return keys.first().map(|key| key.value);
    }
    let left = &keys[next - 1];
    let Some(right) = keys.get(next) else {
        return Some(left.value);
    };
    if matches!(left.interpolation, Ease::Hold) {
        return Some(left.value);
    }
    let time = f64::from(frame - left.frame) / f64::from(right.frame - left.frame);
    Some(left.value.lerp(right.value, time))
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum MatteMode {
    Alpha,
    AlphaInverted,
    Luma,
    LumaInverted,
}

impl MatteMode {
    fn luma(self) -> bool {
        matches!(self, Self::Luma | Self::LumaInverted)
    }

    fn invert(self) -> bool {
        matches!(self, Self::AlphaInverted | Self::LumaInverted)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Matte {
    pub(crate) source: String,
    mode: MatteMode,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Effects {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    mask: Vec<Key<MaskPose>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    shape_masks: Vec<stack::Item>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    depth: Vec<Key<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    matte: Option<Matte>,
}

impl Effects {
    fn is_empty(&self) -> bool {
        self.mask.is_empty()
            && self.shape_masks.is_empty()
            && self.depth.is_empty()
            && self.matte.is_none()
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct MotionScene {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    stage_camera: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    camera: Vec<Key<CameraPose>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    light: Vec<Key<LightPose>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    layers: BTreeMap<String, Effects>,
}

impl MotionScene {
    fn is_empty(&self) -> bool {
        self.camera.is_empty() && self.light.is_empty() && self.layers.is_empty()
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Channel {
    Mask,
    Depth,
    Camera,
    Light,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum MotionEdit {
    SetMaskKey {
        layer: String,
        key: Key<MaskPose>,
    },
    SetMaskStack {
        layer: String,
        shapes: Vec<stack::Item>,
    },
    SetDepthKey {
        layer: String,
        key: Key<f64>,
    },
    AddStageCamera {},
    SetStageCamera {
        frame: u32,
        x: f64,
        y: f64,
        zoom: f64,
        #[serde(default)]
        interpolation: Ease,
    },
    RemoveStageCamera {
        frame: Option<u32>,
    },
    SetCameraKey {
        key: Key<CameraPose>,
    },
    SetLightKey {
        key: Key<LightPose>,
    },
    SetMatte {
        layer: String,
        matte: Option<Matte>,
    },
    RemoveKey {
        channel: Channel,
        layer: Option<String>,
        frame: u32,
    },
    ClearLayer {
        layer: String,
    },
    Clear {},
}

#[derive(Clone, Debug, Serialize)]
struct LayerSample {
    #[serde(skip_serializing_if = "Option::is_none")]
    mask: Option<MaskPose>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    shape_masks: Vec<stack::Item>,
    #[serde(skip_serializing_if = "Option::is_none")]
    depth: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    matte: Option<Matte>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct MotionFrame {
    frame: u32,
    camera: Option<CameraPose>,
    light: Option<LightPose>,
    layers: BTreeMap<String, LayerSample>,
}

impl MotionScene {
    fn sample(&self, frame: u32) -> MotionFrame {
        MotionFrame {
            frame,
            camera: at(&self.camera, frame),
            light: at(&self.light, frame),
            layers: self
                .layers
                .iter()
                .map(|(id, effects)| {
                    (
                        id.clone(),
                        LayerSample {
                            mask: at(&effects.mask, frame),
                            shape_masks: effects.shape_masks.clone(),
                            depth: at(&effects.depth, frame),
                            matte: effects.matte.clone(),
                        },
                    )
                })
                .collect(),
        }
    }
}

impl Document {
    /// Accepts what paints as one picture: a layer, a group, a symbol or a composition, at any depth.
    pub(crate) fn require_picture(&self, id: &str, effect: &str) -> Result<(), String> {
        if !self.groups.iter().any(|group| group.id == id)
            && !self.layers.iter().any(|layer| layer.id == id)
        {
            return Err(format!("{effect} name an unknown layer or group {id:?}"));
        }
        if self
            .multicam
            .as_ref()
            .is_some_and(|project| project.owns_layer(id))
        {
            return Err(format!(
                "{effect} do not work on the multicam layer {id:?}; flatten the multicam first"
            ));
        }
        if let Some(group) = self
            .groups
            .iter()
            .find(|group| group.clip.as_deref() == Some(id))
        {
            return Err(format!(
                "{effect} do not work on {id:?}, the clip mask of group {:?}; use the group",
                group.id
            ));
        }
        Ok(())
    }

    /// The groups that contain a layer or a group, from the inside out.
    fn containers<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a str> {
        std::iter::successors(Some(id), |id| {
            self.groups
                .iter()
                .find(|group| group.members.iter().any(|member| member == id))
                .map(|group| group.id.as_str())
        })
        .skip(1)
        .take(64)
    }

    pub(crate) fn is_motion_matte_source(&self, id: &str) -> bool {
        self.motion_scene.as_ref().is_some_and(|scene| {
            scene.layers.values().any(|effects| {
                effects
                    .matte
                    .as_ref()
                    .is_some_and(|matte| matte.source == id)
            })
        })
    }

    pub(crate) fn has_motion_through_dependency(&self, id: &str) -> bool {
        self.motion_scene
            .as_ref()
            .is_some_and(|scene| scene.layers.contains_key(id))
            || self.is_motion_matte_source(id)
    }

    pub(crate) fn has_motion_depth(&self, id: &str) -> bool {
        self.motion_scene
            .as_ref()
            .and_then(|scene| scene.layers.get(id))
            .is_some_and(|effects| !effects.depth.is_empty())
    }

    pub(crate) fn validate_motion(&self) -> Result<(), String> {
        let Some(scene) = &self.motion_scene else {
            return Ok(());
        };
        let timeline = self.require_timeline()?;
        let boards = self.artboards();
        if boards.len() != 1
            || boards[0].width > MAX_POSITION
            || boards[0].height > MAX_POSITION
            || boards[0].width.ceil() * boards[0].height.ceil() > MOTION_MAX_PIXELS as f64
        {
            return Err(format!(
                "motion effects need one artboard of at most {MOTION_MAX_PIXELS} pixels"
            ));
        }
        if scene.is_empty() || scene.layers.len() > MOTION_MAX_LAYERS {
            return Err(format!(
                "motion effects need 1 to {MOTION_MAX_LAYERS} layer entries or an active camera or light"
            ));
        }
        validate_keys(&scene.camera, timeline.frames, "camera")?;
        scene.validate_stage_camera()?;
        validate_keys(&scene.light, timeline.frames, "ambient light")?;
        let mut mattes = BTreeSet::new();
        for (id, effects) in &scene.layers {
            self.require_picture(id, "motion effects")?;
            if effects.is_empty() {
                return Err("motion effects contain an empty layer entry".into());
            }
            validate_keys(&effects.mask, timeline.frames, "mask")?;
            stack::validate(&effects.shape_masks)?;
            validate_keys(&effects.depth, timeline.frames, "depth")?;
            if let Some(matte) = &effects.matte {
                self.require_picture(&matte.source, "motion effects")?;
                if matte.source == *id
                    || self.containers(id).any(|group| group == matte.source)
                    || self.containers(&matte.source).any(|group| group == id)
                {
                    return Err(format!(
                        "the matte source {:?} and the layer {id:?} must be separate pictures, one not inside the other",
                        matte.source
                    ));
                }
                if let Some((other, _)) = scene.layers.iter().find(|(other, effects)| {
                    effects.matte.is_some()
                        && (**other == matte.source
                            || self.containers(other).any(|group| group == matte.source))
                }) {
                    return Err(format!(
                        "the matte source {:?} cannot have or contain a track matte (on {other:?})",
                        matte.source
                    ));
                }
                mattes.insert(&matte.source);
            }
            if !effects.depth.is_empty()
                && let Some(group) = self.containers(id).find(|group| {
                    scene
                        .layers
                        .get(*group)
                        .is_some_and(|item| !item.depth.is_empty())
                })
            {
                return Err(format!(
                    "{id:?} is inside {group:?}, which has a depth already; keep the depth on one of them"
                ));
            }
            if !effects.depth.is_empty() && !scene.camera.is_empty() {
                let frames = effects
                    .depth
                    .iter()
                    .map(|key| key.frame)
                    .chain(scene.camera.iter().map(|key| key.frame));
                for frame in frames.flat_map(|frame| [frame, frame.saturating_sub(1)]) {
                    let camera = at(&scene.camera, frame).expect("camera keys");
                    let depth = at(&effects.depth, frame).expect("depth keys");
                    let distance = camera.distance + depth;
                    if distance < 1.0 || !(0.03125..=32.0).contains(&(camera.zoom / distance)) {
                        return Err(format!(
                            "camera must stay in front of layer {id:?} with projection scale from 1/32 to 32"
                        ));
                    }
                }
            }
        }
        if scene.layers.len()
            + mattes
                .iter()
                .filter(|id| !scene.layers.contains_key(**id))
                .count()
            > MOTION_MAX_LAYERS
        {
            return Err(format!(
                "motion effects support at most {MOTION_MAX_LAYERS} layer and matte references"
            ));
        }
        Ok(())
    }

    /// Removes the motion effects of a deleted object.
    pub(crate) fn forget_motion(&mut self, id: &str) {
        let Some(scene) = &mut self.motion_scene else {
            return;
        };
        if scene.layers.contains_key(id) {
            let scene = Arc::make_mut(scene);
            scene.layers.remove(id);
            if scene.is_empty() {
                self.motion_scene = None;
            }
        }
    }

    pub(crate) fn edit_motion(&mut self, edit: MotionEdit) -> Result<(), String> {
        let target = match &edit {
            MotionEdit::SetMaskKey { layer, .. }
            | MotionEdit::SetMaskStack { layer, .. }
            | MotionEdit::SetDepthKey { layer, .. }
            | MotionEdit::SetMatte { layer, .. }
            | MotionEdit::ClearLayer { layer }
            | MotionEdit::RemoveKey {
                layer: Some(layer), ..
            } => Some(layer.as_str()),
            _ => None,
        };
        if let Some(id) = target {
            self.require_picture(id, "motion effects")?;
            crate::groups::Hierarchy::new(self)?.unlocked(self, id)?;
        }
        if matches!(edit, MotionEdit::Clear {}) {
            self.motion_scene = None;
            return Ok(());
        }
        let board =
            matches!(edit, MotionEdit::AddStageCamera {}).then(|| self.artboards()[0].clone());
        let scene = Arc::make_mut(self.motion_scene.get_or_insert_with(Default::default));
        match edit {
            MotionEdit::SetMaskKey { layer, key } => {
                put_key(&mut scene.layers.entry(layer).or_default().mask, key)?
            }
            MotionEdit::SetMaskStack { layer, shapes } => {
                stack::validate(&shapes)?;
                let effects = scene.layers.entry(layer).or_default();
                if effects.shape_masks == shapes {
                    return Err("This layer mask stack is already saved".into());
                }
                effects.shape_masks = shapes;
            }
            MotionEdit::SetDepthKey { layer, key } => {
                put_key(&mut scene.layers.entry(layer).or_default().depth, key)?
            }
            MotionEdit::AddStageCamera {} => {
                scene.add_stage_camera(board.as_ref().expect("stage board"))?
            }
            MotionEdit::SetStageCamera {
                frame,
                x,
                y,
                zoom,
                interpolation,
            } => scene.set_stage_camera(frame, x, y, zoom, interpolation)?,
            MotionEdit::RemoveStageCamera { frame } => scene.remove_stage_camera(frame)?,
            MotionEdit::SetCameraKey { key } => {
                if scene.stage_camera {
                    return Err("edit the existing whole-stage camera in Draw".into());
                }
                put_key(&mut scene.camera, key)?;
            }
            MotionEdit::SetLightKey { key } => put_key(&mut scene.light, key)?,
            MotionEdit::SetMatte { layer, matte } => {
                scene.layers.entry(layer).or_default().matte = matte
            }
            MotionEdit::ClearLayer { layer } => {
                if scene.layers.remove(&layer).is_none() {
                    return Err("this layer has no motion effects".into());
                }
            }
            MotionEdit::RemoveKey {
                channel,
                layer,
                frame,
            } => {
                match (channel, layer) {
                    (Channel::Camera, None) => {
                        if scene.stage_camera {
                            return Err("remove keys from the whole-stage camera in Draw".into());
                        }
                        remove_key(&mut scene.camera, frame)?;
                    }
                    (Channel::Light, None) => remove_key(&mut scene.light, frame)?,
                    (Channel::Mask | Channel::Depth, Some(layer)) => {
                        let effects = scene
                            .layers
                            .get_mut(&layer)
                            .ok_or("this layer has no motion keys")?;
                        if matches!(channel, Channel::Mask) {
                            remove_key(&mut effects.mask, frame)?;
                        } else {
                            remove_key(&mut effects.depth, frame)?;
                        }
                    }
                    _ => return Err(
                        "mask and depth require a layer ID. Camera and light are stage channels."
                            .into(),
                    ),
                }
            }
            MotionEdit::Clear {} => unreachable!("remove motion scene"),
        }
        scene.layers.retain(|_, effects| !effects.is_empty());
        if scene.is_empty() {
            self.motion_scene = None;
        }
        Ok(())
    }

    pub(crate) fn evaluate_motion(&mut self, frame: u32) {
        self.motion_frame = self
            .motion_scene
            .as_deref()
            .map(|scene| scene.sample(frame));
    }

    /// Reads saved editable motion controls and, optionally, their evaluated frame.
    pub fn inspect_motion(&self, frame: Option<u32>) -> Result<Value, String> {
        if let Some(frame) = frame {
            self.require_timeline()?.require_frame(frame)?;
        }
        Ok(json!({
            "scene": self.motion_scene.as_deref(),
            "sample": frame.and_then(|frame| self.motion_scene.as_deref().map(|scene| scene.sample(frame))),
        }))
    }

    pub(crate) fn require_no_motion_exchange(&self) -> Result<(), String> {
        self.require_no_clip_grade_exchange()?;
        if self.motion_controllers.is_some() {
            return Err("Editable exchange cannot preserve motion controllers. Render finished frames or a movie.".into());
        }
        if self.has_group_keys() {
            return Err("Editable exchange cannot preserve keys on groups. Render finished frames or a movie.".into());
        }
        if self.motion_scene.is_some() {
            Err("editable exchange cannot preserve animated picture masks, shape mask stacks, track mattes, or the camera and light rig. Render finished frames or a movie.".into())
        } else {
            Ok(())
        }
    }
}
