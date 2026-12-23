//! Explicit synchronization through a user-selected local directory.

use std::{
    fmt,
    fs::{self, File, Metadata},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{
    Document, EncodedProject, HISTORY, MAX_FILE_BYTES, ProjectError, ProjectFile,
    SequenceDirectory, Snapshot, StoredProject, StoredProjectData, same_sequence_entry, store,
};
use crate::raster::{digest, valid_digest};

const NAMESPACE: &str = "liris-sync-v1";
const HEAD_BYTES: u64 = 4096;
const EMPTY: &str = "empty";

/// An explicitly configured local folder. Projects never supply this path.
pub struct SyncFolder {
    path: PathBuf,
    identity: Metadata,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct SyncMark {
    channel: String,
    lineage: String,
    generation: u64,
    head: String,
    content: String,
    recorded_at: u64,
}

impl SyncMark {
    pub(super) fn validate(&self, revision: u64) -> Result<(), ProjectError> {
        if !valid_channel(&self.channel)
            || !valid_lineage(&self.lineage)
            || self.generation == 0
            || !valid_digest(&self.head)
            || !valid_digest(&self.content)
            || self.recorded_at == 0
            || self.recorded_at > revision
        {
            return Err(ProjectError::InvalidDocument(
                "invalid saved sync checkpoint".into(),
            ));
        }
        Ok(())
    }
}

/// State of a project compared with one shared channel.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum SyncState {
    Empty,
    Matched,
    LocalOnly,
    SharedOnly,
    BothChanged,
    Unpaired,
}

/// Explicit conflict resolution chosen after comparison.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum SyncResolution {
    KeepLocal,
    UseShared,
}

/// Required write guards from the same comparison.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyncGuard {
    pub if_revision: u64,
    pub if_head: String,
    #[serde(default)]
    pub resolve: Option<SyncResolution>,
    #[serde(default)]
    pub allow_history: bool,
}

#[derive(Clone, Serialize)]
pub struct SyncHead {
    pub token: String,
    pub lineage: String,
    pub generation: u64,
    pub snapshot: String,
    pub content: String,
    pub undo_entries: usize,
    pub redo_entries: usize,
}

#[derive(Serialize)]
pub struct SyncComparison {
    pub channel: String,
    pub revision: u64,
    pub local_content: String,
    pub local_undo_entries: usize,
    pub local_redo_entries: usize,
    pub state: SyncState,
    pub paired: bool,
    pub checkpoint_current: bool,
    pub recorded_channel: Option<String>,
    pub head: Option<SyncHead>,
}

#[derive(Serialize)]
pub struct SyncResult {
    pub comparison: SyncComparison,
    pub published: bool,
    pub pulled: bool,
    pub checkpoint_saved: bool,
    pub cleared_redo: usize,
    pub compacted_oldest: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<&'static str>,
}

#[derive(Debug)]
pub enum SyncError {
    Project(ProjectError),
    Invalid(&'static str),
    Corrupt(&'static str),
    SharedIo(io::ErrorKind),
    HeadConflict { current_head: String },
    RequiresResolution(SyncState),
}

impl fmt::Display for SyncError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Project(error) => error.fmt(out),
            Self::Invalid(message) | Self::Corrupt(message) => out.write_str(message),
            Self::SharedIo(kind) => write!(out, "Cannot access the shared folder ({kind})"),
            Self::HeadConflict { current_head } => {
                write!(out, "Shared head changed to {current_head}. Compare again.")
            }
            Self::RequiresResolution(state) => {
                let message = match state {
                    SyncState::BothChanged => "Both copies changed",
                    SyncState::Unpaired => "The copies have no common checkpoint",
                    SyncState::SharedOnly => "The shared copy has edits",
                    SyncState::LocalOnly => "The local copy has edits",
                    _ => "The copies need review",
                };
                write!(
                    out,
                    "{message}. Compare and explicitly choose which copy to keep."
                )
            }
        }
    }
}

impl std::error::Error for SyncError {}

