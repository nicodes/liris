use std::{
    fs::{self, DirBuilder, File, Metadata},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use liris::{Document, ProjectFile};
use percent_encoding::percent_decode_str;
use serde::Serialize;
use unicode_normalization::UnicodeNormalization;
use uuid::{Uuid, Variant};

use super::{ApiError, ApiResult};

const TITLE_LIMIT: usize = 96;

#[derive(Clone, Serialize)]
pub(super) struct ProjectInfo {
    pub id: String,
    pub name: String,
    pub filename: String,
    pub url: String,
}

pub(super) struct Library {
    root: PathBuf,
}

impl ProjectInfo {
    pub fn new(id: String, name: String) -> Self {
        let url = if id.is_empty() {
            "/".to_owned()
        } else {
            format!("/projects/{id}/")
        };
        let slug = filename_slug(&name, "drawing");
        Self {
            id,
            name,
            filename: format!("{slug}.svg"),
            url,
        }
    }
}

pub(super) fn filename_slug(name: &str, fallback: &str) -> String {
    let mut slug = String::new();
    let mut separator = false;
    for c in name.nfkd().filter(char::is_ascii) {
        if c.is_ascii_alphanumeric() {
            if separator {
                slug.push('-');
            }
            slug.push(c.to_ascii_lowercase());
            separator = false;
        } else if !slug.is_empty() {
            separator = true;
        }
    }
    if slug.is_empty() {
        slug.push_str(fallback);
    }
    slug
}

impl Library {
    pub fn open(root: PathBuf) -> ApiResult<Self> {
        match private_dir(&root) {
            Ok(()) => {}
            Err(err) if err.status == super::StatusCode::NOT_FOUND => {
                match make_private_dir(&root) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(error) => return Err(ApiError::unavailable(error)),
                }
                private_dir(&root)?;
            }
            Err(error) => return Err(error),
        }
        Ok(Self { root })
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    pub(super) fn open_existing(root: PathBuf) -> ApiResult<Option<Self>> {
        match root.symlink_metadata() {
            Ok(_) => {
                private_dir(&root)?;
                Ok(Some(Self { root }))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(ApiError::unavailable(error)),
        }
    }

    pub fn list(&self, primary: &ProjectInfo) -> ApiResult<Vec<ProjectInfo>> {
        let mut projects = self
            .entries()?
            .into_iter()
            .map(|(info, _)| info)
            .collect::<Vec<_>>();
        projects.insert(0, primary.clone());
        Ok(projects)
    }

    pub(super) fn entries(&self) -> ApiResult<Vec<(ProjectInfo, PathBuf)>> {
        private_dir(&self.root)?;
        let mut projects = Vec::new();
        for entry in fs::read_dir(&self.root).map_err(ApiError::unavailable)? {
            let entry = entry.map_err(ApiError::unavailable)?;
            if let Some(id) = entry.file_name().to_str()
                && let Ok(project) = self.project(id)
            {
                projects.push(project);
            }
        }
        projects
            .sort_by_cached_key(|(project, _)| (project.name.to_lowercase(), project.id.clone()));
        Ok(projects)
    }

    pub fn project(&self, id: &str) -> ApiResult<(ProjectInfo, PathBuf)> {
        if !valid_id(id) {
            return Err(ApiError::not_found("Project not found"));
        }
        private_dir(&self.root)?;
        let folder = self.root.join(id);
        private_dir(&folder)?;
        let project = folder.join("project.json");
        require_project(&project)?;
        let title = folder.join("title");
        require_regular(&title)?;
        let mut name = String::new();
        File::open(title)
            .and_then(|file| {
                file.take((TITLE_LIMIT * 4 + 1) as u64)
                    .read_to_string(&mut name)
            })
            .map_err(ApiError::unavailable)?;
        let name = checked_title(&name)?;
        Ok((ProjectInfo::new(id.to_owned(), name), project))
    }

    pub fn create(&self, name: String, document: Document) -> ApiResult<ProjectInfo> {
        self.create_file(name, |file| {
            file.create(document).map(|_| ()).map_err(ApiError::edit)
        })
    }

    pub(super) fn create_shared(&self, name: String, snapshot: &[u8]) -> ApiResult<ProjectInfo> {
        self.create_file(name, |file| {
            file.checkout_shared_snapshot(snapshot)
                .map(|_| ())
                .map_err(super::project_sync::error)
        })
    }

    fn create_file(
        &self,
        name: String,
        write: impl FnOnce(ProjectFile) -> ApiResult<()>,
    ) -> ApiResult<ProjectInfo> {
        private_dir(&self.root)?;
        let (id, directory) = loop {
            let id = Uuid::new_v4().simple().to_string();
            let directory = self.root.join(&id);
            match make_private_dir(&directory) {
                Ok(()) => break (id, directory),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(ApiError::unavailable(error)),
            }
        };
        let result = (|| {
            write(ProjectFile::new(directory.join("project.json")))?;
            let pending = directory.join("title.pending");
            let mut title = File::create_new(&pending).map_err(ApiError::unavailable)?;
            title
                .write_all(name.as_bytes())
                .map_err(ApiError::unavailable)?;
            title.sync_all().map_err(ApiError::unavailable)?;
            drop(title);
            fs::rename(pending, directory.join("title")).map_err(ApiError::unavailable)?;
            Ok(ProjectInfo::new(id, name))
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(directory);
        }
        result
    }
}

pub(super) fn checked_title(value: &str) -> ApiResult<String> {
    let title = value.trim();
    if !(1..=TITLE_LIMIT).contains(&title.chars().count()) || value.chars().any(char::is_control) {
        return Err(ApiError::invalid(
            "Enter a project name of 1 to 96 characters",
        ));
    }
    Ok(title.to_owned())
}

pub(super) fn imported_title(filename: &str, extension: &str) -> String {
    imported_title_with_extensions(filename, &[extension])
}

pub(super) fn imported_title_with_extensions(filename: &str, extensions: &[&str]) -> String {
    let decoded = percent_decode_str(filename).decode_utf8_lossy();
    let basename = decoded.rsplit(['/', '\\']).next().unwrap_or_default();
    let stem = extensions
        .iter()
        .find_map(|extension| {
            let (stem, suffix) =
                basename.split_at_checked(basename.len().saturating_sub(extension.len()))?;
            suffix.eq_ignore_ascii_case(extension).then_some(stem)
        })
        .unwrap_or(basename);
    let clean: String = stem.chars().filter(|c| !c.is_control()).collect();
    let title: String = clean.trim().chars().take(TITLE_LIMIT).collect();
    if title.is_empty() {
        "Untitled drawing".into()
    } else {
        title
    }
}

// The user can navigate to a parent path at the CLI. Store lookups never do:
// their only path input has been reduced to a simple UUID.
pub(super) fn absolute_target(path: &Path) -> ApiResult<PathBuf> {
    let path = std::path::absolute(path).map_err(ApiError::unavailable)?;
    let name = path
        .file_name()
        .ok_or_else(|| ApiError::invalid("Expected a file or directory path"))?;
    let parent = path
        .parent()
        .ok_or_else(|| ApiError::invalid("Expected a parent directory"))?;
    Ok(parent
        .canonicalize()
        .map_err(ApiError::unavailable)?
        .join(name))
}

pub(super) fn require_project(path: &Path) -> ApiResult<()> {
    require_regular(path)?;
    let mut lock = path.to_owned().into_os_string();
    lock.push(".liris-lock");
    match Path::new(&lock).symlink_metadata() {
        Ok(metadata) if metadata.is_file() => Ok(()),
        Ok(_) => Err(ApiError::not_found("Expected a regular project lock file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(ApiError::unavailable(error)),
    }
}

fn require_regular(path: &Path) -> ApiResult<()> {
    if !metadata(path)?.is_file() {
        return Err(ApiError::not_found("Expected a regular project file"));
    }
    Ok(())
}

fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && Uuid::try_parse(id)
            .is_ok_and(|id| id.get_version_num() == 4 && id.get_variant() == Variant::RFC4122)
}

fn metadata(path: &Path) -> ApiResult<Metadata> {
    match path.symlink_metadata() {
        Ok(metadata) => Ok(metadata),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Err(ApiError::not_found("Project not found"))
        }
        Err(error) => Err(ApiError::unavailable(error)),
    }
}

fn private_dir(path: &Path) -> ApiResult<()> {
    let metadata = metadata(path)?;
    if !metadata.is_dir() || !owner_writable_only(&metadata) {
        return Err(ApiError::not_found("Project storage is unavailable"));
    }
    Ok(())
}

#[cfg(unix)]
fn owner_writable_only(metadata: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: geteuid takes no arguments and returns the caller's effective UID.
    metadata.uid() == unsafe { libc::geteuid() } && metadata.mode() & 0o022 == 0
}

#[cfg(not(unix))]
fn owner_writable_only(_: &Metadata) -> bool {
    true
}

fn make_private_dir(path: &Path) -> io::Result<()> {
    let builder = DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    builder.create(path)
}
