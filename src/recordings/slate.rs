//! Editorial logging attached to the saved recording identity.
use serde::{Deserialize, Serialize};

use super::RecordingSource;
use crate::Document;
use crate::report_find::{Needle, Search, scan};

const SHORT_BYTES: usize = 128;
const LONG_BYTES: usize = 1024;

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Slate {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub scene: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub take: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub shot: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub camera_angle: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub log_note: String,
}

/// Omission keeps a field. An empty string clears it.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Patch {
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::present"
    )]
    pub scene: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::present"
    )]
    pub take: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::present"
    )]
    pub shot: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::present"
    )]
    pub camera_angle: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::present"
    )]
    pub description: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::present"
    )]
    pub log_note: Option<String>,
}

impl Slate {
    pub(super) fn is_empty(&self) -> bool {
        self.fields().iter().all(|(_, value, _)| value.is_empty())
    }

    fn fields(&self) -> [(&'static str, &str, bool); 6] {
        [
            ("scene", &self.scene, false),
            ("take", &self.take, false),
            ("shot", &self.shot, false),
            ("camera_angle", &self.camera_angle, false),
            ("description", &self.description, true),
            ("log_note", &self.log_note, true),
        ]
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        for (name, value, long) in self.fields() {
            let limit = if long { LONG_BYTES } else { SHORT_BYTES };
            if value.len() > limit
                || value
                    .chars()
                    .any(|ch| ch.is_control() && !(long && ch == '\n'))
                || (value.trim().is_empty() && !value.is_empty())
            {
                return Err(format!(
                    "Recording slate {name} requires at most {limit} UTF-8 bytes, visible text or an empty value, and no unsupported control characters"
                ));
            }
        }
        Ok(())
    }

    fn patched(&self, patch: &Patch) -> Result<Self, String> {
        let after = Self {
            scene: patch.scene.as_ref().unwrap_or(&self.scene).clone(),
            take: patch.take.as_ref().unwrap_or(&self.take).clone(),
            shot: patch.shot.as_ref().unwrap_or(&self.shot).clone(),
            camera_angle: patch
                .camera_angle
                .as_ref()
                .unwrap_or(&self.camera_angle)
                .clone(),
            description: patch
                .description
                .as_ref()
                .unwrap_or(&self.description)
                .clone(),
            log_note: patch.log_note.as_ref().unwrap_or(&self.log_note).clone(),
        };
        after.validate()?;
        if after == *self {
            return Err("Recording slate already has those values".into());
        }
        Ok(after)
    }
}

#[derive(Debug, Serialize)]
pub struct Use<'a> {
    scope: &'static str,
    id: &'a str,
    start_us: u64,
    end_us: u64,
}

#[derive(Debug, Serialize)]
pub struct Entry<'a> {
    pub id: &'a str,
    pub slate: &'a Slate,
    pub uses: Vec<Use<'a>>,
}

#[derive(Debug, Serialize)]
pub struct Preview<'a> {
    pub revision: u64,
    pub id: &'a str,
    pub before: &'a Slate,
    pub after: Slate,
    pub uses: Vec<Use<'a>>,
    pub plan: String,
}

pub struct Edit {
    pub(crate) id: String,
    pub(crate) patch: Patch,
    pub(crate) plan: String,
}

fn contains(text: &str, needle: &Needle) -> bool {
    let mut found = false;
    scan(text, needle, |_| found = true);
    found
}

impl Document {
    fn slate_uses(&self, id: &str) -> Vec<Use<'_>> {
        let draft = self.episode_draft();
        let program = self.episode_program();
        let draft_choices = draft
            .into_iter()
            .flat_map(|draft| draft.choices.iter())
            .map(|choice| ("draft_choice", choice.clip.id.as_str(), &choice.clip.source));
        let program_shots = program
            .into_iter()
            .flat_map(|program| program.clips.iter())
            .map(|shot| ("program_shot", shot.id.as_str(), &shot.source));
        let draft_moments = draft
            .into_iter()
            .flat_map(|draft| draft.brief.protected.iter())
            .map(|moment| ("draft_protected_moment", moment.id.as_str(), &moment.source));
        let program_moments = program
            .into_iter()
            .flat_map(|program| program.brief.protected.iter())
            .map(|moment| {
                (
                    "program_protected_moment",
                    moment.id.as_str(),
                    &moment.source,
                )
            });
        draft_choices
            .chain(program_shots)
            .chain(draft_moments)
            .chain(program_moments)
            .filter(|(_, _, source)| source.recording == id)
            .map(|(scope, id, source)| Use {
                scope,
                id,
                start_us: source.start_us,
                end_us: source.end_us,
            })
            .collect()
    }

    /// Reads editorial logging without probing media or exposing filesystem paths.
    pub fn read_recording_slates(
        &self,
        id: Option<&str>,
        query: Option<&str>,
    ) -> Result<Vec<Entry<'_>>, String> {
        let needle = query
            .map(|query| {
                Needle::multiline(&Search {
                    query: query.to_owned(),
                    case_sensitive: false,
                    whole_word: false,
                })
            })
            .transpose()?;
        let matched = |source: &RecordingSource| {
            needle.as_ref().is_none_or(|needle| {
                contains(&source.id, needle)
                    || source
                        .slate
                        .fields()
                        .iter()
                        .any(|(_, value, _)| contains(value, needle))
            })
        };
        let candidates = if let Some(id) = id {
            std::slice::from_ref(self.recording(id)?)
        } else {
            self.recordings()
        };
        let mut entries = candidates
            .iter()
            .filter(|source| matched(source))
            .map(|source| Entry {
                id: &source.id,
                slate: &source.slate,
                uses: self.slate_uses(&source.id),
            })
            .collect::<Vec<_>>();
        entries.sort_by_key(|entry| entry.id);
        Ok(entries)
    }

    pub(crate) fn preview_recording_slate(
        &self,
        path: &std::path::Path,
        revision: u64,
        id: &str,
        patch: &Patch,
    ) -> Result<Preview<'_>, String> {
        use sha2::{Digest, Sha256};
        let source = self.recording(id)?;
        let after = source.slate.patched(patch)?;
        let uses = self.slate_uses(id);
        let path = path
            .canonicalize()
            .map_err(|_| "Recording slate review project path is unavailable")?;
        let mut digest = Sha256::new();
        digest.update(b"liris-recording-slate-v1\0");
        digest.update(path.as_os_str().as_encoded_bytes());
        digest.update([0]);
        digest.update(
            serde_json::to_vec(&(
                revision,
                &source.id,
                &source.sha256,
                source.byte_length,
                patch,
                &source.slate,
                &after,
                &uses,
            ))
            .map_err(|error| error.to_string())?,
        );
        let plan = format!("{:x}", digest.finalize());
        Ok(Preview {
            revision,
            id: &source.id,
            before: &source.slate,
            after,
            uses,
            plan,
        })
    }

    pub(crate) fn apply_recording_slate(
        &mut self,
        path: &std::path::Path,
        revision: u64,
        edit: Edit,
    ) -> Result<(), String> {
        let preview = self.preview_recording_slate(path, revision, &edit.id, &edit.patch)?;
        if preview.plan != edit.plan {
            return Err("Recording slate review no longer matches; preview the edit again".into());
        }
        let after = preview.after;
        let source = std::sync::Arc::make_mut(&mut self.recordings)
            .iter_mut()
            .find(|source| source.id == edit.id)
            .expect("reviewed recording ID");
        source.slate = after;
        Ok(())
    }
}
