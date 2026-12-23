//! An atomic local delivery folder built from a checked episode render snapshot.
use std::collections::BTreeSet;

use super::{delivery, *};
use crate::{
    CaptionFormat, ProjectError,
    episode::{MetadataField, PublicationPreview},
    recordings::{RecordingStatus, same_recording_file},
};

const MASTER_FILE: &str = "master.mp4";
const MANIFEST: &str = "manifest.json";

pub struct EpisodePackageOptions<'a> {
    pub job: &'a str,
    pub folder: &'a str,
    /// The current saved project revision expected by the operator.
    pub revision: u64,
    /// An independently approved saved thumbnail and its project revision.
    pub thumbnail: Option<(&'a Document, u64)>,
}

#[derive(Debug, Serialize)]
pub struct EpisodePackageFile {
    pub name: &'static str,
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Debug, Serialize)]
pub struct EpisodePackageOmission {
    pub items: &'static [&'static str],
    pub reason: &'static str,
}

#[derive(Debug, Serialize)]
pub struct EpisodePackage {
    pub folder: String,
    pub job: String,
    pub revision: u64,
    pub project_revision: u64,
    pub duration_us: u64,
    pub snapshot_sha256: String,
    pub ready: bool,
    pub exported: bool,
    pub manifest: &'static str,
    pub files: Vec<EpisodePackageFile>,
    pub omitted: Vec<EpisodePackageOmission>,
    pub blockers: Vec<String>,
    pub warnings: Vec<String>,
    pub audio_meter: DeliveryAudioMeter,
}

