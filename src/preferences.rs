//! Host profile settings and shareable project presentation defaults.
use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{Document, ProjectError, ProjectFile, project};

pub mod shortcuts;
use shortcuts::{ShortcutChange, ShortcutOverrides};

const PROFILE_VERSION: u32 = 1;
const MAX_PROFILE_BYTES: u64 = 16 * 1024;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum StartupWorkspace {
    #[default]
    Auto,
    Canvas,
    Draw,
    Photo,
    Video,
    Audio,
    Docs,
    Sculpt,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Motion {
    #[default]
    System,
    Reduce,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct HostSettings {
    pub startup_workspace: StartupWorkspace,
    pub motion: Motion,
    #[serde(skip_serializing_if = "ShortcutOverrides::is_empty")]
    pub shortcut_overrides: ShortcutOverrides,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HostPatch {
    pub startup_workspace: Option<StartupWorkspace>,
    pub motion: Option<Motion>,
    pub shortcut: Option<ShortcutChange>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HostProfile {
    version: u32,
    pub revision: u64,
    pub settings: HostSettings,
}

impl Default for HostProfile {
    fn default() -> Self {
        Self {
            version: PROFILE_VERSION,
            revision: 0,
            settings: HostSettings::default(),
        }
    }
}

impl HostProfile {
    pub fn read(path: &Path) -> Result<Self, ProjectError> {
        check_path(path)?;
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(source) => {
                return Err(ProjectError::Storage {
                    action: "read host preferences",
                    path: path.to_owned(),
                    source,
                });
            }
        };
        if !metadata.is_file() {
            return Err(ProjectError::InvalidPath(
                "Host preferences require a regular profile file",
            ));
        }
        if metadata.len() > MAX_PROFILE_BYTES {
            return Err(ProjectError::InvalidDocument(
                "Host preferences exceed 16 KiB".into(),
            ));
        }
        let mut bytes = Vec::new();
        fs::File::open(path)
            .and_then(|file| file.take(MAX_PROFILE_BYTES + 1).read_to_end(&mut bytes))
            .map_err(|source| ProjectError::Storage {
                action: "read host preferences",
                path: path.to_owned(),
                source,
            })?;
        if bytes.len() as u64 > MAX_PROFILE_BYTES {
            return Err(ProjectError::InvalidDocument(
                "Host preferences exceed 16 KiB".into(),
            ));
        }
        let profile: Self = serde_json::from_slice(&bytes).map_err(ProjectError::InvalidProject)?;
        if profile.version != PROFILE_VERSION {
            return Err(ProjectError::InvalidDocument(
                "Unsupported host preferences version".into(),
            ));
        }
        shortcuts::validate(&profile.settings.shortcut_overrides)
            .map_err(ProjectError::InvalidDocument)?;
        Ok(profile)
    }

    /// Applies a patch or resets defaults under the shared sibling file lock.
    pub fn update(
        path: &Path,
        expected: u64,
        patch: Option<HostPatch>,
    ) -> Result<Self, ProjectError> {
        check_path(path)?;
        if patch.as_ref().is_some_and(|patch| {
            patch.startup_workspace.is_none() && patch.motion.is_none() && patch.shortcut.is_none()
        }) {
            return Err(ProjectError::InvalidEdit(
                "Choose a host preference to change".into(),
            ));
        }
        let preview = Self::read(path)?;
        guard(preview.revision, expected)?;
        let parent = path
            .parent()
            .expect("absolute profile path has a parent directory");
        fs::create_dir_all(parent).map_err(|source| ProjectError::Storage {
            action: "create host preferences folder",
            path: parent.to_owned(),
            source,
        })?;
        let _lock = ProjectFile::new(path).lock()?;
        let mut profile = Self::read(path)?;
        guard(profile.revision, expected)?;
        let settings = if let Some(patch) = patch {
            let mut settings = profile.settings.clone();
            settings.startup_workspace = patch
                .startup_workspace
                .unwrap_or(settings.startup_workspace);
            settings.motion = patch.motion.unwrap_or(settings.motion);
            if let Some(change) = patch.shortcut {
                change
                    .apply(&mut settings.shortcut_overrides)
                    .map_err(ProjectError::InvalidEdit)?;
            }
            settings
        } else {
            HostSettings::default()
        };
        if settings != profile.settings {
            profile.revision = profile.revision.checked_add(1).ok_or_else(|| {
                ProjectError::InvalidEdit("Host preferences revision overflow".into())
            })?;
            profile.settings = settings;
            let bytes = serde_json::to_vec(&profile).map_err(ProjectError::InvalidProject)?;
            project::store(path, &bytes, path.is_file())?;
        }
        Ok(profile)
    }
}

fn guard(revision: u64, expected: u64) -> Result<(), ProjectError> {
    if revision == expected {
        Ok(())
    } else {
        Err(ProjectError::Conflict {
            current_revision: revision,
        })
    }
}

fn check_path(path: &Path) -> Result<(), ProjectError> {
    if path.is_absolute() && path.file_name().is_some() {
        Ok(())
    } else {
        Err(ProjectError::InvalidPath(
            "Host preferences path must be an absolute file path",
        ))
    }
}

/// Resolves the native host profile location without reading or creating files.
pub fn host_path() -> Result<PathBuf, ProjectError> {
    if let Some(path) = env::var_os("LIRIS_PREFERENCES_FILE").map(PathBuf::from) {
        check_path(&path)?;
        return Ok(path);
    }
    let home = || {
        env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let dir = if cfg!(windows) {
        env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .map(|path| path.join("Liris"))
    } else if cfg!(target_os = "macos") {
        home().map(|path| path.join("Library/Application Support/Liris"))
    } else {
        env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| home().map(|path| path.join(".config")))
            .map(|path| path.join("liris"))
    };
    dir.map(|path| path.join("preferences.json"))
        .ok_or(ProjectError::InvalidPath(
            "Set LIRIS_PREFERENCES_FILE to an absolute profile file",
        ))
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectPreferences {
    pub show_grid: bool,
}

impl Default for ProjectPreferences {
    fn default() -> Self {
        Self { show_grid: true }
    }
}

impl ProjectPreferences {
    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl Document {
    pub fn project_preferences(&self) -> ProjectPreferences {
        self.project_preferences
    }
}
