//! File-backed projects with optimistic revisions and atomic commits.

use std::{
    collections::VecDeque,
    fmt,
    fs::{self, File, Metadata},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Change, Document};

/// Maximum input or persisted project size, including undo and redo history.
pub const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
const HISTORY: usize = 50;
const FORMAT: u32 = 1;

/// A project path. Creating a handle does not access the filesystem.
pub struct ProjectFile {
    path: PathBuf,
}

/// The current document and its persisted revision.
#[derive(Debug)]
pub struct Snapshot {
    pub revision: u64,
    pub document: Document,
}

impl Snapshot {
    /// Writes an SVG export without replacing an existing file.
    pub fn write_svg(&self, path: &Path) -> Result<usize, ProjectError> {
        let svg = self.document.svg().map_err(ProjectError::InvalidDocument)?;
        store(path, svg.as_bytes(), false)?;
        Ok(svg.len())
    }

    /// Writes a single artboard as SVG without replacing an existing file.
    pub fn write_svg_for_board(&self, path: &Path, id: &str) -> Result<usize, ProjectError> {
        let svg = self
            .document
            .svg_for_board(id)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, svg.as_bytes(), false)?;
        Ok(svg.len())
    }
    /// Writes a raster export without replacing an existing file.
    pub fn write_png(
        &self,
        path: &Path,
        board: Option<&str>,
        scale: u32,
        background: Option<&str>,
    ) -> Result<usize, ProjectError> {
        let png = self
            .document
            .render_png(board, scale, background)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &png, false)?;
        Ok(png.len())
    }
}

/// A validated sequence of edit commands. Targets are resolved against the
/// selection in the locked project revision when the batch is committed.
pub struct EditBatch(Vec<Change>);

impl TryFrom<Vec<Value>> for EditBatch {
    type Error = ProjectError;

    fn try_from(values: Vec<Value>) -> Result<Self, Self::Error> {
        if values.is_empty() {
            return Err(ProjectError::InvalidEdit("Empty batch".into()));
        }
        values
            .into_iter()
            .enumerate()
            .map(|(index, value)| {
                Change::deserialize(value).map_err(|error| {
                    ProjectError::InvalidEdit(format!("change {}: {error}", index + 1))
                })
            })
            .collect::<Result<_, _>>()
            .map(Self)
    }
}

/// A project mutation. A successful mutation advances the revision exactly once.
pub enum ProjectEdit {
    Batch(EditBatch),
    Undo,
    Redo,
}

#[derive(Debug)]
pub enum ProjectError {
    Conflict {
        current_revision: u64,
    },
    AlreadyExists(PathBuf),
    InvalidPath(&'static str),
    Storage {
        action: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    InvalidProject(serde_json::Error),
    UnsupportedFormat,
    InvalidDocument(String),
    InvalidEdit(String),
    NothingToUndo,
    NothingToRedo,
    RevisionOverflow,
    InputTooLarge,
    OutputTooLarge,
}

impl fmt::Display for ProjectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Conflict { current_revision } => {
                write!(
                    f,
                    "Revision conflict. Current revision is {current_revision}"
                )
            }
            Self::AlreadyExists(path) => write!(f, "Project already exists: {}", path.display()),
            Self::Storage {
                action,
                path,
                source,
            } => {
                write!(f, "Cannot {action} {}: {source}", path.display())
            }
            Self::InvalidPath(message) => f.write_str(message),
            Self::InvalidProject(error) => write!(f, "Invalid project: {error}"),
            Self::UnsupportedFormat => f.write_str("Unsupported project version"),
            Self::InvalidDocument(error) | Self::InvalidEdit(error) => f.write_str(error),
            Self::NothingToUndo => f.write_str("Nothing to undo"),
            Self::NothingToRedo => f.write_str("Nothing to redo"),
            Self::RevisionOverflow => f.write_str("Revision overflow"),
            Self::InputTooLarge => f.write_str("Input exceeds 32 MiB"),
            Self::OutputTooLarge => f.write_str("Output exceeds 32 MiB"),
        }
    }
}

impl std::error::Error for ProjectError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Storage { source, .. } => Some(source),
            Self::InvalidProject(error) => Some(error),
            _ => None,
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StoredProject {
    format: u32,
    revision: u64,
    document: Document,
    past: VecDeque<Document>,
    future: VecDeque<Document>,
}

impl ProjectFile {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Reads a complete snapshot while allowing concurrent atomic commits.
    pub fn read(&self) -> Result<Snapshot, ProjectError> {
        self.load().map(StoredProject::into_snapshot)
    }

