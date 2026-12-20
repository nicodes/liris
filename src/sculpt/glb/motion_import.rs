use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{
    import::Rows,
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
        let (kind, components) = match property {
            Property::Rotation => ("VEC4", 4),
            _ => ("VEC3", 3),
        };
        let limit = (*samples_left).min(MAX_FRAMES * 2 + 1);
        let times = Rows::new(root, bin, sampler.input, "SCALAR", 1, limit)?;
        let values = Rows::new(root, bin, sampler.output, kind, components, limit)?;
        let plain_floats = |index: usize| {
            let accessor = &root.accessors[index];
            !accessor.normalized
                && root.buffer_views[accessor.buffer_view]
                    .byte_stride
                    .is_none()
        };
        if times.component != 5126
            || values.component != 5126
            || times.count != values.count
            || !plain_floats(sampler.input)
            || !plain_floats(sampler.output)
        {
            return Err(
                "Animated GLB samplers require matching packed float32 input and output".into(),
            );
        }
        *samples_left -= times.count;
        let times: Vec<_> = (0..times.count)
            .map(|i| times.floating::<1>(i)[0] as f32)
            .collect();
        if times.iter().any(|t| !t.is_finite() || *t < 0.0)
            || times.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err(
                "Animated GLB times must be finite, nonnegative and strictly increasing".into(),
            );
        }

        let mut samples = Vec::with_capacity(values.count);
        for i in 0..values.count {
            let sample = if components == 4 {
                let q = values.floating::<4>(i);
                require_unit_rotation(q)?;
                q
            } else {
                let [x, y, z] = values.floating::<3>(i);
                [x, y, z, 0.0]
            };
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

fn validate_materials(root: &Root) -> Result<(), String> {
    for primitive in root.meshes.iter().flat_map(|mesh| &mesh.primitives) {
        let material = primitive
            .material
            .and_then(|index| root.materials.get(index))
            .ok_or("Animated GLB requires an explicit supported material on every primitive")?;
        if material.double_sided != Some(true) {
            return Err("Animated GLB cannot preserve single-sided material culling".into());
        }
        let pbr = &material.pbr_metallic_roughness;
        for assignment in [&pbr.base_color_texture, &pbr.metallic_roughness_texture]
            .into_iter()
            .flatten()
        {
            let texture = &root.textures[assignment.index];
            let supported = texture.sampler.is_some_and(|index| {
                let sampler = &root.samplers[index];
                sampler.mag_filter == Some(9729)
                    && sampler.min_filter == Some(9729)
                    && sampler.wrap_s == Some(33071)
                    && sampler.wrap_t == Some(33071)
            });
            if !supported {
                return Err(
                    "Animated GLB textures require linear filtering and clamp-to-edge sampling"
                        .into(),
                );
            }
        }
    }
    Ok(())
}

impl Document {
    /// Opens one embedded GLB transform clip as editable integer-frame keys.
    /// A general GLB requires an explicit sampling rate. A Liris GLB can use
    /// its checked export clock and preserves its half-open duration.
    pub fn from_animated_scene_glb(
        bytes: &[u8],
        fps: Option<f64>,
    ) -> Result<(Self, AnimatedGlbImportSummary), String> {
        let (root, bin) = read::read(bytes)?;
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
            let node = channels
                .get_mut(entry.target.node)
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

        validate_materials(&root)?;
        let mut doc = Self::from_parsed_scene_glb(&root, bin)?;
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
            tracks.objects.insert(format!("object-{}", index + 1), keys);
        }

        // The scene importer already checked that this graph is a forest. Test
        // composed matrices and geometry at each frame before creating a project.
        let mut stack: Vec<_> = root.scenes[0]
            .nodes
            .iter()
            .map(|&root| (root, None))
            .collect();
        while let Some((node, parent)) = stack.pop() {
            let id = format!("object-{}", node + 1);
            let state = doc.sculpt_object_state(&id)?;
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
            },
        ))
    }
}
