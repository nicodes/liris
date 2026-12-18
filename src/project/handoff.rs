use serde::Serialize;

use super::{MAX_FILE_BYTES, ProjectError, ProjectFile, store};

/// Maximum UTF-8 byte length of a local project handoff note.
pub const PROJECT_HANDOFF_MAX_BYTES: usize = 8 * 1024;

#[derive(Debug, Serialize)]
pub struct ProjectHandoff {
    pub revision: u64,
    pub note: Option<String>,
}

pub(super) fn validate_handoff(note: &str) -> Result<(), String> {
    if note.is_empty() || note.len() > PROJECT_HANDOFF_MAX_BYTES {
        return Err("Use a nonempty handoff note of at most 8 KiB, or clear the note".into());
    }
    if note
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err("The handoff note contains a control character".into());
    }
    Ok(())
}

impl ProjectFile {
    /// Reads the local note from one saved revision.
    pub fn read_handoff(&self, expected: Option<u64>) -> Result<ProjectHandoff, ProjectError> {
        let project = self.load()?;
        if expected.is_some_and(|revision| revision != project.revision) {
            return Err(ProjectError::Conflict {
                current_revision: project.revision,
            });
        }
        Ok(ProjectHandoff {
            revision: project.revision,
            note: project.handoff,
        })
    }

    /// Replaces or clears local project metadata without changing artwork history.
    pub fn edit_handoff(
        &self,
        expected: u64,
        note: Option<String>,
    ) -> Result<ProjectHandoff, ProjectError> {
        let note = note
            .map(|note| {
                if note.contains('\r') {
                    note.replace("\r\n", "\n").replace('\r', "\n")
                } else {
                    note
                }
            })
            .filter(|note| !note.is_empty());
        if let Some(note) = &note {
            validate_handoff(note).map_err(ProjectError::InvalidEdit)?;
        }
        let _lock = self.lock()?;
        let mut project = self.load()?;
        if project.revision != expected {
            return Err(ProjectError::Conflict {
                current_revision: project.revision,
            });
        }
        let next = expected
            .checked_add(1)
            .ok_or(ProjectError::RevisionOverflow)?;
        // Keep the current artwork revision stable as the optimistic write counter advances.
        project.review_mut();
        project.revision = next;
        project.handoff = note;
        let history = (project.past.len(), project.future.len());
        let bytes = project.encode(MAX_FILE_BYTES as usize)?;
        if history != (project.past.len(), project.future.len()) {
            return Err(ProjectError::OutputTooLarge);
        }
        store(self.path(), &bytes, true)?;
        Ok(ProjectHandoff {
            revision: project.revision,
            note: project.handoff,
        })
    }
}
