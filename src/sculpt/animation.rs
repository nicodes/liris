use std::{collections::BTreeMap, sync::Arc};

use serde::{Deserialize, Serialize};

use super::{Document, scene::SceneTransform};

pub use super::camera::{Pose as SculptCameraPose, Projection as SculptProjection};

pub(super) const MAX_KEYS: usize = 4096;

/// Local translation in meters, a quaternion in XYZW order, and positive axis scales.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SculptPose {
    pub translation: [f64; 3],
    pub rotation_xyzw: [f64; 4],
    pub scale: [f64; 3],
}

impl Default for SculptPose {
    fn default() -> Self {
        Self {
            translation: [0.0; 3],
            rotation_xyzw: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0; 3],
        }
    }
}

impl SculptPose {
    fn checked(mut self) -> Result<Self, String> {
        if self
            .translation
            .iter()
            .any(|n| !(-1.0e12..=1.0e12).contains(n))
            || self.scale.iter().any(|n| !(1.0e-6..=1.0e6).contains(n))
        {
            return Err(
                "Sculpt pose translation or positive axis scale exceeds the scene limits".into(),
            );
        }
        self.rotation_xyzw = unit(self.rotation_xyzw)?;
        Ok(self)
    }

    /// The pose of a matrix, or nothing if the matrix has a skew.
    pub(super) fn from_matrix(matrix: SceneTransform) -> Option<Self> {
        let column = |index: usize| matrix.0.map(|row| row[index]);
        let mut scale: [f64; 3] =
            std::array::from_fn(|axis| column(axis).iter().map(|v| v * v).sum::<f64>().sqrt());
        if matrix.mirrors() {
            scale = scale.map(|value| -value);
        }
        let m: [[f64; 3]; 3] = std::array::from_fn(|row| {
            std::array::from_fn(|axis| matrix.0[row][axis] / scale[axis])
        });
        let trace = m[0][0] + m[1][1] + m[2][2];
        let rotation = if trace > 0.0 {
            [
                m[2][1] - m[1][2],
                m[0][2] - m[2][0],
                m[1][0] - m[0][1],
                1.0 + trace,
            ]
        } else {
            let i = (0..3).fold(0, |best, axis| {
                if m[axis][axis] > m[best][best] {
                    axis
                } else {
                    best
                }
            });
            let (j, k) = ((i + 1) % 3, (i + 2) % 3);
            let mut value = [0.0; 4];
            value[i] = 1.0 + m[i][i] - m[j][j] - m[k][k];
            value[j] = m[j][i] + m[i][j];
            value[k] = m[k][i] + m[i][k];
            value[3] = m[k][j] - m[j][k];
            value
        };
        let pose = Self {
            translation: column(3),
            rotation_xyzw: unit(rotation).ok()?,
            scale,
        };
        let again = pose.matrix_from_unit_pose();
        let size = scale
            .iter()
            .fold(0.0_f64, |size, value| size.max(value.abs()));
        let same = (0..3).all(|row| {
            (0..3).all(|axis| (again.0[row][axis] - matrix.0[row][axis]).abs() <= 1e-4 * size)
        });
        same.then_some(pose)
    }

    pub fn local_matrix(self) -> Result<SceneTransform, String> {
        Ok(self.checked()?.matrix_from_unit_pose())
    }

    pub(super) fn matrix_from_unit_pose(self) -> SceneTransform {
        let [x, y, z, w] = self.rotation_xyzw;
        let matrix = [
            [
                1.0 - 2.0 * (y * y + z * z),
                2.0 * (x * y - w * z),
                2.0 * (x * z + w * y),
            ],
            [
                2.0 * (x * y + w * z),
                1.0 - 2.0 * (x * x + z * z),
                2.0 * (y * z - w * x),
            ],
            [
                2.0 * (x * z - w * y),
                2.0 * (y * z + w * x),
                1.0 - 2.0 * (x * x + y * y),
            ],
        ];
        SceneTransform(std::array::from_fn(|row| {
            [
                matrix[row][0] * self.scale[0],
                matrix[row][1] * self.scale[1],
                matrix[row][2] * self.scale[2],
                self.translation[row],
            ]
        }))
    }

