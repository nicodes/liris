use serde::Serialize;
use serde_json::{Value, json};

use super::{Buffer, Document, SceneGlbSummary};
use crate::sculpt::{
    animation::{SculptInterpolation, SculptPose, sample_validated_pose, unit},
    scene::{ObjectInspection, SceneTransform},
};
use crate::timeline::TimelineClock;

const MAX_FRAMES: usize = 4096;
const MAX_NODE_SAMPLES: usize = 65_536;
const MAX_TRIANGLE_SAMPLES: usize = 4_000_000;

/// Zero-based, half-open saved Sculpt frame range.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct AnimatedGlbRange {
    pub start: u32,
    pub end: u32,
}

impl AnimatedGlbRange {
    pub fn checked(self, document: &Document) -> Result<usize, String> {
        let timeline = document.require_timeline()?;
        let frames = self.end.saturating_sub(self.start) as usize;
        if !(2..=MAX_FRAMES).contains(&frames) {
            return Err(format!(
                "Animated GLB requires 2–{MAX_FRAMES} frames in a half-open range"
            ));
        }
        timeline.require_frame(self.end - 1)?;
        Ok(frames)
    }
}

#[derive(Debug, Serialize)]
pub struct AnimatedSceneGlbSummary {
    pub range: AnimatedGlbRange,
    pub frames: usize,
    pub clock: TimelineClock,
    pub duration_seconds: f64,
    pub duration_numerator: u64,
    pub duration_denominator: u32,
    pub animated_nodes: usize,
    pub omitted_cameras: usize,
    pub scene: SceneGlbSummary,
}

#[derive(Debug)]
pub struct AnimatedSceneGlbExport {
    pub bytes: Vec<u8>,
    pub summary: AnimatedSceneGlbSummary,
}

#[derive(Clone, Copy)]
struct EncodedPose {
    translation: [f32; 3],
    rotation: [f32; 4],
    scale: [f32; 3],
}

impl EncodedPose {
    fn new(pose: SculptPose, previous: Option<Self>) -> Self {
        let mut rotation = pose.rotation_xyzw.map(|n| n as f32);
        if previous.is_some_and(|previous| {
            previous
                .rotation
                .into_iter()
                .zip(rotation)
                .map(|(a, b)| f64::from(a) * f64::from(b))
                .sum::<f64>()
                < 0.0
        }) {
            rotation = rotation.map(|axis| -axis);
        }
        Self {
            translation: pose.translation.map(|n| n as f32),
            rotation,
            scale: pose.scale.map(|n| n as f32),
        }
    }

    fn matrix(self) -> Result<SceneTransform, String> {
        Ok(SculptPose {
            translation: self.translation.map(f64::from),
            rotation_xyzw: unit(self.rotation.map(f64::from))?,
            scale: self.scale.map(f64::from),
        }
        .matrix_from_unit_pose())
    }
}

struct Track {
    times: Vec<[f32; 1]>,
    samples: Vec<EncodedPose>,
}

pub(super) struct Animation {
    range: AnimatedGlbRange,
    frames: usize,
    clock: TimelineClock,
    tracks: Vec<Option<Track>>,
    worlds: Vec<Vec<SceneTransform>>,
    omitted_cameras: usize,
}

