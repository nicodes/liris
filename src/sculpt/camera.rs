use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Document, Point,
    animation::{SculptAnimationEdit, SculptAnimationOperation, SculptCameraKey},
    sub,
};

const MAX_CAMERAS: usize = 32;
pub(super) const MIN_ZOOM: f64 = 0.25;
pub(super) const MAX_ZOOM: f64 = 12.0;
pub(super) const MAX_DISTANCE: f64 = 32.0;

pub(super) fn fitted_distance() -> f64 {
    1.1 / 20.0_f64.to_radians().sin()
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Projection {
    #[default]
    Ortho,
    Perspective,
}

impl Projection {
    pub(super) fn from_str(value: &str) -> Result<Self, String> {
        match value {
            "ortho" => Ok(Self::Ortho),
            "perspective" => Ok(Self::Perspective),
            _ => Err("Sculpt PNG projection must be ortho or perspective".into()),
        }
    }

    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Ortho => "ortho",
            Self::Perspective => "perspective",
        }
    }
}

/// Half of the view height of a perspective camera with zoom 1.
pub(super) fn half_view() -> f64 {
    20.0_f64.to_radians()
}

const MAX_COORDINATE: f64 = 1.0e6;

/// A perspective camera at a place of the scene, in the units of the scene.
/// It does not depend on the size of the mesh, so two projects can share it.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Eye {
    pub from: Point,
    pub look_at: Point,
    /// The angle in degrees that the height of the picture covers.
    #[serde(default = "default_fov")]
    pub fov: f64,
}

fn default_fov() -> f64 {
    40.0
}

impl Eye {
    fn validate(self) -> Result<(), String> {
        let places = self.from.into_iter().chain(self.look_at);
        if !places
            .into_iter()
            .all(|n| (-MAX_COORDINATE..=MAX_COORDINATE).contains(&n))
        {
            return Err("A camera must stand and look within 1000000 units of the origin".into());
        }
        if !(1.0..=150.0).contains(&self.fov) {
            return Err("The fov of a camera must be from 1 to 150 degrees".into());
        }
        if self.from == self.look_at {
            return Err("A camera cannot look at the point where it stands".into());
        }
        Ok(())
    }

    /// The same view as a pose in radii of a mesh, without the limits of such a pose.
    pub(super) fn pose(self, center: Point, radius: f64) -> Result<Pose, String> {
        self.validate()?;
        let [x, y, z] = sub(self.from, self.look_at);
        let level = x.hypot(z);
        Ok(Pose {
            projection: Projection::Perspective,
            yaw: x.atan2(z).to_degrees(),
            pitch: y.atan2(level).to_degrees(),
            zoom: half_view().tan() / (self.fov.to_radians() * 0.5).tan(),
            target: sub(self.look_at, center).map(|n| n / radius),
            distance: level.hypot(y) / radius,
            eye: Some(self),
        })
    }

    fn toward(self, next: Self, part: f64) -> Self {
        let mix = |a: f64, b: f64| (b - a).mul_add(part, a);
        let point = |a: Point, b: Point| std::array::from_fn(|axis| mix(a[axis], b[axis]));
        Self {
            from: point(self.from, next.from),
            look_at: point(self.look_at, next.look_at),
            fov: mix(self.fov, next.fov),
        }
    }
}

/// A view of the scene. With `eye`, the other fields do not count.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Pose {
    pub projection: Projection,
    pub yaw: f64,
    pub pitch: f64,
    pub zoom: f64,
    pub target: Point,
    pub distance: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eye: Option<Eye>,
}

impl Default for Pose {
    fn default() -> Self {
        Self {
            projection: Projection::Ortho,
            yaw: 0.63_f64.to_degrees(),
            pitch: 0.38_f64.to_degrees(),
            zoom: 1.0,
            target: [0.0; 3],
            distance: fitted_distance(),
            eye: None,
        }
    }
}

