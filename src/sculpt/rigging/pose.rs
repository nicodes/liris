use std::collections::{BTreeMap, BTreeSet};

use crate::sculpt::{
    MeshPool, Point, animation::SculptPose, bounded, cross, dot, normalize, scene::SceneTransform,
    sub,
};

use super::{
    MAX_BONES, MAX_IK, Rig, RigIk, RigIkInspection, RigJointInspection, RigRotationLimit, valid_id,
};

pub(super) struct Skeleton<'a> {
    rig: &'a Rig,
    pub indices: BTreeMap<&'a str, usize>,
    pub rest: Vec<SceneTransform>,
    pub posed: Vec<SceneTransform>,
    pub skin: Vec<SceneTransform>,
}

/// Bones that carry a scale, such as a unit conversion, have no fixed length.
fn rigid(transform: SceneTransform) -> bool {
    (0..3).all(|column| {
        let axis = transform.0.map(|row| row[column]);
        (dot(axis, axis) - 1.0).abs() < 1e-6
    })
}

pub(super) fn rigid_matrix(pose: SculptPose) -> Result<SceneTransform, String> {
    if pose.scale != [1.0; 3] {
        return Err("Rig pose transforms require unit scale".into());
    }
    pose.local_matrix()
}

impl<'a> Skeleton<'a> {
    pub(super) fn new(rig: &'a Rig, assets: &MeshPool) -> Result<Self, String> {
        if !(1..=MAX_BONES).contains(&rig.bones.len()) || rig.ik.len() > MAX_IK {
            return Err(format!(
                "A Sculpt rig needs 1–{MAX_BONES} bones and supports up to {MAX_IK} IK constraints"
            ));
        }
        let mut indices = BTreeMap::new();
        let mut rest_locals = Vec::with_capacity(rig.bones.len());
        for (index, bone) in rig.bones.iter().enumerate() {
            if !valid_id(&bone.id)
                || indices.insert(bone.id.as_str(), index).is_some()
                || bone.name.trim().is_empty()
                || bone.name.len() > 128
                || bone.name.chars().any(char::is_control)
                || !(0.000001..=1_000_000.0).contains(&bone.length)
            {
                return Err(format!("Invalid or duplicate rig bone {:?}", bone.id));
            }
            rest_locals.push(bone.rest.local_matrix()?);
        }
        let parents =
            rig.bones
                .iter()
                .map(|bone| {
                    bone.parent
                        .as_ref()
                        .map(|id| {
                            indices.get(id.as_str()).copied().ok_or_else(|| {
                                format!("Bone {:?} has unknown parent {id:?}", bone.id)
                            })
                        })
                        .transpose()
                })
                .collect::<Result<Vec<_>, _>>()?;
        if parents.iter().filter(|parent| parent.is_none()).count() != 1 {
            return Err("A Sculpt rig must have exactly one root bone".into());
        }
        for (bone, limit) in &rig.limits {
            if !indices.contains_key(bone.as_str()) {
                return Err(format!("Rotation limit references unknown bone {bone:?}"));
            }
            for (min, max) in limit.minimum_degrees.into_iter().zip(limit.maximum_degrees) {
                if !(-180.0..=180.0).contains(&min) || !(-180.0..=180.0).contains(&max) || min > max
                {
                    return Err(
                        "Rig rotation limits require ordered angles within ±180 degrees".into(),
                    );
                }
            }
        }
        for bone in rig.poses.keys() {
            if !indices.contains_key(bone.as_str()) {
                return Err(format!("Pose references unknown bone {bone:?}"));
            }
        }
        let rest = worlds(&rest_locals, &parents, &BTreeMap::new())?;
        let mut starts = rest_locals;
        // From the oldest clip that still shows to the newest one.
        let older = rig.older_clips.iter().rev();
        let newest = rig.clip.iter().map(|clip| (clip, rig.clip_part));
        let layers = older.map(|(clip, part)| (clip, *part)).chain(newest);
        let mut poses: Vec<_> = rig.bones.iter().map(|bone| bone.rest).collect();
        for (number, (shown, part)) in layers.enumerate() {
            let data = assets.rig_data(&rig.saved_clip(&shown.clip)?.asset)?;
            let clip = data.as_clip().ok_or("A rig clip has no motion")?;
            let tracks: BTreeMap<_, _> = clip
                .tracks
                .iter()
                .map(|track| (track.bone.as_str(), track))
                .collect();
            for ((start, pose), bone) in starts.iter_mut().zip(&mut poses).zip(&rig.bones) {
                let track = tracks.get(bone.name.as_str());
                if number == 0 && track.is_none() {
                    continue;
                }
                let wrong = |error| format!("Clip {:?}, bone {:?}: {error}", shown.clip, bone.name);
                let next = match track {
                    Some(track) => track.pose(shown.seconds, bone.rest).map_err(wrong)?,
                    None => bone.rest,
                };
                *pose = if number == 0 {
                    next
                } else {
                    pose.interpolate(next, part).map_err(wrong)?
                };
                *start = pose.local_matrix().map_err(wrong)?;
            }
        }
        let locals = rig
            .bones
            .iter()
            .zip(&starts)
            .map(|(bone, rest)| {
                let pose = rig.poses.get(&bone.id).copied().unwrap_or_default();
                let delta = rigid_matrix(pose)?;
                let transform = if let Some(limit) = rig.limits.get(&bone.id) {
                    limited(delta, *limit)?
                } else {
                    delta
                };
                Ok(rest.compose(transform))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let mut overrides = BTreeMap::new();
        let mut posed = worlds(&locals, &parents, &overrides)?;
        let mut constraint_ids = BTreeSet::new();
        let mut chains = Vec::new();
        for constraint in &rig.ik {
            let (upper, lower) = validate_ik(constraint, rig, &indices, &parents)?;
            if !constraint_ids.insert(&constraint.id) {
                return Err("Rig IK constraint IDs must be unique".into());
            }
            if !constraint.enabled {
                continue;
            }
            if chains
                .iter()
                .any(|&other| ancestor(upper, other, &parents) || ancestor(other, upper, &parents))
            {
                return Err("Enabled IK chains must not overlap or nest".into());
            }
            chains.push(upper);
            if !rigid(posed[upper]) || !rigid(posed[lower]) {
                return Err("IK needs bones without scale".into());
            }
            let (a, b) = solve(
                constraint,
                posed[upper],
                rig.bones[upper].length,
                rig.bones[lower].length,
            )?;
            overrides.insert(upper, a);
            overrides.insert(lower, b);
            posed = worlds(&locals, &parents, &overrides)?;
        }
        let skin = posed
            .iter()
            .zip(&rest)
            .map(|(pose, rest)| Ok(pose.compose(rest.inverse()?)))
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Self {
            rig,
            indices,
            rest,
            posed,
            skin,
        })
    }

    pub(super) fn names(&self) -> impl Iterator<Item = &str> {
        self.rig.bones.iter().map(|bone| bone.id.as_str())
    }

    pub(super) fn lengths(&self) -> impl Iterator<Item = f64> + '_ {
        self.rig.bones.iter().map(|bone| bone.length)
    }

