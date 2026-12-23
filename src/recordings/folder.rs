//! Which folder holds the recordings of a project.
//!
//! A recording has a path below a media folder. Three folders can be this folder, in this
//! order: the one that the project keeps, `LIRIS_MEDIA_ROOT` and the folder of the project.
//! The one with the most recordings of the project is taken, so a project still finds its
//! recordings after it or they moved.
use std::path::{Component, Path, PathBuf};

use super::{RecordingRoot, RecordingSource, RecordingStatus};
use crate::{
    Document, ProjectFile,
    episode::{EpisodePlan, graphics::SceneFile},
};

const MAX_LENGTH: usize = 4096;

/// A folder as a project keeps it: relative to the project file, with `/` between the names.
pub(crate) fn validate(folder: &str) -> Result<(), String> {
    let relative = Path::new(folder).components().all(|part| {
        matches!(
            part,
            Component::Normal(_) | Component::ParentDir | Component::CurDir
        )
    });
    if folder.is_empty()
        || folder.len() > MAX_LENGTH
        || folder.chars().any(|c| c.is_control() || c == '\\')
        || !relative
    {
        return Err(format!(
            "media_root {folder:?} is not a folder relative to the project file"
        ));
    }
    Ok(())
}

/// The way from one folder to another. Both paths are absolute and resolved. There is none
/// between two drives, or through a name that is not text.
fn relative(from: &Path, to: &Path) -> Option<String> {
    let [from, to] = [from, to].map(|path| path.components().collect::<Vec<_>>());
    let shared = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    if shared == 0 {
        return None;
    }
    let mut names = vec![".."; from.len() - shared];
    for part in &to[shared..] {
        names.push(part.as_os_str().to_str()?);
    }
    let folder = if names.is_empty() {
        ".".to_owned()
    } else {
        names.join("/")
    };
    validate(&folder).is_ok().then_some(folder)
}

fn found(root: &RecordingRoot, recordings: &[RecordingSource]) -> usize {
    recordings
        .iter()
        .filter(|recording| root.has_movie(&recording.path))
        .count()
}

