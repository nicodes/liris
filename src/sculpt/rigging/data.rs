//! Skin weights and motion clips of an imported character.
//!
//! Both can hold many numbers, so a project keeps each one time in its pool of
//! mesh assets. A rig refers to them by digest.
use std::sync::Arc;

use super::{MAX_BONES, valid_id};
use crate::sculpt::{
    MAX_COORD,
    animation::{SculptPose, unit},
    density::DENSE_MAX_VERTICES,
    pool::{Reader, digest},
    scene::SceneTransform,
};

const SKIN_MAGIC: &[u8] = b"LIRISSKIN\x01";
const CLIP_MAGIC: &[u8] = b"LIRISCLIP\x01";
const MAX_SLOTS: usize = 4 * MAX_BONES;
const MAX_TRACKS: usize = 1024;
pub(in crate::sculpt) const MAX_CHANNEL_KEYS: usize = 65_536;
/// Numbers in one clip. This is about 10 minutes of a full character.
pub(in crate::sculpt) const MAX_CLIP_VALUES: usize = 3_000_000;
pub(in crate::sculpt) const MAX_CLIP_SECONDS: f64 = 3600.0;

/// Up to four bones that move one vertex. A weight of zero is not used.
pub(in crate::sculpt) type VertexWeights = [(u16, f32); 4];

/// A bone that a skin uses, and the matrix from the mesh to the bone.
#[derive(Clone, Debug)]
pub(in crate::sculpt) struct SkinSlot {
    pub bone: String,
    pub bind: SceneTransform,
}

/// The weights of each vertex of one mesh asset, in the order of the mesh.
#[derive(Clone, Debug)]
pub(in crate::sculpt) struct Skin {
    pub slots: Vec<SkinSlot>,
    pub vertices: Vec<VertexWeights>,
}

#[derive(Clone, Debug)]
pub(in crate::sculpt) struct Keys<const N: usize> {
    /// Holds each value until the next key.
    pub step: bool,
    pub times: Vec<f32>,
    pub values: Vec<[f32; N]>,
}

/// The motion of one bone. It replaces the rest pose of the bone.
#[derive(Clone, Debug)]
pub(in crate::sculpt) struct ClipTrack {
    /// The name of the bone in the model file.
    pub bone: String,
    pub translation: Option<Keys<3>>,
    pub rotation: Option<Keys<4>>,
    pub scale: Option<Keys<3>>,
}

#[derive(Clone, Debug)]
pub(in crate::sculpt) struct Clip {
    pub seconds: f64,
    pub tracks: Vec<ClipTrack>,
}

#[derive(Clone, Debug)]
enum Content {
    Skin(Arc<Skin>),
    Clip(Arc<Clip>),
}

#[derive(Clone, Debug)]
pub(in crate::sculpt) struct RigData {
    bytes: Arc<[u8]>,
    content: Content,
}

impl RigData {
    pub fn skin(skin: Skin) -> Result<(String, Self), String> {
        Self::store(encode_skin(&skin))
    }

    pub fn clip(clip: &Clip) -> Result<(String, Self), String> {
        Self::store(encode_clip(clip))
    }

    fn store(bytes: Vec<u8>) -> Result<(String, Self), String> {
        let id = digest(&bytes);
        let data = Self::load(bytes)?.expect("encoded with a header");
        Ok((id, data))
    }

