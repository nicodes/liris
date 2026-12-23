use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{
    accessor, model,
    read::{self, AnimationSampler, Node, Root},
    scene::read_local_transform,
};
use crate::{
    Document,
    sculpt::{
        animation::{
            MAX_KEYS, SculptAnimation, SculptInterpolation, SculptPose, SculptTransformKey,
        },
        scene::MAX_OBJECTS,
    },
    timeline::{Timeline, TimelineClock},
};

const MAX_FRAMES: usize = 4096;
const MAX_CHANNEL_SAMPLES: usize = 65_536;
const MAX_WORLD_SAMPLES: usize = 65_536;
const MAX_GEOMETRY_SAMPLES: usize = 16_000_000;

#[derive(Debug, Serialize)]
pub struct AnimatedGlbImportSummary {
    pub name: Option<String>,
    pub clock: TimelineClock,
    pub frames: u32,
    pub duration_numerator: u64,
    pub duration_denominator: u32,
    pub source_seconds: f64,
    pub source_start_frame: Option<u32>,
    pub objects: usize,
    pub animated_objects: usize,
    pub editable_keys: usize,
    /// Optional parts of the file that Sculpt does not show.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<read::SkippedFeature>,
}

#[derive(Deserialize)]
struct ExportedRange {
    start: u32,
    end: u32,
}

#[derive(Deserialize)]
struct ExportedClock {
    numerator: u32,
    denominator: u32,
}

#[derive(Deserialize)]
struct ExportedTiming {
    range: ExportedRange,
    frames: u32,
    clock: ExportedClock,
    duration_numerator: u64,
    duration_denominator: u32,
}

impl ExportedTiming {
    fn checked_rate(&self) -> Result<f64, String> {
        let rate = f64::from(self.clock.numerator) / f64::from(self.clock.denominator);
        if !(1.0..=240.0).contains(&rate)
            || !(2..=MAX_FRAMES as u32).contains(&self.frames)
            || self.range.end.checked_sub(self.range.start) != Some(self.frames)
            || self.duration_numerator != u64::from(self.frames) * u64::from(self.clock.denominator)
            || self.duration_denominator != self.clock.numerator
            || crate::animation_export::frame_rate(rate)
                != (self.clock.numerator, self.clock.denominator)
        {
            return Err("GLB Liris animation timing metadata is inconsistent".into());
        }
        Ok(rate)
    }
}

#[derive(Clone, Copy)]
enum Property {
    Translation,
    Rotation,
    Scale,
}

impl Property {
    fn read(path: &str) -> Result<Self, String> {
        match path {
            "translation" => Ok(Self::Translation),
            "rotation" => Ok(Self::Rotation),
            "scale" => Ok(Self::Scale),
            _ => Err(
                "Animated GLB supports only local translation, rotation and scale channels".into(),
            ),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Translation => "translation",
            Self::Rotation => "rotation",
            Self::Scale => "scale",
        }
    }

    fn set(self, pose: &mut SculptPose, values: [f64; 4]) {
        let [x, y, z, _] = values;
        match self {
            Self::Translation => pose.translation = [x, y, z],
            Self::Rotation => pose.rotation_xyzw = values,
            Self::Scale => pose.scale = [x, y, z],
        }
    }
}

struct Channel {
    times: Vec<f32>,
    values: Vec<[f64; 4]>,
    property: Property,
    step: bool,
}

impl Channel {
    fn read(
        root: &Root,
        bin: &[u8],
        sampler: &AnimationSampler,
        property: Property,
        samples_left: &mut usize,
    ) -> Result<Self, String> {
        let step = match sampler.interpolation.as_deref().unwrap_or("LINEAR") {
            "STEP" => true,
            "LINEAR" => false,
            _ => return Err("Animated GLB supports LINEAR and STEP interpolation".into()),
        };
        let limit = (*samples_left).min(MAX_FRAMES * 2 + 1);
        let use_of = || format!("animation {} channel", property.name());
        let times: Vec<_> = accessor::read::<1>(root, bin, sampler.input, limit, &use_of)?
            .into_iter()
            .map(|[time]| time as f32)
            .collect();
        let values: Vec<[f64; 4]> = match property {
            Property::Rotation => accessor::read::<4>(root, bin, sampler.output, limit, &use_of)?,
            _ => accessor::read::<3>(root, bin, sampler.output, limit, &use_of)?
                .into_iter()
                .map(|[x, y, z]| [x, y, z, 0.0])
                .collect(),
        };
        if times.len() != values.len() {
            return Err(format!(
                "{}: it has {} times for {} values",
                use_of(),
                times.len(),
                values.len()
            ));
        }
        *samples_left -= times.len();
        if times.iter().any(|t| !t.is_finite() || *t < 0.0)
            || times.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err(
                "Animated GLB times must be finite, nonnegative and strictly increasing".into(),
            );
        }

