//! A drawing of a Liris project over the episode, with its animation and transparency.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Write},
    sync::Arc,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};
use serde_json::json;
use sha2::{Digest, Sha256};

use super::GraphicRange;
use crate::{Document, project, recordings::RecordingRational};

/// Largest project that a scene can embed.
pub const SCENE_MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_PACKED_BYTES: usize = 6 * 1024 * 1024;

/// A Liris project as a graphic. Its file is read when the graphic is saved.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SceneInsert {
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artboard: Option<String>,
    /// New words for editable text layers, by layer ID.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub text: BTreeMap<String, String>,
    #[serde(default)]
    pub playback: ScenePlayback,
    /// The scene waits on this frame. The frames after it end with the graphic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_at: Option<u32>,
    /// Names the embedded project. Liris writes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScenePlayback {
    /// Plays one time and stays on the last frame.
    #[default]
    Hold,
    Loop,
}

/// The project of a scene as it is on the disk.
#[derive(Clone, Debug)]
pub struct SceneFile {
    pub(crate) bytes: Vec<u8>,
    /// Folder of the recordings that the scene shows, relative to the project of the episode.
    pub(crate) media_root: Option<String>,
}

impl SceneFile {
    pub(crate) fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            media_root: None,
        }
    }
}

struct Scene {
    packed: String,
    document: Document,
}

/// The projects that the scenes of an episode embed, by digest.
#[derive(Clone, Default)]
pub(crate) struct SceneLibrary(BTreeMap<String, Arc<Scene>>);

impl std::fmt::Debug for SceneLibrary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

impl Serialize for SceneLibrary {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.0.iter().map(|(id, scene)| (id, &scene.packed)))
    }
}

impl<'de> Deserialize<'de> for SceneLibrary {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let mut library = Self::default();
        for (id, packed) in BTreeMap::<String, String>::deserialize(input)? {
            let scene = unpack(&id, packed).map_err(D::Error::custom)?;
            library.0.insert(id, Arc::new(scene));
        }
        Ok(library)
    }
}