impl EpisodeRenderQueue {
    pub fn package_episode(
        &self,
        options: EpisodePackageOptions<'_>,
        root: &RecordingRoot,
        export: bool,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<EpisodePackage, ProjectError> {
        let invalid = ProjectError::InvalidEdit;
        let project = ProjectFile::new(&self.project_path);
        guard(&project, options.revision)?;
        if !folder_name(options.folder)
            || !crate::local_path::is_local_directory_path(&self.project_path)
        {
            return Err(invalid("Choose a plain local folder name beside the project using letters, numbers, dashes or underscores".into()));
        }
        let target = self.project_path.with_file_name(options.folder);
        let job_dir = self.path(options.job).map_err(invalid)?;
        let job = load(&job_dir, options.job).map_err(invalid)?;
        if job.status != JobState::Done {
            return Err(invalid(
                "Finish rendering the episode master before packaging".into(),
            ));
        }
        job.require_master().map_err(invalid)?;
        let document = delivery::pinned_document(&job_dir, &job).map_err(invalid)?;
        let program = program(&document).map_err(invalid)?;
        let master = delivery::master(&job_dir).map_err(invalid)?;
        let targets = document.episode_audio().map(|settings| &settings.mix);
        let mut report = EpisodePackage {
            folder: options.folder.to_owned(),
            job: job.id.clone(),
            revision: job.revision,
            project_revision: options.revision,
            duration_us: program.duration_us,
            snapshot_sha256: job.snapshot_sha256.clone(),
            ready: false,
            exported: false,
            manifest: MANIFEST,
            files: vec![EpisodePackageFile {
                name: MASTER_FILE,
                bytes: master.artifact.bytes,
                sha256: master.artifact.sha256.clone(),
            }],
            omitted: Vec::new(),
            blockers: Vec::new(),
            warnings: Vec::new(),
            audio_meter: DeliveryAudioMeter::unavailable(
                targets,
                "A master matching the render receipt is required to measure encoded audio.",
            ),
        };
        if !job.mastering_matches_receipt(&master) {
            return Err(invalid(
                "Episode mastering report does not match the master receipt".into(),
            ));
        }
        if let Some(mastering) = &job.pcm_mastering {
            report.warnings.push("Mastering values measure PCM before AAC encoding. Delivery checks inspect the finished movie separately.".into());
            if mastering.loudness_target_met == Some(false) {
                report
                    .warnings
                    .push("Mastered PCM did not reach the selected loudness target.".into());
            }
            if mastering.input_full_scale_samples > 0 {
                report.warnings.push("The postmix PCM reached full scale before mastering. Check the mix for existing clipping.".into());
            }
        }
        if job.revision != options.revision {
            report.warnings.push(format!("This package uses the render's pinned revision {}, while the saved project is revision {}.", job.revision, options.revision));
        }
        if !target_absent(&target).map_err(invalid)? {
            report.blockers.push(
                "A file or folder already uses this package name. Choose a new folder name.".into(),
            );
        }
        let publication = document.preview_episode_publication().map_err(invalid)?;
        let (mut sidecars, cues) = publication_files(&publication, &mut report).map_err(invalid)?;
        report
            .blockers
            .extend(unavailable_sources(&document, &program, root).map_err(invalid)?);
        let mut download = match self.delivery_download(options.job) {
            Ok(download) => Some(download),
            Err(_) => {
                report.blockers.push("The master is missing or its bytes changed. Restore or render a verified master.".into());
                None
            }
        };
        if let Some((thumbnail, revision)) = options.thumbnail {
            if report.blockers.is_empty() {
                match thumbnail.package_thumbnail(&document, job.revision, root, cancelled) {
                    Ok(png) => sidecars.push(Sidecar::new("thumbnail.png", png)),
                    Err(error) => report.blockers.push(error),
                }
            }
            report.warnings.push(format!(
                "Thumbnail selection uses saved thumbnail revision {revision}."
            ));
        } else {
            report.omitted.push(EpisodePackageOmission {
                items: &["thumbnail.png"],
                reason: "No approved thumbnail was selected.",
            });
        }
        report.files.extend(sidecars.iter().map(Sidecar::receipt));
        report.ready = report.blockers.is_empty();
        if !export {
            if let Some(download) = &mut download {
                let tools = CodecTools::discover();
                report.audio_meter = delivery::measure_delivery_audio(
                    tools.as_ref().map_err(Clone::clone),
                    &mut download.file,
                    &download.identity,
                    program.sample_count,
                    None,
                    targets,
                    cancelled,
                );
            }
            if cancelled() {
                return Err(invalid("Episode package preflight was cancelled".into()));
            }
            guard(&project, options.revision)?;
            return Ok(report);
        }
        if !report.ready {
            return Err(invalid(report.blockers.join(" ")));
        }
        let mut temp = Staging::new(&self.project_path).map_err(invalid)?;
        let mut download = download.expect("verified master download");
        let movie = temp.path.join(MASTER_FILE);
        copy_master(&mut download.file, &movie, &master.artifact, cancelled).map_err(invalid)?;
        let verified = self
            .verify_delivery_with_cancel(
                options.job,
                Some(&movie),
                Some(root),
                Some(&cues),
                cancelled,
            )
            .map_err(invalid)?;
        if !verified.ready {
            let failed = verified
                .checks
                .iter()
                .chain(verified.decode.iter().flat_map(|decode| &decode.checks))
                .filter(|check| !check.passed)
                .map(|check| check.id)
                .collect::<Vec<_>>()
                .join(", ");
            return Err(invalid(format!(
                "Delivery verification failed ({failed}). Check the original media, master and caption timing."
            )));
        }
        let checked: Vec<_> = verified
            .checks
            .iter()
            .chain(verified.decode.iter().flat_map(|decode| &decode.checks))
            .map(|check| check.id)
            .collect();
        report.audio_meter = verified.audio_meter;
        let mut manifest = serde_json::json!({
            "version":1, "preset":"youtube-master",
            "render":{"id":report.job,"revision":job.revision,"snapshot_sha256":job.snapshot_sha256},
            "duration_us":program.duration_us,"clock":program.clock,
            "frames":program.frame_count,"samples":program.sample_count,
            "files":report.files,"omitted":report.omitted,"warnings":report.warnings,"checks":checked,
            "audio_meter":report.audio_meter,
        });
        if let Some(mastering) = &job.pcm_mastering {
            manifest["pcm_mastering"] = serde_json::json!(mastering);
        }
        let manifest =
            serde_json::to_vec_pretty(&manifest).map_err(ProjectError::InvalidProject)?;
        for sidecar in &sidecars {
            store(&temp.path.join(sidecar.name), &sidecar.bytes).map_err(invalid)?;
        }
        store(&temp.path.join(MANIFEST), &manifest).map_err(invalid)?;
        #[cfg(unix)]
        File::open(&temp.path)
            .and_then(|dir| dir.sync_all())
            .map_err(|error| invalid(io_error(error)))?;
        let unavailable = unavailable_sources(&document, &program, root).map_err(invalid)?;
        if !unavailable.is_empty() {
            return Err(invalid(unavailable.join(" ")));
        }
        if cancelled() {
            return Err(invalid("Episode package export was cancelled".into()));
        }
        let _editing = project.lock()?;
        guard(&project, options.revision)?;
        let _render = lock(&job_dir.join("state.lock")).map_err(invalid)?;
        let final_job = load(&job_dir, options.job).map_err(invalid)?;
        if final_job.status != JobState::Done
            || final_job.snapshot_sha256 != job.snapshot_sha256
            || delivery::master(&job_dir).map_err(invalid)?.artifact != master.artifact
        {
            return Err(invalid(
                "The episode render changed while packaging. Inspect the selected render again."
                    .into(),
            ));
        }
        if !temp.is_current() {
            return Err(invalid(
                "The package staging folder changed during export".into(),
            ));
        }
        publish_new(&temp.path, &target).map_err(|error| {
            invalid(
                if error.kind() == io::ErrorKind::AlreadyExists
                    || target_absent(&target).is_ok_and(|absent| !absent)
                {
                    "A file or folder already uses this package name. Choose a new folder name."
                        .into()
                } else {
                    format!("Cannot publish the package folder: {error}")
                },
            )
        })?;
        temp.published = true;
        report.exported = true;
        report
            .files
            .push(Sidecar::new(MANIFEST, manifest).receipt());
        Ok(report)
    }
}

fn guard(project: &ProjectFile, revision: u64) -> Result<(), ProjectError> {
    let current_revision = project.read()?.revision;
    if current_revision != revision {
        return Err(ProjectError::Conflict { current_revision });
    }
    Ok(())
}

fn folder_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 80
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        && !matches!(
            name.to_ascii_uppercase().as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM0"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT0"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        )
}