        let mut samples = Vec::with_capacity(values.len());
        for sample in values {
            if matches!(property, Property::Rotation) {
                require_unit_rotation(sample)?;
            }
            let mut pose = SculptPose::default();
            property.set(&mut pose, sample);
            pose.local_matrix()?;
            samples.push(sample);
        }
        Ok(Self {
            times,
            values: samples,
            property,
            step,
        })
    }

    fn value_at(&self, time: f32) -> Result<[f64; 4], String> {
        let after = self.times.partition_point(|&t| t <= time);
        if after == 0 {
            return Ok(self.values[0]);
        }
        let before = after - 1;
        let a = self.values[before];
        if self.step || after == self.times.len() || time == self.times[before] {
            return Ok(a);
        }
        let left = f64::from(self.times[before]);
        let right = f64::from(self.times[after]);
        let fraction = (f64::from(time) - left) / (right - left);
        let b = self.values[after];
        if matches!(self.property, Property::Rotation) {
            let pose = |rotation_xyzw| SculptPose {
                rotation_xyzw,
                ..SculptPose::default()
            };
            Ok(pose(a).interpolate(pose(b), fraction)?.rotation_xyzw)
        } else {
            Ok(std::array::from_fn(|i| {
                (b[i] - a[i]).mul_add(fraction, a[i])
            }))
        }
    }

    // p189 endpoints are actual float32 timestamps. Holds may add exactly
    // one sample immediately before a grid sample, with the prior pose.
    fn validate_export_grid(&self, frames: u32, clock: TimelineClock) -> Result<(), String> {
        let mut next = 0;
        for frame in 0..=frames {
            let time = frame_time(frame, clock);
            if frame > 0
                && frame < frames
                && self.times.get(next) == Some(&time.next_down())
                && self.values[next] == self.values[next - 1]
            {
                next += 1;
            }
            if self.times.get(next) != Some(&time) {
                return Err("GLB Liris animation times disagree with the saved frame clock".into());
            }
            next += 1;
        }
        if next != self.times.len() || self.step || self.values[next - 1] != self.values[next - 2] {
            return Err("GLB Liris animation must end with its held terminal sample".into());
        }
        Ok(())
    }
}

fn frame_time(frame: u32, clock: TimelineClock) -> f32 {
    (f64::from(frame) * f64::from(clock.denominator) / f64::from(clock.numerator)) as f32
}

fn require_unit_rotation(q: [f64; 4]) -> Result<(), String> {
    if (q.into_iter().map(|axis| axis * axis).sum::<f64>() - 1.0).abs() <= 1e-5 {
        Ok(())
    } else {
        Err("Animated GLB rotation must be a finite unit quaternion".into())
    }
}

fn base_pose(node: &Node) -> Result<SculptPose, String> {
    if node.matrix.is_some() {
        return Err("Animated GLB target nodes must use local TRS properties, not matrices".into());
    }
    let pose = SculptPose {
        translation: node.translation.unwrap_or([0.0; 3]),
        rotation_xyzw: node.rotation.unwrap_or([0.0, 0.0, 0.0, 1.0]),
        scale: node.scale.unwrap_or([1.0; 3]),
    };
    require_unit_rotation(pose.rotation_xyzw)?;
    pose.local_matrix()?;
    Ok(pose)
}

