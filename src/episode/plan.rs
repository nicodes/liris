//! One file that says what an episode is.
//!
//! A part of the plan that is present replaces the same part of the project. A part
//! that is absent stays as it is. A plan that is applied twice changes nothing.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use super::{
    DissolveBlend, EpisodeBrief, EpisodeClip, EpisodeDecision, EpisodeEdit, EpisodePictureHold,
    EpisodeProposal, EpisodeTransition, MetadataField, PublicationEdit, SourceRange,
    audio::EpisodeAudioSettings,
    brand::{BRAND_KIT_MAX_BYTES, BrandEdit, PreparedBrandKit},
    graphics::{
        GraphicAnchor, GraphicContent, GraphicEdit, GraphicSpec, SCENE_MAX_BYTES, SceneFile,
        SceneLibrary,
    },
};
use crate::{
    Change, Document, ProjectFile, WAV_IMPORT_MAX_BYTES,
    audio::WavPlacement,
    codecs::episode::{DissolvePicture, check_dissolve},
    recordings::{
        ColorMatrix, PreparedRecording, RecordingEdit, RecordingRational, RecordingRoot,
        RecordingStatus,
    },
    timeline::Timeline,
};

pub const EPISODE_PLAN_MAX_BYTES: usize = 4 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sections {
    width: Option<u32>,
    height: Option<u32>,
    #[serde(default, deserialize_with = "optional_fps")]
    fps: Option<f64>,
    media_root: Option<String>,
    brand_kit: Option<String>,
    #[serde(default)]
    recordings: BTreeMap<String, Value>,
    clips: Option<Vec<Value>>,
    brief: Option<EpisodeBrief>,
    graphics: Option<Vec<Value>>,
    audio: Option<Vec<Value>>,
    mix: Option<Value>,
    #[serde(default)]
    metadata: BTreeMap<MetadataField, String>,
    captions_from_graphics: Option<bool>,
}

fn optional_fps<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<f64>, D::Error> {
    crate::timeline::deserialize_fps(input).map(Some)
}

/// A recording is a path, or an object with the path and the color matrix.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlannedRecording {
    file: String,
    matrix: Option<String>,
}

/// The path of a recording, and its matrix if the plan names it.
struct Link {
    path: String,
    matrix: Option<Option<ColorMatrix>>,
}

impl Link {
    fn read(value: Value) -> Result<Self, String> {
        let planned = match value {
            Value::String(file) => PlannedRecording { file, matrix: None },
            value => serde_json::from_value(value).map_err(|error| error.to_string())?,
        };
        Ok(Self {
            path: planned.file,
            matrix: planned
                .matrix
                .as_deref()
                .map(ColorMatrix::parse)
                .transpose()?,
        })
    }
}

/// A shot. Times are seconds in the recording.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Shot {
    id: Option<String>,
    recording: String,
    #[serde(default)]
    start: f64,
    end: Option<f64>,
    speed: Option<Speed>,
    reason: Option<String>,
    /// Starts a chapter with this title at the shot.
    chapter: Option<String>,
    /// Frames of a dissolve to the next shot.
    dissolve: Option<u32>,
    #[serde(default)]
    blend: DissolveBlend,
    /// Seconds of a dip to black at the end of the shot.
    dip_to_black: Option<f64>,
    picture_hold: Option<EpisodePictureHold>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(untagged)]
enum Speed {
    Factor(f64),
    Ratio(RecordingRational),
}

/// A sound. `start` is seconds in the film.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sound {
    id: String,
    file: String,
    #[serde(default)]
    start: f64,
    #[serde(default)]
    gain_db: f64,
}

/// When a graphic shows, in seconds of film. With a clip, the seconds count from
/// the start of that clip, and the graphic follows the clip.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Showing {
    clip: Option<String>,
    #[serde(default)]
    from: f64,
    to: Option<f64>,
}

struct PlannedGraphic {
    spec: GraphicSpec,
    /// Absent if the plan gives an anchor.
    showing: Option<Showing>,
}

impl PlannedGraphic {
    fn read(mut value: Value) -> Result<Self, String> {
        let mut showing = None;
        if let Some(fields) = value.as_object_mut() {
            let times: serde_json::Map<_, _> = ["clip", "from", "to"]
                .into_iter()
                .filter_map(|name| fields.remove_entry(name))
                .collect();
            if fields.contains_key("anchor") {
                if let Some(name) = times.keys().next() {
                    return Err(format!("choose anchor or {name}, not both"));
                }
            } else {
                showing = Some(
                    serde_json::from_value(Value::Object(times))
                        .map_err(|error| error.to_string())?,
                );
                // The document gives the real anchor when it has the cut.
                fields.insert(
                    "anchor".into(),
                    serde_json::json!({"kind":"output","start_frame":0,"end_frame":1}),
                );
            }
        }
        let spec = serde_json::from_value(value).map_err(|error| error.to_string())?;
        Ok(Self { spec, showing })
    }
}

fn factor(ratio: RecordingRational) -> f64 {
    f64::from(ratio.numerator) / f64::from(ratio.denominator)
}