    /// Interpolates translation and scale linearly and follows the shortest rotation arc.
    pub fn interpolate(self, next: Self, fraction: f64) -> Result<Self, String> {
        if !(0.0..=1.0).contains(&fraction) {
            return Err("Sculpt pose interpolation fraction must be between zero and one".into());
        }
        let left = self.checked()?;
        let right = next.checked()?;
        let q0 = left.rotation_xyzw;
        let mut q1 = right.rotation_xyzw;
        let mut dot = q0
            .into_iter()
            .zip(q1)
            .map(|(a, b)| a * b)
            .sum::<f64>()
            .clamp(-1.0, 1.0);
        if dot < 0.0 {
            q1 = q1.map(|n| -n);
            dot = -dot;
        }
        let rotation_xyzw = if dot > 0.9995 {
            unit(lerp(q0, q1, fraction))?
        } else {
            let angle = dot.acos();
            let divisor = angle.sin();
            let a = ((1.0 - fraction) * angle).sin() / divisor;
            let b = (fraction * angle).sin() / divisor;
            unit(std::array::from_fn(|i| a * q0[i] + b * q1[i]))?
        };
        Ok(Self {
            translation: lerp(left.translation, right.translation, fraction),
            rotation_xyzw,
            scale: lerp(left.scale, right.scale, fraction),
        })
    }
}

pub(super) fn unit(quaternion: [f64; 4]) -> Result<[f64; 4], String> {
    if quaternion.iter().any(|n| !n.is_finite()) {
        return Err("Sculpt rotation requires a finite nonzero XYZW quaternion".into());
    }
    let magnitude = quaternion.iter().map(|n| n.abs()).fold(0.0_f64, f64::max);
    if magnitude == 0.0 {
        return Err("Sculpt rotation requires a finite nonzero XYZW quaternion".into());
    }
    let scaled = quaternion.map(|n| n / magnitude);
    let norm = scaled.iter().map(|n| n * n).sum::<f64>().sqrt();
    Ok(scaled.map(|n| n / norm))
}