fn target_absent(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(format!("Cannot inspect the package folder name: {error}")),
    }
}

fn unavailable_sources(
    document: &Document,
    program: &EpisodeResolution,
    root: &RecordingRoot,
) -> Result<Vec<String>, String> {
    let sources: BTreeSet<_> = program
        .clips
        .iter()
        .map(|clip| &clip.clip.source.recording)
        .collect();
    let mut unavailable = Vec::new();
    for id in sources {
        let status = root.status(document.recording(id)?);
        if status != RecordingStatus::Available {
            unavailable.push(format!("Approved recording {id} is {status:?}. Restore the linked original in the selected media folder."));
        }
    }
    Ok(unavailable)
}

struct Sidecar {
    name: &'static str,
    bytes: Vec<u8>,
}

impl Sidecar {
    fn new(name: &'static str, bytes: Vec<u8>) -> Self {
        Self { name, bytes }
    }

    fn receipt(&self) -> EpisodePackageFile {
        EpisodePackageFile {
            name: self.name,
            bytes: self.bytes.len() as u64,
            sha256: format!("{:x}", Sha256::digest(&self.bytes)),
        }
    }
}

fn publication_files(
    publication: &PublicationPreview,
    report: &mut EpisodePackage,
) -> Result<(Vec<Sidecar>, Vec<DeliveryCaptionCue>), String> {
    let mut files = Vec::new();
    let mut cues = Vec::new();
    if let Err(reason) = publication.validate_caption_delivery() {
        report.blockers.push(reason);
    } else if publication.cues.is_empty() {
        report.omitted.push(EpisodePackageOmission {
            items: &["captions.srt","captions.vtt"],
            reason: "The approved cut has no timed speech. Add a transcript and render its saved revision to include captions.",
        });
    } else {
        for (name, format) in [
            ("captions.srt", CaptionFormat::Srt),
            ("captions.vtt", CaptionFormat::Vtt),
        ] {
            files.push(Sidecar::new(
                name,
                publication.sidecar(format)?.into_bytes(),
            ));
        }
        cues.extend(publication.cues.iter().map(|item| DeliveryCaptionCue {
            id: item.cue.id.clone(),
            start_us: item.cue.start_us,
            end_us: item.cue.end_us,
        }));
    }
    if !publication.missing_transcripts.is_empty() {
        report.warnings.push(format!(
            "{} approved recording(s) lack a transcript and contribute no generated captions.",
            publication.missing_transcripts.len()
        ));
    }
    if let Ok(values) = publication.metadata() {
        if publication
            .fields
            .get(&MetadataField::Description)
            .is_none_or(|field| field.text.trim().is_empty())
        {
            report.warnings.push("Public metadata has no description. Add approved spoken text or supply a description before publishing elsewhere.".into());
        }
        let chapter_lines = values["chapters"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|chapter| {
                Some(format!(
                    "{} {}\n",
                    chapter["timestamp"].as_str()?,
                    chapter["title"].as_str()?
                ))
            })
            .collect::<String>();
        files.push(Sidecar::new(
            "metadata.json",
            serde_json::to_vec_pretty(&values).map_err(json_error)?,
        ));
        files.push(Sidecar::new("chapters.txt", chapter_lines.into_bytes()));
    } else {
        report.blockers.push("Review stale public copy, chapter titles and markers on the approved cut before packaging.".into());
    }
    Ok((files, cues))
}

