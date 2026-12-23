mod caption_pass;
mod captions;
pub use caption_pass::{
    CaptionPassCue, CaptionPassEdit, CaptionPassReview, CaptionPassSpec, CaptionPassStatus,
};
pub use captions::EpisodeCue;
pub(crate) use captions::frame_at_or_after;

use std::path::Path;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::EpisodeResolution;
use crate::{CaptionFormat, Document, ProjectError, TimelineMarkerKind, recordings::RecordingRoot};

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Publication {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    captions: BTreeMap<String, Override>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    passes: BTreeMap<String, caption_pass::SavedPass>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    metadata: BTreeMap<MetadataField, Override>,
    /// Titles by chapter ID. A title for `clip:ID` starts a chapter at that clip.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    chapters: BTreeMap<String, Override>,
    /// Older projects list the markers here that count as chapters. Each marker
    /// of the kind chapter counts now.
    #[serde(default, rename = "markers", skip_serializing)]
    _markers: serde::de::IgnoredAny,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    captions_from_graphics: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Override {
    text: String,
    basis: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MetadataField {
    Title,
    Description,
    ShowNotes,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum PublicationEdit {
    Caption {
        id: String,
        text: Option<String>,
    },
    Metadata {
        field: MetadataField,
        text: Option<String>,
    },
    Chapter {
        id: String,
        text: Option<String>,
    },
    CaptionsFromGraphics {
        enabled: bool,
    },
}

#[derive(Clone, Debug, Serialize)]
pub struct PublicationText {
    pub text: String,
    pub generated: String,
    pub edited: bool,
    pub stale: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct PublicationCue {
    #[serde(flatten)]
    pub cue: EpisodeCue,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub correction: Option<PublicationText>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub reviewed_pass: bool,
}

impl PublicationCue {
    /// The words are on the screen already, so they are never burned into the picture.
    pub(crate) fn repeats_a_graphic(&self) -> bool {
        self.cue.id.starts_with("graphic:")
    }

    pub fn text(&self) -> &str {
        self.correction
            .as_ref()
            .map_or(&self.cue.text, |correction| &correction.text)
    }
}

#[derive(Debug, Serialize)]
pub struct PublicationChapter {
    pub id: String,
    pub start_us: u64,
    pub title: PublicationText,
}

#[derive(Debug, Serialize)]
pub struct RemovedOverride {
    pub id: String,
    pub text: String,
}

#[derive(Debug, Serialize)]
pub struct PublicationPreview {
    pub duration_us: u64,
    pub cues: Vec<PublicationCue>,
    pub fields: BTreeMap<MetadataField, PublicationText>,
    pub chapters: Vec<PublicationChapter>,
    pub removed_corrections: Vec<RemovedOverride>,
    pub removed_chapters: Vec<RemovedOverride>,
    /// Rules of video platforms that the chapters break. They do not stop an export.
    pub chapter_problems: Vec<String>,
    pub captions_from_graphics: bool,
    pub missing_transcripts: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub caption_passes: Vec<CaptionPassStatus>,
}

pub struct PublicationFrame {
    pub frame: u32,
    pub source_recording: String,
    pub source_time_us: u64,
    pub held_picture_frame: Option<u32>,
    pub cue: Option<PublicationCue>,
    pub dissolve: Option<super::ResolvedEpisodeDissolve>,
    pub png: Vec<u8>,
}

fn digest(input: &impl Serialize) -> String {
    let raw = serde_json::to_vec(input).expect("episode delivery data is serializable");
    format!("{:x}", Sha256::digest(raw))
}

fn text_view(generated: &str, basis: &str, changed: Option<&Override>) -> PublicationText {
    PublicationText {
        text: changed.map_or_else(|| generated.to_owned(), |edited| edited.text.clone()),
        generated: generated.to_owned(),
        edited: changed.is_some(),
        stale: changed.is_some_and(|edited| edited.basis != basis),
    }
}

fn short(text: &str, limit: usize) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(limit)
        .collect()
}

/// A time as video platforms read it in a description: `0:00`, `12:05`, `1:02:05`.
fn stamp(start: u64) -> String {
    let seconds = start / 1_000_000;
    let [hours, minutes, seconds] = [seconds / 3600, seconds / 60 % 60, seconds % 60];
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

const MIN_CHAPTERS: usize = 3;
const MIN_CHAPTER_US: u64 = 10_000_000;

fn chapter_problems(chapters: &[PublicationChapter], duration_us: u64) -> Vec<String> {
    let mut problems = Vec::new();
    let Some(first) = chapters.first() else {
        return problems;
    };
    if first.start_us != 0 {
        problems.push(format!(
            "The first chapter must start at 0:00. {} starts at {}.",
            first.id,
            stamp(first.start_us)
        ));
    }
    if chapters.len() < MIN_CHAPTERS {
        problems.push(format!(
            "A list needs at least {MIN_CHAPTERS} chapters. This one has {}.",
            chapters.len()
        ));
    }
    let ends = chapters[1..]
        .iter()
        .map(|chapter| chapter.start_us)
        .chain([duration_us]);
    for (chapter, end) in chapters.iter().zip(ends) {
        let length = end.saturating_sub(chapter.start_us);
        if length < MIN_CHAPTER_US {
            problems.push(format!(
                "Each chapter needs at least 10 seconds. {} at {} has {:.1}.",
                chapter.id,
                stamp(chapter.start_us),
                length as f64 / 1e6
            ));
        }
    }
    problems
}

fn metadata_limit(field: MetadataField) -> usize {
    match field {
        MetadataField::Title => 100,
        MetadataField::Description => 5_000,
        MetadataField::ShowNotes => 8_000,
    }
}

fn valid_copy(value: &str, limit: usize, multiline: bool) -> bool {
    !value.trim().is_empty()
        && value.len() <= limit
        && value
            .chars()
            .all(|ch| !ch.is_control() || multiline && ch == '\n')
}

fn valid_basis(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

impl Publication {
    pub(super) fn validate(&self) -> Result<(), String> {
        self.validate_caption_passes()?;
        if self.captions.len() > 4_000 || self.chapters.len() > 384 {
            return Err("Episode delivery adjustments exceed their limits".into());
        }
        for (id, correction) in &self.captions {
            if !valid_copy(id, 192, false) {
                return Err(format!("Caption correction {id:?} has an invalid ID"));
            }
            if !valid_basis(&correction.basis) {
                return Err(format!(
                    "Caption correction {id:?} has an invalid source basis"
                ));
            }
            captions::validate_text(&correction.text)?;
        }
        for (field, value) in &self.metadata {
            if !valid_basis(&value.basis)
                || !valid_copy(
                    &value.text,
                    metadata_limit(*field),
                    *field != MetadataField::Title,
                )
            {
                return Err("Invalid publication copy override".into());
            }
        }
        if self.chapters.iter().any(|(id, value)| {
            !valid_copy(id, 192, false)
                || !valid_basis(&value.basis)
                || !valid_copy(&value.text, 160, false)
        }) {
            return Err("Invalid publication chapter title".into());
        }
        Ok(())
    }
}

impl PublicationPreview {
    pub fn write_sidecar(&self, format: CaptionFormat, path: &Path) -> Result<usize, ProjectError> {
        let text = self.sidecar(format).map_err(ProjectError::InvalidEdit)?;
        crate::project::store(path, text.as_bytes(), false)?;
        Ok(text.len())
    }

    pub fn write_metadata(&self, path: &Path) -> Result<usize, ProjectError> {
        let metadata = self.metadata().map_err(ProjectError::InvalidEdit)?;
        let raw = serde_json::to_vec_pretty(&metadata).map_err(ProjectError::InvalidProject)?;
        crate::project::store(path, &raw, false)?;
        Ok(raw.len())
    }

    fn validate_caption_pass_delivery(&self) -> Result<(), String> {
        if self.caption_passes.iter().any(|pass| pass.state == "stale") {
            return Err("Review or clear stale caption passes before delivering captions".into());
        }
        if self.cues.len() > captions::MAX_CUES {
            return Err("The effective caption list exceeds 4,000 cues".into());
        }
        Ok(())
    }

    pub(crate) fn validate_caption_delivery(&self) -> Result<(), String> {
        self.validate_caption_pass_delivery()?;
        if !self.removed_corrections.is_empty()
            || self
                .cues
                .iter()
                .any(|cue| cue.correction.as_ref().is_some_and(|change| change.stale))
        {
            return Err("Review the stale caption corrections before exporting".into());
        }
        Ok(())
    }

    pub fn sidecar(&self, format: CaptionFormat) -> Result<String, String> {
        self.validate_caption_delivery()?;
        if self.cues.is_empty() {
            return Err("No approved spoken ranges have caption timing".into());
        }
        crate::timeline::captions::write_times(
            format,
            self.cues
                .iter()
                .map(|cue| (cue.cue.start_us / 1000, cue.cue.end_us / 1000, cue.text())),
        )
    }

    pub fn metadata(&self) -> Result<serde_json::Value, String> {
        if !self.removed_chapters.is_empty() || self.fields.values().any(|field| field.stale) {
            return Err(
                "Review stale publication copy, and clear the chapters of removed clips, before exporting".into(),
            );
        }
        let mut fields = self
            .fields
            .iter()
            .map(|(field, value)| (field, value.text.clone()))
            .collect::<BTreeMap<_, _>>();
        if !self.chapters.is_empty()
            && self.chapter_problems.is_empty()
            && let Some(description) = fields.get_mut(&MetadataField::Description)
        {
            let lines = self.chapter_lines();
            if !description.contains(lines.trim_end()) {
                let copy = description.trim_end();
                let gap = if copy.is_empty() { "" } else { "\n\n" };
                *description = format!("{copy}{gap}{}", lines.trim_end());
            }
        }
        let chapters: Vec<_> = self.chapters.iter().map(|chapter| serde_json::json!({
            "start_us":chapter.start_us,"timestamp":stamp(chapter.start_us),"title":chapter.title.text,
        })).collect();
        Ok(serde_json::json!({
            "copy":fields,"chapters":chapters,"chapter_problems":self.chapter_problems,
            "duration_us":self.duration_us
        }))
    }

    /// The chapters as lines of a video description.
    pub fn chapter_lines(&self) -> String {
        self.chapters
            .iter()
            .map(|chapter| format!("{} {}\n", stamp(chapter.start_us), chapter.title.text))
            .collect()
    }
}

impl Document {
    /// Previews a verified original frame on the approved timeline with an optional native caption overlay.
    pub fn preview_episode_caption_frame(
        &self,
        root: &RecordingRoot,
        frame: u32,
        burn: bool,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<PublicationFrame, String> {
        let (output, recording, source_time_us) = self.publication_source_time(frame)?;
        let time = captions::frame_us(frame, output.clock);
        let preview = self.preview_episode_publication()?;
        if burn {
            preview.validate_caption_pass_delivery()?;
        }
        let cue = preview
            .cues
            .into_iter()
            .find(|item| item.cue.start_us <= time && time < item.cue.end_us);
        let [width, height] = self.episode_preview_size()?.map(f64::from);
        let fit = (1280.0 / width).min(720.0 / height).min(1.0);
        let size = [width, height].map(|side| ((side * fit / 2.0).round() as u32).max(1) * 2);
        let picture = self.episode_preview_picture(root, &output, frame, size, cancelled)?;
        let png = match cue.as_ref().filter(|cue| burn && !cue.repeats_a_graphic()) {
            Some(cue) => crate::timeline::captions::burn_caption_on_picture(
                &picture,
                size[0],
                size[1],
                cue.text(),
            )?,
            None => picture,
        };
        let held_picture_frame = output
            .clip_at_frame(frame)
            .filter(|clip| clip.has_held_picture(frame))
            .map(|clip| clip.picture_frame(frame));
        Ok(PublicationFrame {
            frame,
            held_picture_frame,
            source_recording: recording,
            source_time_us,
            cue,
            dissolve: output.dissolve_at(frame).cloned(),
            png,
        })
    }

    pub fn preview_episode_publication(&self) -> Result<PublicationPreview, String> {
        let approved = self
            .resolve_episode_program()?
            .ok_or("Apply an approved episode before drafting captions or publication copy")?;
        let empty = Publication::default();
        let state = self
            .episode
            .as_ref()
            .and_then(|episode| episode.publication.as_ref())
            .unwrap_or(&empty);
        let generated = captions::generate(self, &approved)?;
        // A chapter of a clip follows the clip when the cut changes. It wins over a
        // marker at the same time.
        let mut chapters = BTreeMap::new();
        for marker in self.timeline_markers.iter().filter(|marker| {
            marker.kind == TimelineMarkerKind::Chapter && marker.start < approved.frame_count
        }) {
            let start_us = captions::frame_us(marker.start, approved.clock);
            let id = format!("marker:{}", marker.id);
            let name = short(&marker.name, 72);
            let title = text_view(&name, "", state.chapters.get(&id));
            chapters.insert(start_us, (id, title));
        }
        for clip in &approved.clips {
            let id = format!("clip:{}", clip.clip.id);
            if let Some(title) = state.chapters.get(&id) {
                let start_us = captions::frame_us(clip.start_frame, approved.clock);
                chapters.insert(start_us, (id, text_view(&title.text, "", Some(title))));
            }
        }
        let chapters: Vec<_> = chapters
            .into_iter()
            .map(|(start_us, (id, mut title))| {
                title.stale = false;
                PublicationChapter {
                    id,
                    start_us,
                    title,
                }
            })
            .collect();
        let duration_us = captions::frame_us(approved.frame_count, approved.clock);
        let chapter_problems = chapter_problems(&chapters, duration_us);
        let title = generated
            .first()
            .map_or_else(|| "Episode".into(), |cue| short(&cue.text, 76));
        let description = generated
            .iter()
            .take(6)
            .map(|cue| short(&cue.text, 100))
            .collect::<Vec<_>>()
            .join(" ");
        let notes = chapters
            .iter()
            .map(|chapter| format!("{} {}", stamp(chapter.start_us), chapter.title.text))
            .collect::<Vec<_>>()
            .join("\n");
        let fields = [
            (MetadataField::Title, title),
            (MetadataField::Description, description),
            (MetadataField::ShowNotes, notes),
        ]
        .into_iter()
        .map(|(field, value)| {
            (
                field,
                text_view(&value, &digest(&value), state.metadata.get(&field)),
            )
        })
        .collect();
        let missing_transcripts = approved
            .clips
            .iter()
            .filter_map(|clip| {
                self.recording(&clip.clip.source.recording)
                    .ok()
                    .filter(|source| source.transcript.is_none())
                    .map(|source| source.id.clone())
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let (mut cues, caption_passes, replaced) =
            caption_pass::effective(self, &approved, state, &generated);
        let mut dormant = BTreeSet::new();
        for pass in caption_passes.iter().filter(|pass| pass.state == "active") {
            dormant.extend(pass.hidden_corrections.iter().map(|item| item.id.as_str()));
        }
        cues.extend(
            generated
                .into_iter()
                .filter(|cue| !replaced.contains(&cue.clip))
                .map(|cue| {
                    let correction = state
                        .captions
                        .get(&cue.id)
                        .map(|changed| text_view(&cue.text, &digest(&cue), Some(changed)));
                    PublicationCue {
                        cue,
                        correction,
                        reviewed_pass: false,
                    }
                }),
        );
        cues.sort_by_key(|cue| (cue.cue.start_us, cue.cue.end_us));
        let removed = |input: &BTreeMap<String, Override>, exists: &dyn Fn(&str) -> bool| {
            input
                .iter()
                .filter(|(id, _)| !exists(id))
                .map(|(id, value)| RemovedOverride {
                    id: id.clone(),
                    text: value.text.clone(),
                })
                .collect()
        };
        let removed_corrections = removed(&state.captions, &|id| {
            dormant.contains(id) || cues.iter().any(|cue| cue.cue.id == id)
        });
        let removed_chapters = removed(&state.chapters, &|id| match id.split_once(':') {
            Some(("clip", clip)) => approved.clips.iter().any(|item| item.clip.id == clip),
            Some(("marker", marker)) => self.timeline_markers.iter().any(|item| {
                item.id == marker
                    && item.kind == TimelineMarkerKind::Chapter
                    && item.start < approved.frame_count
            }),
            _ => false,
        });
        Ok(PublicationPreview {
            duration_us,
            cues,
            fields,
            chapters,
            removed_corrections,
            removed_chapters,
            chapter_problems,
            captions_from_graphics: state.captions_from_graphics,
            missing_transcripts,
            caption_passes,
        })
    }

    pub(crate) fn edit_episode_publication(&mut self, edit: PublicationEdit) -> Result<(), String> {
        let view = self.preview_episode_publication()?;
        let mut episode = self
            .episode
            .as_deref()
            .cloned()
            .ok_or("Apply an approved episode first")?;
        let state = episode.publication.get_or_insert_with(Publication::default);
        match edit {
            PublicationEdit::Caption {
                id,
                text: Some(text),
            } => {
                let cue = view
                    .cues
                    .iter()
                    .find(|cue| cue.cue.id == id)
                    .ok_or("Unknown delivered caption cue")?;
                if cue.reviewed_pass {
                    return Err("Revise the reviewed caption pass to change this cue".into());
                }
                state.captions.insert(
                    id,
                    Override {
                        text,
                        basis: digest(&cue.cue),
                    },
                );
            }
            PublicationEdit::Caption { id, text: None } => {
                state.captions.remove(&id);
            }
            PublicationEdit::Metadata {
                field,
                text: Some(text),
            } => {
                state.metadata.insert(
                    field,
                    Override {
                        text,
                        basis: digest(&view.fields[&field].generated),
                    },
                );
            }
            PublicationEdit::Metadata { field, text: None } => {
                state.metadata.remove(&field);
            }
            PublicationEdit::Chapter {
                id,
                text: Some(text),
            } => {
                let known = match id.split_once(':') {
                    Some(("clip", clip)) => self
                        .episode_program()
                        .is_some_and(|program| program.clips.iter().any(|item| item.id == clip)),
                    _ => view.chapters.iter().any(|chapter| chapter.id == id),
                };
                if !known {
                    return Err(format!(
                        "Unknown chapter {id:?}. Use clip:ID to start a chapter at an approved clip, or marker:ID to rename a chapter marker"
                    ));
                }
                let basis = digest(&text);
                state.chapters.insert(id, Override { text, basis });
            }
            PublicationEdit::Chapter { id, text: None } => {
                state.chapters.remove(&id);
            }
            PublicationEdit::CaptionsFromGraphics { enabled } => {
                state.captions_from_graphics = enabled;
            }
        }
        state.validate()?;
        self.episode = Some(Arc::new(episode));
        Ok(())
    }

    pub(crate) fn publication_source_time(
        &self,
        frame: u32,
    ) -> Result<(EpisodeResolution, String, u64), String> {
        let output = self
            .resolve_episode_program()?
            .ok_or("Apply an approved episode first")?;
        let clip = output
            .clip_at_frame(frame)
            .ok_or("Caption preview frame is outside the approved movie")?;
        let speed = clip
            .clip
            .speed
            .unwrap_or(crate::recordings::RecordingRational {
                numerator: 1,
                denominator: 1,
            });
        let offset = u128::from(frame - clip.start_frame)
            * 1_000_000
            * u128::from(output.clock.denominator)
            * u128::from(speed.numerator)
            / (u128::from(output.clock.numerator) * u128::from(speed.denominator));
        let time = (u128::from(clip.clip.source.start_us) + offset)
            .min(u128::from(clip.clip.source.end_us - 1)) as u64;
        let source = clip.clip.source.recording.clone();
        Ok((output, source, time))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chapter_times_and_rules_match_video_platforms() {
        assert_eq!(
            [0, 59_999_999, 725_000_000, 3_725_000_000].map(stamp),
            ["0:00", "0:59", "12:05", "1:02:05"]
        );
        let chapters = |starts: &[u64]| -> Vec<_> {
            starts
                .iter()
                .map(|start| PublicationChapter {
                    id: format!("clip:c{start}"),
                    start_us: start * 1_000_000,
                    title: text_view("Part", "", None),
                })
                .collect()
        };
        let check = |starts: &[u64]| chapter_problems(&chapters(starts), 60_000_000);
        assert!(check(&[]).is_empty());
        assert!(check(&[0, 10, 50]).is_empty());
        let late = check(&[1, 20, 52]);
        assert!(late[0].contains("clip:c1 starts at 0:01"), "{late:?}");
        assert!(late[1].contains("clip:c52 at 0:52 has 8.0"), "{late:?}");
        assert!(check(&[0, 30])[0].contains("at least 3"));
    }

    #[test]
    fn older_projects_with_public_markers_still_open() {
        let state: Publication = serde_json::from_str(r#"{"markers":["intro"]}"#).unwrap();
        assert_eq!(serde_json::to_string(&state).unwrap(), "{}");
    }
}