impl From<ProjectError> for SyncError {
    fn from(error: ProjectError) -> Self {
        Self::Project(error)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct HeadRecord {
    version: u32,
    lineage: String,
    generation: u64,
    previous: Option<String>,
    snapshot: String,
    content: String,
}

struct Remote {
    head: SyncHead,
    previous: Option<String>,
    project: StoredProject,
}

struct Channel {
    guard: PathBuf,
    base: PathBuf,
    head: PathBuf,
    snapshots: PathBuf,
}

impl SyncFolder {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, SyncError> {
        let path = path.as_ref();
        if !crate::local_path::is_local_directory_path(path)
            || (path.to_string_lossy().starts_with('\\') && !path.is_absolute())
        {
            return Err(SyncError::Invalid("Choose a local sync directory"));
        }
        let path = fs::canonicalize(absolute_directory(path)?).map_err(io_error)?;
        let identity = directory(&path)?.ok_or(SyncError::Invalid(
            "Choose an existing local directory for synchronization",
        ))?;
        Ok(Self { path, identity })
    }

    pub fn compare(&self, file: &ProjectFile, channel: &str) -> Result<SyncComparison, SyncError> {
        let file = ProjectFile::new(project_path(file, &self.path)?);
        let channel_path = self.channel(channel)?;
        let local = file.load()?;
        let remote = channel_path.read()?;
        comparison(channel, &local, remote.as_ref())
    }

    pub fn publish(
        &self,
        file: &ProjectFile,
        channel: &str,
        guard: SyncGuard,
    ) -> Result<SyncResult, SyncError> {
        self.change(file, channel, &guard, true)
    }

    pub fn pull(
        &self,
        file: &ProjectFile,
        channel: &str,
        guard: SyncGuard,
    ) -> Result<SyncResult, SyncError> {
        self.change(file, channel, &guard, false)
    }

    fn channel(&self, channel: &str) -> Result<Channel, SyncError> {
        if !valid_channel(channel) {
            return Err(SyncError::Invalid(
                "Use a channel of 1–48 lowercase letters, digits, hyphens or underscores starting with a letter",
            ));
        }
        if !directory(&self.path)?.is_some_and(|entry| same_sequence_entry(&entry, &self.identity))
        {
            return Err(SyncError::Invalid("The configured sync folder changed"));
        }
        let namespace = self.path.join(NAMESPACE);
        directory(&namespace)?;
        let base = namespace.join(channel);
        Ok(Channel {
            guard: namespace.join(format!("{channel}.guard")),
            head: base.join("head.json"),
            snapshots: base.join("snapshots"),
            base,
        })
    }

    fn change(
        &self,
        file: &ProjectFile,
        channel: &str,
        guard: &SyncGuard,
        publish: bool,
    ) -> Result<SyncResult, SyncError> {
        if guard.if_head != EMPTY && !valid_digest(&guard.if_head) {
            return Err(SyncError::Invalid(
                "Expected a reviewed head token or empty",
            ));
        }
        let path = project_path(file, &self.path)?;
        let file = ProjectFile::new(path);
        let location = self.channel(channel)?;
        // A failed guard must leave an uninitialized shared directory untouched.
        let tentative = comparison(channel, &file.load()?, location.read()?.as_ref())?;
        authorize_change(&tentative, guard, publish)?;
        if tentative.state == SyncState::Empty {
            ensure_directory(
                location
                    .guard
                    .parent()
                    .expect("validated channel directory"),
            )?;
        }

        // All writers acquire the channel and then exactly one local project.
        let _shared_lock = ProjectFile::new(&location.guard)
            .lock()
            .map_err(shared_error)?;
        let _project_lock = file.lock()?;
        self.channel(channel)?;
        let mut local = file.load()?;
        let remote = location.read()?;
        let before = comparison(channel, &local, remote.as_ref())?;
        authorize_change(&before, guard, publish)?;
        if publish && before.state != SyncState::Matched {
            return publish_content(&file, channel, &location, local, remote.as_ref(), before);
        }

        let remote = remote.ok_or(SyncError::Corrupt("This channel has no shared head"))?;
        let pulled = before.local_content != remote.head.content;
        let already_checked = local
            .sync
            .as_ref()
            .is_some_and(|mark| mark.channel == channel && mark.head == remote.head.token);
        if !pulled && already_checked {
            return Ok(SyncResult::new(before));
        }

        let next = next_revision(&mut local)?;
        let cleared_redo = if pulled { local.future.len() } else { 0 };
        let expected_past = if pulled {
            (local.past.len() + 1).min(HISTORY)
        } else {
            local.past.len()
        };
        let compacted_oldest = usize::from(pulled && local.past.len() == HISTORY);
        if pulled {
            local.commit_document(remote.project.document, next);
        }
        local.revision = next;
        local.sync = Some(mark(channel, &remote.head, next));
        let encoded = encode_without_history_loss(&mut local, expected_past)?;
        file.publish(&encoded, true)?;
        Ok(SyncResult {
            pulled,
            checkpoint_saved: true,
            cleared_redo,
            compacted_oldest,
            ..SyncResult::new(matched(channel, &local, remote.head))
        })
    }
}

impl Channel {
    fn read(&self) -> Result<Option<Remote>, SyncError> {
        if directory(&self.base)?.is_none() {
            return Ok(None);
        }
        let Some(head_bytes) = read_regular(&self.head, HEAD_BYTES)? else {
            return Err(SyncError::Corrupt(
                "The shared head is missing. Retained snapshots were left untouched.",
            ));
        };
        let record: HeadRecord = serde_json::from_slice(&head_bytes)
            .map_err(|_| SyncError::Corrupt("The shared head is invalid"))?;
        if !record.valid() {
            return Err(SyncError::Corrupt("The shared head is invalid"));
        }
        if directory(&self.snapshots)?.is_none() {
            return Err(SyncError::Corrupt(
                "The shared snapshot directory is missing",
            ));
        }
        let bytes = read_regular(&self.snapshot_path(&record.snapshot), MAX_FILE_BYTES)?.ok_or(
            SyncError::Corrupt("The reviewed shared snapshot is missing"),
        )?;
        if digest(&bytes) != record.snapshot {
            return Err(SyncError::Corrupt(
                "The shared snapshot digest does not match",
            ));
        }
        let project = open_shared_snapshot(&bytes)?;
        if content(&project.document)? != record.content {
            return Err(SyncError::Corrupt(
                "The shared content digest does not match",
            ));
        }
        Ok(Some(Remote {
            head: record.view(digest(&head_bytes), &project),
            previous: record.previous,
            project,
        }))
    }

    fn write(
        &self,
        head: &SyncHead,
        head_bytes: &[u8],
        snapshot: &[u8],
        replace: bool,
    ) -> Result<(), SyncError> {
        if !replace {
            // Make the first head and its snapshot visible as one directory entry.
            let staging_path = self
                .base
                .with_file_name(format!(".initial-{}", Uuid::new_v4()));
            let mut staging = SequenceDirectory::create(&staging_path).map_err(shared_error)?;
            let snapshots_path = staging_path.join("snapshots");
            let mut snapshots = SequenceDirectory::create(&snapshots_path).map_err(shared_error)?;
            snapshots
                .write_output(&format!("{}.json", head.snapshot), snapshot)
                .map_err(shared_error)?;
            staging
                .write_output("head.json", head_bytes)
                .map_err(shared_error)?;
            if directory(&self.base)?.is_some() || !staging.is_current() || !snapshots.is_current()
            {
                return Err(SyncError::Invalid(
                    "The channel changed during publication. Compare again.",
                ));
            }
            fs::rename(&staging_path, &self.base).map_err(io_error)?;
            snapshots.completed = true;
            staging.completed = true;
            return Ok(());
        }
        let path = self.snapshot_path(&head.snapshot);
        if let Some(existing) = read_regular(&path, MAX_FILE_BYTES)? {
            if existing != snapshot {
                return Err(SyncError::Corrupt(
                    "An immutable shared snapshot differs from its digest",
                ));
            }
        } else {
            store(&path, snapshot, false).map_err(shared_error)?;
        }
        store(&self.head, head_bytes, true).map_err(shared_error)
    }

    fn snapshot_path(&self, digest: &str) -> PathBuf {
        self.snapshots.join(format!("{digest}.json"))
    }
}

impl HeadRecord {
    fn valid(&self) -> bool {
        self.version == 1
            && valid_lineage(&self.lineage)
            && self.generation > 0
            && (self.generation == 1) == self.previous.is_none()
            && self.previous.as_deref().is_none_or(valid_digest)
            && valid_digest(&self.snapshot)
            && valid_digest(&self.content)
    }

    fn view(&self, token: String, project: &StoredProject) -> SyncHead {
        SyncHead {
            token,
            lineage: self.lineage.clone(),
            generation: self.generation,
            snapshot: self.snapshot.clone(),
            content: self.content.clone(),
            undo_entries: project.past.len(),
            redo_entries: project.future.len(),
        }
    }
}

fn comparison(
    channel: &str,
    local: &StoredProject,
    remote: Option<&Remote>,
) -> Result<SyncComparison, SyncError> {
    let local_content = content(&local.document)?;
    let saved = local.sync.as_ref().filter(|mark| mark.channel == channel);
    let state = match (saved, remote) {
        (Some(_), None) => {
            return Err(SyncError::Corrupt(
                "No shared head was found for this saved checkpoint. Check the configured folder.",
            ));
        }
        (_, None) => SyncState::Empty,
        (Some(mark), Some(remote)) if mark.lineage == remote.head.lineage => {
            let head = &remote.head;
            if head.generation < mark.generation
                || head.generation == mark.generation && head.token != mark.head
                || head.generation.checked_sub(1) == Some(mark.generation)
                    && remote.previous.as_deref() != Some(mark.head.as_str())
            {
                return Err(SyncError::Corrupt(
                    "The shared head is older than or diverges from the saved checkpoint",
                ));
            }
            if local_content == head.content {
                SyncState::Matched
            } else if local_content == mark.content {
                SyncState::SharedOnly
            } else if head.content == mark.content {
                SyncState::LocalOnly
            } else {
                SyncState::BothChanged
            }
        }
        (None, Some(remote)) if local.sync.is_none() && local_content == remote.head.content => {
            SyncState::Matched
        }
        (_, Some(_)) => SyncState::Unpaired,
    };
    Ok(SyncComparison {
        channel: channel.to_owned(),
        revision: local.revision,
        local_content,
        local_undo_entries: local.past.len(),
        local_redo_entries: local.future.len(),
        state,
        paired: saved
            .zip(remote)
            .is_some_and(|(mark, remote)| mark.lineage == remote.head.lineage),
        checkpoint_current: saved
            .zip(remote)
            .is_some_and(|(mark, remote)| mark.head == remote.head.token),
        recorded_channel: local.sync.as_ref().map(|mark| mark.channel.clone()),
        head: remote.map(|remote| remote.head.clone()),
    })
}

fn authorize_change(
    comparison: &SyncComparison,
    guard: &SyncGuard,
    publish: bool,
) -> Result<(), SyncError> {
    if comparison.revision != guard.if_revision {
        return Err(ProjectError::Conflict {
            current_revision: comparison.revision,
        }
        .into());
    }
    let head = comparison.head.as_ref().map_or(EMPTY, |head| &head.token);
    if guard.if_head != head {
        return Err(SyncError::HeadConflict {
            current_head: head.to_owned(),
        });
    }

    let state = comparison.state;
    if state == SyncState::Empty && !publish {
        return Err(SyncError::Invalid(
            "Publish the first shared copy before pulling",
        ));
    }
    if matches!(
        (publish, guard.resolve),
        (true, Some(SyncResolution::UseShared)) | (false, Some(SyncResolution::KeepLocal))
    ) {
        return Err(SyncError::Invalid(
            "The resolution must match the sync operation",
        ));
    }
    let allowed = if publish {
        matches!(
            state,
            SyncState::Empty | SyncState::LocalOnly | SyncState::Matched
        ) || guard.resolve == Some(SyncResolution::KeepLocal)
    } else {
        matches!(state, SyncState::SharedOnly | SyncState::Matched)
            || guard.resolve == Some(SyncResolution::UseShared)
    };
    if !allowed {
        return Err(SyncError::RequiresResolution(state));
    }
    if publish && state != SyncState::Matched && !guard.allow_history {
        return Err(SyncError::Invalid(
            "Publishing shares current artwork, Undo/Redo history and their embedded assets. Named versions, checkpoints and revision comments stay local. Explicit approval is required.",
        ));
    }
    Ok(())
}

fn publish_content(
    file: &ProjectFile,
    channel: &str,
    location: &Channel,
    mut local: StoredProject,
    remote: Option<&Remote>,
    before: SyncComparison,
) -> Result<SyncResult, SyncError> {
    let generation = match remote {
        None => 1,
        Some(remote) => remote
            .head
            .generation
            .checked_add(1)
            .ok_or(SyncError::Invalid("The shared generation is exhausted"))?,
    };
    let snapshot = checked_shared_bytes(&mut local)?;
    let record = HeadRecord {
        version: 1,
        lineage: remote.map_or_else(
            || Uuid::new_v4().to_string(),
            |remote| remote.head.lineage.clone(),
        ),
        generation,
        previous: remote.map(|remote| remote.head.token.clone()),
        snapshot: digest(&snapshot),
        content: before.local_content.clone(),
    };
    let head_bytes = serde_json::to_vec(&record).map_err(ProjectError::InvalidProject)?;
    let head = record.view(digest(&head_bytes), &local);
    let paired = local
        .sync
        .as_ref()
        .is_some_and(|mark| mark.channel == channel && mark.lineage == head.lineage);
    let failure_state = if paired || local.sync.is_none() {
        SyncState::Matched
    } else {
        SyncState::Unpaired
    };
    let next = next_revision(&mut local)?;
    local.revision = next;
    local.sync = Some(mark(channel, &head, local.revision));
    let past = local.past.len();
    let local_bytes = encode_without_history_loss(&mut local, past)?;
    location.write(&head, &head_bytes, &snapshot, remote.is_some())?;

    if file.publish(&local_bytes, true).is_err() {
        return Ok(SyncResult {
            published: true,
            warning: Some(
                "The shared snapshot was published. The local checkpoint could not be saved. Compare again before attaching the matching copy.",
            ),
            checkpoint_saved: false,
            ..SyncResult::new(SyncComparison {
                head: Some(head),
                state: failure_state,
                paired,
                checkpoint_current: false,
                ..before
            })
        });
    }
    Ok(SyncResult {
        published: true,
        checkpoint_saved: true,
        ..SyncResult::new(matched(channel, &local, head))
    })
}

fn open_shared_snapshot(bytes: &[u8]) -> Result<StoredProject, SyncError> {
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(ProjectError::InputTooLarge.into());
    }
    let data: StoredProjectData = serde_json::from_slice(bytes)
        .map_err(|_| SyncError::Corrupt("The shared snapshot is invalid"))?;
    if data.sync.is_some()
        || data.handoff.is_some()
        || !data.versions.is_empty()
        || data
            .review
            .as_ref()
            .is_some_and(|review| !review.comments.is_empty())
    {
        return Err(SyncError::Corrupt(
            "The shared snapshot contains local project metadata",
        ));
    }
    let project = data
        .load()
        .map_err(|_| SyncError::Corrupt("The shared snapshot is invalid"))?;
    if project.collect_smart_assets().contains_local_sync_data() {
        return Err(SyncError::Corrupt(
            "A shared Smart Object contains a local checkpoint, handoff note, revision comment or named version",
        ));
    }
    Ok(project)
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SharedSnapshotInfo {
    pub digest: String,
    pub artwork: String,
    pub source_revision: u64,
    pub undo_entries: usize,
    pub redo_entries: usize,
}

pub fn inspect_shared_snapshot(bytes: &[u8]) -> Result<SharedSnapshotInfo, SyncError> {
    let project = open_shared_snapshot(bytes)?;
    if project.past.len() > HISTORY || project.future.len() > HISTORY {
        return Err(SyncError::Invalid(
            "The shared snapshot exceeds the native history limit",
        ));
    }
    Ok(SharedSnapshotInfo {
        digest: digest(bytes),
        artwork: content(&project.document)?,
        source_revision: project.revision,
        undo_entries: project.past.len(),
        redo_entries: project.future.len(),
    })
}

impl Snapshot {
    pub fn shared_artwork_digest(&self) -> Result<String, ProjectError> {
        content(&self.document)
    }
}

impl ProjectFile {
    pub fn export_shared_snapshot(&self, if_revision: u64) -> Result<Vec<u8>, SyncError> {
        let mut local = self.load()?;
        if local.revision != if_revision {
            return Err(ProjectError::Conflict {
                current_revision: local.revision,
            }
            .into());
        }
        checked_shared_bytes(&mut local)
    }

    pub fn checkout_shared_snapshot(&self, bytes: &[u8]) -> Result<Snapshot, SyncError> {
        let project = open_shared_snapshot(bytes)?;
        let _lock = self.lock()?;
        self.check_new_destination()?;
        store(&self.path, bytes, false)?;
        Ok(project.into_snapshot())
    }
}

fn checked_shared_bytes(local: &mut StoredProject) -> Result<Vec<u8>, SyncError> {
    let versions = std::mem::take(&mut local.versions);
    let result = if local.collect_smart_assets().contains_local_sync_data() {
        Err(SyncError::Invalid(
            "An embedded Smart Object contains a local checkpoint, handoff note, revision comment or named version",
        ))
    } else {
        shared_bytes(local)
            .map_err(SyncError::from)
            .and_then(|bytes| {
                if bytes.len() as u64 > MAX_FILE_BYTES {
                    Err(ProjectError::OutputTooLarge.into())
                } else {
                    Ok(bytes)
                }
            })
    };
    local.versions = versions;
    result
}

fn shared_bytes(local: &mut StoredProject) -> Result<Vec<u8>, ProjectError> {
    let sync = local.sync.take();
    let handoff = local.handoff.take();
    let comments = local
        .review
        .as_mut()
        .map(|review| std::mem::take(&mut review.comments));
    let bytes = serde_json::to_vec(local).map_err(ProjectError::InvalidProject);
    local.sync = sync;
    local.handoff = handoff;
    if let Some(comments) = comments
        && let Some(review) = &mut local.review
    {
        review.comments = comments;
    }
    bytes
}

fn next_revision(local: &mut StoredProject) -> Result<u64, ProjectError> {
    let next = local
        .revision
        .checked_add(1)
        .ok_or(ProjectError::RevisionOverflow)?;
    // Pin the saved content ID before moving the optimistic write counter.
    local.review_mut();
    Ok(next)
}

fn encode_without_history_loss(
    local: &mut StoredProject,
    expected_past: usize,
) -> Result<EncodedProject, SyncError> {
    let future = local.future.len();
    let encoded = local.encode_file(MAX_FILE_BYTES as usize)?;
    if local.past.len() < expected_past || local.future.len() != future {
        return Err(SyncError::Invalid(
            "Synchronization would exceed the project limit and remove saved history",
        ));
    }
    Ok(encoded)
}

fn mark(channel: &str, head: &SyncHead, revision: u64) -> SyncMark {
    SyncMark {
        channel: channel.to_owned(),
        lineage: head.lineage.clone(),
        generation: head.generation,
        head: head.token.clone(),
        content: head.content.clone(),
        recorded_at: revision,
    }
}

fn matched(channel: &str, local: &StoredProject, head: SyncHead) -> SyncComparison {
    SyncComparison {
        channel: channel.to_owned(),
        revision: local.revision,
        local_content: head.content.clone(),
        local_undo_entries: local.past.len(),
        local_redo_entries: local.future.len(),
        state: SyncState::Matched,
        paired: true,
        checkpoint_current: true,
        recorded_channel: Some(channel.to_owned()),
        head: Some(head),
    }
}

impl SyncResult {
    fn new(comparison: SyncComparison) -> Self {
        Self {
            comparison,
            published: false,
            pulled: false,
            checkpoint_saved: false,
            cleared_redo: 0,
            compacted_oldest: 0,
            warning: None,
        }
    }
}

fn content(document: &Document) -> Result<String, ProjectError> {
    let mut view = document.view(true);
    // Selection is interface state. Identical artwork after Undo stays matched.
    view.selection = None;
    let mut hasher = ContentHasher(Sha256::new());
    serde_json::to_writer(&mut hasher, &view).map_err(ProjectError::InvalidProject)?;
    Ok(format!("{:x}", hasher.0.finalize()))
}

struct ContentHasher(Sha256);

impl Write for ContentHasher {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn valid_channel(channel: &str) -> bool {
    !channel.is_empty()
        && channel.len() <= 48
        && channel.as_bytes()[0].is_ascii_lowercase()
        && channel.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
        })
        && !matches!(
            channel,
            "con"
                | "prn"
                | "aux"
                | "nul"
                | "com1"
                | "com2"
                | "com3"
                | "com4"
                | "com5"
                | "com6"
                | "com7"
                | "com8"
                | "com9"
                | "lpt1"
                | "lpt2"
                | "lpt3"
                | "lpt4"
                | "lpt5"
                | "lpt6"
                | "lpt7"
                | "lpt8"
                | "lpt9"
        )
}

fn valid_lineage(value: &str) -> bool {
    value.len() == 36
        && Uuid::parse_str(value)
            .is_ok_and(|id| id.get_version_num() == 4 && id.to_string() == value)
}

fn absolute_directory(path: &Path) -> Result<PathBuf, SyncError> {
    let path = std::path::absolute(path).map_err(io_error)?;
    #[cfg(windows)]
    if !matches!(
        path.components().next(),
        Some(std::path::Component::Prefix(prefix))
            if matches!(prefix.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_))
    ) {
        return Err(SyncError::Invalid("Choose a directory on a local drive"));
    }
    for ancestor in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        if directory(ancestor)?.is_none() {
            return Err(SyncError::Invalid(
                "Choose an existing local directory for synchronization",
            ));
        }
    }
    Ok(path)
}