    /// Checks the destination before preparing input. Creation repeats this
    /// check with the project lock held.
    pub fn check_new_destination(&self) -> Result<(), ProjectError> {
        if project_metadata(&self.path)?.is_some() {
            return Err(ProjectError::AlreadyExists(self.path.clone()));
        }
        Ok(())
    }

    /// Creates a revision-zero project. Returns an error if the destination exists.
    pub fn create(&self, document: Document) -> Result<Snapshot, ProjectError> {
        document.validate().map_err(ProjectError::InvalidDocument)?;
        let mut project = StoredProject {
            format: FORMAT,
            revision: 0,
            document,
            past: VecDeque::new(),
            future: VecDeque::new(),
        };
        let bytes = project.encode(MAX_FILE_BYTES as usize)?;
        let _lock = self.lock()?;
        self.check_new_destination()?;
        match store(&self.path, &bytes, false) {
            Err(ProjectError::Storage {
                action: "write",
                source,
                ..
            }) if source.kind() == io::ErrorKind::AlreadyExists => {
                return Err(ProjectError::AlreadyExists(self.path.clone()));
            }
            result => result?,
        }
        Ok(project.into_snapshot())
    }

    /// Updates the current project under its sibling lock. When supplied,
    /// `expected_revision` must match the persisted revision.
    ///
    /// History keeps up to 50 undo snapshots. If project data exceeds 32 MiB,
    /// it drops the oldest undo snapshots first, then the farthest redo
    /// snapshots, until the current document and remaining history fit.
    pub fn update(
        &self,
        expected_revision: Option<u64>,
        edit: ProjectEdit,
    ) -> Result<Snapshot, ProjectError> {
        self.update_with_limit(expected_revision, edit, MAX_FILE_BYTES as usize)
    }

    fn update_with_limit(
        &self,
        expected_revision: Option<u64>,
        edit: ProjectEdit,
        limit: usize,
    ) -> Result<Snapshot, ProjectError> {
        let _lock = self.lock()?;
        let mut project = self.load()?;
        if expected_revision.is_some_and(|expected| project.revision != expected) {
            return Err(ProjectError::Conflict {
                current_revision: project.revision,
            });
        }
        match edit {
            ProjectEdit::Batch(EditBatch(changes)) => {
                let edited = project
                    .document
                    .edited_changes(changes.into_iter().map(Ok))
                    .map_err(ProjectError::InvalidEdit)?;
                project
                    .past
                    .push_back(std::mem::replace(&mut project.document, edited));
                project.future.clear();
            }
            ProjectEdit::Undo => {
                let previous = project.past.pop_back().ok_or(ProjectError::NothingToUndo)?;
                project
                    .future
                    .push_back(std::mem::replace(&mut project.document, previous));
            }
            ProjectEdit::Redo => {
                let next = project
                    .future
                    .pop_back()
                    .ok_or(ProjectError::NothingToRedo)?;
                project
                    .past
                    .push_back(std::mem::replace(&mut project.document, next));
            }
        }
        project.revision = project
            .revision
            .checked_add(1)
            .ok_or(ProjectError::RevisionOverflow)?;
        project
            .document
            .validate()
            .map_err(ProjectError::InvalidDocument)?;
        let bytes = project.encode(limit)?;
        store(&self.path, &bytes, true)?;
        Ok(project.into_snapshot())
    }

    fn load(&self) -> Result<StoredProject, ProjectError> {
        project_metadata(&self.path)?;
        let file = File::open(&self.path).map_err(storage("open", &self.path))?;
        let mut bytes = Vec::new();
        file.take(MAX_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(storage("read", &self.path))?;
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err(ProjectError::InputTooLarge);
        }
        let project: StoredProject =
            serde_json::from_slice(&bytes).map_err(ProjectError::InvalidProject)?;
        if project.format != FORMAT {
            return Err(ProjectError::UnsupportedFormat);
        }
        Ok(project)
    }

    fn lock(&self) -> Result<File, ProjectError> {
        project_metadata(&self.path)?;
        let path = sibling(&self.path, ".liris-lock")?;
        lock_metadata(&path)?;
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(storage("open lock", &path))?;
        // Check the opened entry before locking it. Cooperating writers never
        // remove this sibling, so replacing the project leaves the lock stable.
        verify_lock_path(&file, &path)?;
        file.lock().map_err(storage("lock", &path))?;
        verify_lock_path(&file, &path)?;
        Ok(file)
    }
}

impl StoredProject {
    fn into_snapshot(self) -> Snapshot {
        Snapshot {
            revision: self.revision,
            document: self.document,
        }
    }