    /// A posed bone in the space of its parent.
    pub(super) fn posed_local(&self, index: usize) -> Result<SculptPose, String> {
        let bone = &self.rig.bones[index];
        let local = match &bone.parent {
            Some(parent) => self.posed[self.indices[parent.as_str()]]
                .inverse()?
                .compose(self.posed[index]),
            None => self.posed[index],
        };
        SculptPose::from_matrix(local)
            .ok_or_else(|| format!("its pose skews the bone {:?}", bone.name))
    }

    pub(super) fn is_root(&self, bone: &str) -> bool {
        self.indices
            .get(bone)
            .is_some_and(|&index| self.rig.bones[index].parent.is_none())
    }

    pub(super) fn joints(&self) -> Vec<RigJointInspection<'a>> {
        self.rig
            .bones
            .iter()
            .enumerate()
            .map(|(index, bone)| RigJointInspection {
                bone,
                rest_head: self.rest[index].position([0.0; 3]),
                rest_tip: self.rest[index].position([0.0, bone.length, 0.0]),
                posed_head: self.posed[index].position([0.0; 3]),
                posed_tip: self.posed[index].position([0.0, bone.length, 0.0]),
                pose: self.rig.poses.get(&bone.id).copied().unwrap_or_default(),
                limit: self.rig.limits.get(&bone.id).copied(),
            })
            .collect()
    }

    pub(super) fn ik(&self) -> Vec<RigIkInspection<'a>> {
        self.rig
            .ik
            .iter()
            .filter(|constraint| constraint.enabled)
            .map(|constraint| {
                let lower = self.indices[constraint.lower.as_str()];
                let tip = self.posed[lower].position([0.0, self.rig.bones[lower].length, 0.0]);
                let distance = length(sub(tip, constraint.target));
                RigIkInspection {
                    id: &constraint.id,
                    tip,
                    target: constraint.target,
                    distance,
                    reached: distance <= 1e-6,
                }
            })
            .collect()
    }
}

