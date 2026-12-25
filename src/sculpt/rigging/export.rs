//! A rig as plain bones, weights and keys, for a file that another program reads.
use std::collections::{BTreeMap, BTreeSet};

use super::{
    Rig, RigClip, RigClipTime,
    data::{ClipTrack, Keys, MAX_CHANNEL_KEYS, VertexWeights},
    pose::Skeleton,
    skin,
};
use crate::sculpt::{Mesh, MeshPool, animation::SculptPose, scene::SceneTransform};

/// The name of the clip that holds a pose which no clip of the rig has.
const POSE_CLIP: &str = "Pose";
/// A smaller change of a position, a rotation or a scale is rounding.
const SAME: f64 = 1e-6;

pub(in crate::sculpt) struct FileBone {
    pub name: String,
    pub parent: Option<usize>,
    pub rest: SculptPose,
}

pub(in crate::sculpt) struct FileClip {
    pub name: String,
    pub seconds: f64,
    /// The keys of each bone that the clip moves.
    pub tracks: Vec<(usize, ClipTrack)>,
}

pub(in crate::sculpt) struct FileRig {
    pub bones: Vec<FileBone>,
    /// A bone that moves the mesh, and the matrix from the mesh to the bone.
    pub slots: Vec<(usize, SceneTransform)>,
    /// The slots and the weights of each vertex of the mesh.
    pub vertices: Vec<VertexWeights>,
    pub clips: Vec<FileClip>,
    /// The clip that holds a pose made by hand.
    pub pose_clip: Option<String>,
}

/// Keys at some of the times, if they say something else than `plain`.
fn changed<const N: usize>(
    times: &[f32],
    values: Vec<[f64; N]>,
    plain: impl Iterator<Item = [f64; N]>,
) -> Option<Keys<N>> {
    let same = values
        .iter()
        .zip(plain)
        .all(|(a, b)| a.iter().zip(b).all(|(a, b)| (a - b).abs() <= SAME));
    (!same).then(|| Keys {
        step: false,
        times: times.to_vec(),
        values: values
            .into_iter()
            .map(|value| value.map(|axis| axis as f32))
            .collect(),
    })
}

/// Replaces each part of a track that differs from what the bone really does.
fn follow(track: &mut ClipTrack, times: &[f32], mut shown: Vec<SculptPose>, plain: &[SculptPose]) {
    // A quaternion and its opposite are one rotation. Neighbors stay on one side.
    let mut near = plain[0].rotation_xyzw;
    for (pose, plain) in shown.iter_mut().zip(plain) {
        let side = |a: [f64; 4], b: [f64; 4]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        if side(plain.rotation_xyzw, pose.rotation_xyzw) < 0.0 {
            pose.rotation_xyzw = pose.rotation_xyzw.map(|axis| -axis);
        }
    }
    let translation = shown.iter().map(|pose| pose.translation).collect();
    let translation = changed(
        times,
        translation,
        plain.iter().map(|pose| pose.translation),
    );
    let scale = shown.iter().map(|pose| pose.scale).collect();
    let scale = changed(times, scale, plain.iter().map(|pose| pose.scale));
    let rotation = shown.iter().map(|pose| pose.rotation_xyzw).collect();
    let mut rotation = changed(times, rotation, plain.iter().map(|pose| pose.rotation_xyzw));
    for value in rotation.iter_mut().flat_map(|keys| &mut keys.values) {
        let turn: f64 = value.iter().zip(near).map(|(a, b)| f64::from(*a) * b).sum();
        if turn < 0.0 {
            *value = value.map(|axis| -axis);
        }
        near = value.map(f64::from);
    }
    track.translation = translation.or(track.translation.take());
    track.rotation = rotation.or(track.rotation.take());
    track.scale = scale.or(track.scale.take());
}

fn still(bone: &str) -> ClipTrack {
    ClipTrack {
        bone: bone.into(),
        translation: None,
        rotation: None,
        scale: None,
    }
}

/// Holds the last value of one part until the end of a clip, so that the clip
/// keeps its length although no key is there.
fn reach(tracks: &mut [(usize, ClipTrack)], seconds: f64) {
    fn last<const N: usize>(keys: &Option<Keys<N>>) -> f32 {
        let last = keys.as_ref().and_then(|keys| keys.times.last());
        last.copied().unwrap_or(0.0)
    }
    fn hold<const N: usize>(keys: &mut Option<Keys<N>>, end: f32) -> bool {
        let Some(keys) = keys else { return false };
        let value = *keys.values.last().expect("a channel has keys");
        keys.times.push(end);
        keys.values.push(value);
        true
    }
    let end = seconds as f32;
    let ends = tracks.iter().map(|(_, track)| {
        last(&track.translation)
            .max(last(&track.rotation))
            .max(last(&track.scale))
    });
    if ends.fold(0.0, f32::max) < end
        && let Some((_, track)) = tracks.first_mut()
    {
        let _ = hold(&mut track.rotation, end)
            || hold(&mut track.translation, end)
            || hold(&mut track.scale, end);
    }
}

