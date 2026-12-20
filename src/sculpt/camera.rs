use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Document, Point};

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

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Pose {
    pub projection: Projection,
    pub yaw: f64,
    pub pitch: f64,
    pub zoom: f64,
    pub target: Point,
    pub distance: f64,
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
        }
    }
}

impl Pose {
    pub(super) fn validate(self) -> Result<(), String> {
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
}

impl CameraFields {
    fn apply(self, pose: Pose) -> Result<Pose, String> {
        let updated = Pose {
            projection: self.projection.unwrap_or(pose.projection),
            yaw: self.yaw.unwrap_or(pose.yaw),
            pitch: self.pitch.unwrap_or(pose.pitch),
            zoom: self.zoom.unwrap_or(pose.zoom),
            target: self.target.unwrap_or(pose.target),
            distance: self.distance.unwrap_or(pose.distance),
        };
        updated.validate()?;
        Ok(updated)
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum CameraEdit {
    Add { name: String, fields: CameraFields },
    Set { name: String, fields: CameraFields },
    Rename { name: String, to: String },
    Remove { name: String },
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
        json!({"cameras": self.sculpt_cameras})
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
            CameraEdit::Set { name, fields } => {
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