/// The project of a scene as text, from its packed form in the project of the episode.
pub(crate) fn unpack_scene(id: &str, packed: &str) -> Result<Vec<u8>, String> {
    if packed.len() > MAX_PACKED_BYTES {
        return Err("An embedded scene is too large".into());
    }
    let compressed = STANDARD
        .decode(packed)
        .map_err(|error| format!("Invalid embedded scene: {error}"))?;
    let mut bytes = Vec::new();
    ZlibDecoder::new(compressed.as_slice())
        .take(SCENE_MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Invalid embedded scene: {error}"))?;
    if bytes.len() > SCENE_MAX_BYTES || format!("{:x}", Sha256::digest(&bytes)) != id {
        return Err("An embedded scene does not match its digest".into());
    }
    Ok(bytes)
}

/// The reverse of [`unpack_scene`].
pub(crate) fn pack_scene(bytes: &[u8]) -> Result<String, String> {
    let mut writer = ZlibEncoder::new(Vec::new(), Compression::default());
    writer
        .write_all(bytes)
        .and_then(|()| writer.finish())
        .map(|packed| STANDARD.encode(packed))
        .map_err(|error| error.to_string())
}

fn unpack(id: &str, packed: String) -> Result<Scene, String> {
    let bytes = unpack_scene(id, &packed)?;
    let document = project::read_embedded_scene(&bytes)?;
    if document.episode.is_some() {
        return Err("A scene cannot contain an episode".into());
    }
    Ok(Scene { packed, document })
}

impl SceneLibrary {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn document(&self, scene: &SceneInsert) -> Result<&Document, String> {
        scene
            .source
            .as_ref()
            .and_then(|source| self.0.get(source))
            .map(|scene| &scene.document)
            .ok_or_else(|| {
                format!(
                    "Scene {:?} is not in the project. Save it with edit-episode-graphics or build-episode",
                    scene.file
                )
            })
    }

    /// The digest that `embed` gives to a project.
    pub(in crate::episode) fn digest(file: &SceneFile) -> Result<String, String> {
        Self::default().embed(file)
    }

    /// Embeds a project without its history, sound and episode. It keeps the links of the
    /// recordings that it shows, but not the recordings. Returns its digest.
    pub(super) fn embed(&mut self, file: &SceneFile) -> Result<String, String> {
        let mut document = project::read_embedded_scene(&file.bytes)?;
        document.episode = None;
        document.audio = None;
        document.keep_shown_recordings();
        document.media_root = None;
        if let Some(recording) = document.recordings.first() {
            // Without the folder, no later command could find the recording.
            let folder = file.media_root.clone().ok_or_else(|| {
                format!(
                    "The scene shows the recording {:?}, but its folder is not known. Save the graphic with build-episode or edit-episode-graphics",
                    recording.id
                )
            })?;
            document.media_root = Some(folder);
        }
        document.selection = None;
        document.reconcile_saved_tracks()?;
        document.refresh_raster_assets()?;
        document.audio_assets = Default::default();
        document.validate()?;
        let bytes = project::write_embedded_scene(&document, SCENE_MAX_BYTES)?;
        let id = format!("{:x}", Sha256::digest(&bytes));
        if !self.0.contains_key(&id) {
            let packed = pack_scene(&bytes)?;
            if packed.len() > MAX_PACKED_BYTES {
                return Err(format!(
                    "A scene can use {} MiB in the episode. Use smaller images",
                    MAX_PACKED_BYTES / (1024 * 1024)
                ));
            }
            self.0
                .insert(id.clone(), Arc::new(Scene { packed, document }));
        }
        Ok(id)
    }

    pub(crate) fn show_recordings(&self) -> bool {
        self.0.values().any(|scene| scene.document.has_footage())
    }

    pub(super) fn keep(&mut self, used: &BTreeSet<&str>) {
        self.0.retain(|id, _| used.contains(id.as_str()));
    }
}

impl SceneInsert {
    pub(super) fn validate(&self) -> Result<(), String> {
        let plain = |text: &str, limit| {
            !text.trim().is_empty() && text.len() <= limit && !text.chars().any(char::is_control)
        };
        if !plain(&self.file, 1024) {
            return Err("Name the Liris project of the scene in file".into());
        }
        if self.text.len() > 32 {
            return Err("A scene accepts new words for up to 32 text layers".into());
        }
        if self.hold_at.is_some() && self.playback == ScenePlayback::Loop {
            return Err("hold_at needs the playback \"hold\"".into());
        }
        Ok(())
    }

    /// The project with the words of this graphic.
    pub(super) fn resolved(&self, library: &SceneLibrary) -> Result<Document, String> {
        let mut document = library.document(self)?.clone();
        if let Some(board) = &self.artboard
            && !document.artboards().iter().any(|item| &item.id == board)
        {
            return Err(format!(
                "Scene {:?} has no artboard {board:?}. It has: {}",
                self.file,
                names(document.artboards().iter().map(|item| item.id.as_str()))
            ));
        }
        for (id, text) in &self.text {
            document
                .edit(&[json!({"op":"set_text","id":id,"text":text})])
                .map_err(|error| {
                    let editable = document
                        .layers
                        .iter()
                        .filter(|layer| layer.typography.is_some())
                        .map(|layer| layer.id.as_str());
                    format!(
                        "Scene {:?}: {error}. Its text layers: {}",
                        self.file,
                        names(editable)
                    )
                })?;
        }
        if let Some(hold) = self.hold_at
            && hold >= frames(&document)
        {
            return Err(format!(
                "hold_at {hold} is outside the {} frames of the scene",
                frames(&document)
            ));
        }
        Ok(document)
    }

    /// The scene frame at a frame of the movie inside `range`.
    pub(super) fn frame(
        &self,
        document: &Document,
        range: GraphicRange,
        clock: RecordingRational,
        frame: u32,
    ) -> u32 {
        let count = frames(document);
        let at = |frames: u32| scene_time(document, clock, frames);
        let elapsed = at(frame - range.start_frame);
        if self.playback == ScenePlayback::Loop {
            return (elapsed % u64::from(count)) as u32;
        }
        let last = u64::from(count - 1);
        let Some(hold) = self.hold_at.map(u64::from) else {
            return elapsed.min(last) as u32;
        };
        if elapsed <= hold {
            return elapsed as u32;
        }
        let left = at(range.end_frame - range.start_frame - 1).saturating_sub(elapsed);
        last.saturating_sub(left).max(hold) as u32
    }

    /// Whether the range ends before the scene does.
    pub(super) fn is_cut_short(
        &self,
        document: &Document,
        range: GraphicRange,
        clock: RecordingRational,
    ) -> bool {
        self.playback == ScenePlayback::Hold
            && scene_time(document, clock, range.end_frame - range.start_frame)
                < u64::from(frames(document) - 1)
    }
}

fn names<'a>(ids: impl Iterator<Item = &'a str>) -> String {
    let ids: Vec<_> = ids.take(24).collect();
    if ids.is_empty() {
        "none".into()
    } else {
        ids.join(", ")
    }
}

fn frames(document: &Document) -> u32 {
    document
        .timeline
        .map_or(1, |timeline| timeline.frames.max(1))
}

fn scene_time(document: &Document, clock: RecordingRational, frames: u32) -> u64 {
    let Some(timeline) = document.timeline else {
        return 0;
    };
    let seconds = f64::from(frames) * f64::from(clock.denominator) / f64::from(clock.numerator);
    // The small part keeps equal clocks equal after the division.
    (seconds * timeline.fps + 1e-6) as u64
}