fn worlds(
    locals: &[SceneTransform],
    parents: &[Option<usize>],
    overrides: &BTreeMap<usize, SceneTransform>,
) -> Result<Vec<SceneTransform>, String> {
    fn visit(
        index: usize,
        locals: &[SceneTransform],
        parents: &[Option<usize>],
        overrides: &BTreeMap<usize, SceneTransform>,
        results: &mut [Option<SceneTransform>],
        in_progress: &mut [bool],
    ) -> Result<SceneTransform, String> {
        if let Some(world) = results[index] {
            return Ok(world);
        }
        if in_progress[index] {
            return Err("A rig bone parent cycle is not allowed".into());
        }
        in_progress[index] = true;
        let parent = parents[index]
            .map(|parent| visit(parent, locals, parents, overrides, results, in_progress))
            .transpose()?;
        let result = overrides.get(&index).copied().unwrap_or_else(|| {
            parent.map_or(locals[index], |parent| parent.compose(locals[index]))
        });
        result.inverse()?;
        results[index] = Some(result);
        in_progress[index] = false;
        Ok(result)
    }
    let mut results = vec![None; locals.len()];
    let mut in_progress = vec![false; locals.len()];
    (0..locals.len())
        .map(|index| {
            visit(
                index,
                locals,
                parents,
                overrides,
                &mut results,
                &mut in_progress,
            )
        })
        .collect()
}

fn ancestor(ancestor: usize, mut child: usize, parents: &[Option<usize>]) -> bool {
    loop {
        if ancestor == child {
            return true;
        }
        let Some(parent) = parents[child] else {
            return false;
        };
        child = parent;
    }
}

fn validate_ik(
    constraint: &RigIk,
    rig: &Rig,
    indices: &BTreeMap<&str, usize>,
    parents: &[Option<usize>],
) -> Result<(usize, usize), String> {
    if !valid_id(&constraint.id)
        || !bounded(constraint.target, 1e9)
        || !bounded(constraint.pole, 1e9)
    {
        return Err(
            "A rig IK constraint needs a stable ID and bounded target and pole points".into(),
        );
    }
    let upper = *indices
        .get(constraint.upper.as_str())
        .ok_or("IK references an unknown upper bone")?;
    let lower = *indices
        .get(constraint.lower.as_str())
        .ok_or("IK references an unknown lower bone")?;
    let offset = rig.bones[lower].rest.translation;
    let upper_length = rig.bones[upper].length;
    if parents[lower] != Some(upper)
        || length(sub(offset, [0.0, upper_length, 0.0])) > upper_length * 1e-7
    {
        return Err("An IK lower bone must begin at its upper parent's +Y tip".into());
    }
    if constraint.enabled
        && (rig.limits.contains_key(&constraint.upper)
            || rig.limits.contains_key(&constraint.lower))
    {
        return Err("Use the IK flexion limits for bones controlled by an enabled IK chain".into());
    }
    if constraint
        .flexion_degrees
        .is_some_and(|[min, max]| !(0.0..=180.0).contains(&min) || !(min..=180.0).contains(&max))
    {
        return Err("IK flexion limits must be ordered between 0 and 180 degrees".into());
    }
    Ok((upper, lower))
}