impl Pose {
    pub(super) fn validate(self) -> Result<(), String> {
        if let Some(eye) = self.eye {
            if self.projection != Projection::Perspective {
                return Err("A camera with from and look_at needs perspective projection".into());
            }
            return eye.validate();
        }
        if !(-36_000.0..=36_000.0).contains(&self.yaw) {
            return Err("Sculpt camera yaw must be between -36000 and 36000 degrees".into());
        }
        if !(-90.0..=90.0).contains(&self.pitch) {
            return Err("Sculpt camera pitch must be between -90 and 90 degrees".into());
        }
        if !(MIN_ZOOM..=MAX_ZOOM).contains(&self.zoom) {
            return Err("Sculpt camera zoom must be between 0.25 and 12".into());
        }
        if !(0.0..=1.0).contains(&self.target[0].hypot(self.target[1]).hypot(self.target[2])) {
            return Err("Sculpt camera target must be within one mesh radius of its center".into());
        }
        if !(2.1..=MAX_DISTANCE).contains(&self.distance) {
            return Err("Sculpt camera distance must be between 2.1 and 32 mesh radii".into());
        }
        Ok(())
    }

    /// The pose between two keys that both have, or both do not have, an eye.
    pub(super) fn eye_toward(self, next: Self, part: f64) -> Option<Self> {
        let eye = self.eye?.toward(next.eye?, part);
        Some(Self {
            eye: Some(eye),
            ..self
        })
    }

    /// The same view in units of the scene.
    fn in_scene_units(self, center: Point, radius: f64) -> Result<Self, String> {
        if self.eye.is_some() {
            return Ok(self);
        }
        if self.projection == Projection::Ortho {
            return Err(
                "Only a perspective camera has a place in the scene. Change it with set-camera NAME --projection perspective".into(),
            );
        }
        let toward = super::render::camera_axes(self.yaw.to_radians(), self.pitch.to_radians())[2];
        let place = |distance: f64| {
            std::array::from_fn(|axis| {
                toward[axis].mul_add(distance, self.target[axis]) * radius + center[axis]
            })
        };
        let half = (half_view().tan() / self.zoom).atan();
        let pose = Self {
            eye: Some(Eye {
                from: place(self.distance),
                look_at: place(0.0),
                fov: 2.0 * half.to_degrees(),
            }),
            projection: Projection::Perspective,
            ..Self::default()
        };
        pose.validate()?;
        Ok(pose)
    }

