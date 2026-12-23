use std::{
    env,
    fs::{File, Metadata},
    io,
    path::{Path, PathBuf},
};

use serde::Serialize;

const MAX_FOLDER_ENTRIES: usize = 512;
const MAX_DIRECTORY_SCAN: usize = 8192;

#[derive(Debug, Serialize)]
pub struct RecordingFolderEntry {
    pub name: String,
    pub path: String,
    pub directory: bool,
}

/// Operator-selected directory, held open while a media operation runs.
pub struct RecordingRoot {
    directory: platform::Directory,
    selected: PathBuf,
}

pub(super) struct CacheDirectory(platform::Directory);

impl RecordingRoot {
    pub fn new(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref();
        if path.as_os_str().is_empty() || !crate::local_path::is_local_directory_path(path) {
            return Err("Choose a local recording directory".into());
        }
        let absolute = std::path::absolute(path).map_err(super::local_error)?;
        let directory = platform::Directory::root(&absolute)
            .map_err(|error| format!("Recording folder: {error}"))?;
        let selected = std::fs::canonicalize(absolute).map_err(super::local_error)?;
        Ok(Self {
            directory,
            selected,
        })
    }

    pub fn from_env() -> Result<Self, String> {
        Self::given_by_env()
            .ok_or("Give the folder of the recordings with --media-root DIR or LIRIS_MEDIA_ROOT")?
    }

    /// The folder in `LIRIS_MEDIA_ROOT`, if it is set.
    pub fn given_by_env() -> Option<Result<Self, String>> {
        env::var_os("LIRIS_MEDIA_ROOT")
            .filter(|path| !path.is_empty())
            .map(Self::new)
    }

    /// Lists immediate folders and MP4 or MOV files without reading file contents.
    /// An empty path denotes the root.
    pub fn browse(&self, path: &str) -> Result<Vec<RecordingFolderEntry>, String> {
        let parts = parts(path, true)?;
        let directory = self.directory.descend(&parts).map_err(super::local_error)?;
        let mut entries = directory.entries().map_err(super::local_error)?;
        entries
            .retain(|(name, directory)| parts_for_name(name) && (*directory || movie_path(name)));
        if entries.len() > MAX_FOLDER_ENTRIES {
            return Err(format!(
                "Recording folder has more than {MAX_FOLDER_ENTRIES} visible entries"
            ));
        }
        entries.sort_by(|(a, a_dir), (b, b_dir)| b_dir.cmp(a_dir).then_with(|| a.cmp(b)));
        Ok(entries
            .into_iter()
            .map(|(name, directory)| RecordingFolderEntry {
                path: if path.is_empty() {
                    name.clone()
                } else {
                    format!("{path}/{name}")
                },
                name,
                directory,
            })
            .collect())
    }

    pub(crate) fn selected_entries(&self) -> io::Result<Vec<(String, Option<bool>)>> {
        let mut entries = self.directory.entries_with_unsupported()?;
        entries.retain(|(name, _)| name != "." && name != "..");
        Ok(entries)
    }

    pub(crate) fn open_selected_file(&self, name: &str) -> io::Result<File> {
        if !parts_for_name(name) {
            return Err(unsafe_entry());
        }
        self.directory.open_file(name)
    }

    /// Reports a regular MP4 or MOV file at a root-relative path.
    pub(crate) fn has_movie(&self, path: &str) -> bool {
        self.open_movie(path).is_ok()
    }

    pub(crate) fn open_movie(&self, path: &str) -> io::Result<File> {
        let invalid = |reason: &str| io::Error::new(io::ErrorKind::InvalidInput, reason);
        let parts = parts(path, false).map_err(|reason| invalid(&reason))?;
        if !movie_path(path) {
            return Err(invalid("Choose an MP4 or MOV recording"));
        }
        let (name, parents) = parts.split_last().expect("nonempty recording path");
        self.directory.descend(parents)?.open_file(name)
    }
    pub(super) fn movie_size(&self, path: &str) -> io::Result<u64> {
        let invalid = |reason: &str| io::Error::new(io::ErrorKind::InvalidInput, reason);
        let parts = parts(path, false).map_err(|reason| invalid(&reason))?;
        if !movie_path(path) {
            return Err(invalid("Choose an MP4 or MOV recording"));
        }
        let (name, parents) = parts.split_last().expect("nonempty recording path");
        self.directory.descend(parents)?.file_size(name)
    }
}

