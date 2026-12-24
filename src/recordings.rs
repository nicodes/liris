//! Local recording links. Loading a project only validates its saved metadata.
mod container;
mod folder;
mod preview;
pub mod proxy;
mod root;
pub mod slate;
pub mod transcript;
pub mod transcript_review;

pub(crate) use folder::validate as validate_media_root;
pub use preview::{
    RECORDING_PREVIEW_MAX_MS, RECORDING_PREVIEW_RATE, RecordingPicture, RecordingReader,
    RecordingSound, RecordingTime,
};
pub(crate) use root::same_file as same_recording_file;
pub use root::{RecordingFolderEntry, RecordingRoot};

use std::{
    collections::{BTreeMap, HashSet},
    fs::File,
    io::{Read, Seek},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const MAX_RECORDINGS: usize = 256;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecordingRational {
    pub numerator: u32,
    pub denominator: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecordingAudio {
    pub stream_index: u32,
    pub sample_rate: u32,
    pub channels: u16,
}

/// How the brightness and color of a video become red, green and blue.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorMatrix {
    Bt601,
    Bt709,
}

impl ColorMatrix {
    /// The name in FFmpeg.
    pub(crate) fn tag(self) -> &'static str {
        match self {
            Self::Bt601 => "smpte170m",
            Self::Bt709 => "bt709",
        }
    }

    /// The matrix with this name. `auto` gives none: the recording or the rule decides.
    pub fn parse(name: &str) -> Result<Option<Self>, String> {
        match name {
            "bt601" => Ok(Some(Self::Bt601)),
            "bt709" => Ok(Some(Self::Bt709)),
            "auto" => Ok(None),
            _ => Err(format!("The matrix is bt601, bt709 or auto, not {name:?}")),
        }
    }
}

/// A seekable self-contained local MOV or MP4. The ID persists across relinks.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecordingSource {
    pub id: String,
    pub path: String,
    pub sha256: String,
    pub byte_length: u64,
    pub duration_us: u64,
    pub width: u32,
    pub height: u32,
    /// Display matrix rotation in degrees, counterclockwise.
    pub rotation: i16,
    pub time_base: RecordingRational,
    /// Exact average frame rate reported by the video stream.
    pub fps: RecordingRational,
    pub video_stream_index: u32,
    /// The color matrix that the user chose. Without it the tag of the file decides, and a
    /// file without a tag is BT.601: FFmpeg writes that when it makes a video from pictures.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matrix: Option<ColorMatrix>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<RecordingAudio>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<transcript::Transcript>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) speaker_aliases: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "slate::Slate::is_empty")]
    pub slate: slate::Slate,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordingStatus {
    Available,
    Missing,
    Changed,
    Unsafe,
}

#[derive(Debug, Serialize)]
pub struct RecordingRelink {
    pub id: String,
    pub current_path: String,
    pub candidate_path: String,
    pub status: RecordingStatus,
    pub can_relink: bool,
}

/// A validated candidate produced by probing or verifying a recording under an explicit root.
pub struct PreparedRecording {
    source: RecordingSource,
    untagged: bool,
}

impl PreparedRecording {
    /// A link whose file was checked before.
    pub(crate) fn known(source: RecordingSource) -> Self {
        Self {
            source,
            untagged: false,
        }
    }

    pub fn source(&self) -> &RecordingSource {
        &self.source
    }

    /// Reads the colors with this matrix. Without one, the tag or the rule decides.
    pub fn with_matrix(mut self, matrix: Option<ColorMatrix>) -> Self {
        self.source.matrix = matrix;
        self
    }

    /// What Liris assumed, if neither the file nor the user says the color matrix.
    pub fn matrix_warning(&self) -> Option<String> {
        (self.untagged && self.source.matrix.is_none()).then(|| self.source.matrix_warning())
    }
}

