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
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{JobState, lock, open_lock, private_dir, read, valid_id, write};
use crate::{
    CodecTools, Document, MAX_FILE_BYTES, ProjectFile,
    animation_export::draw::in_order,
    codecs::episode::{
        DissolveChunk, EPISODE_VIDEO_POLICY, EpisodeSource, MAX_CHUNK_BYTES, MAX_MASTER_BYTES,
        MovieLength, VideoChunk, dissolve_chunk_limit, validate_dissolve_pair,
    },
    codecs::recording_audio_warning,
    episode::{
        EPISODE_SAMPLE_RATE, EpisodeResolution, ResolvedEpisodeDissolve,
        audio::{EPISODE_PCM_POLICY_VERSION, EpisodeAudioProcessor, prepare_episode_pcm_mix},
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
/// A draft of a smaller film keeps the size of the film.
const DRAFT_MIN_SIDE: u32 = 64;
const VERSION: u32 = 1;
// A report can contain one warning for each clip of the episode.
const REPORT_LIMIT: u64 = 2 * 1024 * 1024;

/// What to render of an episode, and how.
#[derive(Clone, Copy, Debug, Default)]
pub struct EpisodeRenderOptions {
    pub burn_captions: bool,
    pub mastering: Option<EpisodeMasteringOptions>,
    /// Half the width and height, with fast compression.
    pub draft: bool,
    /// Seconds of the film. Without it the film starts at its first frame.
    pub from: Option<f64>,
    /// Seconds of the film. Without it the film goes to its last frame.
    pub to: Option<f64>,
}

impl EpisodeRenderOptions {
    fn frames(&self, program: &EpisodeResolution) -> Result<Option<[u32; 2]>, String> {
        if self.from.is_none() && self.to.is_none() {
            return Ok(None);
        }
        if self.mastering.is_some() {
            return Err("Mastering measures the whole film. Leave out --from and --to".into());
        }
        let rate = f64::from(program.clock.numerator) / f64::from(program.clock.denominator);
        let length = f64::from(program.frame_count) / rate;
        let from = self.from.unwrap_or(0.0);
        let to = self.to.unwrap_or(length).min(length);
        let frames = [from, to].map(|seconds| (seconds * rate).round() as u32);
        if !(from >= 0.0 && frames[0] < frames[1]) {
            return Err(format!(
                "Give seconds with --from before --to. The film has {length:.3} seconds"
            ));
        }
        Ok(Some(frames))
    }
}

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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub draft: bool,
    /// The first frame and the end of a part of the film.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<[u32; 2]>,
    pub status: JobState,
    pub frames: u32,
    pub frames_done: u32,
    pub samples: u64,
    pub samples_done: u64,
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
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
    /// True if the job was queued with these options.
    pub fn renders(&self, options: &EpisodeRenderOptions) -> bool {
        self.part.is_none()
            && options.from.is_none()
            && options.to.is_none()
            && self.draft == options.draft
            && self.burn_captions == options.burn_captions
            && self.mastering == options.mastering
    }

    /// Drafts and parts of a film are for looking only.
    fn require_master(&self) -> Result<(), String> {
        if self.draft || self.part.is_some() {
            return Err("This render is a draft or a part of the film. Render the whole film without --draft, --from and --to first".into());
        }
        Ok(())
    }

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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    audio_checked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    missing_audio: Option<Range<u64>>,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<String>,
}

pub struct EpisodeRenderQueue {
    root: PathBuf,
    project_path: PathBuf,
}

impl EpisodeRenderQueue {
    pub fn new(project: &Path) -> Result<Self, String> {
        let project_path = fs::canonicalize(project)
            .map_err(|error| format!("Cannot open {}: {error}", project.display()))?;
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

    pub fn enqueue(
        &self,
        revision: u64,
        filename: &str,
        options: EpisodeRenderOptions,
    ) -> Result<EpisodeRenderJob, String> {
        let EpisodeRenderOptions {
            burn_captions,
            mastering,
            draft,
            ..
        } = options;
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
        let part = options.frames(&program)?;
        let length = length(&program, part);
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
        private_dir(&path).map_err(io_error)?;
        let sounds = path.join(super::SOUNDS);
        let data = snapshot.document.to_snapshot(&sounds).inspect_err(|_| {
            let _ = fs::remove_dir_all(&path);
        })?;
        let job = EpisodeRenderJob {
            id,
            version: VERSION,
            revision,
            snapshot_sha256: format!("{:x}", Sha256::digest(&data)),
            filename: filename.to_owned(),
            burn_captions,
            draft,
            part,
            status: JobState::Queued,
            frames: length.frames,
            frames_done: 0,
            samples: length.samples,
            samples_done: 0,
            inspection: None,
            error: None,
            video_cache_notice: None,
            warnings: Vec::new(),
            mastering,
            pcm_mastering: None,
            mastering_active: false,
            overwrite: crate::export_file::is_allowed(),
        };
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
            let master: Master =
                serde_json::from_slice(&read(&folder.join("master.json"), REPORT_LIMIT)?)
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

    /// The job that writes `filename` and did not finish.
    pub fn unfinished(&self, filename: &str) -> Result<Option<EpisodeRenderJob>, String> {
        let jobs = self.list()?;
        Ok(jobs
            .into_iter()
            .find(|job| job.filename == filename && job.status != JobState::Done))
    }

    /// Renders a job. `jobs` is the number of parts that it makes at one time.
    pub fn run(
        &self,
        id: &str,
        root: &RecordingRoot,
        jobs: u32,
    ) -> Result<EpisodeRenderJob, String> {
        let worker = self.worker()?;
        let (path, job) = self.begin(id)?;
        self.run_worker(path, job, root, worker, jobs)
    }

    /// Renders a job in the background.
    pub fn start(
        self,
        id: String,
        root: RecordingRoot,
        jobs: u32,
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
                let _ = self.run_worker(path, job, &root, worker, jobs);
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
        jobs: u32,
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
            let project = ProjectFile::new(&self.project_path);
            render(
                &path,
                &project,
                &destination,
                &mut job,
                root,
                jobs,
                &cancelled,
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
                Ok(master)
            });
            match completed {
                Ok(master) => {
                    job.status = JobState::Done;
                    job.inspection = Some(master.inspection);
                    job.pcm_mastering = master.pcm_mastering;
                    job.warnings = master.warnings;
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
        self.discard(id, false)
    }

    /// Removes a job. With `unfinished` it can also be a job whose program was
    /// stopped. A job that another program renders now is always refused.
    pub fn discard(&self, id: &str, unfinished: bool) -> Result<(), String> {
        let _queue = self.queue_lock()?;
        let path = self.path(id)?;
        let worker = open_lock(&self.root.join("worker.lock"))?;
        worker
            .try_lock()
            .map_err(|_| "Wait for the episode worker to finish before removing jobs")?;
        let state = lock(&path.join("state.lock"))?;
        let job = load(&path, id)?;
        if !unfinished
            && matches!(
                job.status,
                JobState::Queued | JobState::Running | JobState::Cancelling
            )
        {
            return Err("Cancel the episode render before removing its job".into());
        }
        let retired = self.root.join(format!("removed-{id}"));
        // Windows does not rename a folder with an open file. There, an open file
        // of another program stops the rename too.
        let state = (!cfg!(windows)).then_some(state);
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

/// The length of the film, or of a part of it.
fn length(program: &EpisodeResolution, part: Option<[u32; 2]>) -> MovieLength {
    let [start, end] = part.unwrap_or([0, program.frame_count]);
    MovieLength {
        clock: program.clock,
        frames: end - start,
        samples: sample_at(program, end) - sample_at(program, start),
    }
}

/// The audio sample that belongs to the start of a frame.
fn sample_at(program: &EpisodeResolution, frame: u32) -> u64 {
    if frame >= program.frame_count {
        return program.sample_count;
    }
    let rate = u64::from(program.clock.numerator);
    let time =
        u64::from(frame) * u64::from(program.clock.denominator) * u64::from(EPISODE_SAMPLE_RATE);
    ((time + rate / 2) / rate).min(program.sample_count)
}

/// A piece of work that does not depend on the others.
enum Part<'a> {
    Picture {
        clip: usize,
        frames: Range<u32>,
        dissolve: Option<&'a ResolvedEpisodeDissolve>,
        overlay: bool,
    },
    Sound {
        clip: usize,
    },
}

fn parts<'a>(
    program: &'a EpisodeResolution,
    overlays: &Overlays<'_>,
    frames: Range<u32>,
    size: [u32; 2],
) -> Vec<Part<'a>> {
    let mut parts = Vec::new();
    for (index, clip) in program.clips.iter().enumerate() {
        if clip.start_frame >= frames.end {
            break;
        }
        // The mix of the sound needs all earlier sound.
        parts.push(Part::Sound { clip: index });
        let mut start = clip.start_frame.max(frames.start);
        let last = clip.end_frame.min(frames.end);
        while start < last {
            let dissolve = program.dissolve_at(start);
            let mut end = (start + CHUNK_FRAMES).min(last);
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
            end = overlays.end(start..end);
            parts.push(Part::Picture {
                clip: index,
                frames: start..end,
                dissolve,
                overlay: overlays.has_frames(start..end),
            });
            start = end;
        }
    }
    parts
}

fn render(
    folder: &Path,
    project: &ProjectFile,
    destination: &Path,
    job: &mut EpisodeRenderJob,
    root: &RecordingRoot,
    jobs: u32,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<Master, String> {
    let mut poll = cancelled;
    let snapshot = read(&folder.join("snapshot.json"), MAX_FILE_BYTES)?;
    if format!("{:x}", Sha256::digest(&snapshot)) != job.snapshot_sha256 {
        return Err("Episode snapshot changed after enqueue".into());
    }
    let mut document = Document::from_snapshot(&snapshot, &folder.join(super::SOUNDS))?;
    project.connect_media(&mut document, Some(root));
    let program = program(&document)?;
    if job.mastering.is_some() && program.sample_count > mastering::MAX_SAMPLES {
        return Err("Full-program mastering supports episodes up to 12 hours".into());
    }
    let mut size = size(&document)?;
    if job.draft && size.iter().all(|side| *side >= DRAFT_MIN_SIDE) {
        size = size.map(|side| side / 4 * 2);
    }
    let size = size;
    let [first, end] = job.part.unwrap_or([0, program.frame_count]);
    if end > program.frame_count || first >= end {
        return Err("The part of the film is outside its frames".into());
    }
    let length = length(&program, job.part);
    if length.frames != job.frames || length.samples != job.samples {
        return Err("Episode snapshot duration does not match the queued job".into());
    }
    let tools = CodecTools::discover()?;
    let mut sources = BTreeMap::new();
    for clip in &program.clips {
        let id = &clip.clip.source.recording;
        if let std::collections::btree_map::Entry::Vacant(entry) = sources.entry(id.clone()) {
            check_cancel(&mut poll)?;
            entry.insert(EpisodeSource::open(
                root,
                document.recording(id)?,
                &tools,
                &mut poll,
            )?);
        }
    }
    for dissolve in &program.dissolves {
        check_cancel(&mut poll)?;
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
    let pcm_pipeline = job.mastering.map_or_else(
        || EPISODE_PCM_POLICY_VERSION.to_owned(),
        |options| options.policy(EPISODE_PCM_POLICY_VERSION),
    );
    let mix_settings = document
        .episode_audio()
        .map(|settings| settings.mix.clone())
        .unwrap_or_default();

    let overlays = Overlays::new(&document, &program, size, job.burn_captions)?;
    let overlay_key = overlays.key().to_owned();
    if let Ok(prior) = read(&master_receipt, REPORT_LIMIT)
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
                || fingerprint(destination, MAX_MASTER_BYTES, &mut poll)
                    .ok()
                    .as_ref()
                    == Some(&prior.artifact))
            && fingerprint(&master_path, MAX_MASTER_BYTES, &mut poll)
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
            note_video_refresh(folder, job, &mut poll)?;
        }
    }
    check_cancel(&mut poll)?;
    remove_file(&master_path)?;
    remove_file(&master_receipt)?;
    let parts = parts(&program, &overlays, first..end, size);
    let picture_file = |frames: &Range<u32>, overlay: bool| {
        if overlay {
            format!(
                "overlay-{overlay_key}-{:07}-{:07}.mp4",
                frames.start, frames.end
            )
        } else {
            format!("picture-{:07}-{:07}.mp4", frames.start, frames.end)
        }
    };
    let sound_file = |clip: usize| format!("audio-{clip:04}.pcm");
    let outdated = AtomicBool::new(false);
    let failure = Mutex::new(None);
    let stopped = AtomicBool::new(false);
    let stop = || stopped.load(Ordering::Relaxed) || cancelled();
    let build = |sources: &mut BTreeMap<String, EpisodeSource>, part: &Part<'_>| {
        let mut poll = &stop;
        match part {
            Part::Picture {
                clip,
                frames,
                dissolve,
                overlay,
            } => checkpoint(
                folder,
                &picture_file(frames, *overlay),
                MAX_CHUNK_BYTES,
                Some(video_policy),
                &mut poll,
                || outdated.store(true, Ordering::Relaxed),
                |output, cancel| {
                    let overlay = if *overlay {
                        overlays.render(frames.clone(), &stop)?
                    } else {
                        None
                    };
                    if let Some(dissolve) = dissolve {
                        let chunk = DissolveChunk {
                            dissolve,
                            clips: &program.clips,
                            clock: program.clock,
                            frames: frames.clone(),
                            size,
                            draft: job.draft,
                        };
                        return tools
                            .render_episode_dissolve(
                                sources,
                                chunk,
                                overlay.as_ref(),
                                output,
                                cancel,
                            )
                            .map(|()| None);
                    }
                    let resolved = &program.clips[*clip];
                    let source = sources
                        .get_mut(&resolved.clip.source.recording)
                        .expect("pinned episode source");
                    let chunk = VideoChunk {
                        clip: resolved,
                        previous: clip
                            .checked_sub(1)
                            .map(|before| &program.clips[before].clip.transition),
                        final_clip: clip + 1 == program.clips.len(),
                        clock: program.clock,
                        frames: frames.clone(),
                        size,
                        draft: job.draft,
                    };
                    tools
                        .render_episode_video(source, chunk, overlay.as_ref(), output, cancel)
                        .map(|()| None)
                },
            ),
            Part::Sound { clip } => {
                let resolved = &program.clips[*clip];
                let source = sources
                    .get_mut(&resolved.clip.source.recording)
                    .expect("pinned episode source");
                checkpoint(
                    folder,
                    &sound_file(*clip),
                    (resolved.end_sample - resolved.start_sample) * 4,
                    None,
                    &mut poll,
                    || (),
                    |output, cancel| tools.render_episode_audio(source, resolved, output, cancel),
                )
            }
        }
    };
    let mut done = job.clone();
    let made = in_order(
        parts.len() as u32,
        jobs,
        &|| {
            sources
                .iter()
                .map(|(id, source)| Ok((id.clone(), source.again(root)?)))
                .collect::<Result<BTreeMap<_, _>, String>>()
        },
        &|sources, index| {
            build(sources, &parts[index as usize]).map_err(|error| {
                // The others stop too. Only the first error says what went wrong.
                let mut first = failure.lock().unwrap_or_else(PoisonError::into_inner);
                stopped.store(true, Ordering::Relaxed);
                first.get_or_insert(error).clone()
            })?;
            Ok(Vec::new())
        },
        &|| check_cancel(&mut &*cancelled),
        &mut |index, _| {
            if outdated.load(Ordering::Relaxed) && done.video_cache_notice.is_none() {
                note_video_refresh(folder, &mut done, &mut &*cancelled)?;
            }
            match &parts[index as usize] {
                Part::Picture { frames, .. } => {
                    done.frames_done += frames.end - frames.start;
                    progress(folder, &done, &mut &*cancelled)
                }
                Part::Sound { .. } => Ok(()),
            }
        },
    );
    if let Err(error) = made {
        let first = failure.into_inner().unwrap_or_else(PoisonError::into_inner);
        return Err(first.unwrap_or(error));
    }
    *job = done;
    let mut playlist = String::from("ffconcat version 1.0\n");
    for part in &parts {
        if let Part::Picture {
            frames, overlay, ..
        } = part
        {
            playlist.push_str(&format!("file {}\n", picture_file(frames, *overlay)));
        }
    }
    let mut mix = prepare_episode_pcm_mix(&document, &program)?;
    let mut analysis = job.mastering.map(|_| mastering::Analysis::default());
    let wave = folder.join("episode.pcm");
    remove_file(&wave)?;
    let mut pcm = File::create_new(&wave).map_err(io_error)?;
    let kept = sample_at(&program, first)..sample_at(&program, end);
    let mut warnings = Vec::new();
    for part in &parts {
        let Part::Sound { clip: index } = part else {
            continue;
        };
        let clip = &program.clips[*index];
        let name = sound_file(*index);
        let checkpoint: Checkpoint =
            serde_json::from_slice(&read(&folder.join(format!("{name}.json")), 8192)?)
                .map_err(json_error)?;
        if let Some(missing) = checkpoint.missing_audio {
            let start = missing.start.max(kept.start);
            let end = missing.end.min(kept.end);
            if start < end {
                let recording = document.recording(&clip.clip.source.recording)?;
                warnings.push(recording_audio_warning(&recording.path, end - start));
            }
        }
        copy_pcm(
            &folder.join(name),
            &mut pcm,
            clip.start_sample..clip.end_sample,
            &kept,
            &mut mix,
            analysis.as_mut(),
            &mut poll,
        )?;
    }
    job.samples_done = job.samples;
    progress(folder, job, &mut poll)?;
    pcm.sync_all().map_err(io_error)?;
    drop(pcm);
    let pcm_mastering = if let (Some(options), Some(analysis)) = (job.mastering, analysis) {
        drop(mix);
        job.mastering_active = true;
        progress(folder, job, &mut poll)?;
        let report = mastering::master(
            &wave,
            job.samples,
            analysis,
            options,
            mix_settings.target_lufs,
            mix_settings.target_true_peak_dbtp,
            &mut poll,
        )?;
        job.mastering_active = false;
        progress(folder, job, &mut poll)?;
        Some(report)
    } else {
        None
    };
    let playlist_path = folder.join("picture.ffconcat");
    write(&playlist_path, playlist.as_bytes(), true)?;
    let inspection = tools.mux_episode(length, &playlist_path, &wave, &master_path, &mut poll)?;
    for source in sources.values() {
        source.check()?;
    }
    crate::export_file::sync(&master_path).map_err(io_error)?;
    let artifact = fingerprint(&master_path, MAX_MASTER_BYTES, &mut poll)?;
    let master = Master {
        artifact,
        inspection,
        pcm_pipeline,
        pcm_mastering,
        overlays: overlay_key,
        video_policy: video_policy.to_owned(),
        warnings,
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
    on_outdated: impl FnOnce(),
    build: impl FnOnce(&Path, &mut C) -> Result<Option<Range<u64>>, String>,
) -> Result<(), String> {
    let output = folder.join(name);
    let receipt = folder.join(format!("{name}.json"));
    let prior = read(&receipt, 8192)
        .and_then(|bytes| serde_json::from_slice::<Checkpoint>(&bytes).map_err(json_error));
    if let Ok(prior) = &prior
        && prior.video_policy.as_deref() == video_policy
        && (video_policy.is_some() || prior.audio_checked)
        && fingerprint(&output, limit, cancelled).ok().as_ref() == Some(&prior.artifact)
    {
        return Ok(());
    }
    let outdated = video_policy.is_some()
        && prior.is_ok_and(|prior| prior.video_policy.as_deref() != video_policy);
    check_cancel(cancelled)?;
    if outdated {
        on_outdated();
    }
    remove_file(&output)?;
    remove_file(&receipt)?;
    let missing_audio = build(&output, cancelled)?;
    check_cancel(cancelled)?;
    crate::export_file::sync(&output).map_err(io_error)?;
    let checkpoint = Checkpoint {
        artifact: fingerprint(&output, limit, cancelled)?,
        video_policy: video_policy.map(str::to_owned),
        audio_checked: video_policy.is_none(),
        missing_audio,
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
    samples: Range<u64>,
    kept: &Range<u64>,
    mix: &mut Option<EpisodeAudioProcessor<'_>>,
    mut analysis: Option<&mut mastering::Analysis>,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<(), String> {
    let length = (samples.end - samples.start) * 4;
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
        let start = samples.start + (length - remaining) / 4;
        if mix.is_some() || analysis.is_some() {
            let frames = &mut stereo[..count / 4];
            for (frame, bytes) in frames.iter_mut().zip(buffer[..count].chunks_exact(4)) {
                *frame = [
                    i16::from_le_bytes([bytes[0], bytes[1]]),
                    i16::from_le_bytes([bytes[2], bytes[3]]),
                ];
            }
            if let Some(mix) = mix {
                mix.mix(start, frames)?;
            }
            if let Some(analysis) = analysis.as_deref_mut() {
                analysis.measure(frames);
            }
            for (frame, bytes) in frames.iter().zip(buffer[..count].chunks_exact_mut(4)) {
                bytes[..2].copy_from_slice(&frame[0].to_le_bytes());
                bytes[2..].copy_from_slice(&frame[1].to_le_bytes());
            }
        }
        let inside = |sample: u64| sample.clamp(start, start + count as u64 / 4) - start;
        let bytes = [kept.start, kept.end].map(|sample| inside(sample) as usize * 4);
        output
            .write_all(&buffer[bytes[0]..bytes[1]])
            .map_err(io_error)?;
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
        serde_json::from_slice(&read(&path.join("job.json"), REPORT_LIMIT)?).map_err(json_error)?;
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