    fn encode(&mut self, limit: usize) -> Result<Vec<u8>, ProjectError> {
        while self.past.len() > HISTORY {
            self.past.pop_front();
        }
        let bytes = serde_json::to_vec(self).map_err(ProjectError::InvalidProject)?;
        let mut size = bytes.len();
        if size <= limit {
            return Ok(bytes);
        }
        drop(bytes);

        // Removing a compact JSON array entry removes its bytes and, when
        // another entry remains, one comma. Preserve the nearest snapshots.
        while size > limit {
            let stack = if self.past.is_empty() {
                &mut self.future
            } else {
                &mut self.past
            };
            let removed = stack.pop_front().ok_or(ProjectError::OutputTooLarge)?;
            let entry = serde_json::to_vec(&removed).map_err(ProjectError::InvalidProject)?;
            size -= entry.len() + usize::from(!stack.is_empty());
        }
        serde_json::to_vec(self).map_err(ProjectError::InvalidProject)
    }
}

fn storage<'a>(
    action: &'static str,
    path: &'a Path,
) -> impl FnOnce(io::Error) -> ProjectError + 'a {
    move |source| ProjectError::Storage {
        action,
        path: path.to_owned(),
        source,
    }
}

fn project_metadata(path: &Path) -> Result<Option<Metadata>, ProjectError> {
    let metadata = optional_metadata(path)?;
    if let Some(entry) = &metadata {
        if entry.is_symlink() {
            return Err(ProjectError::InvalidPath(
                "Open the project directly instead of through a symbolic link",
            ));
        }
        if !entry.is_file() {
            return Err(ProjectError::InvalidPath("Project must be a regular file"));
        }
    }
    Ok(metadata)
}

fn lock_metadata(path: &Path) -> Result<Option<Metadata>, ProjectError> {
    let metadata = optional_metadata(path)?;
    if metadata.as_ref().is_some_and(|entry| !entry.is_file()) {
        return Err(ProjectError::InvalidPath(
            "Project lock must be a regular file",
        ));
    }
    Ok(metadata)
}

fn verify_lock_path(file: &File, path: &Path) -> Result<(), ProjectError> {
    let opened = file.metadata().map_err(storage("inspect lock", path))?;
    let current = lock_metadata(path)?.ok_or(ProjectError::InvalidPath(
        "Project lock changed while opening it",
    ))?;
    if !opened.is_file() || !same_file(&opened, &current) {
        return Err(ProjectError::InvalidPath(
            "Project lock changed while opening it",
        ));
    }
    Ok(())
}

fn optional_metadata(path: &Path) -> Result<Option<Metadata>, ProjectError> {
    match path.symlink_metadata() {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(storage("inspect", path)(error)),
    }
}

#[cfg(unix)]
fn same_file(a: &Metadata, b: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    (a.dev(), a.ino()) == (b.dev(), b.ino())
}

#[cfg(not(unix))]
fn same_file(_: &Metadata, _: &Metadata) -> bool {
    true
}

fn sibling(path: &Path, suffix: &str) -> Result<PathBuf, ProjectError> {
    let mut name = path
        .file_name()
        .ok_or(ProjectError::InvalidPath("Expected a file path"))?
        .to_os_string();
    name.push(suffix);
    Ok(path.with_file_name(name))
}