/// Each edit requires the expected project revision.
pub enum RecordingEdit {
    Attach(PreparedRecording),
    Relink(PreparedRecording),
    /// Links the file under its ID, new or in place of the recording there.
    Replace(PreparedRecording),
    Remove(String),
    /// Without a matrix, the tag of the file or the rule decides.
    SetMatrix {
        id: String,
        matrix: Option<ColorMatrix>,
    },
    SetTranscript {
        id: String,
        transcript: transcript::Transcript,
        replace: bool,
    },
    RemoveTranscript(String),
    SetTranscriptSpeaker {
        id: String,
        speaker: String,
        name: Option<String>,
    },
    CorrectTranscriptSegment {
        id: String,
        correction: transcript::SegmentCorrection,
    },
    CorrectTranscriptWord {
        id: String,
        word: transcript::WordId,
        text: String,
        segment_text: Option<String>,
    },
}

impl RecordingSource {
    /// Source metadata and transcript availability without duplicating its text.
    pub fn summary(&self) -> serde_json::Value {
        let mut source = self.clone();
        source.transcript = None;
        source.speaker_aliases.clear();
        let mut summary = serde_json::json!(source);
        if let Some(transcript) = &self.transcript {
            summary["transcript"] = serde_json::json!({
                "segments": transcript.segments().len(),
                "language": transcript.language(),
            });
        }
        summary
    }

    /// The first part of each FFmpeg filter that reads the pictures: the matrix that the
    /// user chose. FFmpeg itself reads a tag, and takes BT.601 if there is none.
    pub(crate) fn matrix_filter(&self) -> String {
        self.matrix.map_or_else(String::new, |matrix| {
            format!("setparams=colorspace={},", matrix.tag())
        })
    }

    pub(crate) fn matrix_warning(&self) -> String {
        format!(
            "Recording {:?} ({}) has no tag for its color matrix. Liris reads it as bt601. If its colors are wrong, change this with \"matrix\":\"bt709\" in the plan, or with set-recording-matrix",
            self.id, self.path
        )
    }

    fn validate_identity(&self) -> Result<(), String> {
        root::parts(&self.path, false)?;
        if !root::movie_path(&self.path)
            || self.byte_length == 0
            || self.sha256.len() != 64
            || !self
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err("Invalid recording file identity".into());
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), String> {
        self.validate_media()?;
        self.slate.validate()?;
        if let Some(transcript) = &self.transcript {
            transcript.require_source(self)?;
        }
        self.validate_speaker_aliases()
    }

    fn validate_media(&self) -> Result<(), String> {
        self.validate_identity()?;
        validate_id(&self.id)?;
        let positive = |ratio: RecordingRational| ratio.numerator > 0 && ratio.denominator > 0;
        if self.duration_us == 0
            || self.width == 0
            || self.height == 0
            || !(-180..=180).contains(&self.rotation)
            || !positive(self.time_base)
            || !positive(self.fps)
            || self.audio.as_ref().is_some_and(|audio| {
                audio.sample_rate == 0
                    || audio.channels == 0
                    || audio.stream_index == self.video_stream_index
            })
        {
            return Err("Invalid recording metadata".into());
        }
        Ok(())
    }
}

fn validate_id(id: &str) -> Result<(), String> {
    if id.len() > 128 || !crate::valid_layer_id(id) {
        return Err("Invalid recording ID".into());
    }
    Ok(())
}

pub(crate) fn validate(sources: &[RecordingSource]) -> Result<(), String> {
    if sources.len() > MAX_RECORDINGS {
        return Err(format!(
            "A project can hold up to {MAX_RECORDINGS} linked recordings"
        ));
    }
    let mut ids = HashSet::new();
    let mut paths = HashSet::new();
    let mut transcript_bytes = 0;
    for source in sources {
        source.validate()?;
        if !ids.insert(&source.id) || !paths.insert(&source.path) {
            return Err("Linked recording IDs and paths must be unique".into());
        }
        if let Some(transcript) = &source.transcript {
            transcript_bytes += transcript.encoded_len();
        }
    }
    if transcript_bytes > 8 * 1024 * 1024 {
        return Err("A project can hold up to 8 MiB of current recording transcripts".into());
    }
    Ok(())
}

fn fingerprint(file: &mut File) -> Result<(String, u64), String> {
    fingerprint_cancellable(file, &mut || false)
}