impl Showing {
    fn anchor(&self, document: &Document) -> Result<GraphicAnchor, String> {
        let program = document.resolve_episode_program()?;
        let program = program.ok_or("the episode has no clips")?;
        let check = |length: f64| {
            let to = self.to.unwrap_or(length);
            if !(self.from >= 0.0 && self.from < to && self.from < length) {
                return Err(format!(
                    "from {} to {to} is not inside 0 to {length:.3} seconds",
                    self.from
                ));
            }
            Ok(to.min(length))
        };
        let Some(id) = &self.clip else {
            let fps = factor(document.episode_clock()?);
            let to = check(f64::from(program.frame_count) / fps)?;
            return Ok(GraphicAnchor::Output {
                start_frame: (self.from * fps).round() as u32,
                end_frame: ((to * fps).round() as u32).min(program.frame_count),
            });
        };
        let clips = || program.clips.iter().map(|clip| &clip.clip);
        let clip = clips().find(|clip| clip.id == *id).ok_or_else(|| {
            let known: Vec<_> = clips().map(|clip| clip.id.as_str()).collect();
            format!("no clip {id:?}. The clips are {}", known.join(", "))
        })?;
        let speed = clip.speed.map_or(1.0, factor);
        let length = (clip.source.end_us - clip.source.start_us) as f64 / 1e6 / speed;
        let to = check(length)?;
        let source = |seconds: f64| -> Result<u64, String> {
            Ok((clip.source.start_us + microseconds(seconds * speed)?).min(clip.source.end_us))
        };
        Ok(GraphicAnchor::Clip {
            clip: id.clone(),
            start_us: source(self.from)?,
            end_us: source(to)?,
        })
    }
}

pub struct EpisodePlan {
    sections: Sections,
    links: BTreeMap<String, Link>,
    shots: Option<Vec<Shot>>,
    graphics: Option<Vec<PlannedGraphic>>,
    sounds: Option<Vec<Sound>>,
    mix: Option<EpisodeAudioSettings>,
    recordings: Vec<PreparedRecording>,
    opened_root: Option<PathBuf>,
    /// How the project keeps the media root.
    kept_root: Option<String>,
    /// What the dissolves need to know of their recordings.
    pictures: BTreeMap<String, DissolvePicture>,
    /// The recordings whose color matrix nobody says.
    untagged: Vec<String>,
    /// Why some of them are not known.
    unchecked: Option<String>,
    placements: Vec<WavPlacement>,
    /// The projects of the scenes, by file name.
    scenes: BTreeMap<String, SceneFile>,
    brand: Option<PreparedBrandKit>,
}

