use std::{collections::BTreeSet, io::Seek};

use crate::recordings::{RecordingStatus, same_recording_file};
use serde_json::{Value, json};

use super::*;

const PRESET: &str = "youtube-master";

pub fn delivery_preset() -> Value {
    json!({
        "id":PRESET,"container":"MP4","video":{"codec":"H.264","progressive":true,"pixel_format":"yuv420p",
            "size":"pinned project dimensions","frame_rate":"approved episode rational clock"},
        "audio":{"codec":"AAC-LC","sample_rate":48_000,"channels":2,"bit_rate":192_000},
        "delivery":"local file","check_source_identity":true,"check_full_decode":true,
    })
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DeliveryCaptionCue {
    pub id: String,
    pub start_us: u64,
    pub end_us: u64,
}

#[derive(Debug, Serialize)]
pub struct DeliveryCaptionReport {
    pub checked: usize,
    pub invalid: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct DeliveryReport {
    pub preset: &'static str,
    pub ready: bool,
    pub job: String,
    pub revision: u64,
    pub project_revision: u64,
    pub output: PathBuf,
    pub candidate: PathBuf,
    pub sha256: Option<String>,
    pub duration_us: u64,
    pub decode: Option<DeliveryDecode>,
    pub checks: Vec<DeliveryCheck>,
    pub warnings: Vec<String>,
    pub captions: Option<DeliveryCaptionReport>,
}

pub struct DeliveryDownload {
    pub filename: String,
    pub bytes: u64,
    pub file: File,
}

impl EpisodeRenderQueue {
    /// Reopens a completed master or its independently downloaded local copy.
    pub fn verify_delivery(
        &self,
        id: &str,
        candidate: Option<&Path>,
        root: Option<&RecordingRoot>,
        cues: Option<&[DeliveryCaptionCue]>,
    ) -> Result<DeliveryReport, String> {
        let folder = self.path(id)?;
        let job = load(&folder, id)?;
        if job.status != JobState::Done {
            return Err("Only a completed episode render can be verified for delivery".into());
        }
        let master = master(&folder)?;
        let document = pinned_document(&folder, &job)?;
        let program = program(&document)?;
        let project_revision = ProjectFile::new(&self.project_path)
            .read()
            .map_err(|error| error.to_string())?
            .revision;
        let output = self.destination(&job.filename)?;
        let candidate = candidate
            .map(std::path::absolute)
            .transpose()
            .map_err(io_error)?
            .unwrap_or_else(|| output.clone());
        let mut checks = Vec::new();
        let mut warnings = Vec::new();
        if project_revision != job.revision {
            warnings.push(format!("The master uses pinned revision {}. The current project is revision {project_revision}.",job.revision));
        }
        if let Some(root) = root {
            let mut missing = Vec::new();
            let sources: BTreeSet<_> = program
                .clips
                .iter()
                .map(|clip| clip.clip.source.recording.as_str())
                .collect();
            for id in sources {
                let source = document.recording(id)?;
                let status = root.status(source);
                if status != RecordingStatus::Available {
                    missing.push(format!("{} ({status:?})", source.path));
                }
            }
            let detail = if missing.is_empty() {
                "All approved originals match the saved identities.".into()
            } else {
                format!(
                    "Originals are unavailable or changed: {}.",
                    missing.join(", ")
                )
            };
            checks.push(DeliveryCheck::new("originals", missing.is_empty(), detail));
        } else {
            checks.push(DeliveryCheck::new(
                "originals",
                false,
                "Choose the original media root to verify the input identities.",
            ));
        }
        let captions = cues.map(|cues| caption_timing(cues, program.duration_us));
        if let Some(captions) = &captions {
            checks.push(DeliveryCheck::new(
                "caption_timing",
                captions.invalid.is_empty(),
                format!(
                    "Checked {} supplied caption cues against the approved duration.",
                    captions.checked
                ),
            ));
        } else {
            warnings.push("Caption timing was not supplied.".into());
        }
        let mut sha256 = None;
        let mut decode = None;
        match open_regular(&candidate) {
            Ok((mut file, identity)) => match fingerprint_open(&mut file, &identity) {
                Ok(fingerprint) => {
                    checks.push(DeliveryCheck::new(
                        "output_identity",
                        fingerprint == master.artifact,
                        "The candidate bytes must match the inspected master.",
                    ));
                    sha256 = Some(fingerprint.sha256);
                    match CodecTools::discover().and_then(|tools| {
                        tools.verify_episode_delivery(&mut file, &program, size(&document)?)
                    }) {
                        Ok(result) => decode = Some(result),
                        Err(error) => checks.push(DeliveryCheck::new("decode", false, error)),
                    }
                    let unchanged = file
                        .metadata()
                        .is_ok_and(|after| same_recording_file(&identity, &after));
                    checks.push(DeliveryCheck::new(
                        "stable_file",
                        unchanged,
                        "The opened movie must remain unchanged through decoding.",
                    ));
                }
                Err(error) => checks.push(DeliveryCheck::new("output_identity", false, error)),
            },
            Err(error) => checks.push(DeliveryCheck::new("output_file", false, error)),
        }
        let ready = checks.iter().all(|check| check.passed)
            && decode
                .as_ref()
                .is_some_and(|result| result.checks.iter().all(|check| check.passed));
        Ok(DeliveryReport {
            preset: PRESET,
            ready,
            job: job.id,
            revision: job.revision,
            project_revision,
            output,
            candidate,
            sha256,
            duration_us: program.duration_us,
            decode,
            checks,
            warnings,
            captions,
        })
    }

    /// Opens the inspected master for a byte-preserving streamed download.
    pub fn delivery_download(&self, id: &str) -> Result<DeliveryDownload, String> {
        let folder = self.path(id)?;
        let job = load(&folder, id)?;
        if job.status != JobState::Done {
            return Err("Only a completed episode master is available for download".into());
        }
        let expected = master(&folder)?.artifact;
        let (mut file, identity) = open_regular(&self.destination(&job.filename)?)?;
        if fingerprint_open(&mut file, &identity)? != expected {
            return Err("Published episode does not match its inspected output".into());
        }
        Ok(DeliveryDownload {
            filename: job.filename,
            bytes: expected.bytes,
            file,
        })
    }
}

pub(super) fn pinned_document(folder: &Path, job: &EpisodeRenderJob) -> Result<Document, String> {
    let snapshot = read(&folder.join("snapshot.json"), MAX_FILE_BYTES)?;
    if format!("{:x}", Sha256::digest(&snapshot)) != job.snapshot_sha256 {
        return Err("The pinned delivery snapshot has changed".into());
    }
    serde_json::from_slice(&snapshot).map_err(json_error)
}

pub(super) fn master(folder: &Path) -> Result<Master, String> {
    serde_json::from_slice(&read(&folder.join("master.json"), 8192)?).map_err(json_error)
}

fn caption_timing(cues: &[DeliveryCaptionCue], duration_us: u64) -> DeliveryCaptionReport {
    let mut ids = BTreeSet::new();
    let invalid = cues
        .iter()
        .filter(|cue| {
            cue.id.trim().is_empty()
                || !ids.insert(cue.id.as_str())
                || cue.start_us >= cue.end_us
                || cue.end_us > duration_us
        })
        .map(|cue| cue.id.clone())
        .collect();
    DeliveryCaptionReport {
        checked: cues.len(),
        invalid,
    }
}

fn open_regular(path: &Path) -> Result<(File, fs::Metadata), String> {
    let identity = fs::symlink_metadata(path).map_err(io_error)?;
    if !identity.is_file() || identity.len() == 0 || identity.len() > MAX_MASTER_BYTES {
        return Err("Choose a regular, nonempty episode MP4 within the delivery byte limit".into());
    }
    let file = File::open(path).map_err(io_error)?;
    if !same_recording_file(&identity, &file.metadata().map_err(io_error)?) {
        return Err("The episode file changed while opening it".into());
    }
    Ok((file, identity))
}

fn fingerprint_open(file: &mut File, identity: &fs::Metadata) -> Result<Fingerprint, String> {
    file.rewind().map_err(io_error)?;
    let mut input = (&mut *file).take(identity.len().saturating_add(1));
    let mut digest = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    let mut bytes = 0;
    loop {
        let amount = input.read(&mut buffer).map_err(io_error)?;
        if amount == 0 {
            break;
        }
        digest.update(&buffer[..amount]);
        bytes += amount as u64;
    }
    if bytes != identity.len()
        || !same_recording_file(identity, &file.metadata().map_err(io_error)?)
    {
        return Err("The episode file changed during delivery verification".into());
    }
    file.rewind().map_err(io_error)?;
    Ok(Fingerprint {
        bytes,
        sha256: format!("{:x}", digest.finalize()),
    })
}