fn fingerprint_cancellable(
    file: &mut File,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<(String, u64), String> {
    let before = file.metadata().map_err(local_error)?;
    file.rewind().map_err(local_error)?;
    let mut data = (&mut *file).take(before.len());
    let mut digest = Sha256::new();
    let mut buffer = vec![0; 256 * 1024];
    loop {
        if cancelled() {
            return Err("Recording verification cancelled".into());
        }
        let count = data.read(&mut buffer).map_err(local_error)?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    if data.limit() != 0 || !root::same_file(&before, &file.metadata().map_err(local_error)?) {
        return Err("Recording changed while it was being read".into());
    }
    file.rewind().map_err(local_error)?;
    Ok((format!("{:x}", digest.finalize()), before.len()))
}

fn local_error(error: std::io::Error) -> String {
    format!("Recording I/O error: {error}")
}

impl RecordingRoot {
    /// Collects metadata and a stable ID for a newly attached recording.
    pub fn prepare(&self, path: &str) -> Result<PreparedRecording, String> {
        self.probe_colors(path)
    }

    /// Prepares a recording with a caller-supplied stable project ID.
    pub fn prepare_with_id(&self, path: &str, id: &str) -> Result<PreparedRecording, String> {
        validate_id(id)?;
        let mut prepared = self.probe_colors(path)?;
        prepared.source.id = id.to_owned();
        Ok(prepared)
    }

    /// Collects metadata and fingerprints the selected file in bounded memory.
    pub fn probe(&self, path: &str) -> Result<RecordingSource, String> {
        self.probe_colors(path).map(|prepared| prepared.source)
    }

    fn probe_colors(&self, path: &str) -> Result<PreparedRecording, String> {
        let mut file = self.open_movie(path).map_err(local_error)?;
        let before = file.metadata().map_err(local_error)?;
        container::check(&mut file)?;
        let (sha256, byte_length) = fingerprint(&mut file)?;
        let metadata = crate::CodecTools::discover()?.probe_recording(&file)?;
        if !root::same_file(&before, &file.metadata().map_err(local_error)?) {
            return Err("Recording changed while it was being probed".into());
        }
        let source = RecordingSource {
            id: format!("recording-{}", uuid::Uuid::new_v4().simple()),
            path: path.to_owned(),
            sha256,
            byte_length,
            duration_us: metadata.duration_us,
            width: metadata.width,
            height: metadata.height,
            rotation: metadata.rotation,
            time_base: metadata.time_base,
            fps: metadata.fps,
            video_stream_index: metadata.video_stream_index,
            matrix: None,
            audio: metadata.audio,
            transcript: None,
            speaker_aliases: Default::default(),
            slate: slate::Slate::default(),
        };
        source.validate()?;
        Ok(PreparedRecording {
            source,
            untagged: metadata.color.no_matrix(),
        })
    }

    /// Checks saved file identity under the selected root, without probing or decoding.
    pub fn status(&self, source: &RecordingSource) -> RecordingStatus {
        self.status_at(source, &source.path)
    }

    fn status_at(&self, source: &RecordingSource, path: &str) -> RecordingStatus {
        if source.validate_identity().is_err() {
            return RecordingStatus::Unsafe;
        }
        match self.open_movie(path) {
            Ok(mut file) => match file.metadata() {
                Ok(metadata) if metadata.len() != source.byte_length => RecordingStatus::Changed,
                Ok(_) => match fingerprint(&mut file) {
                    Ok((hash, size)) if hash == source.sha256 && size == source.byte_length => {
                        RecordingStatus::Available
                    }
                    Ok(_) => RecordingStatus::Changed,
                    Err(_) => RecordingStatus::Unsafe,
                },
                Err(_) => RecordingStatus::Unsafe,
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => RecordingStatus::Missing,
            Err(_) => RecordingStatus::Unsafe,
        }
    }

    /// Compares a candidate with the exact saved bytes. The project is unchanged.
    pub fn preview_relink(&self, source: &RecordingSource, path: &str) -> RecordingRelink {
        let status = self.status_at(source, path);
        RecordingRelink {
            id: source.id.clone(),
            current_path: source.path.clone(),
            candidate_path: path.to_owned(),
            status,
            can_relink: status == RecordingStatus::Available && path != source.path,
        }
    }

    /// Prepares a move of the saved link without assigning a new recording identity.
    pub fn prepare_relink(
        &self,
        source: &RecordingSource,
        path: &str,
    ) -> Result<PreparedRecording, String> {
        if !self.preview_relink(source, path).can_relink {
            return Err("Relink requires a different path to the identical recording".into());
        }
        let mut replacement = source.clone();
        replacement.path = path.to_owned();
        Ok(PreparedRecording::known(replacement))
    }

    fn missing(&self, source: &RecordingSource) -> String {
        format!(
            "Recording {:?} ({}) is not in {}. Give its folder with --media-root DIR or LIRIS_MEDIA_ROOT",
            source.id,
            source.path,
            self.selected().display()
        )
    }

    /// Verifies the file and returns the same seekable handle, rewound and ready to read.
    pub fn open_verified(&self, source: &RecordingSource) -> Result<File, String> {
        source.validate()?;
        self.open_verified_with_stamp(source, || false)
            .map(|(file, _)| file)
    }

    pub(crate) fn open_verified_with_stamp(
        &self,
        source: &RecordingSource,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<(File, std::fs::Metadata), String> {
        source.validate_media()?;
        let mut file = self.open_movie(&source.path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                self.missing(source)
            } else {
                local_error(error)
            }
        })?;
        let before = file.metadata().map_err(local_error)?;
        if before.len() != source.byte_length {
            return Err("Linked recording has changed".into());
        }
        let (hash, length) = fingerprint_cancellable(&mut file, &mut cancelled)?;
        if hash != source.sha256 || length != source.byte_length {
            return Err("Linked recording has changed".into());
        }
        container::check(&mut file)?;
        if !root::same_file(&before, &file.metadata().map_err(local_error)?) {
            return Err("Linked recording changed while it was being verified".into());
        }
        Ok((file, before))
    }

    /// Opens the file of a link, and compares only its length.
    pub(crate) fn open_linked(&self, source: &RecordingSource) -> Result<File, String> {
        let mut file = self.open_movie(&source.path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                self.missing(source)
            } else {
                local_error(error)
            }
        })?;
        if file.metadata().map_err(local_error)?.len() != source.byte_length {
            return Err("Linked recording has changed".into());
        }
        container::check(&mut file)?;
        Ok(file)
    }

    /// Opens a verified recording one more time, for another thread. `identity`
    /// is the one from the verification.
    pub(crate) fn open_again(
        &self,
        source: &RecordingSource,
        identity: &std::fs::Metadata,
    ) -> Result<File, String> {
        let file = self.open_movie(&source.path).map_err(local_error)?;
        if !root::same_file(identity, &file.metadata().map_err(local_error)?) {
            return Err("Linked recording has changed".into());
        }
        Ok(file)
    }
}