    /// Reads a stored asset, or returns nothing if the bytes are not rig data.
    pub fn load(bytes: Vec<u8>) -> Result<Option<Self>, String> {
        let content = if let Some(data) = bytes.strip_prefix(SKIN_MAGIC) {
            Content::Skin(Arc::new(decode_skin(data).ok_or("invalid skin weights")?))
        } else if let Some(data) = bytes.strip_prefix(CLIP_MAGIC) {
            Content::Clip(Arc::new(decode_clip(data).ok_or("invalid motion clip")?))
        } else {
            return Ok(None);
        };
        Ok(Some(Self {
            bytes: bytes.into(),
            content,
        }))
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn as_skin(&self) -> Option<&Arc<Skin>> {
        match &self.content {
            Content::Skin(skin) => Some(skin),
            Content::Clip(_) => None,
        }
    }

    pub fn as_clip(&self) -> Option<&Arc<Clip>> {
        match &self.content {
            Content::Clip(clip) => Some(clip),
            Content::Skin(_) => None,
        }
    }
}

impl<const N: usize> Keys<N> {
    /// The two values around a time and the way between them.
    fn around(&self, time: f64) -> ([f64; N], [f64; N], f64) {
        let value = |index: usize| self.values[index].map(f64::from);
        let after = self.times.partition_point(|&key| f64::from(key) <= time);
        if after == 0 {
            return (value(0), value(0), 0.0);
        }
        let before = after - 1;
        if self.step || after == self.times.len() {
            return (value(before), value(before), 0.0);
        }
        let [left, right] = [before, after].map(|index| f64::from(self.times[index]));
        (value(before), value(after), (time - left) / (right - left))
    }

    fn mix(&self, time: f64) -> [f64; N] {
        let (left, right, part) = self.around(time);
        std::array::from_fn(|axis| (right[axis] - left[axis]).mul_add(part, left[axis]))
    }
}

impl ClipTrack {
    pub fn moves(&self) -> bool {
        self.translation.is_some() || self.rotation.is_some() || self.scale.is_some()
    }

