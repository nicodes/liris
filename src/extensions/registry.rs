use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use super::{ExtensionError, ExtensionInfo, ExtensionManifest, Inputs, ParameterType, invalid};
use crate::{ActionPreview, ProjectFile};

const REGISTRY_LIMIT: usize = 5 * 1024 * 1024;
const MAX_INSTALLED: usize = 16;
const FILE_NAME: &str = "liris-extensions.json";

/// A registry attached to an explicitly selected local Studio library.
pub struct ExtensionRegistry {
    path: PathBuf,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Installed {
    digest: String,
    manifest: ExtensionManifest,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LastRun {
    pub extension: String,
    pub command: String,
    pub digest: String,
    pub parameters: Inputs,
    pub required_text: Vec<String>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct State {
    revision: u64,
    installed: BTreeMap<String, Installed>,
    last: Option<LastRun>,
}

#[derive(Serialize)]
pub struct RegistryView {
    pub revision: u64,
    pub installed: Vec<ExtensionInfo>,
    pub last: Option<LastRun>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtensionRun {
    pub registry_revision: u64,
    pub digest: String,
    pub revision: u64,
    pub extension: Option<String>,
    pub command: Option<String>,
    #[serde(default)]
    pub parameters: Inputs,
    #[serde(default)]
    pub targets: BTreeMap<String, String>,
}

#[derive(Serialize)]
pub struct ExtensionResult {
    pub registry_revision: u64,
    pub digest: String,
    pub extension: String,
    pub command: String,
    pub result: ActionPreview,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remember_warning: Option<String>,
}

impl State {
    fn checked(&self, revision: u64) -> Result<(), ExtensionError> {
        if revision != self.revision {
            return Err(ExtensionError::RegistryConflict {
                current_revision: self.revision,
            });
        }
        Ok(())
    }

    fn next(&self) -> Result<u64, ExtensionError> {
        self.revision
            .checked_add(1)
            .ok_or_else(|| invalid("extension registry revision overflow"))
    }

    fn view(&self) -> Result<RegistryView, ExtensionError> {
        if self.installed.len() > MAX_INSTALLED {
            return Err(invalid("extension registry exceeds its installed limit"));
        }
        let installed = self
            .installed
            .iter()
            .map(|(id, entry)| {
                let info = entry.manifest.describe()?;
                if info.id != *id || info.digest != entry.digest {
                    return Err(invalid("installed extension identity or digest is invalid"));
                }
                Ok(info)
            })
            .collect::<Result<Vec<_>, ExtensionError>>()?;
        if let Some(last) = &self.last {
            let entry = self
                .installed
                .get(&last.extension)
                .filter(|entry| entry.digest == last.digest)
                .ok_or_else(|| {
                    invalid("last command refers to an unavailable extension revision")
                })?;
            let command = entry
                .manifest
                .commands
                .get(&last.command)
                .ok_or_else(|| invalid("unknown saved last command"))?;
            if !last.parameters.iter().all(|(name, value)| {
                command.parameters.get(name).is_some_and(|parameter| {
                    parameter.kind != ParameterType::Text && parameter.accepts(value)
                })
            }) || !last.required_text.iter().all(|name| {
                command
                    .parameters
                    .get(name)
                    .is_some_and(|parameter| parameter.kind == ParameterType::Text)
            }) || last.required_text.len() > command.parameters.len()
            {
                return Err(invalid("invalid last command parameters"));
            }
        }
        Ok(RegistryView {
            revision: self.revision,
            installed,
            last: self.last.clone(),
        })
    }
}

impl ExtensionRegistry {
    /// Opens a fixed registry location inside an existing user-selected library.
    pub fn open(library: &Path) -> Result<Self, ExtensionError> {
        if !is_local_library_path(library) {
            return Err(invalid(
                "extensions require an explicitly selected local library directory",
            ));
        }
        if !fs::symlink_metadata(library)?.is_dir() {
            return Err(invalid("extensions require a real local library directory"));
        }
        Ok(Self {
            path: library.join(FILE_NAME),
        })
    }

    fn load(&self) -> Result<(State, bool), ExtensionError> {
        match fs::symlink_metadata(&self.path) {
            Ok(info) if !info.is_file() => {
                return Err(invalid("extension registry must be a regular file"));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok((State::default(), false));
            }
            Err(error) => return Err(error.into()),
        }
        let mut bytes = Vec::new();
        File::open(&self.path)?
            .take(REGISTRY_LIMIT as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > REGISTRY_LIMIT {
            return Err(invalid("extension registry exceeds 5 MiB"));
        }
        let state: State = serde_json::from_slice(&bytes).map_err(invalid)?;
        state.view()?;
        Ok((state, true))
    }

    fn save(&self, state: &mut State, exists: bool) -> Result<(), ExtensionError> {
        state.revision = state.next()?;
        let bytes = serde_json::to_vec(state).map_err(invalid)?;
        if bytes.len() > REGISTRY_LIMIT {
            return Err(invalid("extension registry exceeds 5 MiB"));
        }
        crate::project::store(&self.path, &bytes, exists)?;
        Ok(())
    }

    pub fn list(&self) -> Result<RegistryView, ExtensionError> {
        self.load()?.0.view()
    }

    pub fn install(
        &self,
        manifest: ExtensionManifest,
        revision: u64,
        digest: &str,
        allow_edit: bool,
        replace: bool,
    ) -> Result<RegistryView, ExtensionError> {
        let info = manifest.describe()?;
        if !allow_edit || digest != info.digest {
            return Err(invalid(
                "review the manifest digest and explicitly allow editing artwork before installation",
            ));
        }
        let _lock = ProjectFile::new(&self.path).lock()?;
        let (mut state, exists) = self.load()?;
        state.checked(revision)?;
        if state.installed.contains_key(&info.id) && !replace {
            return Err(invalid(
                "extension ID already installed; explicitly review and replace it",
            ));
        }
        if !state.installed.contains_key(&info.id) && state.installed.len() >= MAX_INSTALLED {
            return Err(invalid(
                "extension registry already has 16 installed manifests",
            ));
        }
        if state
            .last
            .as_ref()
            .is_some_and(|last| last.extension == info.id && last.digest != info.digest)
        {
            state.last = None;
        }
        state.installed.insert(
            info.id,
            Installed {
                digest: info.digest,
                manifest,
            },
        );
        self.save(&mut state, exists)?;
        state.view()
    }

    pub fn uninstall(
        &self,
        id: &str,
        revision: u64,
        digest: &str,
    ) -> Result<RegistryView, ExtensionError> {
        let _lock = ProjectFile::new(&self.path).lock()?;
        let (mut state, exists) = self.load()?;
        state.checked(revision)?;
        if state
            .installed
            .get(id)
            .is_none_or(|entry| entry.digest != digest)
        {
            return Err(invalid("installed extension identity or digest changed"));
        }
        state.installed.remove(id);
        if state.last.as_ref().is_some_and(|last| last.extension == id) {
            state.last = None;
        }
        self.save(&mut state, exists)?;
        state.view()
    }

    pub fn clear_last(&self, revision: u64) -> Result<RegistryView, ExtensionError> {
        let _lock = ProjectFile::new(&self.path).lock()?;
        let (mut state, exists) = self.load()?;
        state.checked(revision)?;
        if state.last.take().is_some() {
            self.save(&mut state, exists)?;
        }
        state.view()
    }

    pub fn execute(
        &self,
        project: &ProjectFile,
        request: ExtensionRun,
        preview: bool,
        last: bool,
    ) -> Result<ExtensionResult, ExtensionError> {
        let _lock = if preview {
            None
        } else {
            Some(ProjectFile::new(&self.path).lock()?)
        };
        let (mut state, exists) = self.load()?;
        state.checked(request.registry_revision)?;
        let (extension, command, parameters) = if last {
            if request.extension.is_some() || request.command.is_some() {
                return Err(invalid(
                    "omit extension and command when running the last command",
                ));
            }
            let previous = state
                .last
                .as_ref()
                .ok_or_else(|| invalid("no successfully run extension command is remembered"))?;
            if request.digest != previous.digest {
                return Err(invalid("the remembered extension digest changed"));
            }
            if previous
                .required_text
                .iter()
                .any(|id| !request.parameters.contains_key(id))
            {
                return Err(invalid(format!(
                    "provide fresh text inputs for {}",
                    previous.required_text.join(", ")
                )));
            }
            let mut parameters = previous.parameters.clone();
            parameters.extend(request.parameters);
            (
                previous.extension.clone(),
                previous.command.clone(),
                parameters,
            )
        } else {
            (
                request
                    .extension
                    .ok_or_else(|| invalid("expected an installed extension ID"))?,
                request
                    .command
                    .ok_or_else(|| invalid("expected an extension command ID"))?,
                request.parameters,
            )
        };
        let entry = state
            .installed
            .get(&extension)
            .filter(|entry| entry.digest == request.digest)
            .ok_or_else(|| invalid("installed extension identity or digest changed"))?;
        let selected = entry
            .manifest
            .commands
            .get(&command)
            .ok_or_else(|| invalid("unknown installed extension command"))?;
        let recipe = selected.recipe(&parameters)?;
        let result = if preview {
            project.preview_action(request.revision, &recipe, &request.targets)?
        } else {
            project.replay_action(request.revision, &recipe, &request.targets)?
        };
        let mut remember_warning = None;
        let registry_revision = state.revision;
        if !preview {
            let (text, retained): (Inputs, Inputs) = parameters
                .into_iter()
                .partition(|(key, _)| selected.parameters[key].kind == ParameterType::Text);
            state.last = Some(LastRun {
                extension: extension.clone(),
                command: command.clone(),
                digest: request.digest.clone(),
                parameters: retained,
                required_text: text.into_keys().collect(),
            });
            if let Err(error) = self.save(&mut state, exists) {
                state.revision = registry_revision;
                remember_warning = Some(format!(
                    "The project edit was saved. Run Last could not be updated: {error}"
                ));
            }
        }
        Ok(ExtensionResult {
            registry_revision: state.revision,
            digest: request.digest,
            extension,
            command,
            result,
            remember_warning,
        })
    }
}

fn is_local_library_path(path: &Path) -> bool {
    let location = path.to_string_lossy();
    if location.starts_with("//") || location.contains("://") {
        return false;
    }
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};

        let mut components = path.components();
        if let Some(Component::Prefix(prefix)) = components.next() {
            return match prefix.kind() {
                // Canonicalizing a local Windows path can add the verbatim disk prefix.
                Prefix::VerbatimDisk(_) => {
                    components.next() == Some(Component::RootDir)
                        && path
                            .as_os_str()
                            .as_encoded_bytes()
                            .get(prefix.as_os_str().len())
                            == Some(&b'\\')
                }
                Prefix::Disk(_) => true,
                _ => false,
            };
        }
        if location.starts_with(r"\/") || location.starts_with(r"/\") {
            return false;
        }
    }
    !location.starts_with("\\\\")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_library_rejects_network_and_device_paths() {
        for location in [
            "//host/share/library",
            r"\\host\share\library",
            r"\\?\UNC\host\share\library",
            r"\\.\PhysicalDrive0",
            r"\\?\GLOBALROOT\Device\library",
            "https://host/library",
        ] {
            assert!(!is_local_library_path(Path::new(location)), "{location}");
        }
        assert!(is_local_library_path(Path::new("relative-library")));
    }

    #[cfg(windows)]
    #[test]
    fn extension_library_accepts_canonical_windows_drive_paths() {
        assert!(is_local_library_path(Path::new(r"C:\library")));
        assert!(is_local_library_path(Path::new(r"\\?\C:\library")));
        assert!(is_local_library_path(Path::new(r"\\?\C:\")));
        assert!(!is_local_library_path(Path::new(r"\\?\C:")));
        assert!(!is_local_library_path(Path::new(r"\\?\C:library")));
        assert!(!is_local_library_path(Path::new(r"\\?\C:/library")));
        assert!(!is_local_library_path(Path::new(r"\/host\share\library")));
        assert!(!is_local_library_path(Path::new(r"/\host\share\library")));
        let canonical = fs::canonicalize(".").unwrap();
        assert!(ExtensionRegistry::open(&canonical).is_ok(), "{canonical:?}");
    }
}