impl crate::Document {
    /// The folder of the recordings, relative to the project file.
    pub fn media_root(&self) -> Option<&str> {
        self.media_root.as_deref()
    }

    /// Saved metadata. This method never opens media files.
    pub fn recordings(&self) -> &[RecordingSource] {
        &self.recordings
    }

    /// Removes the links that no layer shows, and the words of the others.
    pub(crate) fn keep_shown_recordings(&mut self) {
        let shown = self.shown_recordings();
        let kept = self
            .recordings
            .iter()
            .filter(|source| shown.contains(source.id.as_str()))
            .map(|source| RecordingSource {
                transcript: None,
                speaker_aliases: BTreeMap::new(),
                slate: slate::Slate::default(),
                ..source.clone()
            })
            .collect();
        self.recordings = kept;
    }

    pub fn recording(&self, id: &str) -> Result<&RecordingSource, String> {
        self.recordings
            .iter()
            .find(|source| source.id == id)
            .ok_or_else(|| format!("Unknown recording {id}"))
    }

    /// Validates the same recording edit used at commit on a private snapshot.
    pub fn preview_transcript_segment_correction(
        &self,
        id: &str,
        correction: transcript::SegmentCorrection,
    ) -> Result<Self, String> {
        let mut candidate = self.clone();
        candidate.edit_recording(RecordingEdit::CorrectTranscriptSegment {
            id: id.into(),
            correction,
        })?;
        Ok(candidate)
    }

