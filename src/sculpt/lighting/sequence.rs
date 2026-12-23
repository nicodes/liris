use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{SculptPathOptions, SculptPathReport};
use crate::{ProjectFile, Snapshot, project::store};

const MANIFEST: &str = "path-frames.json";
const VERSION: u32 = 1;
const MAX_FRAMES: u32 = 240;
const MAX_TOTAL_PIXELS: u64 = 64 * 1024 * 1024;
const MAX_FRAME_BYTES: u64 = 20 * 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 65_536;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SculptFrameRange {
    /// Zero-based first frame.
    pub start: u32,
    /// Exclusive end frame.
    pub end: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct SculptSequenceReport {
    pub revision: u64,
    pub range: SculptFrameRange,
    pub clock: Option<[u32; 2]>,
    pub completed: u32,
    pub directory: PathBuf,
    pub outputs: Vec<String>,
    pub render: Option<SculptPathReport>,
    pub settings: SculptPathOptions,
    /// Saved camera projection before animation is evaluated.
    pub projection: String,
    /// Actual projection at each checkpointed frame, keyed by timeline frame.
    pub frame_projections: BTreeMap<u32, String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    revision: u64,
    document: String,
    settings: SculptPathOptions,
    projection: String,
    range: SculptFrameRange,
    clock: Option<[u32; 2]>,
    frames: BTreeMap<u32, String>,
    #[serde(default)]
    frame_projections: BTreeMap<u32, String>,
}

struct DigestWriter(Sha256);

impl Write for DigestWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) fn digest_document(snapshot: &Snapshot) -> Result<String, String> {
    let mut digest = DigestWriter(Sha256::new());
    serde_json::to_writer(&mut digest, &snapshot.document).map_err(|error| error.to_string())?;
    Ok(format!("{:x}", digest.0.finalize()))
}

fn frame_name(frame: u32) -> String {
    format!("frame-{frame:06}.png")
}