fn project_path(file: &ProjectFile, root: &Path) -> Result<PathBuf, SyncError> {
    super::project_metadata(&file.path)?;
    let path = fs::canonicalize(&file.path).map_err(super::storage("open", &file.path))?;
    if path.starts_with(root) {
        return Err(SyncError::Invalid(
            "Keep the editable project outside the shared sync folder",
        ));
    }
    Ok(path)
}

fn directory(path: &Path) -> Result<Option<Metadata>, SyncError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() && !link(&metadata) => Ok(Some(metadata)),
        Ok(_) => Err(SyncError::Invalid(
            "Sync paths must be ordinary directories without symbolic links",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_error(error)),
    }
}

fn ensure_directory(path: &Path) -> Result<(), SyncError> {
    if directory(path)?.is_none() {
        #[cfg(unix)]
        let result = {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(path)
        };
        #[cfg(not(unix))]
        let result = fs::create_dir(path);
        match result {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(io_error(error)),
        }
        directory(path)?.ok_or(SyncError::Invalid("Sync directory changed during setup"))?;
    }
    Ok(())
}

fn link(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        metadata.is_symlink()
    }
}

fn read_regular(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, SyncError> {
    let entry = match fs::symlink_metadata(path) {
        Ok(entry) => entry,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(error)),
    };
    if !entry.is_file() || link(&entry) {
        return Err(SyncError::Invalid(
            "Shared snapshots and heads must be regular files without symbolic links",
        ));
    }
    let file = File::open(path).map_err(io_error)?;
    let opened = file.metadata().map_err(io_error)?;
    if !same_sequence_entry(&opened, &entry) {
        return Err(SyncError::Corrupt(
            "Shared storage changed during comparison. Compare again.",
        ));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() as u64 > limit {
        return Err(SyncError::Corrupt(
            "A shared sync file exceeds its size limit",
        ));
    }
    Ok(Some(bytes))
}

fn io_error(error: io::Error) -> SyncError {
    SyncError::SharedIo(error.kind())
}

fn shared_error(error: ProjectError) -> SyncError {
    match error {
        ProjectError::Storage { source, .. } => io_error(source),
        _ => SyncError::Invalid("The shared head or lock could not be written safely"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_root_accepts_a_canonical_local_directory() {
        let canonical = fs::canonicalize(".").unwrap();
        assert!(SyncFolder::open(&canonical).is_ok(), "{canonical:?}");
        for path in [
            "//host/share",
            r"\\host\share",
            r"\\?\UNC\host\share",
            r"\\.\PhysicalDrive0",
            "https://host/folder",
        ] {
            assert!(matches!(
                SyncFolder::open(path),
                Err(SyncError::Invalid("Choose a local sync directory"))
            ));
        }
    }
}