    pub(crate) fn edit_recording(&mut self, edit: RecordingEdit) -> Result<(), String> {
        let mut sources = self.recordings.to_vec();
        match edit {
            RecordingEdit::Attach(PreparedRecording { source, .. }) => sources.push(source),
            RecordingEdit::Replace(PreparedRecording { mut source, .. }) => {
                match sources.iter_mut().find(|current| current.id == source.id) {
                    // A transcript belongs to the bytes of its recording.
                    Some(current) => {
                        if current.sha256 == source.sha256 {
                            source.transcript = current.transcript.take();
                            source.speaker_aliases = std::mem::take(&mut current.speaker_aliases);
                        }
                        source.slate = std::mem::take(&mut current.slate);
                        *current = source;
                    }
                    None => sources.push(source),
                }
            }
            RecordingEdit::Relink(PreparedRecording { source, .. }) => {
                let current = sources
                    .iter_mut()
                    .find(|current| current.id == source.id)
                    .ok_or_else(|| format!("Unknown recording {}", source.id))?;
                let mut expected = current.clone();
                expected.path.clone_from(&source.path);
                if expected != source || current.path == source.path {
                    return Err("Relink must preserve the saved recording identity".into());
                }
                *current = source;
            }
            RecordingEdit::SetMatrix { id, matrix } => {
                sources
                    .iter_mut()
                    .find(|source| source.id == id)
                    .ok_or_else(|| format!("Unknown recording {id}"))?
                    .matrix = matrix;
            }
            RecordingEdit::Remove(id) => {
                if self.episode_references_recording(&id) {
                    return Err(format!(
                        "Recording {id:?} is used by an episode draft or program"
                    ));
                }
                if let Some(layer) = self.uses_recording(&id) {
                    return Err(format!(
                        "Recording {id:?} is used by footage layer {layer:?}. Delete the layer first"
                    ));
                }
                let index = sources
                    .iter()
                    .position(|source| source.id == id)
                    .ok_or_else(|| format!("Unknown recording {id}"))?;
                if sources[index].transcript.is_some() {
                    return Err("Remove the recording transcript before removing its link".into());
                }
                sources.remove(index);
            }
            RecordingEdit::SetTranscript {
                id,
                transcript,
                replace,
            } => {
                let source = sources
                    .iter_mut()
                    .find(|source| source.id == id)
                    .ok_or_else(|| format!("Unknown recording {id}"))?;
                transcript.require_source(source)?;
                if source.transcript.is_some() && !replace {
                    return Err(
                        "A transcript already exists. Confirm replacement to continue".into(),
                    );
                }
                source.transcript = Some(transcript);
                source.speaker_aliases.clear();
            }
            RecordingEdit::RemoveTranscript(id) => {
                let source = sources
                    .iter_mut()
                    .find(|source| source.id == id)
                    .ok_or_else(|| format!("Unknown recording {id}"))?;
                source
                    .transcript
                    .take()
                    .ok_or("This recording has no transcript")?;
                source.speaker_aliases.clear();
            }
            RecordingEdit::SetTranscriptSpeaker { id, speaker, name } => {
                let source = sources
                    .iter_mut()
                    .find(|source| source.id == id)
                    .ok_or_else(|| format!("Unknown recording {id}"))?;
                source.set_speaker_name(speaker, name)?;
            }
            RecordingEdit::CorrectTranscriptSegment { id, correction } => {
                let source = sources
                    .iter_mut()
                    .find(|current| current.id == id)
                    .ok_or_else(|| format!("Unknown recording {id}"))?;
                let original = source
                    .transcript
                    .as_ref()
                    .ok_or("This recording has no transcript")?;
                source.transcript = Some(original.correct_segment(correction)?);
            }
            RecordingEdit::CorrectTranscriptWord {
                id,
                word,
                text,
                segment_text,
            } => {
                let source = sources
                    .iter_mut()
                    .find(|source| source.id == id)
                    .ok_or_else(|| format!("Unknown recording {id}"))?;
                let original = source
                    .transcript
                    .as_ref()
                    .ok_or("This recording has no transcript")?;
                source.transcript = Some(original.correct_word(word, text, segment_text)?);
            }
        }
        validate(&sources)?;
        self.recordings = sources.into();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
