//! Explicit, project-local render jobs. The workspace owns paths, and jobs own snapshots.
pub mod episode;
use std::{
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
};

use crate::{AnimationOptions, Document, MAX_FILE_BYTES, ProjectFile, project::store};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const MAX_JOBS: usize = 32;
/// The folder of a job for the large sounds of its snapshot.
const SOUNDS: &str = "sounds";
const MAX_RANGE: u32 = 96;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RenderFormat {
    Png,
    Apng,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RenderSpec {
    pub format: RenderFormat,
    pub from: u32,
    pub to: u32,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum JobState {
    Queued,
    Running,
    Cancelling,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RenderJob {
    pub id: String,
    pub revision: u64,
    pub spec: RenderSpec,
    pub snapshot_sha256: String,
    pub status: JobState,
    pub error: Option<String>,
    pub bytes: Option<usize>,
}

pub struct RenderQueue {
    root: PathBuf,
    project: ProjectFile,
}

impl RenderQueue {
    pub fn new(project: &Path) -> Result<Self, String> {
        let path = fs::canonicalize(project).map_err(|e| e.to_string())?;
        let mut name = path
            .file_name()
            .ok_or("project needs a filename")?
            .to_os_string();
        name.push(".liris-queue");
        let root = path.with_file_name(name);
        Ok(Self {
            root,
            project: ProjectFile::new(path),
        })
    }

    fn root_exists(&self) -> Result<bool, String> {
        match fs::symlink_metadata(&self.root) {
            Ok(info) if info.is_dir() => Ok(true),
            Ok(_) => Err("render queue path must be a local directory".into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error.to_string()),
        }
    }

    fn enqueuing_lock(&self) -> Result<File, String> {
        if !self.root_exists()? {
            match private_dir(&self.root) {
                Ok(()) => {}
                Err(error)
                    if error.kind() == std::io::ErrorKind::AlreadyExists
                        && self.root_exists()? => {}
                Err(error) => return Err(error.to_string()),
            }
        }
        lock(&self.root.join("queue.lock"))
    }

    pub fn list(&self) -> Result<Vec<RenderJob>, String> {
        if !self.root_exists()? {
            return Ok(Vec::new());
        }
        let mut jobs = Vec::new();
        for entry in fs::read_dir(&self.root).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let id = entry.file_name().to_string_lossy().into_owned();
            if !valid_id(&id) || !entry.file_type().map_err(|e| e.to_string())?.is_dir() {
                continue;
            }
            if jobs.len() == MAX_JOBS {
                return Err("too many render jobs".into());
            }
            if entry.path().join("job.json").is_file() {
                jobs.push(self.read(&id)?);
            }
        }
        jobs.sort_by(|a, b| a.revision.cmp(&b.revision).then_with(|| a.id.cmp(&b.id)));
        Ok(jobs)
    }

    pub fn enqueue(&self, revision: u64, spec: RenderSpec) -> Result<RenderJob, String> {
        if spec.to < spec.from
            || spec.to - spec.from >= MAX_RANGE
            || spec.format == RenderFormat::Png && spec.from != spec.to
        {
            return Err(format!(
                "render requires an inclusive range up to {MAX_RANGE} frames, or exactly one for PNG"
            ));
        }
        let snapshot = self.project.read().map_err(|e| e.to_string())?;
        if snapshot.revision != revision {
            return Err(format!(
                "project revision conflict: current revision {}",
                snapshot.revision
            ));
        }
        snapshot
            .document
            .require_timeline()?
            .require_frame(spec.to)?;
        let _guard = self.enqueuing_lock()?;
        if self.list()?.len() >= MAX_JOBS {
            return Err("render queue is full; remove a terminal job".into());
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        let path = self.root.join(&id);
        private_dir(&path).map_err(|e| e.to_string())?;
        let sounds = path.join(SOUNDS);
        let data = snapshot.document.to_snapshot(&sounds).inspect_err(|_| {
            let _ = fs::remove_dir_all(&path);
        })?;
        let snapshot_sha256 = format!("{:x}", Sha256::digest(&data));
        let job = RenderJob {
            id,
            revision,
            spec,
            snapshot_sha256,
            status: JobState::Queued,
            error: None,
            bytes: None,
        };
        let stage = (|| {
            write(&path.join("snapshot.json"), &data, false)?;
            save(&path, &job)
        })();
        if stage.is_err() {
            let _ = fs::remove_dir_all(path);
        }
        stage?;
        Ok(job)
    }

    fn job_path(&self, id: &str) -> Result<PathBuf, String> {
        if !valid_id(id) || !self.root_exists()? {
            return Err("unknown render job".into());
        }
        let path = self.root.join(id);
        let info = fs::symlink_metadata(&path).map_err(|_| "unknown render job")?;
        if !info.is_dir() {
            return Err("unknown render job".into());
        }
        Ok(path)
    }

    pub fn read(&self, id: &str) -> Result<RenderJob, String> {
        let path = self.job_path(id)?;
        load(&path, id)
    }

    pub fn run(&self, id: &str) -> Result<RenderJob, String> {
        let path = self.job_path(id)?;
        let project_worker = open_lock(&self.root.join("worker.lock"))?;
        project_worker
            .try_lock()
            .map_err(|_| "this project already has a render worker")?;
        let execute = open_lock(&path.join("worker.lock"))?;
        execute
            .try_lock()
            .map_err(|_| "this render job already has a worker")?;
        let guard = lock(&path.join("state.lock"))?;
        let mut job = load(&path, id)?;
        match job.status {
            JobState::Queued => {}
            JobState::Running | JobState::Cancelling => {
                // The operating system released the worker lock without a terminal record.
                job.status = JobState::Failed;
                job.error =
                    Some("the previous render worker stopped before publishing a result".into());
                save(&path, &job)?;
                return Ok(job);
            }
            _ => return Err("only a queued render job can start".into()),
        }
        job.status = JobState::Running;
        save(&path, &job)?;
        drop(guard);
        let cancelled = || path.join("cancel").exists();
        let result = (|| {
            let data = read(&path.join("snapshot.json"), MAX_FILE_BYTES)?;
            if format!("{:x}", Sha256::digest(&data)) != job.snapshot_sha256 {
                return Err("render snapshot changed after enqueue".into());
            }
            let document = Document::from_snapshot(&data, &path.join(SOUNDS))?;
            match job.spec.format {
                RenderFormat::Png => document.at_frame(job.spec.from)?.render_png(None, 1, None),
                RenderFormat::Apng => document.render_apng_cancellable(
                    AnimationOptions {
                        from: Some(job.spec.from),
                        to: Some(job.spec.to),
                        ..Default::default()
                    },
                    0,
                    cancelled,
                ),
            }
        })();
        let _guard = lock(&path.join("state.lock"))?;
        if cancelled() {
            job.status = JobState::Cancelled;
        } else {
            match result.and_then(|bytes| {
                write(&path.join("output.png"), &bytes, false)?;
                Ok(bytes.len())
            }) {
                Ok(length) => {
                    job.status = JobState::Done;
                    job.bytes = Some(length);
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

    pub fn cancel(&self, id: &str) -> Result<RenderJob, String> {
        let path = self.job_path(id)?;
        let _guard = lock(&path.join("state.lock"))?;
        let mut job = load(&path, id)?;
        match job.status {
            JobState::Queued => {
                job.status = JobState::Cancelled;
                save(&path, &job)?;
            }
            JobState::Running => {
                let cancel = path.join("cancel");
                if !cancel.exists() {
                    write(&cancel, b"", false)?;
                }
                job.status = JobState::Cancelling;
                save(&path, &job)?;
            }
            _ => {}
        }
        Ok(job)
    }

    pub fn output(&self, id: &str) -> Result<Vec<u8>, String> {
        let path = self.job_path(id)?;
        if load(&path, id)?.status != JobState::Done {
            return Err("only completed render jobs have an output".into());
        }
        read(&path.join("output.png"), MAX_FILE_BYTES)
    }

    pub fn export(&self, id: &str, path: &Path) -> Result<usize, String> {
        let data = self.output(id)?;
        write(path, &data, false)?;
        Ok(data.len())
    }

    pub fn remove(&self, id: &str) -> Result<(), String> {
        let _queue = self.enqueuing_lock()?;
        let path = self.job_path(id)?;
        let worker = open_lock(&path.join("worker.lock"))?;
        worker
            .try_lock()
            .map_err(|_| "cancel the running job before removal")?;
        let state = lock(&path.join("state.lock"))?;
        let job = load(&path, id)?;
        if matches!(
            job.status,
            JobState::Queued | JobState::Running | JobState::Cancelling
        ) {
            return Err(
                "cancel the job before removal; run an interrupted job once to record its failure"
                    .into(),
            );
        }
        // Detach the completed job so subsequent readers cannot find it.
        let retired = self.root.join(format!("removed-{id}"));
        // Windows does not rename a folder with an open file. There, an open file
        // of another program stops the rename too.
        let locks = (!cfg!(windows)).then_some((state, worker));
        fs::rename(&path, &retired).map_err(|e| e.to_string())?;
        drop(locks);
        fs::remove_dir_all(retired).map_err(|e| e.to_string())
    }
}

fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn open_lock(path: &Path) -> Result<File, String> {
    if let Ok(info) = fs::symlink_metadata(path)
        && !info.is_file()
    {
        return Err("invalid render queue lock".into());
    }
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(|e| e.to_string())
}

fn lock(path: &Path) -> Result<File, String> {
    let file = open_lock(path)?;
    file.lock().map_err(|e| e.to_string())?;
    Ok(file)
}

fn read(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let info = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !info.is_file() || info.len() > max {
        return Err("invalid or oversized render queue file".into());
    }
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|e| e.to_string())?
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > max {
        return Err("render queue file exceeds its limit".into());
    }
    Ok(bytes)
}

fn load(path: &Path, id: &str) -> Result<RenderJob, String> {
    let job: RenderJob =
        serde_json::from_slice(&read(&path.join("job.json"), 8192)?).map_err(|e| e.to_string())?;
    if job.id != id {
        return Err("render job ID does not match its directory".into());
    }
    Ok(job)
}

fn save(path: &Path, job: &RenderJob) -> Result<(), String> {
    let bytes = serde_json::to_vec(job).map_err(|e| e.to_string())?;
    write(&path.join("job.json"), &bytes, true)
}

fn write(path: &Path, bytes: &[u8], replace: bool) -> Result<(), String> {
    store(path, bytes, replace).map_err(|e| e.to_string())
}

fn private_dir(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(path)
    }
    #[cfg(not(unix))]
    {
        fs::create_dir(path)
    }
}