impl RecordingRoot {
    pub(crate) fn selected(&self) -> &Path {
        &self.selected
    }

    pub(super) fn open_cache(&self) -> io::Result<CacheDirectory> {
        self.directory
            .create_private_directory("liris-recording-proxies-v1")
            .map(CacheDirectory)
    }
}

impl CacheDirectory {
    pub(super) fn entries(&self) -> io::Result<Vec<(String, bool)>> {
        self.0.entries()
    }

    pub(super) fn open(&self, name: &str) -> io::Result<File> {
        self.0.open_cache_read(name)
    }

    pub(super) fn create(&self, name: &str) -> io::Result<File> {
        self.0.open_cache_file(name, true)
    }

    pub(super) fn lock_file(&self) -> io::Result<File> {
        self.0.open_cache_file("cache.lock", false)
    }

    pub(super) fn remove(&self, name: &str) -> io::Result<()> {
        self.0.remove_file(name)
    }

    pub(super) fn replace(&self, from: &str, to: &str) -> io::Result<()> {
        self.0.replace_file(from, to)
    }
}

pub(super) fn parts(path: &str, allow_root: bool) -> Result<Vec<&str>, String> {
    if path.is_empty() && allow_root {
        return Ok(Vec::new());
    }
    let components: Vec<_> = path.split('/').collect();
    if path.len() > 1024 || components.len() > 32 || !components.iter().all(|p| parts_for_name(p)) {
        return Err(
            "Use a safe root-relative recording path (for example, takes/camera.mp4)".into(),
        );
    }
    Ok(components)
}

fn parts_for_name(name: &str) -> bool {
    if name.is_empty()
        || name.len() > 255
        || name.ends_with([' ', '.'])
        || name.chars().any(|c| {
            c.is_control() || matches!(c, '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*')
        })
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

pub(super) fn movie_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|suffix| suffix.to_str())
        .is_some_and(|suffix| {
            suffix.eq_ignore_ascii_case("mp4") || suffix.eq_ignore_ascii_case("mov")
        })
}

fn unsafe_entry() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "Recording paths must use regular files and directories without symbolic links",
    )
}

fn scan_limit() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "Recording folder has too many entries to browse",
    )
}