impl Document {
    /// Opens one embedded GLB transform clip as editable integer-frame keys.
    /// A general GLB requires an explicit sampling rate. A Liris GLB can use
    /// its checked export clock and preserves its half-open duration.
    pub fn from_animated_scene_glb(
        bytes: &[u8],
        fps: Option<f64>,
    ) -> Result<(Self, AnimatedGlbImportSummary), String> {
        let (root, bin, skipped) = read::read(bytes)?;
        if root.nodes.iter().any(|node| node.skin.is_some()) {
            return Err("The model has a skeleton. Open it with liris sculpt import, then show a moment of a clip with liris sculpt pose.".into());
        }
        let [animation] = root.animations.as_slice() else {
            return Err("Animated GLB import requires exactly one transform animation clip".into());
        };
        if root.scenes.len() != 1 || !(1..=MAX_OBJECTS).contains(&root.nodes.len()) {
            return Err("Animated GLB requires one scene with 1–128 mesh objects".into());
        }
        if animation.channels.is_empty()
            || animation.channels.len() > 3 * root.nodes.len()
            || animation.samplers.is_empty()
            || animation.samplers.len() > animation.channels.len()
        {
            return Err("Animated GLB exceeds the supported channel or sampler count".into());
        }

        let tagged = root.scenes[0]
            .extras
            .as_ref()
            .and_then(|extras| extras.get("lirisAnimationExport"))
            .map(|tag| {
                serde_json::from_value::<ExportedTiming>(tag.clone())
                    .map_err(|_| "Invalid Liris animation timing metadata")
            })
            .transpose()?;
        let saved_rate = tagged
            .as_ref()
            .map(ExportedTiming::checked_rate)
            .transpose()?;
        if fps.is_some_and(|rate| !(1.0..=240.0).contains(&rate)) {
            return Err("Animated GLB sampling rate must be between 1 and 240 fps".into());
        }
        if let (Some(fps), Some(saved)) = (fps, saved_rate)
            && crate::animation_export::frame_rate(fps)
                != crate::animation_export::frame_rate(saved)
        {
            return Err("Use the embedded Liris frame clock or supply its matching rate".into());
        }
        let fps = saved_rate
            .or(fps)
            .ok_or("Set an explicit sampling rate for a GLB without a Liris frame clock")?;
        let (numerator, denominator) = crate::animation_export::frame_rate(fps);
        let clock = TimelineClock {
            numerator,
            denominator,
        };

        let mut channels: Vec<[Option<Channel>; 3]> =
            (0..root.nodes.len()).map(|_| [None, None, None]).collect();
        let mut used_samplers = vec![false; animation.samplers.len()];
        let mut samples_left = MAX_CHANNEL_SAMPLES;
        let mut source_seconds = 0.0_f64;
        for entry in &animation.channels {
            let property = Property::read(&entry.target.path)?;
            let node = entry
                .target
                .node
                .and_then(|node| channels.get_mut(node))
                .ok_or("Invalid animated GLB target node")?;
            let slot = &mut node[property as usize];
            if slot.is_some() {
                return Err("Animated GLB has duplicate channels for one node property".into());
            }
            let sampler = animation
                .samplers
                .get(entry.sampler)
                .ok_or("Invalid animated GLB sampler index")?;
            used_samplers[entry.sampler] = true;
            let channel = Channel::read(&root, bin, sampler, property, &mut samples_left)?;
            source_seconds =
                source_seconds.max(f64::from(*channel.times.last().expect("nonempty accessor")));
            if let Some(tagged) = &tagged {
                channel.validate_export_grid(tagged.frames, clock)?;
            }
            *slot = Some(channel);
        }
        if used_samplers.contains(&false) {
            return Err("Animated GLB contains unused animation samplers".into());
        }
        let frames = if let Some(tagged) = &tagged {
            tagged.frames
        } else {
            let end = (source_seconds * f64::from(numerator) / f64::from(denominator)).round();
            if !(1.0..MAX_FRAMES as f64).contains(&end)
                || frame_time(end as u32, clock) != source_seconds as f32
            {
                return Err("GLB clip end is outside 2–4096 sampled frames or falls between chosen frames. Choose a rate with an on-frame clip end.".into());
            }
            end as u32 + 1
        };
        let animated_objects = channels
            .iter()
            .filter(|node| node.iter().any(Option::is_some))
            .count();
        if animated_objects * frames as usize > MAX_KEYS
            || root.nodes.len() * frames as usize > MAX_WORLD_SAMPLES
        {
            return Err("Animated GLB exceeds 4096 editable keys or the node-frame work limit. Use a shorter clip.".into());
        }

        if let Some(index) = root.nodes.iter().position(|node| node.mesh.is_none()) {
            return Err(format!(
                "{} has no mesh. An animated import needs a mesh on each node.",
                root.node_label(index)
            ));
        }
        let opened = model::open(&root, bin, skipped, None)?;
        let mut doc = opened.document;
        let ids = opened
            .ids
            .into_iter()
            .enumerate()
            .map(|(index, id)| {
                id.ok_or_else(|| format!("{} is not shown by the scene", root.node_label(index)))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let geometry = doc
            .sculpt_states()
            .map(|state| state.summary.vertices + state.summary.triangles)
            .sum::<usize>();
        if geometry.saturating_mul(frames as usize) > MAX_GEOMETRY_SAMPLES {
            return Err(
                "Animated GLB exceeds the geometry-frame work limit. Use a shorter clip.".into(),
            );
        }
        let mut tracks = SculptAnimation::default();
        let mut locals = Vec::with_capacity(root.nodes.len());
        for (index, (node, channels)) in root.nodes.iter().zip(&channels).enumerate() {
            if channels.iter().all(Option::is_none) {
                locals.push(vec![read_local_transform(node)?; frames as usize]);
                continue;
            }
            let base = base_pose(node)?;
            let mut keys = Vec::with_capacity(frames as usize);
            let mut transforms = Vec::with_capacity(frames as usize);
            for frame in 0..frames {
                let time = frame_time(frame, clock);
                let mut pose = base;
                for channel in channels.iter().flatten() {
                    channel.property.set(&mut pose, channel.value_at(time)?);
                }
                let following = frame_time(frame + 1, clock).next_down();
                let mut hold = frame + 1 < frames;
                for channel in channels.iter().flatten() {
                    hold &= channel.value_at(following)? == channel.value_at(time)?;
                }
                transforms.push(pose.local_matrix()?);
                keys.push(SculptTransformKey {
                    frame,
                    pose,
                    interpolation: if hold {
                        SculptInterpolation::Hold
                    } else {
                        SculptInterpolation::Linear
                    },
                });
            }
            locals.push(transforms);
            tracks.objects.insert(ids[index].clone(), keys);
        }

        // The scene importer already checked that this graph is a forest. Test
        // composed matrices and geometry at each frame before creating a project.
        let mut stack: Vec<_> = root.scenes[0]
            .nodes
            .iter()
            .map(|&root| (root, None))
            .collect();
        while let Some((node, parent)) = stack.pop() {
            let state = doc.sculpt_object_state(&ids[node])?;
            for frame in 0..frames as usize {
                let local = locals[node][frame];
                let world =
                    parent.map_or(local, |index: usize| locals[index][frame].compose(local));
                let context = |error| format!("GLB node {}, frame {frame}: {error}", node + 1);
                if frame == 0 || world != locals[node][frame - 1] {
                    world.inverse().map_err(context)?;
                    doc.validate_sculpt_object_surface(state, world)
                        .map_err(context)?;
                }
                locals[node][frame] = world;
            }
            stack.extend(
                root.nodes[node]
                    .children
                    .iter()
                    .map(|&child| (child, Some(node))),
            );
        }

        doc.set_timeline(Timeline { fps, frames })?;
        let start = tracks
            .objects
            .iter()
            .map(|(id, keys)| Ok((id.as_str(), keys[0].pose.local_matrix()?)))
            .collect::<Result<Vec<_>, String>>()?;
        doc.apply_sculpt_sampled_transforms(&start)?;
        doc.sculpt_animation = Some(Arc::new(tracks));
        doc.validate_sculpt_animation()?;
        doc.validate_sculpt_scene()?;
        Ok((
            doc,
            AnimatedGlbImportSummary {
                name: animation.name.clone(),
                clock,
                frames,
                duration_numerator: u64::from(frames) * u64::from(denominator),
                duration_denominator: numerator,
                source_seconds,
                source_start_frame: tagged.map(|timing| timing.range.start),
                objects: root.nodes.len(),
                animated_objects,
                editable_keys: animated_objects * frames as usize,
                skipped: opened.report.skipped,
            },
        ))
    }
}