fn solve(
    constraint: &RigIk,
    upper: SceneTransform,
    a: f64,
    b: f64,
) -> Result<(SceneTransform, SceneTransform), String> {
    let root = upper.position([0.0; 3]);
    let delta = sub(constraint.target, root);
    let axis = normalize(delta)
        .or_else(|| normalize(sub(upper.position([0.0, a, 0.0]), root)))
        .ok_or("IK cannot determine a target direction")?;
    let pole = sub(constraint.pole, root);
    let perpendicular = |p: Point| std::array::from_fn(|i| p[i] - dot(p, axis) * axis[i]);
    let bend = normalize(perpendicular(pole))
        .or_else(|| {
            let fallback = if axis[0].abs() < 0.75 {
                [1.0, 0.0, 0.0]
            } else {
                [0.0, 0.0, 1.0]
            };
            normalize(perpendicular(fallback))
        })
        .ok_or("IK cannot determine a bend plane")?;
    let [min, max] = constraint.flexion_degrees.unwrap_or([0.0, 180.0]);
    let reach = |angle: f64| {
        (a * a + b * b + 2.0 * a * b * angle.to_radians().cos())
            .max(0.0)
            .sqrt()
    };
    let maximum = reach(min);
    // The fully folded equal-length case has no unique shoulder-to-wrist axis.
    let minimum = reach(max).max((a + b) * 1e-9).min(maximum);
    let distance = length(delta).clamp(minimum, maximum);
    let along = if distance <= 0.0 {
        0.0
    } else {
        (a * a + distance * distance - b * b) / (2.0 * distance)
    };
    let height = (a * a - along * along).max(0.0).sqrt();
    let elbow = std::array::from_fn(|i| root[i] + axis[i] * along + bend[i] * height);
    let wrist = std::array::from_fn(|i| root[i] + axis[i] * distance);
    let z = normalize(cross(axis, bend)).ok_or("IK produced a collapsed bend plane")?;
    Ok((
        frame(root, sub(elbow, root), z)?,
        frame(elbow, sub(wrist, elbow), z)?,
    ))
}

fn unit_or_fail(vector: Point) -> Result<Point, String> {
    normalize(vector).ok_or_else(|| "IK cannot construct a collapsed bone frame".into())
}

fn frame(origin: Point, y: Point, z: Point) -> Result<SceneTransform, String> {
    let y = unit_or_fail(y)?;
    let x = unit_or_fail(cross(y, z))?;
    let z = cross(x, y);
    Ok(SceneTransform(std::array::from_fn(|i| {
        [x[i], y[i], z[i], origin[i]]
    })))
}

fn length(vector: Point) -> f64 {
    vector[0].hypot(vector[1]).hypot(vector[2])
}