fn frame_digest(path: &Path) -> Result<Option<String>, String> {
    let info = match path.symlink_metadata() {
        Ok(info) => info,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    if !info.is_file() || info.len() > MAX_FRAME_BYTES {
        return Err(format!("Invalid Sculpt frame output {path:?}"));
    }
    let input = File::open(path).map_err(|error| error.to_string())?;
    let mut digest = DigestWriter(Sha256::new());
    let bytes = io::copy(&mut input.take(MAX_FRAME_BYTES + 1), &mut digest)
        .map_err(|error| error.to_string())?;
    if bytes != info.len() {
        return Err(format!(
            "Sculpt frame output changed while reading {path:?}"
        ));
    }
    Ok(Some(format!("{:x}", digest.0.finalize())))
}

fn load_manifest(path: &Path) -> Result<Option<Manifest>, String> {
    let info = match path.symlink_metadata() {
        Ok(info) => info,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    if !info.is_file() || info.len() > MAX_MANIFEST_BYTES {
        return Err("Invalid Sculpt path frame manifest".into());
    }
    let mut bytes = Vec::with_capacity(info.len() as usize);
    File::open(path)
        .map_err(|error| error.to_string())?
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 != info.len() {
        return Err("Sculpt path frame manifest changed while reading".into());
    }
    let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    if manifest.version != VERSION
        || !matches!(manifest.projection.as_str(), "ortho" | "perspective")
        || manifest.frame_projections.iter().any(|(frame, value)| {
            !manifest.frames.contains_key(frame)
                || !matches!(value.as_str(), "ortho" | "perspective")
        })
        || manifest.range.end.saturating_sub(manifest.range.start) > MAX_FRAMES
        || manifest
            .frames
            .keys()
            .any(|frame| !(manifest.range.start..manifest.range.end).contains(frame))
    {
        return Err("Invalid Sculpt path frame manifest metadata".into());
    }
    Ok(Some(manifest))
}

fn save_manifest(path: &Path, manifest: &Manifest, replace: bool) -> Result<(), String> {
    let bytes = serde_json::to_vec(manifest).map_err(|error| error.to_string())?;
    store(path, &bytes, replace).map_err(|error| error.to_string())
}

fn report(
    directory: &Path,
    manifest: &Manifest,
    outputs: Vec<String>,
    render: Option<SculptPathReport>,
) -> SculptSequenceReport {
    SculptSequenceReport {
        revision: manifest.revision,
        range: manifest.range,
        clock: manifest.clock,
        completed: outputs.len() as u32,
        directory: directory.to_path_buf(),
        outputs,
        render,
        settings: manifest.settings.clone(),
        projection: manifest.projection.clone(),
        frame_projections: manifest.frame_projections.clone(),
    }
}

impl Snapshot {
    /// Writes a guarded snapshot's PNG without replacing an existing file.
    pub fn write_sculpt_path_png(
        &self,
        path: &Path,
        options: &SculptPathOptions,
        progress: impl FnMut(u32, u32),
        cancelled: impl FnMut() -> bool,
    ) -> Result<SculptPathReport, String> {
        if crate::export_file::is_taken(path).map_err(|error| error.to_string())? {
            return Err(crate::export_file::exists_message(path));
        }
        let (png, report) = self
            .document
            .render_sculpt_path(options, progress, cancelled)?;
        store(path, &png, false).map_err(|error| error.to_string())?;
        Ok(report)
    }

    /// Writes or resumes a PNG frame range using an immutable snapshot and verified checkpoints.
    pub fn render_sculpt_path_sequence(
        &self,
        directory: &Path,
        range: SculptFrameRange,
        options: &SculptPathOptions,
        mut progress: impl FnMut(u32, u32),
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<SculptSequenceReport, String> {
        options.validate()?;
        if options.camera.frame.is_some() {
            return Err("Choose a frame range or a single Sculpt camera frame".into());
        }
        let count = range.end.saturating_sub(range.start);
        if !(1..=MAX_FRAMES).contains(&count)
            || u64::from(count) * u64::from(options.camera.width) * u64::from(options.camera.height)
                > MAX_TOTAL_PIXELS
        {
            return Err("Sculpt path frame range exceeds the frame or total pixel limit".into());
        }
        let clock = self
            .document
            .timeline_clock()
            .map(|clock| [clock.numerator, clock.denominator]);
        if clock.is_some() {
            self.document.require_sculpt_physics_frame(range.end - 1)?;
            self.document.at_frame(range.end - 1)?;
        } else if range != (SculptFrameRange { start: 0, end: 1 }) {
            return Err("Sculpt path frame ranges require a project timeline".into());
        }
        match fs::create_dir(directory) {
            Ok(()) => (),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                if !directory
                    .symlink_metadata()
                    .map_err(|error| error.to_string())?
                    .is_dir()
                {
                    return Err("Sculpt frame output must be a directory".into());
                }
            }
            Err(error) => return Err(error.to_string()),
        }
        let path = directory.join(MANIFEST);
        let _lock = ProjectFile::new(&path)
            .lock()
            .map_err(|error| error.to_string())?;
        let projection = match options.camera.camera.as_deref() {
            Some(name) => self
                .document
                .camera_pose(name)?
                .projection
                .as_str()
                .to_owned(),
            None => options.camera.projection.clone(),
        };
        let document = digest_document(self)?;
        let mut manifest = if let Some(saved) = load_manifest(&path)? {
            let prior = serde_json::to_value(&saved.settings).map_err(|error| error.to_string())?;
            let current = serde_json::to_value(options).map_err(|error| error.to_string())?;
            if saved.revision != self.revision
                || saved.document != document
                || saved.range != range
                || prior != current
                || saved.clock != clock
                || saved.projection != projection
            {
                return Err("Sculpt path checkpoint belongs to another project revision, frame range, or render setup".into());
            }
            saved
        } else {
            let lock_name = format!("{MANIFEST}.liris-lock");
            for entry in directory.read_dir().map_err(|error| error.to_string())? {
                if entry.map_err(|error| error.to_string())?.file_name() != lock_name.as_str() {
                    return Err(
                        "Choose an empty directory for a new Sculpt path frame range".into(),
                    );
                }
            }
            let manifest = Manifest {
                version: VERSION,
                revision: self.revision,
                document,
                range,
                clock,
                settings: options.clone(),
                projection,
                frames: BTreeMap::new(),
                frame_projections: BTreeMap::new(),
            };
            save_manifest(&path, &manifest, false)?;
            manifest
        };

        let mut outputs = Vec::new();
        let mut last = None;
        for frame in range.start..range.end {
            if cancelled() {
                return Err("Sculpt path frame range cancelled".into());
            }
            let name = frame_name(frame);
            let target = directory.join(&name);
            let expected = manifest.frames.get(&frame);
            if let Some(digest) = frame_digest(&target)? {
                if expected != Some(&digest) {
                    return Err(format!(
                        "Sculpt frame {frame} failed checkpoint verification"
                    ));
                }
            } else {
                let mut timed = options.clone();
                timed.camera.frame = clock.map(|_| frame);
                let (png, render) = if options.offline {
                    let tiles = directory.join(format!("frame-{frame:06}-tiles"));
                    self.resume_sculpt_path_png(&tiles, &timed, |_, _| {}, &mut cancelled)?
                } else {
                    self.document
                        .render_sculpt_path(&timed, |_, _| {}, &mut cancelled)?
                };
                let digest = format!("{:x}", Sha256::digest(&png));
                if expected.is_some_and(|previous| *previous != digest) {
                    return Err(format!(
                        "Sculpt frame {frame} differs from its render checkpoint"
                    ));
                }
                manifest.frames.insert(frame, digest);
                manifest
                    .frame_projections
                    .insert(frame, render.projection.to_owned());
                save_manifest(&path, &manifest, true)?;
                store(&target, &png, false).map_err(|error| error.to_string())?;
                last = Some(render);
            }
            outputs.push(name);
            progress(outputs.len() as u32, count);
        }
        Ok(report(directory, &manifest, outputs, last))
    }
}

/// Inspects completed frame files without interrupting an active render.
pub fn inspect_sculpt_path_sequence(
    directory: &Path,
) -> Result<Option<SculptSequenceReport>, String> {
    match directory.symlink_metadata() {
        Ok(info) if info.is_dir() => (),
        Ok(_) => return Err("Sculpt frame output must be a directory".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    }
    let Some(manifest) = load_manifest(&directory.join(MANIFEST))? else {
        return Ok(None);
    };
    let outputs = manifest
        .frames
        .keys()
        .map(|frame| frame_name(*frame))
        .filter(|name| {
            directory
                .join(name)
                .symlink_metadata()
                .is_ok_and(|info| info.is_file())
        })
        .collect();
    Ok(Some(report(directory, &manifest, outputs, None)))
}
