//! Checkpointed episode export. Only verified originals feed the master.
mod delivery;
mod mastering;
mod overlay;
mod package;
use overlay::Overlays;
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{JobState, lock, open_lock, private_dir, read, valid_id, write};
use crate::{
    CodecTools, Document, MAX_FILE_BYTES, ProjectFile,
    codecs::episode::{
        DissolveChunk, EPISODE_VIDEO_POLICY, EpisodeSource, MAX_CHUNK_BYTES, MAX_MASTER_BYTES,
        VideoChunk, dissolve_chunk_limit, validate_dissolve_pair,
    },
    episode::{
        EpisodeResolution,
        audio::{EPISODE_PCM_POLICY_VERSION, EpisodeAudioProcessor, prepare_episode_pcm_mix},
        graphics::EpisodeGraphicsCompositor,
    },
    recordings::RecordingRoot,
};

pub use crate::codecs::episode::EpisodeMediaInspection;
pub use crate::codecs::episode_delivery::{
    DeliveryAudioMeter, DeliveryAudioWarning, DeliveryCheck, DeliveryDecode,
};
pub use delivery::{
    DeliveryCaptionCue, DeliveryCaptionReport, DeliveryDownload, DeliveryReport, delivery_preset,
};
pub use mastering::{EpisodeMasteringOptions, EpisodeMasteringReport};
pub use package::{
    EpisodePackage, EpisodePackageFile, EpisodePackageOmission, EpisodePackageOptions,
};

const MAX_JOBS: usize = 16;
const CHUNK_FRAMES: u32 = 120;
const VERSION: u32 = 1;

/// A pinned project's audio mix, in contiguous 48 kHz stereo frames.
pub trait EpisodePcmMix {
    fn mix(&mut self, first_sample: u64, frames: &mut [[i16; 2]]) -> Result<(), String>;
}

/// Builds fresh state from the exact pinned project used by both render clocks.
pub type EpisodePcmFactory = for<'a> fn(
    &'a Document,
    &'a EpisodeResolution,
) -> Result<Option<Box<dyn EpisodePcmMix + 'a>>, String>;

#[derive(Clone, Copy)]
pub struct EpisodePcmPipeline {
    /// Change this ID when the same saved document renders differently.
    pub version: &'static str,
    pub prepare: EpisodePcmFactory,
}

impl EpisodePcmMix for EpisodeAudioProcessor<'_> {
    fn mix(&mut self, first_sample: u64, frames: &mut [[i16; 2]]) -> Result<(), String> {
        EpisodeAudioProcessor::mix(self, first_sample, frames)
    }
}

fn prepare_native_mix<'a>(
    document: &'a Document,
    program: &'a EpisodeResolution,
) -> Result<Option<Box<dyn EpisodePcmMix + 'a>>, String> {
    Ok(prepare_episode_pcm_mix(document, program)?
        .map(|processor| Box::new(processor) as Box<dyn EpisodePcmMix + 'a>))
}

const NATIVE_PCM_PIPELINE: EpisodePcmPipeline = EpisodePcmPipeline {
    version: EPISODE_PCM_POLICY_VERSION,
    prepare: prepare_native_mix,
};

/// A pinned project's graphics overlay in packed, straight-alpha RGBA.
pub trait EpisodeRgbaOverlay {
    /// Whether any nontransparent pixel can appear within this half-open frame range.
    fn has_frames(&self, _frames: std::ops::Range<u32>) -> bool {
        true
    }

    fn write_frames(
        &mut self,
        first_frame: u32,
        frame_count: u32,
        width: u32,
        height: u32,
        output: &mut dyn Write,
    ) -> Result<(), String>;
}

pub type EpisodeRgbaFactory =
    for<'a> fn(
        &'a Document,
        &'a EpisodeResolution,
    ) -> Result<Option<Box<dyn EpisodeRgbaOverlay + 'a>>, String>;

#[derive(Clone, Copy)]
pub struct EpisodeRgbaPipeline {
    pub version: &'static str,
    pub prepare: EpisodeRgbaFactory,
}

fn prepare_native_graphics<'a>(
    document: &'a Document,
    program: &'a EpisodeResolution,
) -> Result<Option<Box<dyn EpisodeRgbaOverlay + 'a>>, String> {
    if document.episode_graphics().is_empty() {
        return Ok(None);
    }
    Ok(Some(Box::new(EpisodeGraphicsCompositor::new(
        document, program,
    )?)))
}