impl ProjectFile {
    /// The resolved folder of the project file.
    fn folder(&self) -> Option<PathBuf> {
        let path = std::path::absolute(self.path()).ok()?;
        let folder = path.parent()?;
        Some(std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf()))
    }

    /// How the project keeps this media folder.
    pub(crate) fn relative_media_root(&self, root: &Path) -> Option<String> {
        relative(&self.folder()?, root)
    }

    /// The media folder that the project keeps.
    fn kept_media_root(&self, document: &Document) -> Option<PathBuf> {
        Some(self.folder()?.join(document.media_root()?))
    }

    /// Where footage layers look for their recordings, in order.
    pub fn media_folders(&self, document: &Document) -> Vec<PathBuf> {
        let given = std::env::var_os("LIRIS_MEDIA_ROOT")
            .filter(|path| !path.is_empty())
            .map(|path| std::fs::canonicalize(&path).unwrap_or(path.into()));
        let mut folders: Vec<PathBuf> = Vec::new();
        let kept = self
            .kept_media_root(document)
            .map(|path| std::fs::canonicalize(&path).unwrap_or(path));
        for folder in [kept, given, self.folder()].into_iter().flatten() {
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
        folders
    }

    /// Lets the layers and the scenes of a document find their recordings. `given` is the
    /// folder that a command names.
    pub fn connect_media(&self, document: &mut Document, given: Option<&RecordingRoot>) {
        if !document.has_footage() && !document.has_scene_footage() {
            return;
        }
        let mut folders = self.media_folders(document);
        if let Some(root) = given {
            let given = root.selected();
            folders.retain(|folder| folder != given);
            folders.insert(0, given.to_path_buf());
        }
        document.set_project_media(folders, self.folder());
    }

    /// Reads a drawing that becomes a scene of this project, and finds its recordings.
    /// They stay where they are: the scene keeps their folder, relative to this project.
    pub(crate) fn scene_file(&self, path: &Path, bytes: Vec<u8>) -> Result<SceneFile, String> {
        let document = crate::project::read_embedded_scene(&bytes)?;
        let shown = document.shown_recordings();
        if shown.is_empty() {
            return Ok(SceneFile::new(bytes));
        }
        let drawing = ProjectFile::new(path);
        let Some(root) = drawing.known_recording_root(&document, None)? else {
            let recordings = document.recordings().iter();
            let names: Vec<_> = recordings.map(|source| source.path.as_str()).collect();
            return Err(format!(
                "The drawing shows {}, which is not in the folder of the drawing. Put it there, or set LIRIS_MEDIA_ROOT to its folder",
                names.join(", ")
            ));
        };
        for id in shown {
            let source = document.recording(id)?;
            let status = root.status(source);
            if status != RecordingStatus::Available {
                let folder = root.selected().display();
                let problem = match status {
                    RecordingStatus::Missing => format!("is not in {folder}"),
                    RecordingStatus::Changed => format!(
                        "changed in {folder} after the drawing linked it. Remove the layer and the recording from the drawing, and place the new file"
                    ),
                    _ => format!("cannot be read in {folder}"),
                };
                return Err(format!("Its recording {id:?} ({}) {problem}", source.path));
            }
        }
        let folder = self.relative_media_root(root.selected()).ok_or_else(|| {
            format!(
                "Its recordings are in {}, which has no path relative to the project of the episode",
                root.selected().display()
            )
        })?;
        Ok(SceneFile {
            bytes,
            media_root: Some(folder),
        })
    }

    /// The media folder of an episode plan. `folder` holds the plan. If the plan and the
    /// command name none, the first folder with all recordings of the plan is taken.
    pub fn plan_recording_root(
        &self,
        plan: &EpisodePlan,
        current: Option<&Document>,
        given: Option<&Path>,
        folder: &Path,
    ) -> Result<RecordingRoot, String> {
        if let Some(path) = given {
            return RecordingRoot::new(path);
        }
        let folder = if folder.as_os_str().is_empty() {
            Path::new(".")
        } else {
            folder
        };
        let folder = std::fs::canonicalize(folder)
            .map_err(|error| format!("Cannot open {}: {error}", folder.display()))?;
        if let Some(path) = plan.media_root() {
            return RecordingRoot::new(folder.join(path))
                .map_err(|error| format!("media_root: {error}"));
        }
        let mut paths = plan.linked_paths().peekable();
        if let (None, Some(document)) = (paths.peek(), current) {
            return self.recording_root(document, None);
        }
        let paths: Vec<_> = paths.collect();
        let env = RecordingRoot::given_by_env().transpose()?;
        let kept = current
            .and_then(|document| self.kept_media_root(document))
            .and_then(|path| RecordingRoot::new(path).ok());
        let own = RecordingRoot::new(folder)?;
        let mut searched = Vec::new();
        for root in env.into_iter().chain(kept).chain([own]) {
            if paths.iter().all(|path| root.has_movie(path)) {
                return Ok(root);
            }
            searched.push(root.selected().display().to_string());
        }
        let own = searched.last().map(RecordingRoot::new).transpose()?;
        for path in &paths {
            // A name that no folder can hold is a different problem.
            if let Some(Err(error)) = own.as_ref().map(|root| root.open_movie(path))
                && error.kind() != std::io::ErrorKind::NotFound
            {
                return Err(format!("recordings: {path}: {error}"));
            }
        }
        Err(format!(
            "The recordings of the plan ({}) are not in {}. Name their folder with media_root in the plan, or with --media-root DIR",
            paths.join(", "),
            searched.join(" or ")
        ))
    }

    /// The media folder of a command: the one that it was given, or the one that holds the
    /// recordings of the project.
    pub fn recording_root(
        &self,
        document: &Document,
        given: Option<&Path>,
    ) -> Result<RecordingRoot, String> {
        self.known_recording_root(document, given)?.ok_or_else(|| {
            let missing = document.recordings().first().map_or_else(
                || "The folder of the project cannot hold recordings".to_owned(),
                |recording| {
                    format!(
                        "Recording {:?} ({}) is not in the folder of the project",
                        recording.id, recording.path
                    )
                },
            );
            format!("{missing}. Give the folder of the recordings with --media-root DIR or LIRIS_MEDIA_ROOT")
        })
    }

    /// As [`Self::recording_root`], or nothing if no folder is given and the folder of the
    /// project has none of its recordings.
    pub fn known_recording_root(
        &self,
        document: &Document,
        given: Option<&Path>,
    ) -> Result<Option<RecordingRoot>, String> {
        if let Some(path) = given {
            return RecordingRoot::new(path).map(Some);
        }
        let recordings = document.recordings();
        let mut best: Option<(usize, RecordingRoot)> = None;
        let mut failed = None;
        let kept = self.kept_media_root(document).map(RecordingRoot::new);
        for candidate in kept.into_iter().chain(RecordingRoot::given_by_env()) {
            match candidate {
                Ok(root) => {
                    let count = found(&root, recordings);
                    if best.as_ref().is_none_or(|(most, _)| count > *most) {
                        best = Some((count, root));
                    }
                }
                Err(error) => failed = failed.or(Some(error)),
            }
        }
        if best
            .as_ref()
            .is_none_or(|(most, _)| *most < recordings.len())
            && let Some(Ok(own)) = self.folder().map(RecordingRoot::new)
        {
            let count = found(&own, recordings);
            let least = best.as_ref().map_or(0, |(most, _)| *most);
            if count > least || best.is_none() && recordings.is_empty() {
                best = Some((count, own));
            }
        }
        match (best, failed) {
            // A given folder that does not open is the likely cause.
            (None | Some((0, _)), Some(error)) => Err(format!(
                "{error}. Give the folder of the recordings with --media-root DIR or LIRIS_MEDIA_ROOT"
            )),
            (best, _) => Ok(best.map(|(_, root)| root)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_kept_relative_to_the_project() {
        let way = |from: &str, to: &str| relative(Path::new(from), Path::new(to));
        assert_eq!(way("/a/films", "/a/films").as_deref(), Some("."));
        assert_eq!(way("/a/films", "/a/films/takes").as_deref(), Some("takes"));
        assert_eq!(
            way("/a/films", "/a/plan/takes").as_deref(),
            Some("../plan/takes")
        );
        for folder in [".", "takes", "../plan/takes"] {
            validate(folder).unwrap();
        }
        for folder in ["", "/takes", "takes\n", "..\\takes"] {
            assert!(validate(folder).is_err(), "{folder:?}");
        }
    }
}