impl Animation {
    pub(super) fn prepare(
        document: &Document,
        range: AnimatedGlbRange,
        objects: &[ObjectInspection<'_>],
        parents: &[Option<usize>],
        included: &[bool],
    ) -> Result<Self, String> {
        let frames = range.checked(document)?;
        if objects.len() * (2 * frames + 1) > MAX_NODE_SAMPLES {
            return Err("Animated GLB exceeds the node and frame work limit".into());
        }
        let triangles = objects
            .iter()
            .zip(included)
            .filter(|(object, included)| {
                **included
                    && document
                        .sculpt_object_state(object.id)
                        .is_ok_and(|state| !state.hidden_in_evaluation)
            })
            .map(|(object, _)| object.triangles)
            .sum::<usize>();
        if triangles.saturating_mul(frames) > MAX_TRIANGLE_SAMPLES {
            return Err("Animated GLB exceeds the triangle and frame work limit".into());
        }
        let animation = document
            .sculpt_animation()
            .ok_or("No Sculpt transform animation to export")?;
        let clock = document.timeline_clock().expect("checked Sculpt timeline");
        let time = |sample: usize| {
            (sample as f64 * f64::from(clock.denominator) / f64::from(clock.numerator)) as f32
        };

        let mut tracks = Vec::with_capacity(objects.len());
        let mut locals = Vec::with_capacity(objects.len());
        for (object, &include) in objects.iter().zip(included) {
            let mut local = Vec::with_capacity(frames);
            let track = animation.objects.get(object.id).filter(|_| include);
            let Some(keys) = track else {
                tracks.push(None);
                locals.push(vec![object.local; frames]);
                continue;
            };
            let mut times = Vec::with_capacity(frames + 1);
            let mut samples = Vec::with_capacity(frames + 1);
            for (i, frame) in (range.start..range.end).enumerate() {
                // glTF fixes interpolation per sampler. Preserve Hold spans
                // through the last representable time before the next frame.
                let split = keys.partition_point(|key| key.frame < frame);
                if i > 0
                    && split > 0
                    && keys.get(split).is_some_and(|key| key.frame == frame)
                    && keys[split - 1].interpolation == SculptInterpolation::Hold
                {
                    let prior = time(i).next_down();
                    if prior <= time(i - 1) {
                        return Err("Cannot preserve hold transition at glTF time precision".into());
                    }
                    times.push([prior]);
                    samples.push(*samples.last().expect("prior sample"));
                }
                let pose =
                    sample_validated_pose(keys, frame)?.ok_or("empty Sculpt object track")?;
                let pose = EncodedPose::new(pose, samples.last().copied());
                times.push([time(i)]);
                samples.push(pose);
                local.push(pose.matrix()?);
            }
            times.push([time(frames)]);
            samples.push(*samples.last().expect("at least two frames"));
            tracks.push(Some(Track { times, samples }));
            locals.push(local);
        }
        if tracks.iter().all(Option::is_none) {
            return Err("No exported Sculpt object or ancestor has a transform track".into());
        }

        let mut order = (0..objects.len())
            .filter(|&index| included[index])
            .collect::<Vec<_>>();
        order.sort_by_key(|&index| std::iter::successors(parents[index], |&i| parents[i]).count());
        let mut worlds = vec![vec![SceneTransform::default(); frames]; objects.len()];
        for index in order {
            for frame in 0..frames {
                let local = locals[index][frame];
                let world = match parents[index] {
                    Some(parent) => worlds[parent][frame].compose(local),
                    None => local,
                };
                world.inverse().map_err(|error| {
                    format!(
                        "Sculpt object {:?}, frame {}: {error}",
                        objects[index].name,
                        range.start + frame as u32
                    )
                })?;
                worlds[index][frame] = world;
            }
        }
        Ok(Self {
            range,
            frames,
            clock,
            tracks,
            worlds,
            omitted_cameras: document.sculpt_cameras.len(),
        })
    }

    pub(super) fn worlds(&self, index: usize) -> &[SceneTransform] {
        &self.worlds[index]
    }

    pub(super) fn apply_start_pose(&self, index: usize, node: &mut Value) {
        if let Some(track) = &self.tracks[index] {
            let pose = track.samples[0];
            node.as_object_mut().expect("glTF node").remove("matrix");
            node["translation"] = json!(pose.translation);
            node["rotation"] = json!(pose.rotation);
            node["scale"] = json!(pose.scale);
        }
    }

    pub(super) fn encode(
        self,
        buffer: &mut Buffer,
        exported: &[usize],
        scene: SceneGlbSummary,
    ) -> Result<AnimatedSceneGlbSummary, String> {
        let mut samplers = Vec::new();
        let mut channels = Vec::new();
        let mut animated_nodes = 0;
        for (track, &node) in self.tracks.into_iter().zip(exported) {
            let Some(track) = track else { continue };
            animated_nodes += 1;
            let input = buffer.float_accessor(&track.times, "SCALAR", true, None)?;
            let translations = track
                .samples
                .iter()
                .map(|pose| pose.translation)
                .collect::<Vec<_>>();
            let rotations = track
                .samples
                .iter()
                .map(|pose| pose.rotation)
                .collect::<Vec<_>>();
            let scales = track
                .samples
                .iter()
                .map(|pose| pose.scale)
                .collect::<Vec<_>>();
            for (path, output) in [
                (
                    "translation",
                    buffer.float_accessor(&translations, "VEC3", false, None)?,
                ),
                (
                    "rotation",
                    buffer.float_accessor(&rotations, "VEC4", false, None)?,
                ),
                (
                    "scale",
                    buffer.float_accessor(&scales, "VEC3", false, None)?,
                ),
            ] {
                channels.push(json!({"sampler":samplers.len(),"target":{"node":node,"path":path}}));
                samplers.push(json!({"input":input,"output":output,"interpolation":"LINEAR"}));
            }
        }
        buffer
            .meta
            .animations
            .push(json!({"name":"Sculpt Timeline","channels":channels,"samplers":samplers}));
        let duration_numerator = self.frames as u64 * u64::from(self.clock.denominator);
        let duration_denominator = self.clock.numerator;
        Ok(AnimatedSceneGlbSummary {
            range: self.range,
            frames: self.frames,
            clock: self.clock,
            duration_seconds: duration_numerator as f64 / f64::from(duration_denominator),
            duration_numerator,
            duration_denominator,
            animated_nodes,
            omitted_cameras: self.omitted_cameras,
            scene,
        })
    }
}