const NATIVE_RGBA_PIPELINE: EpisodeRgbaPipeline = EpisodeRgbaPipeline {
    version: "liris-episode-graphics-v1",
    prepare: prepare_native_graphics,
};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EpisodeRenderJob {
    pub id: String,
    pub version: u32,
    pub revision: u64,
    pub snapshot_sha256: String,
    pub filename: String,
    #[serde(default)]
    pub burn_captions: bool,
    pub status: JobState,
    pub frames: u32,
    pub frames_done: u32,
    pub samples: u64,
    pub samples_done: u64,
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_cache_notice: Option<String>,
    pub inspection: Option<EpisodeMediaInspection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mastering: Option<EpisodeMasteringOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pcm_mastering: Option<EpisodeMasteringReport>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mastering_active: bool,
    /// Replaces the file that has the name of the master.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub overwrite: bool,
}

impl EpisodeRenderJob {
    fn mastering_matches_receipt(&self, receipt: &Master) -> bool {
        if self.pcm_mastering != receipt.pcm_mastering {
            return false;
        }
        match (self.mastering, self.pcm_mastering.as_ref()) {
            (None, None) => true,
            (Some(options), Some(report)) => {
                options.validate().is_ok()
                    && report.matches(
                        self.samples,
                        options,
                        report.target_lufs,
                        report.target_true_peak_dbtp,
                    )
            }
            _ => false,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct Fingerprint {
    bytes: u64,
    sha256: String,
}

#[derive(Deserialize, Serialize)]
struct Checkpoint {
    #[serde(flatten)]
    artifact: Fingerprint,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    video_policy: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct Master {
    artifact: Fingerprint,
    inspection: EpisodeMediaInspection,
    pcm_pipeline: String,
    #[serde(default)]
    overlays: String,
    #[serde(default)]
    video_policy: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pcm_mastering: Option<EpisodeMasteringReport>,
}

pub struct EpisodeRenderQueue {
    root: PathBuf,
    project_path: PathBuf,
}

impl EpisodeRenderQueue {
    pub fn new(project: &Path) -> Result<Self, String> {
        let project_path = fs::canonicalize(project).map_err(io_error)?;
        let mut name = project_path
            .file_name()
            .ok_or("Choose a saved project")?
            .to_os_string();
        name.push(".liris-episodes");
        let root = project_path.with_file_name(name);
        Ok(Self { root, project_path })
    }

    fn root_exists(&self) -> Result<bool, String> {
        match fs::symlink_metadata(&self.root) {
            Ok(info) if info.is_dir() => Ok(true),
            Ok(_) => Err("Episode queue path must be a local directory".into()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(io_error(error)),
        }
    }

    fn queue_lock(&self) -> Result<File, String> {
        if !self.root_exists()? {
            match private_dir(&self.root) {
                Ok(()) => {}
                Err(error)
                    if error.kind() == io::ErrorKind::AlreadyExists && self.root_exists()? => {}
                Err(error) => return Err(io_error(error)),
            }
        }
        lock(&self.root.join("queue.lock"))
    }

    pub fn list(&self) -> Result<Vec<EpisodeRenderJob>, String> {
        if !self.root_exists()? {
            return Ok(Vec::new());
        }
        let mut jobs = Vec::new();
        for item in fs::read_dir(&self.root).map_err(io_error)? {
            let item = item.map_err(io_error)?;
            let id = item.file_name();
            let Some(id) = id.to_str().filter(|id| valid_id(id)) else {
                continue;
            };
            if item.file_type().map_err(io_error)?.is_dir() && item.path().join("job.json").exists()
            {
                if jobs.len() >= MAX_JOBS {
                    return Err("Episode render queue exceeds its job limit".into());
                }
                jobs.push(self.read(id)?);
            }
        }
        jobs.sort_by(|a, b| a.revision.cmp(&b.revision).then_with(|| a.id.cmp(&b.id)));
        Ok(jobs)
    }

    pub fn enqueue(&self, revision: u64, filename: &str) -> Result<EpisodeRenderJob, String> {
        self.enqueue_with_captions(revision, filename, false)
    }

    pub fn enqueue_with_captions(
        &self,
        revision: u64,
        filename: &str,
        burn_captions: bool,
    ) -> Result<EpisodeRenderJob, String> {
        self.enqueue_with_options(revision, filename, burn_captions, None)
    }

    pub fn enqueue_with_options(
        &self,
        revision: u64,
        filename: &str,
        burn_captions: bool,
        mastering: Option<EpisodeMasteringOptions>,
    ) -> Result<EpisodeRenderJob, String> {
        if let Some(options) = mastering {
            options.validate()?;
        }
        let destination = self.destination(filename)?;
        let snapshot = ProjectFile::new(&self.project_path)
            .read()
            .map_err(|error| error.to_string())?;
        if snapshot.revision != revision {
            return Err(format!(
                "Project revision conflict: current revision {}",
                snapshot.revision
            ));
        }
        let program = program(&snapshot.document)?;
        if mastering.is_some() && program.sample_count > mastering::MAX_SAMPLES {
            return Err("Full-program mastering supports episodes up to 12 hours".into());
        }
        Overlays::validate_captions(&snapshot.document, burn_captions)?;
        let _guard = self.queue_lock()?;
        let existing = self.list()?;
        if existing.len() >= MAX_JOBS {
            return Err("Episode queue is full. Remove an ended job.".into());
        }
        require_empty(&destination)?;
        if existing
            .iter()
            .filter(|job| {
                !crate::export_file::is_allowed()
                    || matches!(
                        job.status,
                        JobState::Queued | JobState::Running | JobState::Cancelling
                    )
            })
            .any(|job| job.filename.eq_ignore_ascii_case(filename))
        {
            return Err("An episode render job already uses that filename".into());
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        let path = self.root.join(&id);
        let data = serde_json::to_vec(&snapshot.document).map_err(json_error)?;
        let job = EpisodeRenderJob {
            id,
            version: VERSION,
            revision,
            snapshot_sha256: format!("{:x}", Sha256::digest(&data)),
            filename: filename.to_owned(),
            burn_captions,
            status: JobState::Queued,
            frames: program.frame_count,
            frames_done: 0,
            samples: program.sample_count,
            samples_done: 0,
            inspection: None,
            error: None,
            video_cache_notice: None,
            mastering,
            pcm_mastering: None,
            mastering_active: false,
            overwrite: crate::export_file::is_allowed(),
        };
        private_dir(&path).map_err(io_error)?;
        if let Err(error) =
            write(&path.join("snapshot.json"), &data, false).and_then(|()| save(&path, &job))
        {
            let _ = fs::remove_dir_all(path);
            return Err(error);
        }
        Ok(job)
    }

    fn path(&self, id: &str) -> Result<PathBuf, String> {
        if !valid_id(id) || !self.root_exists()? {
            return Err("Unknown episode render job".into());
        }
        let path = self.root.join(id);
        if !fs::symlink_metadata(&path).is_ok_and(|info| info.is_dir()) {
            return Err("Unknown episode render job".into());
        }
        Ok(path)
    }

    pub fn read(&self, id: &str) -> Result<EpisodeRenderJob, String> {
        load(&self.path(id)?, id)
    }

    pub fn inspect(&self, id: &str) -> Result<EpisodeRenderJob, String> {
        let folder = self.path(id)?;
        let job = load(&folder, id)?;
        if job.status == JobState::Done {
            let master: Master = serde_json::from_slice(&read(&folder.join("master.json"), 8192)?)
                .map_err(json_error)?;
            if !job.mastering_matches_receipt(&master) {
                return Err("Episode mastering report does not match the master receipt".into());
            }
            let destination = self.destination(&job.filename)?;
            if fingerprint(&destination, MAX_MASTER_BYTES, &mut || false)
                .ok()
                .as_ref()
                != Some(&master.artifact)
            {
                return Err("Published episode is missing or its bytes have changed".into());
            }
        }
        Ok(job)
    }

    pub fn cancel(&self, id: &str) -> Result<EpisodeRenderJob, String> {
        let path = self.path(id)?;
        let _state = lock(&path.join("state.lock"))?;
        let mut job = load(&path, id)?;
        match job.status {
            JobState::Queued => job.status = JobState::Cancelled,
            JobState::Running => {
                let marker = path.join("cancel");
                if !marker.exists() {
                    write(&marker, b"", false)?;
                }
                job.status = JobState::Cancelling;
            }
            _ => return Ok(job),
        }
        save(&path, &job)?;
        Ok(job)
    }

    pub fn run(&self, id: &str, root: &RecordingRoot) -> Result<EpisodeRenderJob, String> {
        self.run_with_pipelines(
            id,
            root,
            Some(NATIVE_PCM_PIPELINE),
            Some(NATIVE_RGBA_PIPELINE),
        )
    }

    pub fn run_with_pcm(
        &self,
        id: &str,
        root: &RecordingRoot,
        pipeline: Option<EpisodePcmPipeline>,
    ) -> Result<EpisodeRenderJob, String> {
        self.run_with_pipelines(id, root, pipeline, Some(NATIVE_RGBA_PIPELINE))
    }

    pub fn run_with_pipelines(
        &self,
        id: &str,
        root: &RecordingRoot,
        pcm: Option<EpisodePcmPipeline>,
        rgba: Option<EpisodeRgbaPipeline>,
    ) -> Result<EpisodeRenderJob, String> {
        let worker = self.worker()?;
        let (path, job) = self.begin(id)?;
        self.run_worker(path, job, root, worker, pcm, rgba)
    }

    pub fn start(self, id: String, root: RecordingRoot) -> Result<EpisodeRenderJob, String> {
        self.start_with_pipelines(
            id,
            root,
            Some(NATIVE_PCM_PIPELINE),
            Some(NATIVE_RGBA_PIPELINE),
        )
    }

    pub fn start_with_pcm(
        self,
        id: String,
        root: RecordingRoot,
        pipeline: Option<EpisodePcmPipeline>,
    ) -> Result<EpisodeRenderJob, String> {
        self.start_with_pipelines(id, root, pipeline, Some(NATIVE_RGBA_PIPELINE))
    }

    pub fn start_with_pipelines(
        self,
        id: String,
        root: RecordingRoot,
        pcm: Option<EpisodePcmPipeline>,
        rgba: Option<EpisodeRgbaPipeline>,
    ) -> Result<EpisodeRenderJob, String> {
        let worker = self.worker()?;
        let (path, job) = self.begin(&id)?;
        if job.status == JobState::Done {
            return if job.mastering.is_some() {
                self.inspect(&job.id)
            } else {
                Ok(job)
            };
        }
        let response = job.clone();
        let status_path = path.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("liris-episode-render".into())
            .spawn(move || {
                let _ = self.run_worker(path, job, &root, worker, pcm, rgba);
            })
        {
            let _state = lock(&status_path.join("state.lock"))?;
            let mut job = load(&status_path, &id)?;
            job.status = JobState::Failed;
            job.error = Some(io_error(error));
            save(&status_path, &job)?;
            return Ok(job);
        }
        Ok(response)
    }

    fn worker(&self) -> Result<File, String> {
        let worker = open_lock(&self.root.join("worker.lock"))?;
        worker
            .try_lock()
            .map_err(|_| "This project already has an episode render worker")?;
        Ok(worker)
    }

    fn begin(&self, id: &str) -> Result<(PathBuf, EpisodeRenderJob), String> {
        let path = self.path(id)?;
        let _state = lock(&path.join("state.lock"))?;
        let mut job = load(&path, id)?;
        if job.status != JobState::Done {
            remove_file(&path.join("cancel"))?;
            job.status = JobState::Running;
            job.error = None;
            job.frames_done = 0;
            job.samples_done = 0;
            job.mastering_active = false;
            job.pcm_mastering = None;
            save(&path, &job)?;
        }
        Ok((path, job))
    }

    fn run_worker(
        &self,
        path: PathBuf,
        mut job: EpisodeRenderJob,
        root: &RecordingRoot,
        _worker: File,
        pipeline: Option<EpisodePcmPipeline>,
        rgba: Option<EpisodeRgbaPipeline>,
    ) -> Result<EpisodeRenderJob, String> {
        if job.status == JobState::Done {
            return if job.mastering.is_some() {
                self.inspect(&job.id)
            } else {
                Ok(job)
            };
        }
        let cancelled = || path.join("cancel").exists();
        let rendered = self.destination(&job.filename).and_then(|destination| {
            render(
                &path,
                &destination,
                &mut job,
                root,
                pipeline,
                rgba,
                cancelled,
            )
            .map(|master| (master, destination))
        });
        let _state = lock(&path.join("state.lock"))?;
        job.mastering_active = false;
        if cancelled() {
            job.status = JobState::Cancelled;
        } else {
            let completed = rendered.and_then(|(master, destination)| {
                let stage = path.join("master.mp4");
                let replace = job.overwrite || crate::export_file::is_allowed();
                match crate::export_file::publish_unless(&stage, &destination, replace) {
                    Ok(()) => {}
                    Err(error)
                        if error.kind() == io::ErrorKind::AlreadyExists
                            && fingerprint(&destination, MAX_MASTER_BYTES, &mut || false)
                                .ok()
                                .as_ref()
                                == Some(&master.artifact) => {}
                    Err(error) => {
                        return Err(if error.kind() == io::ErrorKind::AlreadyExists {
                            crate::export_file::exists_message(&destination)
                        } else {
                            format!("Cannot publish the episode: {error}")
                        });
                    }
                }
                Ok((master.inspection, master.pcm_mastering))
            });
            match completed {
                Ok((inspection, mastering)) => {
                    job.status = JobState::Done;
                    job.inspection = Some(inspection);
                    job.pcm_mastering = mastering;
                }
                Err(error) => {
                    job.status = JobState::Failed;
                    job.error = Some(error);
                }
            }
        }
        save(&path, &job)?;
        Ok(job)
    }

    pub fn remove(&self, id: &str) -> Result<(), String> {
        let _queue = self.queue_lock()?;
        let path = self.path(id)?;
        let worker = open_lock(&self.root.join("worker.lock"))?;
        worker
            .try_lock()
            .map_err(|_| "Wait for the episode worker to finish before removing jobs")?;
        let state = lock(&path.join("state.lock"))?;
        let job = load(&path, id)?;
        if matches!(
            job.status,
            JobState::Queued | JobState::Running | JobState::Cancelling
        ) {
            return Err("Cancel the episode render before removing its job".into());
        }
        let retired = self.root.join(format!("removed-{id}"));
        fs::rename(path, &retired).map_err(io_error)?;
        drop(state);
        fs::remove_dir_all(retired).map_err(io_error)
    }

    fn destination(&self, filename: &str) -> Result<PathBuf, String> {
        let stem = filename
            .strip_suffix(".mp4")
            .ok_or("Use a plain .mp4 filename")?;
        if stem.is_empty()
            || filename.len() > 96
            || !stem
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(
                "Use a filename with letters, numbers, dashes or underscores and a .mp4 extension"
                    .into(),
            );
        }
        Ok(self.project_path.with_file_name(filename))
    }
}

fn program(document: &Document) -> Result<EpisodeResolution, String> {
    let program = document
        .resolve_episode_program()?
        .ok_or("Apply an approved episode program before rendering")?;
    let [width, height] = size(document)?;
    if program
        .sample_count
        .checked_mul(4)
        .is_none_or(|bytes| bytes > MAX_MASTER_BYTES)
        || u64::from(width) * u64::from(height) > 33_554_432
    {
        return Err("Episode exceeds the render dimensions or audio byte limit".into());
    }
    Ok(program)
}

fn size(document: &Document) -> Result<[u32; 2], String> {
    let values = [document.width, document.height];
    if values
        .iter()
        .any(|value| !(2.0..=7680.0).contains(value) || value % 2.0 != 0.0)
    {
        return Err(
            "Episode H.264 export needs even whole document dimensions from 2 to 7680 pixels"
                .into(),
        );
    }
    Ok(values.map(|value| value as u32))
}

fn render(
    folder: &Path,
    destination: &Path,
    job: &mut EpisodeRenderJob,
    root: &RecordingRoot,
    pipeline: Option<EpisodePcmPipeline>,
    rgba: Option<EpisodeRgbaPipeline>,
    mut cancelled: impl FnMut() -> bool,
) -> Result<Master, String> {
    let snapshot = read(&folder.join("snapshot.json"), MAX_FILE_BYTES)?;
    if format!("{:x}", Sha256::digest(&snapshot)) != job.snapshot_sha256 {
        return Err("Episode snapshot changed after enqueue".into());
    }
    let document: Document = serde_json::from_slice(&snapshot).map_err(json_error)?;
    let program = program(&document)?;
    if job.mastering.is_some() && program.sample_count > mastering::MAX_SAMPLES {
        return Err("Full-program mastering supports episodes up to 12 hours".into());
    }
    let size = size(&document)?;
    if program.frame_count != job.frames || program.sample_count != job.samples {
        return Err("Episode snapshot duration does not match the queued job".into());
    }
    let tools = CodecTools::discover()?;
    let mut sources = BTreeMap::new();
    for clip in &program.clips {
        let id = &clip.clip.source.recording;
        if let std::collections::btree_map::Entry::Vacant(entry) = sources.entry(id.clone()) {
            check_cancel(&mut cancelled)?;
            entry.insert(EpisodeSource::open(
                root,
                document.recording(id)?,
                &tools,
                &mut cancelled,
            )?);
        }
    }
    for dissolve in &program.dissolves {
        check_cancel(&mut cancelled)?;
        validate_dissolve_pair(&sources, dissolve, &program.clips, program.clock)?;
    }
    let dissolve_policy = format!("{EPISODE_VIDEO_POLICY}+centered-dissolve-v1");
    let linear_dissolve_policy = format!("{dissolve_policy}+linear-light-exclusive-v1");
    let video_policy = if program.dissolves.is_empty() {
        EPISODE_VIDEO_POLICY
    } else if program
        .dissolves
        .iter()
        .any(|dissolve| dissolve.blend == crate::episode::DissolveBlend::LinearLight)
    {
        &linear_dissolve_policy
    } else {
        &dissolve_policy
    };
    let master_path = folder.join("master.mp4");
    let master_receipt = folder.join("master.json");
    let pcm_pipeline = pipeline.map_or("original-only-v1", |pipeline| pipeline.version);
    let pcm_pipeline = job.mastering.map_or_else(
        || pcm_pipeline.to_owned(),
        |options| options.policy(pcm_pipeline),
    );
    let mix_settings = document
        .episode_audio()
        .map(|settings| settings.mix.clone())
        .unwrap_or_default();

    let mut overlays = Overlays::new(&document, &program, size, job.burn_captions, rgba)?;
    let overlay_key = overlays.key().to_owned();
    if let Ok(prior) = read(&master_receipt, 8192)
        .and_then(|bytes| serde_json::from_slice::<Master>(&bytes).map_err(json_error))
    {
        // An interrupted publication can already have linked its finished file.
        // Adopt that exact output even if it used an older video policy.
        let current_video_policy = prior.video_policy == video_policy;
        let mastering_matches = match (job.mastering, prior.pcm_mastering.as_ref()) {
            (None, None) => true,
            (Some(options), Some(report)) => report.matches(
                job.samples,
                options,
                mix_settings.target_lufs,
                mix_settings.target_true_peak_dbtp,
            ),
            _ => false,
        };
        if mastering_matches
            && prior.pcm_pipeline == pcm_pipeline
            && prior.overlays == overlay_key
            && (current_video_policy
                || fingerprint(destination, MAX_MASTER_BYTES, &mut cancelled)
                    .ok()
                    .as_ref()
                    == Some(&prior.artifact))
            && fingerprint(&master_path, MAX_MASTER_BYTES, &mut cancelled)
                .ok()
                .as_ref()
                == Some(&prior.artifact)
        {
            for source in sources.values() {
                source.check()?;
            }
            job.frames_done = job.frames;
            job.samples_done = job.samples;
            return Ok(prior);
        }
        if !current_video_policy {
            note_video_refresh(folder, job, &mut cancelled)?;
        }
    }
    check_cancel(&mut cancelled)?;
    remove_file(&master_path)?;
    remove_file(&master_receipt)?;
    let mut mix = pipeline
        .map(|p| (p.prepare)(&document, &program))
        .transpose()?
        .flatten();
    let mut analysis = job.mastering.map(|_| mastering::Analysis::default());
    let wave = folder.join("episode.pcm");
    remove_file(&wave)?;
    let mut pcm = File::options()
        .create_new(true)
        .write(true)
        .open(&wave)
        .map_err(io_error)?;
    let mut playlist = String::from("ffconcat version 1.0\n");
    let mut previous = None;
    for (index, clip) in program.clips.iter().enumerate() {
        let mut start = clip.start_frame;
        while start < clip.end_frame {
            check_cancel(&mut cancelled)?;
            let dissolve = program.dissolve_at(start);
            let mut end = (start + CHUNK_FRAMES).min(clip.end_frame);
            if let Some(edge) = clip.hold_end_boundary(start) {
                end = end.min(edge);
            }
            if let Some(dissolve) = dissolve {
                end = end
                    .min(dissolve.end_frame)
                    .min(start + dissolve_chunk_limit(size));
            } else if let Some(next) = program.dissolves.get(
                program
                    .dissolves
                    .partition_point(|d| d.start_frame <= start),
            ) {
                end = end.min(next.start_frame);
            }
            if overlays.has_frames(start..end) {
                end = end.min(start + overlays.chunk_limit());
            }
            let has_overlay = overlays.has_frames(start..end);
            let filename = if has_overlay {
                format!("overlay-{overlay_key}-{start:07}-{end:07}.mp4")
            } else {
                format!("picture-{start:07}-{end:07}.mp4")
            };
            checkpoint(
                folder,
                &filename,
                MAX_CHUNK_BYTES,
                Some(video_policy),
                &mut cancelled,
                |cancel| note_video_refresh(folder, job, cancel),
                |output, cancel| {
                    let overlay = if has_overlay {
                        Some(overlays.render(start..end, cancel)?)
                    } else {
                        None
                    };
                    let overlay = overlay.as_ref().map(|artifact| artifact.path.as_path());
                    if let Some(dissolve) = dissolve {
                        tools.render_episode_dissolve(
                            &mut sources,
                            DissolveChunk {
                                dissolve,
                                clips: &program.clips,
                                clock: program.clock,
                                frames: start..end,
                                size,
                            },
                            overlay,
                            output,
                            cancel,
                        )
                    } else {
                        let source = sources
                            .get_mut(&clip.clip.source.recording)
                            .expect("pinned episode source");
                        tools.render_episode_video(
                            source,
                            VideoChunk {
                                clip,
                                previous,
                                final_clip: index + 1 == program.clips.len(),
                                clock: program.clock,
                                frames: start..end,
                                size,
                            },
                            overlay,
                            output,
                            cancel,
                        )
                    }
                },
            )?;
            playlist.push_str(&format!("file {filename}\n"));
            job.frames_done = end;
            progress(folder, job, &mut cancelled)?;
            start = end;
        }
        let source = sources
            .get_mut(&clip.clip.source.recording)
            .expect("pinned episode source");
        let filename = format!("audio-{index:04}.pcm");
        let length = (clip.end_sample - clip.start_sample) * 4;
        checkpoint(
            folder,
            &filename,
            length,
            None,
            &mut cancelled,
            |_| Ok(()),
            |output, cancel| tools.render_episode_audio(source, clip, output, cancel),
        )?;
        copy_pcm(
            &folder.join(filename),
            &mut pcm,
            clip.start_sample,
            length,
            &mut mix,
            analysis.as_mut(),
            &mut cancelled,
        )?;
        job.samples_done = clip.end_sample;
        progress(folder, job, &mut cancelled)?;
        previous = Some(&clip.clip.transition);
    }
    pcm.sync_all().map_err(io_error)?;
    drop(pcm);
    let pcm_mastering = if let (Some(options), Some(analysis)) = (job.mastering, analysis) {
        drop(mix);
        job.mastering_active = true;
        progress(folder, job, &mut cancelled)?;
        let report = mastering::master(
            &wave,
            job.samples,
            analysis,
            options,
            mix_settings.target_lufs,
            mix_settings.target_true_peak_dbtp,
            &mut cancelled,
        )?;
        job.mastering_active = false;
        progress(folder, job, &mut cancelled)?;
        Some(report)
    } else {
        None
    };
    let playlist_path = folder.join("picture.ffconcat");
    write(&playlist_path, playlist.as_bytes(), true)?;
    let inspection = tools.mux_episode(
        &program,
        &playlist_path,
        &wave,
        &master_path,
        &mut cancelled,
    )?;
    for source in sources.values() {
        source.check()?;
    }
    File::open(&master_path)
        .and_then(|file| file.sync_all())
        .map_err(io_error)?;
    let artifact = fingerprint(&master_path, MAX_MASTER_BYTES, &mut cancelled)?;
    let master = Master {
        artifact,
        inspection,
        pcm_pipeline,
        pcm_mastering,
        overlays: overlay_key,
        video_policy: video_policy.to_owned(),
    };
    write(
        &master_receipt,
        &serde_json::to_vec(&master).map_err(json_error)?,
        false,
    )?;
    remove_file(&wave)?;
    Ok(master)
}

fn checkpoint<C: FnMut() -> bool>(
    folder: &Path,
    name: &str,
    limit: u64,
    video_policy: Option<&str>,
    cancelled: &mut C,
    on_outdated: impl FnOnce(&mut C) -> Result<(), String>,
    build: impl FnOnce(&Path, &mut C) -> Result<(), String>,
) -> Result<(), String> {
    let output = folder.join(name);
    let receipt = folder.join(format!("{name}.json"));
    let prior = read(&receipt, 8192)
        .and_then(|bytes| serde_json::from_slice::<Checkpoint>(&bytes).map_err(json_error));
    if let Ok(prior) = &prior
        && prior.video_policy.as_deref() == video_policy
        && fingerprint(&output, limit, cancelled).ok().as_ref() == Some(&prior.artifact)
    {
        return Ok(());
    }
    let outdated = video_policy.is_some()
        && prior.is_ok_and(|prior| prior.video_policy.as_deref() != video_policy);
    check_cancel(cancelled)?;
    if outdated {
        on_outdated(cancelled)?;
    }
    remove_file(&output)?;
    remove_file(&receipt)?;
    build(&output, cancelled)?;
    check_cancel(cancelled)?;
    File::open(&output)
        .and_then(|file| file.sync_all())
        .map_err(io_error)?;
    let checkpoint = Checkpoint {
        artifact: fingerprint(&output, limit, cancelled)?,
        video_policy: video_policy.map(str::to_owned),
    };
    write(
        &receipt,
        &serde_json::to_vec(&checkpoint).map_err(json_error)?,
        false,
    )
}

fn copy_pcm(
    path: &Path,
    output: &mut File,
    first_sample: u64,
    length: u64,
    mix: &mut Option<Box<dyn EpisodePcmMix + '_>>,
    mut analysis: Option<&mut mastering::Analysis>,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<(), String> {
    let mut input = File::open(path).map_err(io_error)?;
    if input.metadata().map_err(io_error)?.len() != length {
        return Err("Episode audio checkpoint does not cover its sample range".into());
    }
    let mut buffer = [0; 64 * 1024];
    let mut stereo = [[0i16; 2]; 16 * 1024];
    let mut remaining = length;
    while remaining != 0 {
        check_cancel(cancelled)?;
        let count = remaining.min(buffer.len() as u64) as usize;
        input.read_exact(&mut buffer[..count]).map_err(io_error)?;
        if mix.is_some() || analysis.is_some() {
            let frames = &mut stereo[..count / 4];
            for (frame, bytes) in frames.iter_mut().zip(buffer[..count].chunks_exact(4)) {
                *frame = [
                    i16::from_le_bytes([bytes[0], bytes[1]]),
                    i16::from_le_bytes([bytes[2], bytes[3]]),
                ];
            }
            if let Some(mix) = mix {
                mix.mix(first_sample + (length - remaining) / 4, frames)?;
            }
            if let Some(analysis) = analysis.as_deref_mut() {
                analysis.measure(frames);
            }
            for (frame, bytes) in frames.iter().zip(buffer[..count].chunks_exact_mut(4)) {
                bytes[..2].copy_from_slice(&frame[0].to_le_bytes());
                bytes[2..].copy_from_slice(&frame[1].to_le_bytes());
            }
        }
        output.write_all(&buffer[..count]).map_err(io_error)?;
        remaining -= count as u64;
    }
    Ok(())
}

fn fingerprint(
    path: &Path,
    limit: u64,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<Fingerprint, String> {
    let info = fs::symlink_metadata(path).map_err(io_error)?;
    if !info.is_file() || info.len() > limit {
        return Err("Invalid or oversized episode artifact".into());
    }
    let mut input = File::open(path)
        .map_err(io_error)?
        .take(limit.saturating_add(1));
    let mut buffer = [0; 64 * 1024];
    let mut digest = Sha256::new();
    let mut bytes = 0;
    loop {
        check_cancel(cancelled)?;
        let count = input.read(&mut buffer).map_err(io_error)?;
        if count == 0 {
            break;
        }
        bytes += count as u64;
        digest.update(&buffer[..count]);
    }
    if bytes > limit || bytes != info.len() {
        return Err("Episode artifact changed while verifying it".into());
    }
    Ok(Fingerprint {
        bytes,
        sha256: format!("{:x}", digest.finalize()),
    })
}

fn check_cancel(cancelled: &mut impl FnMut() -> bool) -> Result<(), String> {
    if cancelled() {
        Err("Episode render cancelled".into())
    } else {
        Ok(())
    }
}

fn note_video_refresh(
    path: &Path,
    job: &mut EpisodeRenderJob,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<(), String> {
    if job.video_cache_notice.is_none() {
        job.video_cache_notice =
            Some("Cached video was invalidated by the updated color conversion.".into());
        progress(path, job, cancelled)?;
    }
    Ok(())
}

fn progress(
    path: &Path,
    job: &EpisodeRenderJob,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<(), String> {
    let _guard = lock(&path.join("state.lock"))?;
    check_cancel(cancelled)?;
    save(path, job)
}

fn load(path: &Path, id: &str) -> Result<EpisodeRenderJob, String> {
    let job: EpisodeRenderJob =
        serde_json::from_slice(&read(&path.join("job.json"), 8192)?).map_err(json_error)?;
    if let Some(options) = job.mastering {
        options.validate()?;
    }
    if job.pcm_mastering.is_some() != (job.mastering.is_some() && job.status == JobState::Done) {
        return Err("Episode mastering job state does not match its report".into());
    }
    if job.id != id || job.version != VERSION {
        return Err("Episode job identity or version does not match".into());
    }
    Ok(job)
}

fn save(path: &Path, job: &EpisodeRenderJob) -> Result<(), String> {
    write(
        &path.join("job.json"),
        &serde_json::to_vec(job).map_err(json_error)?,
        true,
    )
}

fn remove_file(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error(error)),
    }
}

fn require_empty(path: &Path) -> Result<(), String> {
    if crate::export_file::is_taken(path).map_err(io_error)? {
        return Err(crate::export_file::exists_message(path));
    }
    Ok(())
}

fn json_error(error: serde_json::Error) -> String {
    error.to_string()
}
fn io_error(error: io::Error) -> String {
    format!("Episode render I/O: {error}")
}
