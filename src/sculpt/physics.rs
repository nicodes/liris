use std::{collections::BTreeMap, sync::Arc};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{Document, bounded, normalize};

mod solver;
pub(super) use solver::{Target, cloth_normals};

const MAX_BODIES: usize = 32;
const MAX_CLOTHS: usize = 4;
const MAX_COLLIDERS: usize = 16;
const MAX_FRAMES: u32 = 240;
const MAX_POINTS: usize = 4096;
const MAX_POINT_FRAMES: usize = 100_000;
const WORLD_LIMIT: f64 = 1_000_000.0;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SculptPhysics {
    pub gravity: [f64; 3],
    pub substeps: u8,
    /// Exclusive end; frame zero is the unadvanced initial state.
    pub end_frame: u32,
    #[serde(default)]
    pub bodies: BTreeMap<String, Body>,
    #[serde(default)]
    pub cloths: BTreeMap<String, Cloth>,
    #[serde(default)]
    pub colliders: Vec<Collider>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Body {
    pub shape: BodyShape,
    pub mass: f64,
    pub restitution: f64,
    pub friction: f64,
    #[serde(default)]
    pub initial_velocity: [f64; 3],
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BodyShape {
    Box,
    Sphere,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Cloth {
    pub stiffness: f64,
    pub damping: f64,
    pub pin_vertices: Vec<u32>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Collider {
    Plane {
        id: String,
        normal: [f64; 3],
        offset: f64,
    },
    Box {
        id: String,
        object: String,
    },
}

impl Collider {
    fn id(&self) -> &str {
        match self {
            Self::Plane { id, .. } | Self::Box { id, .. } => id,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PhysicsCache {
    fingerprint: String,
    frames: u32,
    bodies: BTreeMap<String, Vec<[f64; 3]>>,
    cloths: BTreeMap<String, Vec<Vec<[f32; 3]>>>,
}

/// Prepared simulation that may only be installed into its original saved inputs.
pub struct PreparedPhysics {
    cache: PhysicsCache,
}

#[derive(Clone, Debug, Serialize)]
pub struct PhysicsStatus<'a> {
    pub settings: Option<&'a SculptPhysics>,
    pub state: &'static str,
    pub baked_frames: u32,
    pub stale_reason: Option<String>,
}

impl SculptPhysics {
    fn validate_values(&self) -> Result<(), String> {
        if !bounded(self.gravity, 100_000.0)
            || !(1..=16).contains(&self.substeps)
            || !(1..=MAX_FRAMES).contains(&self.end_frame)
            || self.bodies.len() > MAX_BODIES
            || self.cloths.len() > MAX_CLOTHS
            || self.colliders.len() > MAX_COLLIDERS
            || self.bodies.len() + self.cloths.len() == 0
        {
            return Err(
                "Sculpt physics exceeds its gravity, substep, frame, actor, or collider limit"
                    .into(),
            );
        }
        for (id, body) in &self.bodies {
            check_id(id)?;
            if self.cloths.contains_key(id) {
                return Err(format!(
                    "Sculpt physics object {id:?} cannot be both rigid and cloth"
                ));
            }
            if !(0.0001..=100_000.0).contains(&body.mass)
                || !(0.0..=1.0).contains(&body.restitution)
                || !(0.0..=1.0).contains(&body.friction)
                || !bounded(body.initial_velocity, 100_000.0)
            {
                return Err(format!(
                    "invalid mass, contact coefficient or initial velocity for {id:?}"
                ));
            }
        }
        for (id, cloth) in &self.cloths {
            check_id(id)?;
            if !(0.0..=1.0).contains(&cloth.stiffness)
                || !(0.0..=1.0).contains(&cloth.damping)
                || cloth.pin_vertices.len() > MAX_POINTS
                || cloth
                    .pin_vertices
                    .iter()
                    .copied()
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
                    != cloth.pin_vertices.len()
            {
                return Err(format!(
                    "invalid or duplicate cloth pins or coefficients for {id:?}"
                ));
            }
        }
        let mut ids = std::collections::BTreeSet::new();
        for collider in &self.colliders {
            check_id(collider.id())?;
            if !ids.insert(collider.id()) {
                return Err(format!("duplicate Sculpt collider {:?}", collider.id()));
            }
            match collider {
                Collider::Plane { normal, offset, .. } => {
                    if !bounded(*normal, WORLD_LIMIT)
                        || normalize(*normal).is_none()
                        || !(-WORLD_LIMIT..=WORLD_LIMIT).contains(offset)
                    {
                        return Err("Sculpt collision plane requires a finite nonzero normal and finite world offset".into());
                    }
                }
                Collider::Box { object, .. } => {
                    check_id(object)?;
                    if self.bodies.contains_key(object) || self.cloths.contains_key(object) {
                        return Err(
                            "a simulated Sculpt object cannot also be a static box collider".into(),
                        );
                    }
                }
            }
        }
        Ok(())
    }
}

fn check_id(id: &str) -> Result<(), String> {
    if id.len() > 64 || !crate::valid_layer_id(id) {
        return Err(format!("invalid Sculpt physics ID {id:?}"));
    }
    Ok(())
}

impl PhysicsCache {
    fn validate(&self) -> Result<(), String> {
        if !crate::raster::valid_digest(&self.fingerprint)
            || !(1..=MAX_FRAMES).contains(&self.frames)
            || self.bodies.len() > MAX_BODIES
            || self.cloths.len() > MAX_CLOTHS
        {
            return Err("invalid Sculpt physics bake metadata".into());
        }
        for (id, frames) in &self.bodies {
            check_id(id)?;
            if frames.len() != self.frames as usize
                || frames
                    .iter()
                    .any(|&point| !bounded(point, WORLD_LIMIT * 4.0))
            {
                return Err("invalid Sculpt rigid-body frame cache".into());
            }
        }
        let mut count = 0;
        for (id, frames) in &self.cloths {
            check_id(id)?;
            let expected = frames.first().map_or(0, Vec::len);
            if frames.len() != self.frames as usize || !(3..=MAX_POINTS).contains(&expected) {
                return Err("invalid Sculpt cloth frame cache".into());
            }
            for points in frames {
                if points.len() != expected
                    || points
                        .iter()
                        .flatten()
                        .any(|n| !(-4.0e6..=4.0e6).contains(n))
                {
                    return Err("invalid Sculpt cloth frame coordinates".into());
                }
                count += points.len();
                if count > MAX_POINT_FRAMES {
                    return Err("Sculpt cloth cache exceeds its point-frame budget".into());
                }
            }
        }
        Ok(())
    }
}

impl Document {
    fn sculpt_physics_fingerprint(&self, settings: &SculptPhysics) -> Result<String, String> {
        let timeline = self.require_timeline()?;
        timeline.require_frame(settings.end_frame - 1)?;
        let clock = self
            .timeline_clock()
            .ok_or("Sculpt physics requires a timeline")?;
        let mut ids: Vec<_> = settings
            .bodies
            .keys()
            .chain(settings.cloths.keys())
            .map(String::as_str)
            .collect();
        ids.extend(
            settings
                .colliders
                .iter()
                .filter_map(|collider| match collider {
                    Collider::Box { object, .. } => Some(object.as_str()),
                    _ => None,
                }),
        );
        let mut previous_count = 0;
        let meshes = ids
            .into_iter()
            .map(|id| {
                let target = self.sculpt_physics_target(id)?;
                for part in &target.ancestors {
                    if self
                        .sculpt_animation()
                        .is_some_and(|animation| animation.objects.contains_key(*part))
                    {
                        return Err(format!(
                            "Sculpt physics object {id:?} has animated scene placement"
                        ));
                    }
                    if *part != id
                        && (settings.bodies.contains_key(*part)
                            || settings.cloths.contains_key(*part))
                    {
                        return Err(format!(
                            "Sculpt physics object {id:?} has a simulated ancestor"
                        ));
                    }
                }
                if let Some(cloth) = settings.cloths.get(id) {
                    if self.sculpt_has_skin_binding(id)? || self.has_sculpt_strokes(id) {
                        return Err(format!(
                            "Unbind the skin and bake or clear brush strokes before simulating Sculpt cloth {id:?}"
                        ));
                    }
                    let mesh = self.sculpt_object_mesh(id)?;
                    if !target.modifiers.is_empty() {
                        return Err(format!(
                            "apply or remove modifiers before simulating Sculpt cloth {id:?}"
                        ));
                    }
                    if mesh.positions.len() > MAX_POINTS
                        || cloth
                            .pin_vertices
                            .iter()
                            .any(|&index| index as usize >= mesh.positions.len())
                    {
                        return Err(format!(
                            "Sculpt cloth {id:?} exceeds its mesh budget or has an unknown pin"
                        ));
                    }
                    previous_count += mesh.positions.len() * settings.end_frame as usize;
                    if previous_count > MAX_POINT_FRAMES {
                        return Err("Sculpt cloth exceeds the total vertex-frame budget".into());
                    }
                }
                Ok(target)
            })
            .collect::<Result<Vec<_>, String>>()?;
        // Modifier operands can introduce additional scene dependencies.
        let modifier_dependencies = meshes
            .iter()
            .any(|target| !target.modifiers.is_empty())
            .then(|| self.inspect_sculpt_scene())
            .transpose()?;
        let dependencies = modifier_dependencies
            .as_ref()
            .map(|scene| {
                scene
                    .objects
                    .iter()
                    .map(|object| self.sculpt_physics_target(object.id))
                    .collect::<Result<Vec<_>, String>>()
            })
            .transpose()?;
        let bytes = serde_json::to_vec(&(settings, clock, meshes, dependencies))
            .map_err(|error| error.to_string())?;
        Ok(format!("{:x}", Sha256::digest(&bytes)))
    }

    pub(crate) fn validate_sculpt_physics(&self) -> Result<(), String> {
        if let Some(settings) = &self.sculpt_physics {
            settings.validate_values()?;
        }
        if let Some(cache) = &self.sculpt_physics_bake {
            cache.validate()?;
        }
        Ok(())
    }

    pub(crate) fn set_sculpt_physics(
        &mut self,
        settings: Option<SculptPhysics>,
    ) -> Result<(), String> {
        if let Some(settings) = &settings {
            settings.validate_values()?;
            self.sculpt_physics_fingerprint(settings)?;
        }
        self.sculpt_physics = settings.map(Arc::new);
        if self.sculpt_physics.is_none() {
            self.sculpt_physics_bake = None;
        }
        Ok(())
    }

    pub fn sculpt_physics_status(&self) -> PhysicsStatus<'_> {
        let settings = self.sculpt_physics.as_deref();
        let cache = self.sculpt_physics_bake.as_deref();
        let Some(settings) = settings else {
            return PhysicsStatus {
                settings: None,
                state: "off",
                baked_frames: 0,
                stale_reason: None,
            };
        };
        let Some(cache) = cache else {
            return PhysicsStatus {
                settings: Some(settings),
                state: "unbaked",
                baked_frames: 0,
                stale_reason: None,
            };
        };
        match self.sculpt_physics_fingerprint(settings) {
            Ok(fingerprint) if fingerprint == cache.fingerprint => PhysicsStatus {
                settings: Some(settings),
                state: "ready",
                baked_frames: cache.frames,
                stale_reason: None,
            },
            current => PhysicsStatus {
                settings: Some(settings),
                state: "stale",
                baked_frames: cache.frames,
                stale_reason: Some(
                    current
                        .err()
                        .unwrap_or_else(|| "Sculpt physics inputs changed".into()),
                ),
            },
        }
    }

    pub fn prepare_sculpt_physics(
        &self,
        mut progress: impl FnMut(u32, u32),
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<PreparedPhysics, String> {
        let settings = self
            .sculpt_physics
            .as_deref()
            .ok_or("configure Sculpt physics before baking")?;
        let fingerprint = self.sculpt_physics_fingerprint(settings)?;
        let cache = solver::bake(self, settings, fingerprint, &mut progress, &mut cancelled)?;
        cache.validate()?;
        Ok(PreparedPhysics { cache })
    }

    pub(crate) fn install_sculpt_physics(
        &mut self,
        prepared: PreparedPhysics,
    ) -> Result<(), String> {
        let settings = self
            .sculpt_physics
            .as_deref()
            .ok_or("Sculpt physics was cleared while baking")?;
        if self.sculpt_physics_fingerprint(settings)? != prepared.cache.fingerprint {
            return Err("Sculpt physics inputs changed while baking".into());
        }
        self.sculpt_physics_bake = Some(Arc::new(prepared.cache));
        Ok(())
    }

    /// Inspects an exact baked frame without modifying the saved simulation.
    pub fn sample_sculpt_physics(&self, frame: u32) -> Result<serde_json::Value, String> {
        self.require_sculpt_physics_frame(frame)?;
        let sampled = self.at_frame(frame)?;
        let physics = self.sculpt_physics_status();
        let cloth = physics
            .settings
            .map(|settings| {
                settings
                    .cloths
                    .keys()
                    .map(|id| {
                        let mesh = sampled.sculpt_object_mesh(id)?;
                        Ok((id.as_str(), mesh.positions))
                    })
                    .collect::<Result<BTreeMap<_, _>, String>>()
            })
            .transpose()?;
        Ok(
            serde_json::json!({"frame":frame,"clock":self.timeline_clock(),"physics":physics,
            "scene":sampled.inspect_sculpt_scene()?, "cloth_local_positions":cloth}),
        )
    }

    pub(crate) fn require_sculpt_physics_frame(&self, frame: u32) -> Result<(), String> {
        let status = self.sculpt_physics_status();
        match status.state {
            "off" => Ok(()),
            "ready" if frame < status.baked_frames => Ok(()),
            "ready" => Err(format!(
                "Sculpt physics frame {frame} is outside its baked range"
            )),
            _ => Err(format!(
                "Sculpt physics {}: {}",
                status.state,
                status
                    .stale_reason
                    .unwrap_or_else(|| "bake the simulation before rendering frames".into())
            )),
        }
    }

    pub(crate) fn apply_sculpt_physics_frame(&mut self, frame: u32) -> Result<(), String> {
        let Some(cache) = self.sculpt_physics_bake.clone() else {
            return Ok(());
        };
        let status = self.sculpt_physics_status();
        if status.state != "ready" || frame >= cache.frames {
            return Ok(());
        }
        if self.sculpt_frame_bounds.is_none() {
            self.sculpt_frame_bounds = Some(self.with_sculpt_evaluation(|document| {
                let objects = document.evaluated_sculpt_scene()?;
                super::Bounds::of(
                    objects
                        .iter()
                        .flat_map(|(_, mesh)| [mesh.bounds.min, mesh.bounds.max]),
                )
            })?);
        }
        for (id, frames) in &cache.bodies {
            let offset = frames[frame as usize];
            self.apply_sculpt_physics_translation(id, offset)?;
        }
        for (id, frames) in &cache.cloths {
            self.apply_sculpt_cloth_positions(id, &frames[frame as usize])?;
        }
        Ok(())
    }
}