pub(crate) fn same_file(before: &Metadata, after: &Metadata) -> bool {
    if before.len() != after.len() || before.modified().ok() != after.modified().ok() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        before.dev() == after.dev()
            && before.ino() == after.ino()
            && before.ctime() == after.ctime()
            && before.ctime_nsec() == after.ctime_nsec()
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[cfg(unix)]
mod platform {
    use std::{
        ffi::{CStr, CString, OsStr},
        fs::File,
        io,
        os::{
            fd::{AsRawFd, FromRawFd, IntoRawFd},
            unix::ffi::OsStrExt,
        },
        path::{Component, Path, PathBuf},
    };

    use super::{MAX_DIRECTORY_SCAN, scan_limit, unsafe_entry};

    pub(super) struct Directory(File);

    impl Directory {
        /// Opens each folder on the way, so no name of the path can be a symbolic link.
        /// `..` returns to the folder that was opened before.
        pub(super) fn root(path: &Path) -> io::Result<Self> {
            let mut way = vec![Self(File::open("/")?)];
            let mut at = PathBuf::from("/");
            for component in path.components() {
                match component {
                    Component::RootDir | Component::CurDir => {}
                    Component::ParentDir => {
                        if at.pop() {
                            way.pop();
                        }
                    }
                    Component::Normal(name) => {
                        at.push(name);
                        let folder = way.last().expect("the root stays open");
                        let next = folder
                            .child(name)
                            .map_err(|error| folder.explain(name, &at, error))?;
                        way.push(next);
                    }
                    Component::Prefix(_) => return Err(unsafe_entry()),
                }
            }
            Ok(way.pop().expect("the root stays open"))
        }

        /// Says which part of a path cannot be a recording folder, and why.
        fn explain(&self, name: &OsStr, at: &Path, error: io::Error) -> io::Error {
            let at = at.display();
            let kind = CString::new(name.as_bytes())
                .ok()
                .and_then(|name| self.kind(&name).ok());
            let reason = match kind {
                Some(libc::S_IFLNK) => format!(
                    "{at} is a symbolic link. Give the path of the folder that it points to"
                ),
                Some(libc::S_IFDIR) => format!("{at}: {error}"),
                Some(_) => format!("{at} is not a folder"),
                None if error.kind() == io::ErrorKind::NotFound => {
                    format!("{at} does not exist")
                }
                None => format!("{at}: {error}"),
            };
            io::Error::new(error.kind(), reason)
        }

        pub(super) fn descend(&self, parts: &[&str]) -> io::Result<Self> {
            parts
                .iter()
                .try_fold(self.child(OsStr::new("."))?, |dir, name| {
                    dir.child(OsStr::new(name))
                })
        }

        fn child(&self, name: &OsStr) -> io::Result<Self> {
            let name = CString::new(name.as_bytes()).map_err(|_| unsafe_entry())?;
            let mode = self.kind(&name)?;
            if mode != libc::S_IFDIR {
                return Err(unsafe_entry());
            }
            self.open(&name, libc::O_DIRECTORY).map(Self)
        }

        fn kind(&self, name: &CStr) -> io::Result<libc::mode_t> {
            Ok(self.stat(name)?.st_mode & libc::S_IFMT)
        }

        fn stat(&self, name: &CStr) -> io::Result<libc::stat> {
            let mut stats = std::mem::MaybeUninit::<libc::stat>::uninit();
            // The directory and name remain valid until fstatat returns.
            let result = unsafe {
                libc::fstatat(
                    self.0.as_raw_fd(),
                    name.as_ptr(),
                    stats.as_mut_ptr(),
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            };
            if result != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(unsafe { stats.assume_init() })
        }

        fn open(&self, name: &CStr, flags: libc::c_int) -> io::Result<File> {
            // The resulting descriptor is independently owned by this File.
            let fd = unsafe {
                libc::openat(
                    self.0.as_raw_fd(),
                    name.as_ptr(),
                    flags | libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
                )
            };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(unsafe { File::from_raw_fd(fd) })
        }

        pub(super) fn open_file(&self, name: &str) -> io::Result<File> {
            let name = CString::new(name).map_err(|_| unsafe_entry())?;
            if self.kind(&name)? != libc::S_IFREG {
                return Err(unsafe_entry());
            }
            let file = self.open(&name, 0)?;
            if !file.metadata()?.is_file() {
                return Err(unsafe_entry());
            }
            Ok(file)
        }

        pub(super) fn open_cache_read(&self, name: &str) -> io::Result<File> {
            self.open_file(name)
        }

        pub(super) fn file_size(&self, name: &str) -> io::Result<u64> {
            let name = CString::new(name).map_err(|_| unsafe_entry())?;
            let stats = self.stat(&name)?;
            if stats.st_mode & libc::S_IFMT != libc::S_IFREG {
                return Err(unsafe_entry());
            }
            u64::try_from(stats.st_size).map_err(|_| unsafe_entry())
        }

        pub(super) fn create_private_directory(&self, name: &str) -> io::Result<Self> {
            let name_c = CString::new(name).map_err(|_| unsafe_entry())?;
            // mkdirat resolves the fixed cache directory name under the held root.
            if unsafe { libc::mkdirat(self.0.as_raw_fd(), name_c.as_ptr(), 0o700) } != 0 {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::AlreadyExists {
                    return Err(error);
                }
            }
            let directory = self.child(OsStr::new(name))?;
            let stat = directory.0.metadata()?;
            use std::os::unix::fs::MetadataExt;
            if stat.uid() != unsafe { libc::geteuid() } || stat.mode() & 0o077 != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "The managed proxy directory must be private to the current account",
                ));
            }
            Ok(directory)
        }

        pub(super) fn open_cache_file(&self, name: &str, exclusive: bool) -> io::Result<File> {
            let name = CString::new(name).map_err(|_| unsafe_entry())?;
            let flags = libc::O_RDWR
                | libc::O_NOFOLLOW
                | libc::O_NONBLOCK
                | libc::O_CLOEXEC
                | libc::O_CREAT;
            let flags = if exclusive {
                flags | libc::O_EXCL
            } else {
                flags
            };
            let fd = unsafe { libc::openat(self.0.as_raw_fd(), name.as_ptr(), flags, 0o600) };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            let file = unsafe { File::from_raw_fd(fd) };
            if !file.metadata()?.is_file() {
                return Err(unsafe_entry());
            }
            Ok(file)
        }

        pub(super) fn remove_file(&self, name: &str) -> io::Result<()> {
            let name = CString::new(name).map_err(|_| unsafe_entry())?;
            if unsafe { libc::unlinkat(self.0.as_raw_fd(), name.as_ptr(), 0) } != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }

        pub(super) fn replace_file(&self, from: &str, to: &str) -> io::Result<()> {
            let from = CString::new(from).map_err(|_| unsafe_entry())?;
            let to = CString::new(to).map_err(|_| unsafe_entry())?;
            let fd = self.0.as_raw_fd();
            if unsafe { libc::renameat(fd, from.as_ptr(), fd, to.as_ptr()) } != 0 {
                return Err(io::Error::last_os_error());
            }
            // The rename has already published the new entry.
            let _ = self.0.sync_all();
            Ok(())
        }

        pub(super) fn entries(&self) -> io::Result<Vec<(String, bool)>> {
            Ok(self
                .entries_with_unsupported()?
                .into_iter()
                .filter_map(|(name, kind)| kind.map(|directory| (name, directory)))
                .collect())
        }

        pub(super) fn entries_with_unsupported(&self) -> io::Result<Vec<(String, Option<bool>)>> {
            struct Stream(*mut libc::DIR);
            impl Drop for Stream {
                fn drop(&mut self) {
                    unsafe { libc::closedir(self.0) };
                }
            }

            let directory = self.child(OsStr::new("."))?.0;
            let stream = unsafe { libc::fdopendir(directory.as_raw_fd()) };
            if stream.is_null() {
                return Err(io::Error::last_os_error());
            }
            // fdopendir owns the descriptor once it succeeds.
            let _ = directory.into_raw_fd();
            let stream = Stream(stream);
            let mut entries = Vec::new();
            for _ in 0..MAX_DIRECTORY_SCAN {
                let item = unsafe { libc::readdir(stream.0) };
                if item.is_null() {
                    return Ok(entries);
                }
                let name = unsafe { CStr::from_ptr((*item).d_name.as_ptr()) };
                let Ok(text) = name.to_str() else {
                    entries.push(("Non-UTF-8 entry".into(), None));
                    continue;
                };
                let kind = match self.kind(name) {
                    Ok(libc::S_IFDIR) => Some(true),
                    Ok(libc::S_IFREG) => Some(false),
                    _ => None,
                };
                entries.push((text.to_owned(), kind));
            }
            Err(scan_limit())
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::{
        fs::{self, File, OpenOptions},
        io,
        os::windows::fs::{MetadataExt, OpenOptionsExt},
        path::{Component, Path, PathBuf},
        sync::Arc,
    };

    use super::{MAX_DIRECTORY_SCAN, scan_limit, unsafe_entry};

    const REPARSE_POINT: u32 = 0x400;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const SHARE_READ: u32 = 0x1;
    const SHARE_WRITE: u32 = 0x2;
    const SHARE_DELETE: u32 = 0x4;

    pub(super) struct Directory {
        path: PathBuf,
        // Denying delete sharing protects the directory chain while resolving its children.
        // Directory writes need compatible sharing to publish entries under the pinned path.
        ancestors: Vec<Arc<File>>,
    }

    impl Directory {
        pub(super) fn root(path: &Path) -> io::Result<Self> {
            let mut current = Self {
                path: PathBuf::new(),
                ancestors: Vec::new(),
            };
            for component in path.components() {
                match component {
                    Component::Prefix(_) => current.path.push(component.as_os_str()),
                    Component::RootDir | Component::Normal(_) => current
                        .push(component.as_os_str())
                        .map_err(|error| explain(&current.path, error))?,
                    _ => return Err(unsafe_entry()),
                }
            }
            Ok(current)
        }

        fn push(&mut self, name: &std::ffi::OsStr) -> io::Result<()> {
            self.path.push(name);
            let file = open_shared(&self.path, true, SHARE_READ | SHARE_WRITE)?;
            self.ancestors.push(Arc::new(file));
            Ok(())
        }

        pub(super) fn descend(&self, parts: &[&str]) -> io::Result<Self> {
            let mut directory = Self {
                path: self.path.clone(),
                ancestors: self.ancestors.clone(),
            };
            for name in parts {
                directory.push(std::ffi::OsStr::new(name))?;
            }
            Ok(directory)
        }

        pub(super) fn open_file(&self, name: &str) -> io::Result<File> {
            open_shared(&self.path.join(name), false, SHARE_READ)
        }

        pub(super) fn open_cache_read(&self, name: &str) -> io::Result<File> {
            open_shared(&self.path.join(name), false, SHARE_READ | SHARE_DELETE)
        }

        pub(super) fn file_size(&self, name: &str) -> io::Result<u64> {
            let metadata = fs::symlink_metadata(self.path.join(name))?;
            if metadata.file_attributes() & REPARSE_POINT != 0 || !metadata.is_file() {
                return Err(unsafe_entry());
            }
            Ok(metadata.len())
        }

        pub(super) fn create_private_directory(&self, name: &str) -> io::Result<Self> {
            if let Err(error) = fs::create_dir(self.path.join(name))
                && error.kind() != io::ErrorKind::AlreadyExists
            {
                return Err(error);
            }
            self.descend(&[name])
        }

        pub(super) fn open_cache_file(&self, name: &str, exclusive: bool) -> io::Result<File> {
            let mut options = OpenOptions::new();
            options
                .read(true)
                .write(true)
                .share_mode(SHARE_READ | SHARE_WRITE)
                .custom_flags(OPEN_REPARSE_POINT);
            if exclusive {
                options.create_new(true);
            } else {
                options.create(true);
            }
            let file = options.open(self.path.join(name))?;
            let meta = file.metadata()?;
            if meta.file_attributes() & REPARSE_POINT != 0 || !meta.is_file() {
                return Err(unsafe_entry());
            }
            Ok(file)
        }

        pub(super) fn remove_file(&self, name: &str) -> io::Result<()> {
            fs::remove_file(self.path.join(name))
        }

        pub(super) fn replace_file(&self, from: &str, to: &str) -> io::Result<()> {
            fs::rename(self.path.join(from), self.path.join(to))
        }

        pub(super) fn entries(&self) -> io::Result<Vec<(String, bool)>> {
            Ok(self
                .entries_with_unsupported()?
                .into_iter()
                .filter_map(|(name, kind)| kind.map(|directory| (name, directory)))
                .collect())
        }

        pub(super) fn entries_with_unsupported(&self) -> io::Result<Vec<(String, Option<bool>)>> {
            let mut entries = Vec::new();
            for (index, entry) in fs::read_dir(&self.path)?.enumerate() {
                if index >= MAX_DIRECTORY_SCAN {
                    return Err(scan_limit());
                }
                let entry = entry?;
                let kind = entry.file_type()?;
                let eligible = (kind.is_dir() || kind.is_file())
                    && fs::symlink_metadata(entry.path())?.file_attributes() & REPARSE_POINT == 0;
                match entry.file_name().into_string() {
                    Ok(name) => entries.push((name, eligible.then_some(kind.is_dir()))),
                    Err(_) => entries.push(("Non-UTF-8 entry".into(), None)),
                }
            }
            Ok(entries)
        }
    }

    /// Says which part of a path cannot be a recording folder, and why.
    fn explain(path: &Path, error: io::Error) -> io::Error {
        let at = path.display();
        let reason = match fs::symlink_metadata(path) {
            Ok(meta) if meta.file_attributes() & REPARSE_POINT != 0 => format!(
                "{at} is a symbolic link or a junction. Give the path of the folder that it points to"
            ),
            Ok(meta) if !meta.is_dir() => format!("{at} is not a folder"),
            Err(_) if error.kind() == io::ErrorKind::NotFound => format!("{at} does not exist"),
            _ => format!("{at}: {error}"),
        };
        io::Error::new(error.kind(), reason)
    }

    fn open_shared(path: &Path, directory: bool, share_mode: u32) -> io::Result<File> {
        let file = OpenOptions::new()
            .read(true)
            .share_mode(share_mode)
            .custom_flags(OPEN_REPARSE_POINT | if directory { BACKUP_SEMANTICS } else { 0 })
            .open(path)?;
        let meta = file.metadata()?;
        if meta.file_attributes() & REPARSE_POINT != 0
            || if directory {
                !meta.is_dir()
            } else {
                !meta.is_file()
            }
        {
            return Err(unsafe_entry());
        }
        Ok(file)
    }
}
