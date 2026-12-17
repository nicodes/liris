use serde::{Deserialize, Serialize};
use std::collections::HashSet;

use super::{Document, DocumentData, DocumentView, ProjectError, ProjectFile, StoredProject};

/// Maximum number of named versions retained by one local project.
pub const MAX_PROJECT_VERSIONS: usize = 16;

const MAX_NAME_CHARS: usize = 80;
const MAX_ID_BYTES: usize = 64;

/// Metadata for a named, locally retained project state.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectVersion {
    pub id: String,
    pub name: String,
    pub created_revision: u64,
    pub captured_revision: u64,
}

/// Named versions listed at one optimistic project revision.
#[derive(Serialize)]
pub struct ProjectVersions {
    pub revision: u64,
    pub versions: Vec<ProjectVersion>,
    pub limit: usize,
}

/// Changes the local version collection or restores saved artwork as a document edit.
#[derive(Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProjectVersionEdit {
    Create { id: String, name: String },
    Rename { id: String, name: String },
    Replace { id: String, confirm: bool },
    Delete { id: String, confirm: bool },
    Restore { id: String },
}

impl ProjectVersionEdit {
    pub fn id(&self) -> &str {
        match self {
            Self::Create { id, .. }
            | Self::Rename { id, .. }
            | Self::Replace { id, .. }
            | Self::Delete { id, .. }
            | Self::Restore { id } => id,
        }
    }

    pub fn action(&self) -> &'static str {
        match self {
            Self::Create { .. } => "create-version",
            Self::Rename { .. } => "rename-version",
            Self::Replace { .. } => "replace-version",
            Self::Delete { .. } => "delete-version",
            Self::Restore { .. } => "restore-version",
        }
    }
}

pub(super) struct SavedVersion {
    pub(super) info: ProjectVersion,
    pub(super) document: Document,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SavedVersionData {
    pub(super) info: ProjectVersion,
    pub(super) document: DocumentData,
}

#[derive(Serialize)]
pub(super) struct SavedVersionView<'a> {
    pub(super) info: &'a ProjectVersion,
    pub(super) document: DocumentView<'a>,
}

pub(super) fn check_version_metadata(
    versions: &[SavedVersionData],
    revision: u64,
) -> Result<(), ProjectError> {
    if versions.len() > MAX_PROJECT_VERSIONS {
        return Err(ProjectError::InvalidDocument(
            "too many named project versions".into(),
        ));
    }
    let mut ids = HashSet::new();
    for version in versions {
        let info = &version.info;
        if !valid_id(&info.id)
            || !valid_name(&info.name)
            || info.created_revision == 0
            || info.captured_revision >= revision
            || info.created_revision > revision
            || info.captured_revision.saturating_add(1) < info.created_revision
            || !ids.insert(info.id.as_str())
        {
            return Err(ProjectError::InvalidDocument(
                "invalid named project version metadata".into(),
            ));
        }
    }
    Ok(())
}

fn valid_id(id: &str) -> bool {
    id.len() <= MAX_ID_BYTES && crate::valid_layer_id(id)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.trim() == name
        && name.chars().count() <= MAX_NAME_CHARS
        && !name.chars().any(char::is_control)
}

fn check_name(name: &str) -> Result<(), ProjectError> {
    valid_name(name).then_some(()).ok_or_else(|| ProjectError::InvalidEdit(format!(
        "Version names require 1 to {MAX_NAME_CHARS} characters without control characters or surrounding space"
    )))
}

impl ProjectFile {
    /// Reads metadata for the locally retained named versions.
    pub fn named_versions(
        &self,
        expected_revision: Option<u64>,
    ) -> Result<ProjectVersions, ProjectError> {
        let project = self.load()?;
        if expected_revision.is_some_and(|expected| expected != project.revision) {
            return Err(ProjectError::Conflict {
                current_revision: project.revision,
            });
        }
        Ok(ProjectVersions {
            revision: project.revision,
            versions: project
                .versions
                .into_iter()
                .map(|version| version.info)
                .collect(),
            limit: MAX_PROJECT_VERSIONS,
        })
    }
}

impl StoredProject {
    pub(super) fn edit_version(
        &mut self,
        edit: ProjectVersionEdit,
        revision: u64,
    ) -> Result<(), ProjectError> {
        if !valid_id(edit.id()) {
            return Err(ProjectError::InvalidEdit(format!(
                "Version IDs require a letter or underscore followed by at most {} letters, digits, dots, dashes or underscores",
                MAX_ID_BYTES - 1
            )));
        }
        let existing = self
            .versions
            .iter()
            .position(|version| version.info.id == edit.id());
        // A metadata-only write keeps the saved artwork's review ID and redo stack.
        self.review_mut();
        if let ProjectVersionEdit::Create { id, name } = edit {
            check_name(&name)?;
            if existing.is_some() {
                return Err(ProjectError::InvalidEdit(format!(
                    "Version ID {id:?} already exists"
                )));
            }
            if self.versions.len() == MAX_PROJECT_VERSIONS {
                return Err(ProjectError::InvalidEdit(format!(
                    "A project supports up to {MAX_PROJECT_VERSIONS} named versions"
                )));
            }
            self.versions.push(SavedVersion {
                info: ProjectVersion {
                    id,
                    name,
                    created_revision: revision,
                    captured_revision: self.revision,
                },
                document: self.document.clone(),
            });
            return Ok(());
        }
        let index = existing.ok_or_else(|| {
            ProjectError::InvalidEdit(format!("Unknown project version {:?}", edit.id()))
        })?;
        match edit {
            ProjectVersionEdit::Create { .. } => unreachable!(),
            ProjectVersionEdit::Rename { name, .. } => {
                check_name(&name)?;
                self.versions[index].info.name = name;
            }
            ProjectVersionEdit::Replace { confirm: true, .. } => {
                let version = &mut self.versions[index];
                version.document = self.document.clone();
                version.info.captured_revision = self.revision;
            }
            ProjectVersionEdit::Delete { confirm: true, .. } => {
                self.versions.remove(index);
            }
            ProjectVersionEdit::Replace { confirm: false, .. }
            | ProjectVersionEdit::Delete { confirm: false, .. } => {
                return Err(ProjectError::InvalidEdit(
                    "Replacing or deleting a named version requires confirmation".into(),
                ));
            }
            ProjectVersionEdit::Restore { .. } => {
                self.commit_document(self.versions[index].document.clone(), revision);
            }
        }
        Ok(())
    }
}
