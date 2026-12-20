//! Non-destructive source choices and the independently approved episode program.
pub mod audio;
pub mod brand;
pub mod graphics;
mod publication;
mod speech;
pub mod thumbnail;
pub use publication::{
    EpisodeCue, MetadataField, PublicationChapter, PublicationCue, PublicationEdit,
    PublicationFrame, PublicationPreview, PublicationText,
};
mod picture;
mod timing;
pub use speech::{SpeechEvidence, SpeechPause, SpeechSearch, SpeechSearchResults, SpeechSelection};
pub(crate) use timing::picture_source_phase;

use std::{collections::HashSet, sync::Arc};

use serde::{Deserialize, Serialize};

use crate::{
    Document,
    recordings::{RecordingRational, RecordingSource},
};

pub const MAX_EPISODE_CLIPS: usize = 256;
pub const EPISODE_SAMPLE_RATE: u32 = 48_000;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SourceRange {
    pub recording: String,
    pub start_us: u64,
    pub end_us: u64,
}

impl SourceRange {
    fn validate(&self, doc: &Document) -> Result<(), String> {
        let source = doc.recording(&self.recording)?;
        if self.start_us >= self.end_us || self.end_us > source.duration_us {
            return Err(format!(
                "Range {}–{} µs falls outside recording {:?} or has no duration",
                self.start_us, self.end_us, self.recording
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProtectedMoment {
    pub id: String,
    pub source: SourceRange,
    pub label: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EpisodeBrief {
    pub audience: String,
    pub target_duration_us: u64,
    #[serde(default)]
    pub protected: Vec<ProtectedMoment>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum EpisodeTransition {
    #[default]
    Cut,
    /// Dip at the outgoing boundary without changing the program duration.
    DipToBlack { duration_us: u64 },
    /// Video-only dissolve centered at the boundary to the named next shot.
    CrossDissolve { to: String, frames: u32 },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EpisodeClip {
    pub id: String,
    pub source: SourceRange,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<RecordingRational>,
    #[serde(default)]
    pub transition: EpisodeTransition,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EpisodeProposal {
    pub brief: EpisodeBrief,
    pub clips: Vec<EpisodeClip>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EpisodeDecision {
    #[default]
    Pending,
    Accepted,
    Rejected,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EpisodeChoice {
    pub clip: EpisodeClip,
    pub decision: EpisodeDecision,
    pub locked: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EpisodeDraft {
    pub brief: EpisodeBrief,
    pub choices: Vec<EpisodeChoice>,
    pub reviewed_revision: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovedEpisode {
    pub brief: EpisodeBrief,
    pub clips: Vec<EpisodeClip>,
    pub clock: RecordingRational,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Episode {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    draft: Option<EpisodeDraft>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    program: Option<ApprovedEpisode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    audio: Option<audio::EpisodeAudioSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    publication: Option<publication::Publication>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    graphics: Vec<graphics::EpisodeGraphic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    brand: Option<brand::InstalledBrand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    thumbnail: Option<thumbnail::ThumbnailProvenance>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum EpisodeEdit {
    Save {
        proposal: EpisodeProposal,
    },
    Decide {
        id: String,
        decision: EpisodeDecision,
    },
    Trim {
        id: String,
        start_us: u64,
        end_us: u64,
    },
    TrimSpeech {
        id: String,
        selection: SpeechSelection,
    },
    StageSpeech {
        id: String,
        selection: SpeechSelection,
        reason: String,
        #[serde(default)]
        brief: Option<EpisodeBrief>,
    },
    Move {
        id: String,
        index: usize,
    },
    Dissolve {
        id: String,
        to: String,
        frames: Option<u32>,
    },
    Lock {
        id: String,
        locked: bool,
    },
    Review,
    Apply,
}

#[derive(Clone, Debug, Serialize)]
pub struct ResolvedEpisodeClip {
    pub clip: EpisodeClip,
    pub start_frame: u32,
    pub end_frame: u32,
    pub start_sample: u64,
    pub end_sample: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ResolvedEpisodeDissolve {
    pub from: String,
    pub to: String,
    pub start_frame: u32,
    pub cut_frame: u32,
    pub end_frame: u32,
    #[serde(skip)]
    pub(crate) outgoing_index: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct EpisodeResolution {
    pub brief: EpisodeBrief,
    pub clock: RecordingRational,
    pub duration_us: u64,
    pub frame_count: u32,
    pub sample_count: u64,
    pub clips: Vec<ResolvedEpisodeClip>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dissolves: Vec<ResolvedEpisodeDissolve>,
    pub kept: Vec<SourceRange>,
    pub omitted: Vec<SourceRange>,
    pub uncovered_protected: Vec<String>,
}

impl EpisodeResolution {
    pub(crate) fn dissolve_at(&self, frame: u32) -> Option<&ResolvedEpisodeDissolve> {
        self.dissolves
            .get(
                self.dissolves
                    .partition_point(|item| item.end_frame <= frame),
            )
            .filter(|item| item.start_frame <= frame)
    }
    pub fn clip_at_frame(&self, frame: u32) -> Option<&ResolvedEpisodeClip> {
        self.clips
            .get(self.clips.partition_point(|item| item.end_frame <= frame))
    }

    pub fn clip_at_sample(&self, sample: u64) -> Option<&ResolvedEpisodeClip> {
        self.clips
            .get(self.clips.partition_point(|item| item.end_sample <= sample))
    }
}

#[derive(Serialize)]
pub(crate) struct EpisodeView<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    draft: Option<&'a EpisodeDraft>,
    #[serde(skip_serializing_if = "Option::is_none")]
    program: Option<&'a ApprovedEpisode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    audio: Option<&'a audio::EpisodeAudioSettings>,
    #[serde(skip_serializing_if = "Option::is_none")]
    publication: Option<&'a publication::Publication>,
    #[serde(skip_serializing_if = "<[graphics::EpisodeGraphic]>::is_empty")]
    graphics: &'a [graphics::EpisodeGraphic],
    #[serde(skip_serializing_if = "Option::is_none")]
    brand: Option<brand::InstalledBrandView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thumbnail: Option<&'a thumbnail::ThumbnailProvenance>,
}

impl Episode {
    pub(crate) fn view(&self, references: bool) -> EpisodeView<'_> {
        EpisodeView {
            draft: self.draft.as_ref(),
            program: self.program.as_ref(),
            audio: self.audio.as_ref(),
            publication: self.publication.as_ref(),
            graphics: &self.graphics,
            brand: self.brand.as_ref().map(|brand| brand.view(references)),
            thumbnail: self.thumbnail.as_ref(),
        }
    }

    fn is_empty(&self) -> bool {
        self.draft.is_none()
            && self.program.is_none()
            && self.audio.is_none()
            && self.publication.is_none()
            && self.brand.is_none()
            && self.graphics.is_empty()
            && self.thumbnail.is_none()
    }

    pub(crate) fn hydrate_brand(
        &mut self,
        fonts: &crate::FontPool,
        assets: &mut brand::BrandAssetReader,
    ) -> Result<(), String> {
        if let Some(brand) = &mut self.brand {
            brand.hydrate(fonts, assets)?;
        }
        Ok(())
    }

    pub(crate) fn installed_brand(&self) -> Option<&brand::InstalledBrand> {
        self.brand.as_ref()
    }

    pub(crate) fn brand_fonts(&self) -> impl Iterator<Item = &str> {
        self.brand.iter().flat_map(brand::InstalledBrand::font_ids)
    }
}

impl Document {
    pub fn episode_draft(&self) -> Option<&EpisodeDraft> {
        self.episode.as_ref()?.draft.as_ref()
    }

    pub fn episode_program(&self) -> Option<&ApprovedEpisode> {
        self.episode.as_ref()?.program.as_ref()
    }

    pub fn resolve_episode_program(&self) -> Result<Option<EpisodeResolution>, String> {
        self.episode_program()
            .map(|program| {
                timing::resolve(
                    &program.brief,
                    program.clips.iter(),
                    program.clock,
                    self.recordings(),
                )
            })
            .transpose()
    }

    pub fn preview_episode_proposal(
        &self,
        proposal: &EpisodeProposal,
    ) -> Result<EpisodeResolution, String> {
        self.validate_episode_proposal(&proposal.brief, proposal.clips.iter())?;
        timing::resolve(
            &proposal.brief,
            proposal.clips.iter(),
            self.episode_clock()?,
            self.recordings(),
        )
    }

    pub fn resolve_episode_draft(&self) -> Result<Option<EpisodeResolution>, String> {
        self.episode_draft()
            .map(|draft| {
                timing::resolve(
                    &draft.brief,
                    draft.included(),
                    self.episode_clock()?,
                    self.recordings(),
                )
            })
            .transpose()
    }

    fn episode_clock(&self) -> Result<RecordingRational, String> {
        let clock = self
            .timeline_clock()
            .ok_or("Create a Video timeline before planning an episode")?;
        Ok(RecordingRational {
            numerator: clock.numerator,
            denominator: clock.denominator,
        })
    }

    pub(crate) fn episode_references_recording(&self, id: &str) -> bool {
        let checks = |brief: &EpisodeBrief| {
            brief
                .protected
                .iter()
                .any(|item| item.source.recording == id)
        };
        self.episode_draft().is_some_and(|draft| {
            checks(&draft.brief)
                || draft
                    .choices
                    .iter()
                    .any(|item| item.clip.source.recording == id)
        }) || self.episode_program().is_some_and(|program| {
            checks(&program.brief) || program.clips.iter().any(|item| item.source.recording == id)
        })
    }

    pub(crate) fn validate_episode(&self) -> Result<(), String> {
        self.validate_episode_graphics()?;
        if let Some(thumbnail) = self.thumbnail_provenance() {
            thumbnail.validate()?;
        }
        if let Some(brand) = self
            .episode
            .as_deref()
            .and_then(|episode| episode.brand.as_ref())
        {
            brand.validate(&self.font_assets)?;
        }
        if let Some(settings) = self.episode_audio() {
            settings.validate()?;
        }
        if let Some(publication) = self
            .episode
            .as_ref()
            .and_then(|episode| episode.publication.as_ref())
        {
            publication.validate()?;
        }
        if let Some(draft) = self.episode_draft() {
            self.validate_episode_proposal(
                &draft.brief,
                draft.choices.iter().map(|choice| &choice.clip),
            )?;
        }
        if let Some(program) = self.episode_program() {
            self.validate_episode_proposal(&program.brief, program.clips.iter())?;
            let resolution = self.resolve_episode_program()?.expect("approved episode");
            if !resolution.uncovered_protected.is_empty()
                || self.episode_clock()? != program.clock
                || self.require_timeline()?.frames != resolution.frame_count
            {
                return Err("The approved episode must retain its protected moments and timeline clock and length".into());
            }
        }
        Ok(())
    }

    fn validate_episode_proposal<'a>(
        &self,
        brief: &EpisodeBrief,
        clips: impl Iterator<Item = &'a EpisodeClip>,
    ) -> Result<(), String> {
        check_text(&brief.audience, "Episode audience")?;
        if brief.target_duration_us == 0 {
            return Err("Episode target duration must be positive".into());
        }
        check_ids(brief.protected.iter().map(|item| item.id.as_str()))?;
        for item in &brief.protected {
            item.source.validate(self)?;
            check_text(&item.label, "Protected moment label")?;
        }
        let clips: Vec<_> = clips.collect();
        if clips.is_empty() {
            return Err("An episode proposal needs at least one clip".into());
        }
        check_ids(clips.iter().map(|clip| clip.id.as_str()))?;
        for clip in clips {
            clip.source.validate(self)?;
            check_text(&clip.reason, "Episode clip reason")?;
            if clip
                .speed
                .is_some_and(|ratio| ratio.denominator == 0 || ratio.numerator == 0)
            {
                return Err("Episode clip speed requires a positive ratio".into());
            }
            if matches!(
                clip.transition,
                EpisodeTransition::DipToBlack { duration_us: 0 }
            ) {
                return Err("Dip to black requires a positive duration".into());
            }
            if let EpisodeTransition::CrossDissolve { to, frames } = &clip.transition
                && (!(2..=60).contains(frames) || !frames.is_multiple_of(2) || to == &clip.id)
            {
                return Err(
                    "A centered dissolve needs another shot and an even duration of 2 to 60 frames"
                        .into(),
                );
            }
        }
        Ok(())
    }

    pub(crate) fn edit_episode(
        &mut self,
        edit: EpisodeEdit,
        current: u64,
        next: u64,
    ) -> Result<(), String> {
        let mut episode = self.episode.as_deref().cloned().unwrap_or_default();
        let mut draft = match &edit {
            EpisodeEdit::Save { proposal } => {
                self.preview_episode_proposal(proposal)?;
                let choices = proposal
                    .clips
                    .iter()
                    .cloned()
                    .map(|clip| EpisodeChoice {
                        clip,
                        decision: EpisodeDecision::Pending,
                        locked: false,
                    })
                    .collect();
                if episode
                    .draft
                    .as_ref()
                    .is_some_and(|draft| draft.choices.iter().any(|choice| choice.locked))
                {
                    return Err("Unlock the locked choices before replacing the draft".into());
                }
                EpisodeDraft {
                    brief: proposal.brief.clone(),
                    choices,
                    reviewed_revision: next,
                }
            }
            EpisodeEdit::StageSpeech { brief, .. } if episode.draft.is_none() => EpisodeDraft {
                brief: brief
                    .clone()
                    .ok_or("Set an episode audience and target duration for the first choice")?,
                choices: Vec::new(),
                reviewed_revision: current,
            },
            EpisodeEdit::StageSpeech { brief: Some(_), .. } => {
                return Err("Keep the saved brief when adding a choice to a draft".into());
            }
            _ => episode.draft.take().ok_or("Save an episode draft first")?,
        };
        if !matches!(edit, EpisodeEdit::Review | EpisodeEdit::Save { .. })
            && draft.reviewed_revision != current
        {
            return Err(
                "The episode draft needs re-review against the current project revision".into(),
            );
        }
        match edit {
            EpisodeEdit::Save { .. } | EpisodeEdit::Review => {}
            EpisodeEdit::Decide { id, decision } => draft.unlocked(&id)?.decision = decision,
            EpisodeEdit::Trim {
                id,
                start_us,
                end_us,
            } => draft.trim_choice(self.recordings(), &id, start_us, end_us)?,
            EpisodeEdit::TrimSpeech { id, selection } => {
                let evidence = self.speech_range(&selection)?;
                let choice = draft.unlocked(&id)?;
                if choice.clip.source.recording != evidence.source.recording {
                    return Err("Transcript trim must use the choice's recording".into());
                }
                draft.trim_choice(
                    self.recordings(),
                    &id,
                    evidence.source.start_us,
                    evidence.source.end_us,
                )?;
            }
            EpisodeEdit::StageSpeech {
                id,
                selection,
                reason,
                ..
            } => {
                let evidence = self.speech_range(&selection)?;
                draft.choices.push(EpisodeChoice {
                    clip: EpisodeClip {
                        id,
                        source: evidence.source,
                        reason,
                        speed: None,
                        transition: EpisodeTransition::Cut,
                    },
                    decision: EpisodeDecision::Pending,
                    locked: false,
                });
            }
            EpisodeEdit::Move { id, index } => draft.move_to(&id, index)?,
            EpisodeEdit::Dissolve { id, to, frames } => {
                if frames.is_some() && draft.choices[draft.index(&to)?].locked {
                    return Err("Unlock the incoming choice before setting its dissolve".into());
                }
                let outgoing = draft.unlocked(&id)?;
                if let Some(frames) = frames {
                    outgoing.clip.transition = EpisodeTransition::CrossDissolve { to, frames };
                } else if matches!(&outgoing.clip.transition, EpisodeTransition::CrossDissolve { to: next, .. } if *next == to)
                {
                    outgoing.clip.transition = EpisodeTransition::Cut;
                } else {
                    return Err("This dissolve does not connect the requested choices".into());
                }
            }
            EpisodeEdit::Lock { id, locked } => {
                let index = draft.index(&id)?;
                draft.choices[index].locked = locked;
            }
            EpisodeEdit::Apply => {
                if draft
                    .choices
                    .iter()
                    .any(|choice| choice.decision == EpisodeDecision::Pending)
                {
                    return Err(
                        "Accept or reject every draft choice before applying the episode".into(),
                    );
                }
                let clips: Vec<_> = draft.included().cloned().collect();
                if clips.is_empty() {
                    return Err("Accept at least one draft choice".into());
                }
                let clock = self.episode_clock()?;
                let program =
                    timing::resolve(&draft.brief, clips.iter(), clock, self.recordings())?;
                if !program.uncovered_protected.is_empty() {
                    return Err(format!(
                        "The approved choices omit protected moments: {}",
                        program.uncovered_protected.join(", ")
                    ));
                }
                let mut timeline = self.require_timeline()?;
                timeline.frames = program.frame_count;
                self.set_timeline(timeline)?;
                episode.program = Some(ApprovedEpisode {
                    brief: draft.brief.clone(),
                    clips,
                    clock,
                });
            }
        }
        self.validate_episode_proposal(
            &draft.brief,
            draft.choices.iter().map(|choice| &choice.clip),
        )?;
        timing::resolve(
            &draft.brief,
            draft.included(),
            self.episode_clock()?,
            self.recordings(),
        )?;
        draft.reviewed_revision = next;
        episode.draft = Some(draft);
        self.episode = Some(Arc::new(episode));
        Ok(())
    }
}

impl EpisodeDraft {
    fn trim_choice(
        &mut self,
        recordings: &[RecordingSource],
        id: &str,
        start_us: u64,
        end_us: u64,
    ) -> Result<(), String> {
        let before = timing::coverage(&self.brief, self.included(), recordings).2;
        let clip = &mut self.unlocked(id)?.clip;
        clip.source.start_us = start_us;
        clip.source.end_us = end_us;
        let after = timing::coverage(&self.brief, self.included(), recordings).2;
        if after.iter().any(|moment| !before.contains(moment)) {
            return Err("This trim would exclude a protected moment".into());
        }
        Ok(())
    }
    fn index(&self, id: &str) -> Result<usize, String> {
        self.choices
            .iter()
            .position(|item| item.clip.id == id)
            .ok_or_else(|| format!("Unknown episode choice {id:?}"))
    }
    fn unlocked(&mut self, id: &str) -> Result<&mut EpisodeChoice, String> {
        let index = self.index(id)?;
        let item = &mut self.choices[index];
        if item.locked {
            return Err(format!("Episode choice {id:?} is locked"));
        }
        Ok(item)
    }
    fn move_to(&mut self, id: &str, index: usize) -> Result<(), String> {
        let from = self.index(id)?;
        let lo = from.min(index);
        let hi = from.max(index);
        let affected = self
            .choices
            .get(lo..=hi)
            .ok_or("Episode position is outside the draft")?;
        if affected.iter().any(|item| item.locked) {
            return Err("The move would reorder a locked episode choice".into());
        }
        let item = self.choices.remove(from);
        self.choices.insert(index, item);
        Ok(())
    }
    fn included(&self) -> impl Iterator<Item = &EpisodeClip> {
        self.choices
            .iter()
            .filter(|item| item.decision != EpisodeDecision::Rejected)
            .map(|item| &item.clip)
    }
}

fn check_ids<'a>(ids: impl Iterator<Item = &'a str>) -> Result<(), String> {
    let mut seen = HashSet::new();
    for id in ids {
        if id.len() > 128 || !crate::valid_layer_id(id) || !seen.insert(id) {
            return Err(format!("Invalid or duplicate episode ID {id:?}"));
        }
        if seen.len() > MAX_EPISODE_CLIPS {
            return Err(format!(
                "An episode supports at most {MAX_EPISODE_CLIPS} choices or protected moments"
            ));
        }
    }
    Ok(())
}

fn check_text(value: &str, field: &str) -> Result<(), String> {
    if value.trim().is_empty() || value.len() > 1024 || value.chars().any(char::is_control) {
        return Err(format!("{field} must contain 1–1024 bytes of text"));
    }
    Ok(())
}