fn lerp<const N: usize>(left: [f64; N], right: [f64; N], t: f64) -> [f64; N] {
    std::array::from_fn(|i| (right[i] - left[i]).mul_add(t, left[i]))
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SculptInterpolation {
    #[default]
    Linear,
    Hold,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SculptTransformKey {
    pub frame: u32,
    pub pose: SculptPose,
    #[serde(default)]
    pub interpolation: SculptInterpolation,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SculptCameraKey {
    pub frame: u32,
    pub pose: SculptCameraPose,
    #[serde(default)]
    pub interpolation: SculptInterpolation,
}

/// Plays a clip of a character from a frame of the timeline, until the next clip starts.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SculptClipKey {
    pub frame: u32,
    pub clip: String,
    /// The moment of the clip that the first frame shows, in seconds.
    #[serde(default)]
    pub from: f64,
    /// Seconds of the clip for each second of the timeline.
    #[serde(default = "normal_speed")]
    pub speed: f64,
    /// Starts again at the end. Without it, the last moment stays.
    #[serde(default)]
    pub repeat: bool,
    /// Seconds of the timeline in which the character moves over from the clip before.
    #[serde(default, skip_serializing_if = "no_blend")]
    pub blend: f64,
}

/// The longest blend, in seconds.
const MAX_BLEND: f64 = 60.0;

fn no_blend(seconds: &f64) -> bool {
    *seconds == 0.0
}

const fn normal_speed() -> f64 {
    1.0
}

impl SculptClipKey {
    /// The moment of the clip that a frame shows. Before the start, that is the first one.
    fn seconds(&self, frame: u32, length: f64, frames_per_second: f64) -> f64 {
        let passed = f64::from(frame.saturating_sub(self.frame)) / frames_per_second;
        let seconds = self.speed.mul_add(passed, self.from);
        if self.repeat && length > 0.0 {
            seconds.rem_euclid(length)
        } else {
            seconds.clamp(0.0, length)
        }
    }

    /// How much of the clip a frame shows, from 0 to 1. It starts and ends slowly.
    fn part(&self, frame: u32, frames_per_second: f64) -> f64 {
        let passed = f64::from(frame.saturating_sub(self.frame)) / frames_per_second;
        if passed >= self.blend {
            return 1.0;
        }
        let part = passed / self.blend;
        part * part * 2.0_f64.mul_add(-part, 3.0)
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SculptAnimation {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub objects: BTreeMap<String, Vec<SculptTransformKey>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cameras: BTreeMap<String, Vec<SculptCameraKey>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bones: BTreeMap<String, BTreeMap<String, Vec<SculptTransformKey>>>,
    /// The clips that each character plays.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub clips: BTreeMap<String, Vec<SculptClipKey>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SculptAnimationEdit {
    pub operations: Vec<SculptAnimationOperation>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum SculptAnimationOperation {
    SetObjectKey {
        object: String,
        key: SculptTransformKey,
    },
    RemoveObjectKey {
        object: String,
        frame: u32,
    },
    ClearObjectTrack {
        object: String,
    },
    SetCameraKey {
        camera: String,
        key: SculptCameraKey,
    },
    RemoveCameraKey {
        camera: String,
        frame: u32,
    },
    ClearCameraTrack {
        camera: String,
    },
    SetBoneKey {
        object: String,
        bone: String,
        key: SculptTransformKey,
    },
    RemoveBoneKey {
        object: String,
        bone: String,
        frame: u32,
    },
    ClearBoneTrack {
        object: String,
        bone: String,
    },
    SetClipKey {
        object: String,
        key: SculptClipKey,
    },
    RemoveClipKey {
        object: String,
        frame: u32,
    },
    ClearClipTrack {
        object: String,
    },
}

trait FrameKey {
    fn frame(&self) -> u32;
    fn interpolation(&self) -> SculptInterpolation;
}

impl FrameKey for SculptTransformKey {
    fn frame(&self) -> u32 {
        self.frame
    }
    fn interpolation(&self) -> SculptInterpolation {
        self.interpolation
    }
}

impl FrameKey for SculptCameraKey {
    fn frame(&self) -> u32 {
        self.frame
    }
    fn interpolation(&self) -> SculptInterpolation {
        self.interpolation
    }
}

impl FrameKey for SculptClipKey {
    fn frame(&self) -> u32 {
        self.frame
    }
    fn interpolation(&self) -> SculptInterpolation {
        SculptInterpolation::Hold
    }
}

fn bracket<K: FrameKey>(keys: &[K], frame: u32) -> Option<(&K, Option<(&K, f64)>)> {
    let first = keys.first()?;
    let split = keys.partition_point(|key| key.frame() <= frame);
    if split == 0 {
        return Some((first, None));
    }
    let before = &keys[split - 1];
    if before.frame() == frame || before.interpolation() == SculptInterpolation::Hold {
        return Some((before, None));
    }
    let next = keys.get(split).map(|next| {
        let fraction = f64::from(frame - before.frame()) / f64::from(next.frame() - before.frame());
        (next, fraction)
    });
    Some((before, next))
}

/// Samples a strictly ordered transform track at a zero-based frame.
pub fn sample_sculpt_pose(
    keys: &[SculptTransformKey],
    frame: u32,
) -> Result<Option<SculptPose>, String> {
    if keys.windows(2).any(|pair| pair[0].frame >= pair[1].frame) {
        return Err("Sculpt transform keys must be ordered by increasing frame".into());
    }
    sample_validated_pose(keys, frame)
}

pub(super) fn sample_validated_pose(
    keys: &[SculptTransformKey],
    frame: u32,
) -> Result<Option<SculptPose>, String> {
    let Some((before, next)) = bracket(keys, frame) else {
        return Ok(None);
    };
    match next {
        Some((after, t)) => before.pose.interpolate(after.pose, t).map(Some),
        None => before.pose.checked().map(Some),
    }
}

pub(super) fn camera_at(keys: &[SculptCameraKey], frame: u32) -> Option<SculptCameraPose> {
    let (before, next) = bracket(keys, frame)?;
    let a = before.pose;
    let Some((after, t)) = next else {
        return Some(a);
    };
    let b = after.pose;
    if let Some(pose) = a.eye_toward(b, t) {
        return Some(pose);
    }
    let [pitch, zoom, distance] = lerp(
        [a.pitch, a.zoom, a.distance],
        [b.pitch, b.zoom, b.distance],
        t,
    );
    let delta = (b.yaw - a.yaw + 180.0).rem_euclid(360.0) - 180.0;
    Some(SculptCameraPose {
        projection: a.projection,
        yaw: delta.mul_add(t, a.yaw.rem_euclid(360.0)),
        pitch,
        zoom,
        distance,
        target: lerp(a.target, b.target, t),
        eye: None,
    })
}

fn set<K: FrameKey>(tracks: &mut BTreeMap<String, Vec<K>>, id: String, key: K) {
    let keys = tracks.entry(id).or_default();
    match keys.binary_search_by_key(&key.frame(), K::frame) {
        Ok(index) => keys[index] = key,
        Err(index) => keys.insert(index, key),
    }
}

fn remove<K: FrameKey>(
    tracks: &mut BTreeMap<String, Vec<K>>,
    id: &str,
    frame: u32,
) -> Result<(), String> {
    let keys = tracks
        .get_mut(id)
        .ok_or_else(|| format!("no Sculpt animation track for {id:?}"))?;
    let index = keys
        .binary_search_by_key(&frame, K::frame)
        .map_err(|_| format!("no Sculpt animation key at frame {frame}"))?;
    keys.remove(index);
    if keys.is_empty() {
        tracks.remove(id);
    }
    Ok(())
}

fn check_keys<K: FrameKey>(keys: &[K], timeline: crate::timeline::Timeline) -> Result<(), String> {
    if keys.is_empty()
        || keys
            .windows(2)
            .any(|pair| pair[0].frame() >= pair[1].frame())
    {
        return Err("Sculpt animation keys must be ordered by increasing frame".into());
    }
    for key in keys {
        timeline.require_frame(key.frame())?;
    }
    Ok(())
}

impl SculptAnimation {
    fn is_empty(&self) -> bool {
        self.objects.is_empty()
            && self.cameras.is_empty()
            && self.bones.is_empty()
            && self.clips.is_empty()
    }

    fn validate(&self, document: &Document) -> Result<(), String> {
        let timeline = document.require_timeline()?;
        let count = self
            .objects
            .values()
            .map(Vec::len)
            .chain(self.cameras.values().map(Vec::len))
            .chain(
                self.bones
                    .values()
                    .flat_map(|tracks| tracks.values().map(Vec::len)),
            )
            .chain(self.clips.values().map(Vec::len))
            .sum::<usize>();
        if count > MAX_KEYS || count == 0 {
            return Err("Sculpt animation must have between 1 and 4096 keys".into());
        }
        for (id, keys) in &self.objects {
            document.sculpt_object_state(id)?;
            check_keys(keys, timeline)?;
            for key in keys {
                key.pose.local_matrix()?;
            }
        }
        for (name, keys) in &self.cameras {
            document.camera_pose(name)?;
            check_keys(keys, timeline)?;
            for key in keys {
                key.pose.validate()?;
            }
            let in_scene = keys.iter().filter(|key| key.pose.eye.is_some()).count();
            if in_scene != 0 && in_scene != keys.len() {
                return Err(format!(
                    "The keys of the camera {name:?} must all use from and look_at, or all use radii of the mesh"
                ));
            }
        }
        for (object, keys) in &self.clips {
            check_keys(keys, timeline)?;
            for key in keys {
                let length = document.sculpt_clip_seconds(object, &key.clip)?;
                if !(0.0..=length).contains(&key.from) {
                    return Err(format!(
                        "The clip {:?} runs from 0 to {length} seconds, and cannot start at {}",
                        key.clip, key.from
                    ));
                }
                if !(0.01..=100.0).contains(&key.speed) {
                    return Err("The speed of a Sculpt clip must be from 0.01 to 100".into());
                }
                if !(0.0..=MAX_BLEND).contains(&key.blend) {
                    return Err(format!(
                        "The blend of a Sculpt clip must be from 0 to {MAX_BLEND} seconds"
                    ));
                }
            }
        }
        for (object, tracks) in &self.bones {
            if tracks.is_empty() {
                return Err("A Sculpt bone track set cannot be empty".into());
            }
            for (bone, keys) in tracks {
                check_keys(keys, timeline)?;
                for key in keys {
                    document.validate_sculpt_bone_pose(object, bone, key.pose)?;
                }
            }
        }
        Ok(())
    }
}

impl Document {
    /// Inspects the evaluated scene, saved cameras, and exact presentation time.
    pub fn sample_sculpt_animation(&self, frame: u32) -> Result<serde_json::Value, String> {
        let clock = self.timeline_clock().ok_or("document has no timeline")?;
        self.require_sculpt_physics_frame(frame)?;
        let sampled = self.at_frame(frame)?;
        let mut result = serde_json::json!({
            "frame":frame,
            "timestamp":{"numerator":u64::from(frame)*u64::from(clock.denominator),"denominator":clock.numerator},
            "clock":clock,
            "scene":sampled.inspect_sculpt_scene()?,
            "cameras":sampled.sculpt_cameras,
        });
        if let Some(animation) = self.sculpt_animation()
            && !animation.bones.is_empty()
        {
            let rigs = animation
                .bones
                .keys()
                .map(|object| {
                    sampled
                        .inspect_sculpt_rig(object, &[])
                        .map(|rig| (object, rig))
                })
                .collect::<Result<BTreeMap<_, _>, String>>()?;
            result["rigs"] = serde_json::json!(rigs);
        }
        Ok(result)
    }

    pub fn sculpt_animation(&self) -> Option<&SculptAnimation> {
        self.sculpt_animation.as_deref()
    }

    pub(crate) fn validate_sculpt_animation(&self) -> Result<(), String> {
        if let Some(animation) = self.sculpt_animation() {
            animation.validate(self)?;
        }
        Ok(())
    }

    /// Gives a camera new keys instead of all its old ones.
    pub(super) fn replace_sculpt_camera_keys(
        &mut self,
        camera: &str,
        keys: Vec<SculptCameraKey>,
    ) -> Result<(), String> {
        let mut animation = self.sculpt_animation().cloned().unwrap_or_default();
        animation.cameras.remove(camera);
        if !keys.is_empty() {
            self.require_timeline()?;
            animation.cameras.insert(camera.into(), keys);
        }
        if !animation.is_empty() {
            animation.validate(self)?;
        }
        self.sculpt_animation = (!animation.is_empty()).then(|| Arc::new(animation));
        Ok(())
    }

    pub(crate) fn edit_sculpt_animation(
        &mut self,
        edit: SculptAnimationEdit,
    ) -> Result<(), String> {
        if !(1..=128).contains(&edit.operations.len()) {
            return Err("Sculpt animation batch must contain between 1 and 128 operations".into());
        }
        self.require_timeline()?;
        let mut animation = self.sculpt_animation().cloned().unwrap_or_default();
        for op in edit.operations {
            match op {
                SculptAnimationOperation::SetObjectKey { object, key } => {
                    set(&mut animation.objects, object, key)
                }
                SculptAnimationOperation::RemoveObjectKey { object, frame } => {
                    remove(&mut animation.objects, &object, frame)?
                }
                SculptAnimationOperation::ClearObjectTrack { object } => {
                    animation
                        .objects
                        .remove(&object)
                        .ok_or_else(|| format!("no Sculpt animation track for {object:?}"))?;
                }
                SculptAnimationOperation::SetCameraKey { camera, key } => {
                    set(&mut animation.cameras, camera, key)
                }
                SculptAnimationOperation::RemoveCameraKey { camera, frame } => {
                    remove(&mut animation.cameras, &camera, frame)?
                }
                SculptAnimationOperation::ClearCameraTrack { camera } => {
                    animation
                        .cameras
                        .remove(&camera)
                        .ok_or_else(|| format!("no Sculpt animation track for {camera:?}"))?;
                }
                SculptAnimationOperation::SetBoneKey { object, bone, key } => {
                    self.validate_sculpt_bone_pose(&object, &bone, key.pose)?;
                    set(animation.bones.entry(object).or_default(), bone, key);
                }
                SculptAnimationOperation::RemoveBoneKey {
                    object,
                    bone,
                    frame,
                } => {
                    let tracks = animation
                        .bones
                        .get_mut(&object)
                        .ok_or_else(|| format!("No Sculpt bone tracks for object {object:?}"))?;
                    remove(tracks, &bone, frame)?;
                    if tracks.is_empty() {
                        animation.bones.remove(&object);
                    }
                }
                SculptAnimationOperation::SetClipKey { object, key } => {
                    set(&mut animation.clips, object, key)
                }
                SculptAnimationOperation::RemoveClipKey { object, frame } => {
                    remove(&mut animation.clips, &object, frame)?
                }
                SculptAnimationOperation::ClearClipTrack { object } => {
                    animation
                        .clips
                        .remove(&object)
                        .ok_or_else(|| format!("{object:?} plays no clip on the timeline"))?;
                }
                SculptAnimationOperation::ClearBoneTrack { object, bone } => {
                    let tracks = animation
                        .bones
                        .get_mut(&object)
                        .ok_or_else(|| format!("No Sculpt bone tracks for object {object:?}"))?;
                    tracks
                        .remove(&bone)
                        .ok_or_else(|| format!("No Sculpt animation track for bone {bone:?}"))?;
                    if tracks.is_empty() {
                        animation.bones.remove(&object);
                    }
                }
            }
        }
        if !animation.is_empty() {
            animation.validate(self)?;
        }
        self.sculpt_animation = (!animation.is_empty()).then(|| Arc::new(animation));
        Ok(())
    }

    pub(crate) fn rename_sculpt_camera_animation(&mut self, name: &str, to: &str) {
        if let Some(animation) = &mut self.sculpt_animation
            && animation.cameras.contains_key(name)
        {
            let animation = Arc::make_mut(animation);
            if let Some(keys) = animation.cameras.remove(name) {
                animation.cameras.insert(to.to_owned(), keys);
            }
        }
    }

    pub(crate) fn apply_sculpt_animation_frame(&mut self, frame: u32) -> Result<(), String> {
        let Some(animation) = self.sculpt_animation.clone() else {
            return Ok(());
        };
        let moves = !animation.objects.is_empty()
            || !animation.bones.is_empty()
            || !animation.clips.is_empty();
        if moves && self.sculpt_frame_bounds.is_none() {
            self.sculpt_frame_bounds = Some(self.with_sculpt_evaluation(|document| {
                let objects = document.evaluated_sculpt_scene()?;
                super::Bounds::of(
                    objects
                        .iter()
                        .flat_map(|(_, mesh)| [mesh.bounds.min, mesh.bounds.max]),
                )
            })?);
        }
        let transforms = animation
            .objects
            .iter()
            .map(|(id, keys)| {
                let pose = sample_sculpt_pose(keys, frame)?
                    .ok_or_else(|| format!("empty Sculpt animation track for {id:?}"))?;
                Ok((id.as_str(), pose.local_matrix()?))
            })
            .collect::<Result<Vec<_>, String>>()?;
        self.apply_sculpt_sampled_transforms(&transforms)?;
        if !animation.clips.is_empty() {
            let frames_per_second = self.require_timeline()?.fps;
            for (object, keys) in &animation.clips {
                // Before the first clip, the character shows its first moment.
                let started = keys.partition_point(|key| key.frame <= frame).max(1);
                // The newest clip first, then the older ones that still show through it.
                let mut shown = Vec::new();
                for key in keys.iter().take(started).rev() {
                    let length = self.sculpt_clip_seconds(object, &key.clip)?;
                    let time = super::rigging::RigClipTime {
                        clip: key.clip.clone(),
                        seconds: key.seconds(frame, length, frames_per_second),
                    };
                    let part = key.part(frame, frames_per_second);
                    shown.push((time, part));
                    if part >= 1.0 {
                        break;
                    }
                }
                self.show_sculpt_clips(object, shown)?;
            }
        }
        for (object, tracks) in &animation.bones {
            for (bone, keys) in tracks {
                let pose = sample_sculpt_pose(keys, frame)?
                    .ok_or_else(|| format!("Empty Sculpt animation track for bone {bone:?}"))?;
                self.apply_sampled_sculpt_bone_pose(object, bone, pose)?;
            }
        }
        for camera in &mut self.sculpt_cameras {
            if let Some(keys) = animation.cameras.get(&camera.name)
                && let Some(pose) = camera_at(keys, frame)
            {
                camera.pose = pose;
            }
        }
        Ok(())
    }
}