    /// The pose at a time. A part that the clip does not move stays at `rest`.
    pub fn pose(&self, time: f64, rest: SculptPose) -> Result<SculptPose, String> {
        let mut pose = rest;
        if let Some(keys) = &self.translation {
            pose.translation = keys.mix(time);
        }
        if let Some(keys) = &self.scale {
            pose.scale = keys.mix(time);
        }
        if let Some(keys) = &self.rotation {
            let (left, right, part) = keys.around(time);
            let turn = |rotation_xyzw| SculptPose {
                rotation_xyzw,
                ..SculptPose::default()
            };
            pose.rotation_xyzw = turn(left).interpolate(turn(right), part)?.rotation_xyzw;
        }
        Ok(pose)
    }
}

fn put(output: &mut Vec<u8>, value: usize) {
    output.extend_from_slice(&(value as u32).to_le_bytes());
}

fn put_text(output: &mut Vec<u8>, text: &str) {
    put(output, text.len());
    output.extend_from_slice(text.as_bytes());
}

fn count(reader: &mut Reader<'_>, limit: usize) -> Option<usize> {
    let count = reader.u32().ok()? as usize;
    (count <= limit).then_some(count)
}

fn text(reader: &mut Reader<'_>) -> Option<String> {
    let length = count(reader, 128)?;
    let text = std::str::from_utf8(reader.take(length).ok()?).ok()?;
    (!text.is_empty()).then(|| text.to_owned())
}

fn encode_skin(skin: &Skin) -> Vec<u8> {
    let mut output = SKIN_MAGIC.to_vec();
    put(&mut output, skin.slots.len());
    put(&mut output, skin.vertices.len());
    for slot in &skin.slots {
        put_text(&mut output, &slot.bone);
        for value in slot.bind.0.iter().flatten() {
            output.extend_from_slice(&value.to_le_bytes());
        }
    }
    for vertex in &skin.vertices {
        for (slot, weight) in vertex {
            output.extend_from_slice(&slot.to_le_bytes());
            output.extend_from_slice(&weight.to_le_bytes());
        }
    }
    output
}

fn decode_skin(data: &[u8]) -> Option<Skin> {
    let mut reader = Reader(data);
    let slot_count = count(&mut reader, MAX_SLOTS)?;
    let vertex_count = count(&mut reader, DENSE_MAX_VERTICES)?;
    let mut slots = Vec::with_capacity(slot_count);
    for _ in 0..slot_count {
        let bone = text(&mut reader).filter(|bone| valid_id(bone))?;
        let rows: [[f64; 4]; 3] = [
            reader.vector().ok()?,
            reader.vector().ok()?,
            reader.vector().ok()?,
        ];
        if rows
            .iter()
            .flatten()
            .any(|value| !value.is_finite() || value.abs() > MAX_COORD)
        {
            return None;
        }
        slots.push(SkinSlot {
            bone,
            bind: SceneTransform(rows),
        });
    }
    let mut vertices = Vec::with_capacity(vertex_count);
    for _ in 0..vertex_count {
        let mut vertex: VertexWeights = [(0, 0.0); 4];
        let mut total = 0.0;
        for (slot, weight) in &mut vertex {
            *slot = u16::from_le_bytes(reader.take(2).ok()?.try_into().ok()?);
            *weight = reader.f32().ok()?;
            if usize::from(*slot) >= slot_count || !(0.0..=1.0).contains(weight) {
                return None;
            }
            total += *weight;
        }
        if (total - 1.0).abs() > 1e-4 {
            return None;
        }
        vertices.push(vertex);
    }
    reader.0.is_empty().then_some(Skin { slots, vertices })
}

fn put_keys<const N: usize>(output: &mut Vec<u8>, keys: Option<&Keys<N>>) {
    let Some(keys) = keys else {
        put(output, 0);
        return;
    };
    put(output, keys.times.len());
    output.push(u8::from(keys.step));
    for value in keys.times.iter().chain(keys.values.iter().flatten()) {
        output.extend_from_slice(&value.to_le_bytes());
    }
}

fn read_keys<const N: usize>(reader: &mut Reader<'_>, left: &mut usize) -> Option<Option<Keys<N>>> {
    let length = count(reader, MAX_CHANNEL_KEYS)?;
    if length == 0 {
        return Some(None);
    }
    *left = left.checked_sub(length * (N + 1))?;
    let step = match reader.take(1).ok()?[0] {
        0 => false,
        1 => true,
        _ => return None,
    };
    let mut times = Vec::with_capacity(length);
    for _ in 0..length {
        let time = reader.f32().ok()?;
        if !(0.0..=MAX_CLIP_SECONDS as f32).contains(&time)
            || times.last().is_some_and(|&last| last >= time)
        {
            return None;
        }
        times.push(time);
    }
    let mut values = Vec::with_capacity(length);
    for _ in 0..length {
        let mut value = [0.0; N];
        for axis in &mut value {
            *axis = reader.f32().ok().filter(|axis| axis.is_finite())?;
        }
        values.push(value);
    }
    Some(Some(Keys {
        step,
        times,
        values,
    }))
}

fn encode_clip(clip: &Clip) -> Vec<u8> {
    let mut output = CLIP_MAGIC.to_vec();
    output.extend_from_slice(&clip.seconds.to_le_bytes());
    put(&mut output, clip.tracks.len());
    for track in &clip.tracks {
        put_text(&mut output, &track.bone);
        put_keys(&mut output, track.translation.as_ref());
        put_keys(&mut output, track.rotation.as_ref());
        put_keys(&mut output, track.scale.as_ref());
    }
    output
}

fn decode_clip(data: &[u8]) -> Option<Clip> {
    let mut reader = Reader(data);
    let [seconds] = reader.vector().ok()?;
    if !(0.0..=MAX_CLIP_SECONDS).contains(&seconds) {
        return None;
    }
    let length = count(&mut reader, MAX_TRACKS)?;
    let mut left = MAX_CLIP_VALUES;
    let mut tracks = Vec::with_capacity(length);
    for _ in 0..length {
        let track = ClipTrack {
            bone: text(&mut reader)?,
            translation: read_keys(&mut reader, &mut left)?,
            rotation: read_keys(&mut reader, &mut left)?,
            scale: read_keys(&mut reader, &mut left)?,
        };
        let mut turns = track.rotation.iter().flat_map(|keys| &keys.values);
        if turns.any(|value| unit(value.map(f64::from)).is_err()) {
            return None;
        }
        tracks.push(track);
    }
    reader.0.is_empty().then_some(Clip { seconds, tracks })
}