    /// What a reader sees: only the fields that count.
    fn shown(self) -> Value {
        match self.eye {
            Some(eye) => json!({"projection": self.projection, "eye": eye}),
            None => json!(self),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NamedCamera {
    pub(super) name: String,
    pub(super) pose: Pose,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct CameraFields {
    #[serde(default, deserialize_with = "crate::present")]
    projection: Option<Projection>,
    #[serde(default, deserialize_with = "crate::present")]
    yaw: Option<f64>,
    #[serde(default, deserialize_with = "crate::present")]
    pitch: Option<f64>,
    #[serde(default, deserialize_with = "crate::present")]
    zoom: Option<f64>,
    #[serde(default, deserialize_with = "crate::present")]
    target: Option<Point>,
    #[serde(default, deserialize_with = "crate::present")]
    distance: Option<f64>,
    #[serde(default, deserialize_with = "crate::present")]
    eye: Option<EyeFields>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct EyeFields {
    #[serde(default, deserialize_with = "crate::present")]
    from: Option<Point>,
    #[serde(default, deserialize_with = "crate::present")]
    look_at: Option<Point>,
    #[serde(default, deserialize_with = "crate::present")]
    fov: Option<f64>,
}

impl EyeFields {
    fn apply(self, saved: Option<Eye>) -> Result<Eye, String> {
        let missing = "A camera in the scene needs both places: from and look_at";
        Ok(Eye {
            from: self.from.or(saved.map(|eye| eye.from)).ok_or(missing)?,
            look_at: self
                .look_at
                .or(saved.map(|eye| eye.look_at))
                .ok_or(missing)?,
            fov: self
                .fov
                .or(saved.map(|eye| eye.fov))
                .unwrap_or_else(default_fov),
        })
    }
}

impl CameraFields {
    fn counts_in_radii(&self) -> bool {
        self.projection == Some(Projection::Ortho)
            || self.target.is_some()
            || [self.yaw, self.pitch, self.zoom, self.distance]
                .iter()
                .any(Option::is_some)
    }

    fn apply(self, pose: Pose) -> Result<Pose, String> {
        let eye = match self.eye {
            Some(fields) => Some(fields.apply(pose.eye)?),
            // A field in radii takes the camera back to a view of the mesh.
            None if self.counts_in_radii() => None,
            None => pose.eye,
        };
        let projection = match eye {
            Some(_) => Projection::Perspective,
            None => pose.projection,
        };
        let updated = Pose {
            projection: self.projection.unwrap_or(projection),
            yaw: self.yaw.unwrap_or(pose.yaw),
            pitch: self.pitch.unwrap_or(pose.pitch),
            zoom: self.zoom.unwrap_or(pose.zoom),
            target: self.target.unwrap_or(pose.target),
            distance: self.distance.unwrap_or(pose.distance),
            eye,
        };
        updated.validate()?;
        Ok(updated)
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum CameraEdit {
    Add {
        name: String,
        fields: CameraFields,
    },
    /// With a frame, the change is a key of the timeline.
    Set {
        name: String,
        fields: CameraFields,
        #[serde(default)]
        frame: Option<u32>,
    },
    /// Adds a camera with its keys, or takes the place of the one with that name.
    Put {
        name: String,
        pose: Pose,
        #[serde(default)]
        keys: Vec<SculptCameraKey>,
    },
    Rename {
        name: String,
        to: String,
    },
    Remove {
        name: String,
    },
}

pub(super) fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.trim() != name
        || name.chars().count() > 80
        || name.chars().any(char::is_control)
    {
        return Err("Sculpt camera name must contain 1–80 characters without surrounding whitespace or controls".into());
    }
    Ok(())
}

impl Document {
    pub(crate) fn validate_sculpt_cameras(&self) -> Result<(), String> {
        if self.sculpt_cameras.len() > MAX_CAMERAS {
            return Err(format!("Sculpt supports up to {MAX_CAMERAS} saved cameras"));
        }
        let mut names = std::collections::BTreeSet::new();
        for camera in &self.sculpt_cameras {
            validate_name(&camera.name)?;
            camera.pose.validate()?;
            if !names.insert(&camera.name) {
                return Err("Sculpt camera names must be unique".into());
            }
        }
        Ok(())
    }

    fn camera_index(&self, name: &str) -> Result<usize, String> {
        self.sculpt_cameras
            .iter()
            .position(|camera| camera.name == name)
            .ok_or_else(|| format!("Unknown Sculpt camera {name:?}"))
    }

    pub(super) fn camera_pose(&self, name: &str) -> Result<Pose, String> {
        Ok(self.sculpt_cameras[self.camera_index(name)?].pose)
    }

    fn require_available_name(&self, name: &str) -> Result<(), String> {
        validate_name(name)?;
        if self.sculpt_cameras.iter().any(|camera| camera.name == name) {
            return Err(format!("Sculpt camera {name:?} already exists"));
        }
        Ok(())
    }
}

impl Document {
    /// Lists the named Sculpt cameras saved in the project.
    pub fn sculpt_cameras(&self) -> Value {
        let cameras: Vec<_> = self
            .sculpt_cameras
            .iter()
            .map(|camera| {
                let mut shown = json!({"name": camera.name, "pose": camera.pose.shown()});
                if let Some(keys) = self.sculpt_camera_keys(&camera.name) {
                    let frames: Vec<_> = keys.iter().map(|key| key.frame).collect();
                    shown["key_frames"] = json!(frames);
                }
                shown
            })
            .collect();
        json!({"cameras": cameras})
    }

    fn sculpt_camera_keys(&self, name: &str) -> Option<&[SculptCameraKey]> {
        let keys = self.sculpt_animation()?.cameras.get(name)?;
        Some(keys)
    }

    /// The operation that puts this camera into another project with the same view.
    ///
    /// Keys in radii turn into one key for each frame, because a camera that
    /// circles the mesh does not move on a straight line.
    pub fn copy_sculpt_camera(&self, name: &str, to: &str) -> Result<Value, String> {
        let (center, radius) = self.sculpt_view_frame()?;
        let pose = self.camera_pose(name)?;
        let keys = self.sculpt_camera_keys(name).unwrap_or_default();
        let keys = if keys.iter().all(|key| key.pose.eye.is_some()) {
            keys.to_vec()
        } else {
            let frames = keys[0].frame..=keys[keys.len() - 1].frame;
            frames
                .filter_map(|frame| {
                    let pose = super::animation::camera_at(keys, frame)?;
                    Some(
                        pose.in_scene_units(center, radius)
                            .map(|pose| SculptCameraKey {
                                frame,
                                pose,
                                interpolation: Default::default(),
                            }),
                    )
                })
                .collect::<Result<_, _>>()?
        };
        let pose = match keys.first() {
            Some(key) => key.pose,
            None => pose.in_scene_units(center, radius)?,
        };
        Ok(json!({"op":"sculpt_camera","edit":{
            "action":"put","name":to,"pose":pose,"keys":keys}}))
    }

    pub(crate) fn edit_sculpt_camera(&mut self, edit: CameraEdit) -> Result<(), String> {
        match edit {
            CameraEdit::Add { name, fields } => {
                self.require_available_name(&name)?;
                if self.sculpt_cameras.len() >= MAX_CAMERAS {
                    return Err(format!("Sculpt supports up to {MAX_CAMERAS} saved cameras"));
                }
                let pose = fields.apply(Pose::default())?;
                self.sculpt_cameras.push(NamedCamera { name, pose });
            }
            CameraEdit::Set {
                name,
                fields,
                frame: Some(frame),
            } => {
                let saved = self.camera_pose(&name)?;
                let keys = self.sculpt_camera_keys(&name).unwrap_or_default();
                let pose = super::animation::camera_at(keys, frame).unwrap_or(saved);
                let key = SculptCameraKey {
                    frame,
                    pose: fields.apply(pose)?,
                    interpolation: Default::default(),
                };
                self.edit_sculpt_animation(SculptAnimationEdit {
                    operations: vec![SculptAnimationOperation::SetCameraKey { camera: name, key }],
                })?;
            }
            CameraEdit::Put { name, pose, keys } => {
                validate_name(&name)?;
                pose.validate()?;
                match self.camera_index(&name) {
                    Ok(index) => self.sculpt_cameras[index].pose = pose,
                    Err(_) if self.sculpt_cameras.len() >= MAX_CAMERAS => {
                        return Err(format!("Sculpt supports up to {MAX_CAMERAS} saved cameras"));
                    }
                    Err(_) => self.sculpt_cameras.push(NamedCamera {
                        name: name.clone(),
                        pose,
                    }),
                }
                self.replace_sculpt_camera_keys(&name, keys)?;
            }
            CameraEdit::Set {
                name,
                fields,
                frame: None,
            } => {
                if fields == CameraFields::default() {
                    return Err("Setting a Sculpt camera requires at least one change".into());
                }
                let index = self.camera_index(&name)?;
                let camera = &mut self.sculpt_cameras[index];
                camera.pose = fields.apply(camera.pose)?;
            }
            CameraEdit::Rename { name, to } => {
                let index = self.camera_index(&name)?;
                self.require_available_name(&to)?;
                self.rename_sculpt_camera_animation(&name, &to);
                self.sculpt_cameras[index].name = to;
            }
            CameraEdit::Remove { name } => {
                let index = self.camera_index(&name)?;
                self.sculpt_cameras.remove(index);
            }
        }
        Ok(())
    }
}