fn limited(transform: SceneTransform, limit: RigRotationLimit) -> Result<SceneTransform, String> {
    let m = transform.0;
    let pitch = (-m[2][0]).clamp(-1.0, 1.0).asin();
    let [roll, yaw] = if pitch.cos().abs() > 1e-8 {
        [m[2][1].atan2(m[2][2]), m[1][0].atan2(m[0][0])]
    } else {
        [(-m[1][2]).atan2(m[1][1]), 0.0]
    };
    let angles: [f64; 3] = std::array::from_fn(|i| {
        [roll, pitch, yaw][i]
            .to_degrees()
            .clamp(limit.minimum_degrees[i], limit.maximum_degrees[i])
            .to_radians()
    });
    let [(sx, cx), (sy, cy), (sz, cz)] = angles.map(|angle| (angle * 0.5).sin_cos());
    rigid_matrix(SculptPose {
        translation: m.map(|row| row[3]),
        scale: [1.0; 3],
        rotation_xyzw: [
            sx * cy * cz - cx * sy * sz,
            cx * sy * cz + sx * cy * sz,
            cx * cy * sz - sx * sy * cz,
            cx * cy * cz + sx * sy * sz,
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sculpt::rigging::RigBone;

    fn chain() -> Rig {
        Rig {
            bones: vec![
                RigBone {
                    id: "upper".into(),
                    name: "Upper".into(),
                    parent: None,
                    rest: SculptPose::default(),
                    length: 1.0,
                },
                RigBone {
                    id: "lower".into(),
                    name: "Lower".into(),
                    parent: Some("upper".into()),
                    rest: SculptPose {
                        translation: [0.0, 1.0, 0.0],
                        ..SculptPose::default()
                    },
                    length: 1.0,
                },
            ],
            ..Rig::default()
        }
    }

    #[test]
    fn sculpt_rig_solves_two_bone_ik_on_the_pole_plane_and_clamps_reach() {
        let mut rig = chain();
        let rest = Skeleton::new(&rig, &MeshPool::default()).unwrap();
        assert_eq!(rest.joints()[1].rest_tip, [0.0, 2.0, 0.0]);
        rig.ik.push(RigIk {
            id: "arm".into(),
            upper: "upper".into(),
            lower: "lower".into(),
            target: [1.0, 1.0, 0.0],
            pole: [0.0, 0.0, 1.0],
            enabled: true,
            flexion_degrees: None,
        });
        let solved = Skeleton::new(&rig, &MeshPool::default()).unwrap();
        let joints = solved.joints();
        assert!(length(sub(joints[0].posed_tip, joints[1].posed_head)) < 1e-9);
        assert!(joints[1].posed_head[2] > 0.1);
        assert!(solved.ik()[0].reached);
        for joint in joints {
            assert!((length(sub(joint.posed_tip, joint.posed_head)) - 1.0).abs() < 1e-9);
        }
        rig.ik[0].flexion_degrees = Some([90.0, 140.0]);
        rig.ik[0].target = [0.0, 4.0, 0.0];
        let clamped = Skeleton::new(&rig, &MeshPool::default()).unwrap();
        assert!(!clamped.ik()[0].reached);
        assert!((length(clamped.joints()[1].posed_tip) - 2.0_f64.sqrt()).abs() < 1e-9);
    }

    #[test]
    fn sculpt_rig_rejects_parent_cycles_and_honors_rotation_limits() {
        let mut rig = chain();
        let hook = RigBone {
            id: "hook".into(),
            name: "Hook".into(),
            parent: Some("lower".into()),
            rest: SculptPose::default(),
            length: 1.0,
        };
        rig.bones.push(hook);
        rig.bones[1].parent = Some("hook".into());
        let error = Skeleton::new(&rig, &MeshPool::default()).err().unwrap();
        assert!(error.contains("cycle"), "{error}");
        let mut rig = chain();
        rig.poses.insert(
            "upper".into(),
            SculptPose {
                rotation_xyzw: [0.0, 0.0, 2.0_f64.sqrt() / 2.0, 2.0_f64.sqrt() / 2.0],
                ..SculptPose::default()
            },
        );
        rig.limits.insert(
            "upper".into(),
            RigRotationLimit {
                minimum_degrees: [0.0; 3],
                maximum_degrees: [0.0, 0.0, 30.0],
            },
        );
        let posed = Skeleton::new(&rig, &MeshPool::default()).unwrap();
        assert!(
            length(sub(
                posed.joints()[1].posed_tip,
                [-1.0, 3.0_f64.sqrt(), 0.0]
            )) < 1e-9
        );
    }
}