fn store(path: &Path, bytes: &[u8], replace: bool) -> Result<(), ProjectError> {
    static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);

    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(ProjectError::OutputTooLarge);
    }
    let temp = sibling(
        path,
        &format!(
            ".{}.{}.tmp",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed),
        ),
    )?;
    let mut file = File::create_new(&temp).map_err(storage("create temporary file", &temp))?;
    let status = (|| -> io::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        if replace {
            fs::rename(&temp, path)
        } else {
            fs::hard_link(&temp, path)
        }
    })();
    if !replace || status.is_err() {
        let _ = fs::remove_file(temp);
    }
    status.map_err(storage("write", path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            loop {
                let id = NEXT.fetch_add(1, Ordering::Relaxed);
                let path = std::env::temp_dir()
                    .join(format!("liris-project-{}-{id}", std::process::id(),));
                match fs::create_dir(&path) {
                    Ok(()) => return Self(path),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(error) => panic!("create {}: {error}", path.display()),
                }
            }
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn batch(edits: Vec<Value>) -> ProjectEdit {
        ProjectEdit::Batch(EditBatch::try_from(edits).unwrap())
    }

    #[test]
    fn preserves_recent_history_with_a_small_project_budget() {
        let directory = TestDirectory::new();
        let path = directory.0.join("drawing.json");
        let file = ProjectFile::new(&path);
        let mut document = Document::new(40, 30).unwrap();
        document
            .edit(&[json!({
                "op": "create", "kind": "rectangle", "id": "shape",
                "x": 0, "y": 0, "width": 10, "height": 10
            })])
            .unwrap();
        let zero = file.create(document).unwrap();
        let document_size = serde_json::to_vec(&zero.document).unwrap().len();
        let limit = fs::metadata(&path).unwrap().len() as usize + document_size;

        for x in 1..=3 {
            let snapshot = file
                .update_with_limit(
                    Some(x - 1),
                    batch(vec![json!({"op":"move","id":"shape","x":x,"y":0})]),
                    limit,
                )
                .unwrap();
            assert_eq!(snapshot.revision, x);
            assert_eq!(
                snapshot.document.inspect()["layers"][0]["x"].as_f64(),
                Some(x as f64)
            );
            assert!(fs::metadata(&path).unwrap().len() as usize <= limit);
            assert_eq!(file.load().unwrap().past.len(), 1);
        }

        assert!(matches!(
            file.update_with_limit(Some(2), ProjectEdit::Undo, limit),
            Err(ProjectError::Conflict {
                current_revision: 3
            })
        ));
        let undo = file
            .update_with_limit(Some(3), ProjectEdit::Undo, limit)
            .unwrap();
        assert_eq!(
            undo.document.inspect()["layers"][0]["x"].as_f64(),
            Some(2.0)
        );
        assert!(matches!(
            file.update_with_limit(Some(4), ProjectEdit::Undo, limit),
            Err(ProjectError::NothingToUndo)
        ));
        let redo = file
            .update_with_limit(Some(4), ProjectEdit::Redo, limit)
            .unwrap();
        assert_eq!(
            redo.document.inspect()["layers"][0]["x"].as_f64(),
            Some(3.0)
        );

        let before = fs::read(&path).unwrap();
        assert!(matches!(
            file.update_with_limit(Some(5), ProjectEdit::Undo, 1),
            Err(ProjectError::OutputTooLarge)
        ));
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(file.read().unwrap().revision, 5);
    }

    #[test]
    fn evicts_undo_before_farthest_redo() {
        let document = |width| Document::new(width, 10).unwrap();
        let mut project = StoredProject {
            format: FORMAT,
            revision: 3,
            document: document(20),
            past: VecDeque::from([document(10)]),
            future: VecDeque::from([document(40), document(30)]),
        };
        let one_entry = serde_json::to_vec(&document(10)).unwrap().len();
        let limit = serde_json::to_vec(&project).unwrap().len() - one_entry;
        let bytes = project.encode(limit).unwrap();
        assert_eq!(bytes.len(), limit);
        assert!(project.past.is_empty());
        assert_eq!(project.future.len(), 2);

        let bytes = project.encode(limit - one_entry - 1).unwrap();
        assert_eq!(bytes.len(), limit - one_entry - 1);
        assert_eq!(project.future.len(), 1);
        assert_eq!(project.future.front().unwrap().inspect()["width"], 30);
    }

    #[test]
    fn named_artboard_export_does_not_replace_a_competing_file() {
        let directory = TestDirectory::new();
        let snapshot = Snapshot {
            revision: 0,
            document: Document::new(64, 32).unwrap(),
        };
        let output = directory.0.join("01-main.svg");
        fs::write(&output, b"existing file").unwrap();

        assert!(snapshot.write_svg_for_board(&output, "main").is_err());
        assert_eq!(fs::read(&output).unwrap(), b"existing file");
        assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
    }

    #[test]
    fn rejects_a_directory_as_a_project_without_creating_a_lock() {
        let directory = TestDirectory::new();
        let path = directory.0.join("drawing.json");
        fs::create_dir(&path).unwrap();
        let file = ProjectFile::new(&path);
        assert!(matches!(file.read(), Err(ProjectError::InvalidPath(_))));
        assert!(matches!(
            file.update(None, ProjectEdit::Undo),
            Err(ProjectError::InvalidPath(_))
        ));
        assert!(!directory.0.join("drawing.json.liris-lock").exists());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_project_locks_even_when_the_target_is_missing() {
        let directory = TestDirectory::new();
        let path = directory.0.join("drawing.json");
        let target = directory.0.join("target");
        let lock = directory.0.join("drawing.json.liris-lock");
        let file = ProjectFile::new(&path);
        file.create(Document::new(40, 30).unwrap()).unwrap();
        fs::remove_file(&lock).unwrap();
        std::os::unix::fs::symlink(&target, &lock).unwrap();

        for target_exists in [false, true] {
            if target_exists {
                fs::write(&target, "keep").unwrap();
            }
            assert!(matches!(
                file.update(None, ProjectEdit::Undo),
                Err(ProjectError::InvalidPath(_))
            ));
            assert_eq!(target.exists(), target_exists);
        }
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep");
        assert_eq!(file.read().unwrap().revision, 0);
    }
}