/// What a plan did to a project.
#[derive(Debug, Default, Serialize)]
pub struct EpisodeBuild {
    pub changed: Vec<String>,
    pub clips: usize,
    pub frames: u32,
    pub seconds: f64,
    pub graphics: usize,
    pub chapters: usize,
    pub problems: Vec<String>,
    /// What Liris assumed, or could not check.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

fn part<T: DeserializeOwned>(value: Value, path: &str) -> Result<T, String> {
    serde_json::from_value(value).map_err(|error| format!("{path}: {error}"))
}

fn list<T: DeserializeOwned>(
    values: &mut Option<Vec<Value>>,
    name: &str,
) -> Result<Option<Vec<T>>, String> {
    values
        .take()
        .map(|values| {
            values
                .into_iter()
                .enumerate()
                .map(|(index, value)| part(value, &format!("{name}[{index}]")))
                .collect()
        })
        .transpose()
}

fn at<T>(path: impl std::fmt::Display, result: Result<T, String>) -> Result<T, String> {
    result.map_err(|error| format!("{path}: {error}"))
}

fn microseconds(seconds: f64) -> Result<u64, String> {
    if !(0.0..=1e9).contains(&seconds) {
        return Err(format!("{seconds} is not a time in seconds"));
    }
    Ok((seconds * 1e6).round() as u64)
}

impl Speed {
    fn ratio(self) -> Result<RecordingRational, String> {
        let factor = match self {
            Self::Ratio(ratio) => return Ok(ratio),
            Self::Factor(factor) => factor,
        };
        let scaled = (factor * 1000.0).round();
        if !(1.0..=1_000_000.0).contains(&scaled) {
            return Err(format!("speed {factor} is outside 0.001 to 1000"));
        }
        let gcd = |mut a: u32, mut b: u32| {
            while b != 0 {
                (a, b) = (b, a % b);
            }
            a
        };
        let numerator = scaled as u32;
        let divisor = gcd(numerator, 1000);
        Ok(RecordingRational {
            numerator: numerator / divisor,
            denominator: 1000 / divisor,
        })
    }
}

impl EpisodePlan {
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        let mut sections: Sections =
            serde_json::from_slice(bytes).map_err(|error| format!("Episode plan: {error}"))?;
        let links = std::mem::take(&mut sections.recordings)
            .into_iter()
            .map(|(id, value)| {
                let link = at(format_args!("recordings.{id}"), Link::read(value))?;
                Ok((id, link))
            })
            .collect::<Result<_, String>>()?;
        let shots = list(&mut sections.clips, "clips")?;
        let graphics = sections
            .graphics
            .take()
            .map(|graphics| {
                graphics
                    .into_iter()
                    .enumerate()
                    .map(|(index, graphic)| {
                        at(
                            format_args!("graphics[{index}]"),
                            PlannedGraphic::read(graphic),
                        )
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()?;
        if let Some(index) = graphics
            .iter()
            .flatten()
            .position(|graphic| matches!(graphic.spec.content, GraphicContent::Product { .. }))
        {
            return Err(format!(
                "graphics[{index}]: place a Sculpt view with place-product-insert. A plan keeps it"
            ));
        }
        let sounds = list(&mut sections.audio, "audio")?;
        let mix = sections
            .mix
            .take()
            .map(|value| part(value, "mix"))
            .transpose()?;
        Ok(Self {
            sections,
            links,
            shots,
            graphics,
            sounds,
            mix,
            recordings: Vec::new(),
            opened_root: None,
            kept_root: None,
            pictures: BTreeMap::new(),
            untagged: Vec::new(),
            unchecked: None,
            placements: Vec::new(),
            scenes: BTreeMap::new(),
            brand: None,
        })
    }

    pub fn media_root(&self) -> Option<&str> {
        self.sections.media_root.as_deref()
    }

    /// Says how the project names the media root that the plan opened.
    pub(crate) fn keep_media_root(&mut self, name: impl FnOnce(&Path) -> Option<String>) {
        self.kept_root = self.opened_root.as_deref().and_then(name);
    }

    /// The paths of the recordings that the plan links, below the media root.
    pub(crate) fn linked_paths(&self) -> impl Iterator<Item = &str> {
        self.links.values().map(|link| link.path.as_str())
    }

    /// The media root that `prepare` opened, if the plan links recordings.
    pub fn opened_media_root(&self) -> Option<&Path> {
        self.opened_root.as_deref()
    }

    /// The recordings of the shots that dissolve.
    fn dissolving(&self) -> BTreeSet<&str> {
        let shots = self.shots.as_deref().unwrap_or_default();
        shots
            .windows(2)
            .filter(|pair| pair[0].dissolve.is_some())
            .flatten()
            .map(|shot| shot.recording.as_str())
            .collect()
    }

    /// Reads the files that the plan names. A recording that the project already
    /// links, with the same bytes, is not probed again.
    pub fn prepare(
        &mut self,
        current: Option<&Document>,
        root: impl FnOnce(&Self) -> Result<RecordingRoot, String>,
        read: &mut crate::raster::batch_place::ReadFile<'_>,
    ) -> Result<(), String> {
        let links = !self.links.is_empty();
        let root = if links || !self.dissolving().is_empty() {
            match root(self) {
                Ok(root) => Some(root),
                Err(error) if links => return Err(error),
                Err(error) => {
                    self.unchecked = Some(error);
                    None
                }
            }
        } else {
            None
        };
        if let Some(root) = root {
            let linked = |id: &str| current.and_then(|document| document.recording(id).ok());
            let mut untagged = BTreeMap::new();
            for (id, Link { path, matrix }) in &self.links {
                let same = linked(id).is_some_and(|source| {
                    source.path == *path && root.status(source) == RecordingStatus::Available
                });
                if same {
                    let source = linked(id).expect("the link of the same file");
                    if let Some(matrix) = matrix
                        && source.matrix != *matrix
                    {
                        let link = PreparedRecording::known(source.clone());
                        self.recordings.push(link.with_matrix(*matrix));
                    }
                } else {
                    let prepared = root.prepare_with_id(path, id).map_err(|error| {
                        format!("{error}. The media root is {}", root.selected().display())
                    });
                    let prepared = at(format_args!("recordings.{id}: {path}"), prepared)?;
                    // A choice belongs to the bytes of its recording.
                    let kept = linked(id)
                        .filter(|source| source.sha256 == prepared.source().sha256)
                        .and_then(|source| source.matrix);
                    let prepared = prepared.with_matrix(matrix.unwrap_or(kept));
                    if let Some(warning) = prepared.matrix_warning() {
                        untagged.insert(id.clone(), warning);
                    }
                    self.recordings.push(prepared);
                }
            }
            let mut pictures = BTreeMap::new();
            let mut unchecked = None;
            for id in self.dissolving() {
                let new = self.recordings.iter().map(PreparedRecording::source);
                let Some(source) = new.chain(linked(id)).find(|source| source.id == id) else {
                    // The clip that names it gives the error.
                    continue;
                };
                match DissolvePicture::read(&root, source) {
                    Ok(picture) => {
                        if picture.no_matrix() && source.matrix.is_none() {
                            untagged.insert(id.to_owned(), source.matrix_warning());
                        }
                        pictures.insert(id.to_owned(), picture);
                    }
                    Err(error) if self.links.contains_key(id) => {
                        return Err(format!("recordings.{id}: {error}"));
                    }
                    Err(error) => unchecked = Some(error),
                }
            }
            self.pictures = pictures;
            self.untagged = untagged.into_values().collect();
            self.unchecked = unchecked;
            self.opened_root = links.then(|| root.selected().to_path_buf());
        }
        if let Some(path) = &self.sections.brand_kit {
            let kit = read(path, BRAND_KIT_MAX_BYTES).and_then(|kit| PreparedBrandKit::read(&kit));
            self.brand = Some(at(format_args!("brand_kit: {path}"), kit)?);
        }
        for (index, graphic) in self.graphics.iter().flatten().enumerate() {
            if let GraphicContent::Scene(scene) = &graphic.spec.content
                && !self.scenes.contains_key(&scene.file)
            {
                let bytes = read(&scene.file, SCENE_MAX_BYTES);
                let bytes = at(format_args!("graphics[{index}]: {}", scene.file), bytes)?;
                self.scenes
                    .insert(scene.file.clone(), SceneFile::new(bytes));
            }
        }
        for (index, sound) in self.sounds.iter().flatten().enumerate() {
            let placement = read(&sound.file, WAV_IMPORT_MAX_BYTES)
                .and_then(|bytes| WavPlacement::detect(&bytes, &sound.id, 0))
                .and_then(|placement| placement.starting_at(sound.start));
            self.placements.push(at(
                format_args!("audio[{index}]: {}", sound.file),
                placement,
            )?);
        }
        Ok(())
    }

    /// Finds the recordings of the drawings. `folder` holds the plan. Call it after
    /// [`Self::prepare`].
    pub fn connect_scenes(&mut self, project: &ProjectFile, folder: &Path) -> Result<(), String> {
        for (name, scene) in &mut self.scenes {
            let bytes = std::mem::take(&mut scene.bytes);
            *scene = at(name, project.scene_file(&folder.join(name), bytes))?;
        }
        Ok(())
    }

    /// An empty document of the size of the plan.
    pub fn document(&self) -> Result<Document, String> {
        let (Some(width), Some(height)) = (self.sections.width, self.sections.height) else {
            return Err("A plan for a new project needs width, height, fps and clips".into());
        };
        if self.sections.fps.is_none() || self.shots.is_none() {
            return Err("A plan for a new project needs width, height, fps and clips".into());
        }
        Document::new(width, height)
    }

    fn proposal(&self, document: &Document) -> Result<Option<EpisodeProposal>, String> {
        let Some(shots) = &self.shots else {
            return Ok(None);
        };
        let ids: Vec<_> = shots
            .iter()
            .enumerate()
            .map(|(index, shot)| {
                shot.id
                    .clone()
                    .unwrap_or_else(|| format!("clip-{}", index + 1))
            })
            .collect();
        let mut clips = Vec::new();
        for (index, shot) in shots.iter().enumerate() {
            let clip = || -> Result<EpisodeClip, String> {
                let source = document.recording(&shot.recording)?;
                let transition = match (shot.dissolve, shot.dip_to_black) {
                    (Some(_), Some(_)) => {
                        return Err("choose dissolve or dip_to_black, not both".into());
                    }
                    (Some(frames), None) => EpisodeTransition::CrossDissolve {
                        to: ids
                            .get(index + 1)
                            .ok_or("the last clip has no next clip to dissolve to")?
                            .clone(),
                        frames,
                        blend: shot.blend,
                    },
                    (None, Some(seconds)) => EpisodeTransition::DipToBlack {
                        duration_us: microseconds(seconds)?,
                    },
                    (None, None) => EpisodeTransition::Cut,
                };
                let range = SourceRange {
                    recording: shot.recording.clone(),
                    start_us: microseconds(shot.start)?,
                    end_us: shot.end.map_or(Ok(source.duration_us), microseconds)?,
                };
                range.validate(document)?;
                Ok(EpisodeClip {
                    id: ids[index].clone(),
                    source: range,
                    reason: shot.reason.clone().unwrap_or_else(|| "Planned shot".into()),
                    speed: shot.speed.map(Speed::ratio).transpose()?,
                    picture_hold: shot.picture_hold,
                    transition,
                })
            };
            clips.push(at(format_args!("clips[{index}]"), clip())?);
        }
        let brief = self.sections.brief.clone().unwrap_or_else(|| EpisodeBrief {
            audience: "Viewers".into(),
            target_duration_us: clips
                .iter()
                .map(|clip| clip.source.end_us - clip.source.start_us)
                .sum(),
            protected: Vec::new(),
        });
        Ok(Some(EpisodeProposal { brief, clips }))
    }

    /// The chapter that each shot starts, by chapter ID.
    fn chapters(&self) -> Option<BTreeMap<String, String>> {
        let shots = self.shots.as_ref()?;
        Some(
            shots
                .iter()
                .enumerate()
                .filter_map(|(index, shot)| {
                    let id = shot
                        .id
                        .clone()
                        .unwrap_or_else(|| format!("clip-{}", index + 1));
                    Some((format!("clip:{id}"), shot.chapter.clone()?))
                })
                .collect(),
        )
    }
}

impl Document {
    /// Makes the episode of the plan. `next` is the revision that will hold it.
    pub fn build_episode(&mut self, plan: EpisodePlan, next: u64) -> Result<EpisodeBuild, String> {
        let mut changed = Vec::new();
        self.build_format(&plan, &mut changed)?;
        let mut plan = plan;
        if let Some(folder) = plan.kept_root.take()
            && self.media_root.as_ref() != Some(&folder)
        {
            changed.push(format!("media root {folder}"));
            self.media_root = Some(folder);
        }
        for prepared in std::mem::take(&mut plan.recordings) {
            let id = prepared.source().id.clone();
            changed.push(format!("recording {id}"));
            at(
                format_args!("recordings.{id}"),
                self.edit_recording(RecordingEdit::Replace(prepared)),
            )?;
        }
        if let Some(kit) = plan.brand.take()
            && !self.preview_brand_kit(&kit, true).changes.is_empty()
        {
            changed.push("brand kit".into());
            let kit = Box::new(kit);
            at(
                "brand_kit",
                self.edit_brand(BrandEdit::Apply { kit, replace: true }),
            )?;
        }
        self.build_cut(&plan, next, &mut changed)?;
        let mut warnings = std::mem::take(&mut plan.untagged);
        warnings.extend(self.check_dissolves(&plan)?);
        if self.episode_program().is_none() {
            return Err("clips: a project without an approved episode needs clips".into());
        }
        self.build_sound(&mut plan, &mut changed)?;
        if let Some(graphics) = plan.graphics.take() {
            self.build_graphics(graphics, &plan.scenes, &mut changed)?;
        }
        self.build_copy(&plan, &mut changed)?;

        let program = self.resolve_episode_program()?.expect("approved episode");
        let publication = self.preview_episode_publication()?;
        let mut problems: Vec<_> = self
            .inspect_episode_graphics()?
            .into_iter()
            .flat_map(|item| {
                let id = item.item.spec.id;
                item.diagnostics
                    .into_iter()
                    .map(move |problem| format!("graphic {id}: {problem}"))
            })
            .collect();
        problems.extend(publication.chapter_problems);
        Ok(EpisodeBuild {
            changed,
            clips: program.clips.len(),
            frames: program.frame_count,
            seconds: program.duration_us as f64 / 1e6,
            graphics: self.episode_graphics().len(),
            chapters: publication.chapters.len(),
            problems,
            warnings,
        })
    }

    /// Finds a dissolve that the render would refuse. Gives the warnings.
    fn check_dissolves(&self, plan: &EpisodePlan) -> Result<Vec<String>, String> {
        let mut warnings = Vec::new();
        let program = plan
            .shots
            .is_some()
            .then(|| self.resolve_episode_program())
            .transpose()?
            .flatten();
        let mut untagged = BTreeSet::new();
        for dissolve in program.iter().flat_map(|program| &program.dissolves) {
            let program = program.as_ref().expect("the program of the dissolve");
            let index = dissolve.outgoing_index;
            let known = program.clips[index..=index + 1]
                .iter()
                .all(|clip| plan.pictures.contains_key(&clip.clip.source.recording));
            if known {
                let picture = |id: &str| plan.pictures.get(id);
                let checked = check_dissolve(picture, dissolve, &program.clips, program.clock);
                let (_, assumed) = at(format_args!("clips[{index}].dissolve"), checked)?;
                untagged.extend(assumed.into_iter().map(str::to_owned));
            }
        }
        for id in untagged {
            let path = &self.recording(&id)?.path;
            warnings.push(format!(
                "Recording {id:?} ({path}) has no tag for its color transfer. The dissolve counts it as BT.709"
            ));
        }
        if let Some(error) = &plan.unchecked {
            warnings.push(format!("The dissolves are not checked: {error}"));
        }
        Ok(warnings)
    }

    fn build_format(
        &mut self,
        plan: &EpisodePlan,
        changed: &mut Vec<String>,
    ) -> Result<(), String> {
        let size = [plan.sections.width, plan.sections.height].map(|side| side.map(f64::from));
        let [width, height] = [
            size[0].unwrap_or(self.width),
            size[1].unwrap_or(self.height),
        ];
        if [width, height] != [self.width, self.height] {
            if self.artboards.is_some() || !self.layers.is_empty() {
                return Err(format!(
                    "width, height: the project has {}x{} and its own artwork, so its size stays",
                    self.width, self.height
                ));
            }
            [self.width, self.height] = [width, height];
            changed.push(format!("size {width}x{height}"));
        }
        if let Some(fps) = plan.sections.fps
            && self.timeline.is_none_or(|timeline| timeline.fps != fps)
        {
            let frames = self.timeline.map_or(1, |timeline| timeline.frames);
            at("fps", self.set_timeline(Timeline { fps, frames }))?;
            changed.push(format!("frame rate {fps}"));
        }
        Ok(())
    }

    fn build_cut(
        &mut self,
        plan: &EpisodePlan,
        next: u64,
        changed: &mut Vec<String>,
    ) -> Result<(), String> {
        let Some(proposal) = plan.proposal(self)? else {
            return Ok(());
        };
        let clock = self.episode_clock()?;
        if self.episode_program().is_some_and(|program| {
            program.brief == proposal.brief
                && program.clips == proposal.clips
                && program.clock == clock
        }) {
            return Ok(());
        }
        let ids: Vec<_> = proposal.clips.iter().map(|clip| clip.id.clone()).collect();
        // The author of the plan is the one who approves it.
        let mut edits = vec![EpisodeEdit::Save { proposal }];
        edits.extend(ids.into_iter().map(|id| EpisodeEdit::Decide {
            id,
            decision: EpisodeDecision::Accepted,
        }));
        edits.push(EpisodeEdit::Apply);
        for edit in edits {
            at("clips", self.edit_episode(edit, next, next))?;
        }
        changed.push("cut".into());
        Ok(())
    }

    fn build_sound(
        &mut self,
        plan: &mut EpisodePlan,
        changed: &mut Vec<String>,
    ) -> Result<(), String> {
        if let Some(sounds) = &plan.sounds {
            let planned: BTreeSet<_> = sounds.iter().map(|sound| sound.id.as_str()).collect();
            for id in self.audio_clip_ids() {
                if !planned.contains(id.as_str()) {
                    changed.push(format!("sound {id} removed"));
                    *self = self.edited_changes([Ok(Change::RemoveClip { id })])?;
                }
            }
            for (index, (sound, placement)) in sounds
                .iter()
                .zip(std::mem::take(&mut plan.placements))
                .enumerate()
            {
                let place = || -> Result<(), String> {
                    let mut differs = false;
                    if !placement.is_in(self) {
                        differs = true;
                        if self.audio_clip_ids().contains(&sound.id) {
                            let id = sound.id.clone();
                            *self = self.edited_changes([Ok(Change::RemoveClip { id })])?;
                        }
                        self.apply_wav(placement)?;
                        self.reconcile_saved_tracks()?;
                    }
                    if self.audio_clip_gain(&sound.id) != Some(sound.gain_db) {
                        differs = true;
                        *self = self.edited_changes([Ok(Change::SetClip {
                            id: sound.id.clone(),
                            gain_db: Some(sound.gain_db),
                            muted: None,
                            locked: None,
                        })])?;
                    }
                    if differs {
                        changed.push(format!("sound {}", sound.id));
                    }
                    Ok(())
                };
                at(format_args!("audio[{index}]"), place())?;
            }
        }
        if let Some(mut mix) = plan.mix.take() {
            // A role can name a sound of the plan in place of the track that holds it.
            let routes = self.audio_mix_routes()?;
            for role in [&mut mix.mix.music, &mut mix.mix.effects]
                .into_iter()
                .flatten()
            {
                if let Some(route) = routes
                    .iter()
                    .find(|route| route.members.contains(&role.track.as_str()))
                {
                    role.track.clone_from(&route.id);
                }
            }
            drop(routes);
            if self.episode_audio() != Some(&mix) {
                at("mix", self.edit_episode_audio(Some(mix)))?;
                changed.push("mix".into());
            }
        }
        Ok(())
    }

    fn build_graphics(
        &mut self,
        planned: Vec<PlannedGraphic>,
        scenes: &BTreeMap<String, SceneFile>,
        changed: &mut Vec<String>,
    ) -> Result<(), String> {
        let ids: BTreeSet<_> = planned
            .iter()
            .map(|graphic| graphic.spec.id.clone())
            .collect();
        if ids.len() != planned.len() {
            return Err("graphics: each graphic needs its own id".into());
        }
        let gone: Vec<_> = self
            .episode_graphics()
            .iter()
            .filter(|item| {
                !ids.contains(&item.spec.id)
                    && !matches!(item.spec.content, GraphicContent::Product { .. })
            })
            .map(|item| item.spec.id.clone())
            .collect();
        for id in gone {
            changed.push(format!("graphic {id} removed"));
            self.edit_episode_graphics(GraphicEdit::Remove { id })?;
        }
        for (index, graphic) in planned.into_iter().enumerate() {
            let PlannedGraphic { mut spec, showing } = graphic;
            if let Some(showing) = showing {
                spec.anchor = at(format_args!("graphics[{index}]"), showing.anchor(self))?;
            }
            let mut scene = None;
            if let GraphicContent::Scene(insert) = &mut spec.content {
                scene = scenes.get(&insert.file).cloned();
                if let Some(file) = &scene {
                    let digest = SceneLibrary::digest(file);
                    let path = format!("graphics[{index}]: {}", insert.file);
                    insert.source = Some(at(path, digest)?);
                }
            }
            let same = self.episode_graphics().iter().any(|item| {
                item.spec.id == spec.id
                    && serde_json::to_value(&item.spec).ok() == serde_json::to_value(&spec).ok()
            });
            if !same {
                changed.push(format!("graphic {}", spec.id));
                let edit = GraphicEdit::Set {
                    spec: Box::new(spec),
                    replace: true,
                    scene,
                };
                at(
                    format_args!("graphics[{index}]"),
                    self.edit_episode_graphics(edit),
                )?;
            }
        }
        Ok(())
    }

    fn build_copy(&mut self, plan: &EpisodePlan, changed: &mut Vec<String>) -> Result<(), String> {
        let view = self.preview_episode_publication()?;
        if let Some(enabled) = plan.sections.captions_from_graphics
            && enabled != view.captions_from_graphics
        {
            self.edit_episode_publication(PublicationEdit::CaptionsFromGraphics { enabled })?;
            changed.push("captions".into());
        }
        if let Some(planned) = plan.chapters() {
            let mut saved: BTreeMap<_, _> = view
                .chapters
                .into_iter()
                .filter(|chapter| chapter.id.starts_with("clip:"))
                .map(|chapter| (chapter.id, chapter.title.text))
                .collect();
            saved.extend(
                view.removed_chapters
                    .into_iter()
                    .map(|removed| (removed.id, removed.text)),
            );
            if saved != planned {
                for id in saved.into_keys().filter(|id| !planned.contains_key(id)) {
                    self.edit_episode_publication(PublicationEdit::Chapter { id, text: None })?;
                }
                for (id, title) in planned {
                    at(
                        format!("chapter of {id}"),
                        self.edit_episode_publication(PublicationEdit::Chapter {
                            id,
                            text: Some(title),
                        }),
                    )?;
                }
                changed.push("chapters".into());
            }
        }
        // The drafts depend on the parts above, so the words come last.
        let fields = self.preview_episode_publication()?.fields;
        for (field, text) in &plan.sections.metadata {
            let saved = &fields[field];
            if !saved.edited || saved.stale || saved.text != *text {
                let name = serde_json::to_value(field).unwrap_or_default();
                let name = name.as_str().unwrap_or_default().to_owned();
                at(
                    format_args!("metadata.{name}"),
                    self.edit_episode_publication(PublicationEdit::Metadata {
                        field: *field,
                        text: Some(text.clone()),
                    }),
                )?;
                changed.push(if saved.text == *text {
                    format!("{name} confirmed")
                } else {
                    name
                });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::episode::graphics::EpisodeGraphicsCompositor;

    fn document() -> Document {
        let mut saved = serde_json::to_value(Document::new(64, 32).unwrap()).unwrap();
        saved["recordings"] = json!([{
            "id":"take","path":"take.mp4","sha256":"a".repeat(64),"byte_length":8,
            "duration_us":40_000_000,"width":64,"height":32,"rotation":0,
            "time_base":{"numerator":1,"denominator":24},"fps":{"numerator":24,"denominator":1},
            "video_stream_index":0
        }]);
        serde_json::from_value(saved).unwrap()
    }

    fn plan(input: &Value) -> EpisodePlan {
        EpisodePlan::read(input.to_string().as_bytes()).unwrap()
    }

    fn whole() -> Value {
        json!({
            "fps":24,
            "clips":[
                {"id":"open","recording":"take","end":12,"chapter":"Start","dissolve":12},
                {"id":"work","recording":"take","start":12,"end":32,"speed":2,"chapter":"Work"},
                {"id":"end","recording":"take","start":28.5,"chapter":"End"}
            ],
            "graphics":[{"id":"title","anchor":{"kind":"output","start_frame":0,"end_frame":48},
                "content":{"kind":"title","title":"A quiet day"}}],
            "metadata":{"title":"A quiet day","description":"One day in one take."},
            "captions_from_graphics":true
        })
    }

    #[test]
    fn a_plan_builds_once_and_then_changes_only_what_differs() {
        let mut document = document();
        let built = document.build_episode(plan(&whole()), 1).unwrap();
        assert_eq!((built.clips, built.graphics, built.chapters), (3, 1, 3));
        assert!((built.seconds - 33.5).abs() < 0.1, "{built:?}");
        assert!(built.problems.is_empty(), "{built:?}");
        document.validate().unwrap();
        let copy = document.preview_episode_publication().unwrap();
        assert!(
            copy.sidecar(crate::CaptionFormat::Srt)
                .unwrap()
                .contains("A quiet day")
        );
        let copy = copy.metadata().unwrap();
        assert_eq!(
            copy["copy"]["description"],
            "One day in one take.\n\n0:00 Start\n0:12 Work\n0:22 End"
        );

        let again = document.build_episode(plan(&whole()), 2).unwrap();
        assert!(again.changed.is_empty(), "{again:?}");

        let mut shorter = whole();
        shorter["clips"][0]["end"] = json!(11);
        shorter["graphics"] = json!([]);
        let built = document.build_episode(plan(&shorter), 3).unwrap();
        assert_eq!(
            built.changed,
            [
                "cut",
                "graphic title removed",
                "title confirmed",
                "description confirmed"
            ]
        );
        assert_eq!(
            document.preview_episode_publication().unwrap().chapters[1].start_us,
            11_000_000
        );
        document.validate().unwrap();
    }

    #[test]
    fn a_graphic_can_say_its_seconds_in_a_clip_or_in_the_film() {
        let mut document = document();
        let mut input = whole();
        input["graphics"] = json!([
            {"id":"clip","clip":"work","from":1,"to":3,"content":{"kind":"title","title":"In the clip"}},
            {"id":"film","from":2,"content":{"kind":"title","title":"To the end"}}
        ]);
        document.build_episode(plan(&input), 1).unwrap();
        let ranges: Vec<_> = document
            .inspect_episode_graphics()
            .unwrap()
            .into_iter()
            .map(|item| item.range.unwrap())
            .collect();
        // The clip starts at frame 288 and plays two times faster.
        assert_eq!((ranges[0].start_frame, ranges[0].end_frame), (312, 360));
        let frames = document
            .resolve_episode_program()
            .unwrap()
            .unwrap()
            .frame_count;
        assert_eq!((ranges[1].start_frame, ranges[1].end_frame), (48, frames));
        assert!(
            document
                .build_episode(plan(&input), 2)
                .unwrap()
                .changed
                .is_empty()
        );

        for (graphic, expected) in [
            (
                json!({"clip":"work","from":11,"to":12}),
                "graphics[0]: from 11 to 12 is not inside 0 to 10.000 seconds",
            ),
            (
                json!({"clip":"walk"}),
                "graphics[0]: no clip \"walk\". The clips are open, work, end",
            ),
        ] {
            let mut graphic = graphic;
            graphic["id"] = json!("late");
            graphic["content"] = json!({"kind":"title","title":"Late"});
            input["graphics"] = json!([graphic]);
            assert_eq!(
                document.clone().build_episode(plan(&input), 3).unwrap_err(),
                expected
            );
        }
    }

    #[test]
    fn a_scene_plays_over_the_film_and_waits_on_its_hold_frame() {
        let mut tag = Document::new(64, 32).unwrap();
        tag.edit(&[
            json!({"op":"create","id":"tag","kind":"rectangle","x":0,"y":8,"width":8,"height":8,"fill":"#dd3519"}),
            json!({"op":"set_timeline","fps":24,"frames":10}),
            json!({"op":"set_key","id":"tag","frame":0,"x":0}),
            json!({"op":"set_key","id":"tag","frame":9,"x":36}),
        ])
        .unwrap();
        let file = crate::project::write_embedded_scene(&tag, SCENE_MAX_BYTES).unwrap();
        let mut document = document();
        let mut input = whole();
        input["graphics"] = json!([{"id":"tag","anchor":{"kind":"output","start_frame":10,"end_frame":40},
            "content":{"kind":"scene","file":"tag.json","hold_at":4}}]);
        let read = |input: &Value| {
            let mut plan = plan(input);
            plan.prepare(None, |_| Err("no media".into()), &mut |path, _| {
                assert_eq!(path, "tag.json");
                Ok(file.clone())
            })
            .unwrap();
            plan
        };
        let built = document.build_episode(read(&input), 1).unwrap();
        assert!(built.problems.is_empty(), "{built:?}");
        assert!(
            document
                .build_episode(read(&input), 2)
                .unwrap()
                .changed
                .is_empty()
        );

        let saved = serde_json::to_string(&document).unwrap();
        let document: Document = serde_json::from_str(&saved).unwrap();
        let program = document.resolve_episode_program().unwrap().unwrap();
        let mut art = EpisodeGraphicsCompositor::new(&document, &program).unwrap();
        // The columns at the left edge of the tag, at twice the size.
        let mut left = |frame| {
            let pixels = art.render_rgba(frame, 128, 64).unwrap();
            let row = &pixels[24 * 128 * 4..25 * 128 * 4];
            row.chunks_exact(4)
                .position(|pixel| pixel == [221, 53, 25, 255])
        };
        assert_eq!(left(9), None);
        assert_eq!([10, 12, 14, 30].map(&mut left), [0, 16, 32, 32].map(Some));
        assert_eq!([35, 39].map(&mut left), [40, 72].map(Some));
        assert_eq!(left(40), None);

        input["graphics"][0]["content"]["hold_at"] = json!(10);
        let error = Document::clone(&document)
            .build_episode(read(&input), 3)
            .unwrap_err();
        assert!(
            error.contains("hold_at 10 is outside the 10 frames"),
            "{error}"
        );
        input["graphics"][0]["content"] =
            json!({"kind":"scene","file":"tag.json","text":{"tag":"Ada"}});
        let error = Document::clone(&document)
            .build_episode(read(&input), 3)
            .unwrap_err();
        assert!(error.contains("Its text layers: none"), "{error}");
    }

    #[test]
    fn errors_name_the_wrong_field() {
        let failure = |change: &dyn Fn(&mut Value)| {
            let mut input = whole();
            change(&mut input);
            match EpisodePlan::read(input.to_string().as_bytes()) {
                Err(error) => error,
                Ok(plan) => document().build_episode(plan, 1).unwrap_err(),
            }
        };
        let unknown = failure(&|plan| plan["clips"][1]["sped"] = json!(2));
        assert!(unknown.starts_with("clips[1]: unknown field"), "{unknown}");
        let absent = failure(&|plan| plan["clips"][2]["recording"] = json!("other"));
        assert!(absent.starts_with("clips[2]:"), "{absent}");
        let outside = failure(&|plan| plan["clips"][1]["end"] = json!(90));
        assert!(outside.starts_with("clips[1]: Range"), "{outside}");
        let last = failure(&|plan| plan["clips"][2]["dissolve"] = json!(12));
        assert!(last.contains("no next clip"), "{last}");
        let graphic = failure(&|plan| plan["graphics"][0]["content"]["title"] = json!(""));
        assert_eq!(graphic, "graphics[0]: content.title is empty");
        let low = failure(&|plan| {
            plan["graphics"][0]["placement"] = json!({"x":40,"y":850,"width":385,"height":190});
        });
        assert_eq!(
            low,
            "graphics[0]: placement: y + height is 1040, the limit is 1000 (thousandths of the picture)"
        );
        let color = failure(&|plan| plan["graphics"][0]["style"] = json!({"accent":"red"}));
        assert!(color.contains("style.accent \"red\""), "{color}");
        let keys = json!([{"at":0,"opacity":1000},{"at":500,"opacity":1200}]);
        let key = failure(&|plan| plan["graphics"][0]["keys"] = keys.clone());
        assert!(key.contains("keys[1].opacity is 1200"), "{key}");

        let start = failure(&|plan| {
            plan["clips"][0]["start"] = json!(0);
            plan["clips"][1]["start"] = json!(0.25);
        });
        assert_eq!(
            start,
            "clips: The dissolve at the start of shot \"work\" takes recording \"take\" from -0.25 s to 0.75 s, but the recording has pictures from 0 s to 40 s: 3 of 12 frames are missing. To repair it, start the shot at 0.5 s or later, or make the dissolve 6 frames or shorter"
        );
    }
}