fn store(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut output = File::create_new(path).map_err(io_error)?;
    output.write_all(bytes).map_err(io_error)?;
    output.sync_all().map_err(io_error)
}

fn copy_master(
    input: &mut File,
    path: &Path,
    expected: &Fingerprint,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<(), String> {
    let identity = input.metadata().map_err(io_error)?;
    let mut output = File::create_new(path).map_err(io_error)?;
    let mut buffer = [0u8; 64 * 1024];
    let mut bytes = 0;
    let mut digest = Sha256::new();
    loop {
        if cancelled() {
            return Err("Episode package export was cancelled".into());
        }
        let length = input.read(&mut buffer).map_err(io_error)?;
        if length == 0 {
            break;
        }
        bytes += length as u64;
        if bytes > expected.bytes {
            return Err("The master grew during package creation".into());
        }
        output.write_all(&buffer[..length]).map_err(io_error)?;
        digest.update(&buffer[..length]);
    }
    if bytes != expected.bytes
        || format!("{:x}", digest.finalize()) != expected.sha256
        || !same_recording_file(&identity, &input.metadata().map_err(io_error)?)
    {
        return Err("The master changed during package creation".into());
    }
    output.sync_all().map_err(io_error)
}

struct Staging {
    path: PathBuf,
    identity: fs::Metadata,
    published: bool,
}

impl Staging {
    fn new(project: &Path) -> Result<Self, String> {
        let path = project.with_file_name(format!(".liris-package-{}", uuid::Uuid::new_v4()));
        private_dir(&path).map_err(io_error)?;
        let identity = path.symlink_metadata().map_err(io_error)?;
        if !identity.is_dir() {
            return Err("The package staging folder changed during creation".into());
        }
        Ok(Self {
            path,
            identity,
            published: false,
        })
    }

    fn is_current(&self) -> bool {
        self.path.symlink_metadata().is_ok_and(|entry| {
            if !entry.is_dir() {
                return false;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                self.identity.dev() == entry.dev() && self.identity.ino() == entry.ino()
            }
            #[cfg(not(unix))]
            {
                self.identity
                    .created()
                    .ok()
                    .is_some_and(|time| entry.created().ok() == Some(time))
            }
        })
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if !self.published && self.is_current() {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn publish_new(source: &Path, target: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let source = CString::new(source.as_os_str().as_bytes())?;
    let target = CString::new(target.as_os_str().as_bytes())?;
    // Both encoded paths are NUL-terminated and live for the call.
    #[cfg(target_os = "linux")]
    let status = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            target.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    #[cfg(target_os = "macos")]
    let status = unsafe { libc::renamex_np(source.as_ptr(), target.as_ptr(), libc::RENAME_EXCL) };
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(windows)]
fn publish_new(source: &Path, target: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileW(existing: *const u16, new: *const u16) -> i32;
    }
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    let source = wide(source);
    let target = wide(target);
    // Both UTF-16 paths are NUL-terminated and live for the call.
    if unsafe { MoveFileW(source.as_ptr(), target.as_ptr()) } != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn publish_new(_source: &Path, _target: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Atomic directory publication is unavailable on this platform",
    ))
}