impl Rig {
    /// The parts of the rig for a file. `rate` is the number of keys in a second
    /// for a motion that only IK or a limit gives.
    pub(in crate::sculpt) fn for_file(
        &self,
        mesh: &Mesh,
        assets: &MeshPool,
        rate: f64,
    ) -> Result<FileRig, String> {
        let binding = self
            .binding
            .as_ref()
            .ok_or("the mesh is not bound to them")?;
        let resting = Self {
            bones: self.bones.clone(),
            ..Self::default()
        };
        let rest = Skeleton::new(&resting, assets)?;
        let (slots, vertices) = skin::file_weights(binding, &rest, mesh, assets)?;
        let bones: Vec<_> = self
            .bones
            .iter()
            .map(|bone| FileBone {
                name: bone.name.clone(),
                parent: bone.parent.as_deref().map(|id| rest.indices[id]),
                rest: bone.rest,
            })
            .collect();
        let chains = self.ik.iter().filter(|chain| chain.enabled);
        let held: BTreeSet<usize> = chains
            .flat_map(|chain| [&chain.upper, &chain.lower])
            .chain(self.limits.keys())
            .map(|bone| rest.indices[bone.as_str()])
            .collect();
        let mut clips = self
            .clips
            .iter()
            .map(|clip| self.file_clip(clip, assets, &held, rate))
            .collect::<Result<Vec<_>, _>>()?;
        let pose = self.pose_clip(assets)?;
        let pose_clip = pose.as_ref().map(|clip| clip.name.clone());
        clips.extend(pose);
        clips.retain(|clip| !clip.tracks.is_empty());
        Ok(FileRig {
            bones,
            slots,
            vertices,
            clips,
            pose_clip,
        })
    }

    fn file_clip(
        &self,
        clip: &RigClip,
        assets: &MeshPool,
        held: &BTreeSet<usize>,
        rate: f64,
    ) -> Result<FileClip, String> {
        let data = assets.rig_data(&clip.asset)?.as_clip();
        let data = data.ok_or("A rig clip has no motion")?;
        let saved: BTreeMap<_, _> = data
            .tracks
            .iter()
            .map(|track| (track.bone.as_str(), track))
            .collect();
        let bones = self.bones.iter().enumerate();
        let mut tracks: Vec<_> = bones
            .filter_map(|(index, bone)| Some((index, (*saved.get(bone.name.as_str())?).clone())))
            .collect();
        if !held.is_empty() {
            let step = (1.0 / rate).max(clip.seconds / (MAX_CHANNEL_KEYS - 2) as f64);
            let mut times: Vec<_> = (0..)
                .map(|number| f64::from(number) * step)
                .take_while(|time| *time < clip.seconds)
                .map(|time| time as f32)
                .collect();
            times.push(clip.seconds as f32);
            times.dedup();
            let mut rig = Self {
                poses: BTreeMap::new(),
                older_clips: Vec::new(),
                ..self.clone()
            };
            let mut shown = vec![Vec::with_capacity(times.len()); held.len()];
            for &time in &times {
                rig.clip = Some(RigClipTime {
                    clip: clip.name.clone(),
                    seconds: f64::from(time),
                });
                let skeleton = Skeleton::new(&rig, assets)?;
                for (poses, &bone) in shown.iter_mut().zip(held) {
                    poses.push(skeleton.posed_local(bone)?);
                }
            }
            for (poses, &index) in shown.into_iter().zip(held) {
                let bone = &self.bones[index];
                let mut track = match tracks.iter().position(|(other, _)| *other == index) {
                    Some(place) => tracks.swap_remove(place).1,
                    None => still(&bone.name),
                };
                let plain = times
                    .iter()
                    .map(|&time| track.pose(f64::from(time), bone.rest))
                    .collect::<Result<Vec<_>, _>>()?;
                follow(&mut track, &times, poses, &plain);
                tracks.push((index, track));
            }
            tracks.retain(|(_, track)| track.moves());
            tracks.sort_by_key(|(index, _)| *index);
        }
        reach(&mut tracks, clip.seconds);
        Ok(FileClip {
            name: clip.name.clone(),
            seconds: clip.seconds,
            tracks,
        })
    }

    /// What the character shows now, if somebody posed it by hand or with IK.
    fn pose_clip(&self, assets: &MeshPool) -> Result<Option<FileClip>, String> {
        if !self.has_own_pose() {
            return Ok(None);
        }
        let skeleton = Skeleton::new(self, assets)?;
        let mut tracks = Vec::new();
        // A bone that stays at rest needs no key.
        for (index, bone) in self.bones.iter().enumerate() {
            let mut track = still(&bone.name);
            let shown = skeleton.posed_local(index)?;
            let plain = track.pose(0.0, bone.rest)?;
            follow(&mut track, &[0.0], vec![shown], &[plain]);
            if track.moves() {
                tracks.push((index, track));
            }
        }
        if tracks.is_empty() {
            return Ok(None);
        }
        let taken = |name: &str| self.clips.iter().any(|clip| clip.name == name);
        let name = (2..)
            .map(|number| format!("{POSE_CLIP} {number}"))
            .find(|name| !taken(name))
            .filter(|_| taken(POSE_CLIP))
            .unwrap_or_else(|| POSE_CLIP.into());
        Ok(Some(FileClip {
            name,
            seconds: 0.0,
            tracks,
        }))
    }
}
