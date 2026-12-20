use std::collections::BTreeSet;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{
    EpisodeCue, EpisodeResolution, Publication, PublicationCue, RemovedOverride, captions, digest,
    valid_basis,
};
use crate::{
    Document,
    episode::{ResolvedEpisodeClip, SourceRange},
    recordings::RecordingRational,
};

const MAX_PASSES: usize = 16;
const MAX_PASS_CUES: usize = 512;
const MAX_TOTAL_PASS_CUES: usize = 4000;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CaptionPassCue {
    id: String,
    start_us: u64,
    end_us: u64,
    text: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CaptionPassSpec {
    pub clip: String,
    cues: Vec<CaptionPassCue>,
    #[serde(default)]
    acknowledge_corrections: BTreeSet<String>,
    #[serde(default)]
    allow_uncovered: bool,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum CaptionPassEdit {
    Apply {
        pass: CaptionPassSpec,
        review: String,
    },
    Clear {
        clip: String,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct CoverageGap {
    cue: String,
    start_us: u64,
    end_us: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SavedPass {
    spec: CaptionPassSpec,
    basis: String,
    correction_basis: String,
    uncovered: Vec<CoverageGap>,
}

#[derive(Debug, Serialize)]
pub struct CaptionPassStatus {
    pub clip: String,
    pub state: &'static str,
    pub reason: Option<String>,
    pub saved: CaptionPassSpec,
    pub hidden_corrections: Vec<RemovedOverride>,
}

#[derive(Debug, Serialize)]
pub struct CaptionPassReview {
    pub clip: String,
    pub start_us: u64,
    pub duration_us: u64,
    pub generated: Vec<CaptionPassCue>,
    pub saved: Option<CaptionPassSpec>,
    pub saved_stale_reason: Option<String>,
    pub hidden_corrections: Vec<RemovedOverride>,
    pub blockers: Vec<String>,
    uncovered: Vec<CoverageGap>,
    pub review: Option<String>,
}

fn clip_id(value: &str) -> bool {
    value.len() <= 64 && crate::valid_layer_id(value)
}

fn speed(clip: &ResolvedEpisodeClip) -> RecordingRational {
    clip.clip.speed.unwrap_or(RecordingRational {
        numerator: 1,
        denominator: 1,
    })
}

#[derive(Clone, Copy)]
struct Window {
    start: u64,
    end: u64,
}

impl Window {
    fn for_clip(clip: &ResolvedEpisodeClip, clock: RecordingRational) -> Self {
        Self {
            start: captions::frame_us(clip.start_frame, clock)
                .max(captions::sample_us(clip.start_sample)),
            end: captions::frame_us(clip.end_frame, clock)
                .min(captions::sample_us(clip.end_sample)),
        }
    }

    fn duration(self) -> u64 {
        self.end.saturating_sub(self.start)
    }
}

impl CaptionPassSpec {
    fn validate(&self) -> Result<(), String> {
        if !clip_id(&self.clip)
            || self.cues.is_empty()
            || self.cues.len() > MAX_PASS_CUES
            || self.acknowledge_corrections.len() > 4000
            || self
                .acknowledge_corrections
                .iter()
                .any(|id| !super::valid_copy(id, 192, false))
        {
            return Err(format!(
                "Choose one approved clip and 1 to {MAX_PASS_CUES} reviewed cues"
            ));
        }
        let mut used = BTreeSet::new();
        let mut end = 0;
        for cue in &self.cues {
            if !clip_id(&cue.id) || !used.insert(&cue.id) {
                return Err("Reviewed cue IDs must be unique valid IDs of at most 64 bytes".into());
            }
            if cue.start_us >= cue.end_us || cue.start_us < end {
                return Err(
                    "Reviewed cues need positive, ordered intervals with no overlap".into(),
                );
            }
            captions::validate_text(&cue.text)?;
            if cue.text.ends_with('\n') {
                return Err("A reviewed cue cannot end with a blank caption line".into());
            }
            end = cue.end_us;
        }
        Ok(())
    }

    fn validate_window(&self, window: Window, clock: RecordingRational) -> Result<(), String> {
        self.validate()?;
        for cue in &self.cues {
            if cue.end_us > window.duration() {
                return Err(format!(
                    "Reviewed cue {} is outside the approved clip playback interval",
                    cue.id
                ));
            }
            let start = window.start + cue.start_us;
            let end = window.start + cue.end_us;
            if start / 1000 >= end / 1000
                || captions::frame_at_or_after(start, clock)
                    >= captions::frame_at_or_after(end, clock)
            {
                return Err(format!(
                    "Reviewed cue {} must occupy a sidecar millisecond and at least one movie frame",
                    cue.id
                ));
            }
        }
        Ok(())
    }
}

impl Publication {
    pub(super) fn validate_caption_passes(&self) -> Result<(), String> {
        if self.passes.len() > MAX_PASSES
            || self
                .passes
                .values()
                .map(|pass| pass.spec.cues.len())
                .sum::<usize>()
                > MAX_TOTAL_PASS_CUES
        {
            return Err("Episode caption passes exceed their document limit".into());
        }
        for (clip, pass) in &self.passes {
            pass.spec.validate()?;
            if *clip != pass.spec.clip
                || !valid_basis(&pass.basis)
                || !valid_basis(&pass.correction_basis)
                || pass.uncovered.len() > 4_000 + MAX_PASS_CUES
                || pass.uncovered.iter().any(|gap| {
                    gap.start_us >= gap.end_us || !super::valid_copy(&gap.cue, 192, false)
                })
            {
                return Err("Invalid saved caption pass evidence".into());
            }
        }
        Ok(())
    }

    fn corrections_for(&self, clip: &str) -> Vec<RemovedOverride> {
        let prefix = format!("{clip}:");
        self.captions
            .iter()
            .filter(|(id, _)| id.starts_with(&prefix))
            .map(|(id, value)| RemovedOverride {
                id: id.clone(),
                text: value.text.clone(),
            })
            .collect()
    }
}

fn basis(
    doc: &Document,
    clip: &ResolvedEpisodeClip,
    clock: RecordingRational,
    window: Window,
) -> Result<String, String> {
    let source = &clip.clip.source;
    let recording = doc.recording(&source.recording)?;
    let transcript = recording
        .transcript
        .as_ref()
        .ok_or("The approved clip needs a saved source transcript before reviewing captions")?;
    let segments: Vec<_> = transcript
        .segments()
        .iter()
        .take_while(|part| part.start_us < source.end_us)
        .filter(|part| part.end_us > source.start_us)
        .collect();
    if segments.is_empty() {
        return Err("The saved transcript has no evidence intersecting this approved clip".into());
    }
    Ok(digest(&(
        source,
        &recording.sha256,
        speed(clip),
        clock,
        window.duration(),
        clip.end_frame - clip.start_frame,
        clip.end_sample - clip.start_sample,
        segments,
    )))
}

fn local_cues(generated: &[EpisodeCue], clip: &str, window: Window) -> Vec<CaptionPassCue> {
    generated
        .iter()
        .filter(|cue| cue.clip == clip)
        .filter_map(|cue| {
            let start = cue.start_us.max(window.start);
            let end = cue.end_us.min(window.end);
            (start < end).then(|| CaptionPassCue {
                id: cue.id.clone(),
                start_us: start - window.start,
                end_us: end - window.start,
                text: cue.text.clone(),
            })
        })
        .collect()
}

fn uncovered(generated: &[CaptionPassCue], reviewed: &[CaptionPassCue]) -> Vec<CoverageGap> {
    let mut gaps = Vec::new();
    for old in generated {
        let mut cursor = old.start_us;
        let from = reviewed.partition_point(|cue| cue.end_us <= cursor);
        for new in reviewed[from..]
            .iter()
            .take_while(|cue| cue.start_us < old.end_us)
        {
            if new.start_us > cursor {
                gaps.push(CoverageGap {
                    cue: old.id.clone(),
                    start_us: cursor,
                    end_us: new.start_us,
                });
            }
            cursor = cursor.max(new.end_us);
        }
        if cursor < old.end_us {
            gaps.push(CoverageGap {
                cue: old.id.clone(),
                start_us: cursor,
                end_us: old.end_us,
            });
        }
    }
    gaps
}

fn acknowledged(spec: &CaptionPassSpec, hidden: &[RemovedOverride]) -> bool {
    hidden.len() == spec.acknowledge_corrections.len()
        && hidden
            .iter()
            .all(|item| spec.acknowledge_corrections.contains(&item.id))
}

impl Document {
    pub fn read_episode_caption_pass(&self, id: &str) -> Result<CaptionPassReview, String> {
        self.caption_pass_review(id, None, 0)
    }

    pub fn preview_episode_caption_pass(
        &self,
        spec: &CaptionPassSpec,
        revision: u64,
    ) -> Result<CaptionPassReview, String> {
        self.caption_pass_review(&spec.clip, Some(spec), revision)
    }

    fn caption_pass_review(
        &self,
        id: &str,
        proposed: Option<&CaptionPassSpec>,
        revision: u64,
    ) -> Result<CaptionPassReview, String> {
        let program = self
            .resolve_episode_program()?
            .ok_or("Apply an approved episode before reviewing captions")?;
        let clip = program
            .clips
            .iter()
            .find(|clip| clip.clip.id == id)
            .ok_or("Unknown approved clip for caption pass")?;
        let window = Window::for_clip(clip, program.clock);
        let empty = Publication::default();
        let state = self
            .episode
            .as_ref()
            .and_then(|episode| episode.publication.as_ref())
            .unwrap_or(&empty);
        let all_generated = captions::generate(self, &program)?;
        let generated = local_cues(&all_generated, id, window);
        let hidden_corrections = state.corrections_for(id);
        let saved = state.passes.get(id);
        let saved_stale_reason = saved.and_then(|pass| {
            resolve(self, &program, pass, &all_generated, &hidden_corrections).err()
        });
        let mut report = CaptionPassReview {
            clip: id.to_owned(),
            start_us: window.start,
            duration_us: window.duration(),
            generated,
            saved: saved.map(|pass| pass.spec.clone()),
            saved_stale_reason,
            hidden_corrections,
            blockers: Vec::new(),
            uncovered: Vec::new(),
            review: None,
        };
        if let Some(spec) = proposed {
            spec.validate_window(window, program.clock)?;
            let evidence = basis(self, clip, program.clock, window)?;
            report.uncovered = uncovered(&report.generated, &spec.cues);
            if !report.uncovered.is_empty() && !spec.allow_uncovered {
                report.blockers.push("Review the uncovered generated cue intervals and set allow_uncovered to true if intentional".into());
            }
            if !acknowledged(spec, &report.hidden_corrections) {
                report.blockers.push("Acknowledge the exact existing correction IDs that this pass will hide until cleared".into());
            }
            let (others, _, replaced) = effective(self, &program, state, &all_generated);
            let other_count = others.iter().filter(|cue| cue.cue.clip != id).count()
                + all_generated
                    .iter()
                    .filter(|cue| cue.clip != id && !replaced.contains(&cue.clip))
                    .count();
            let other_saved = state
                .passes
                .iter()
                .filter(|(id, _)| id.as_str() != spec.clip)
                .count();
            let other_saved_cues: usize = state
                .passes
                .iter()
                .filter(|(id, _)| id.as_str() != spec.clip)
                .map(|(_, item)| item.spec.cues.len())
                .sum();
            if other_saved >= MAX_PASSES || other_saved_cues + spec.cues.len() > MAX_TOTAL_PASS_CUES
            {
                report.blockers.push(
                    "Clear an existing caption pass to stay within the saved pass limits".into(),
                );
            }
            if other_count + spec.cues.len() > captions::MAX_CUES {
                report
                    .blockers
                    .push("The effective caption list would exceed 4,000 cues".into());
            }
            if report.blockers.is_empty() {
                report.review = Some(digest(&(
                    revision,
                    spec,
                    evidence,
                    &report.uncovered,
                    &report.hidden_corrections,
                )));
            }
        }
        Ok(report)
    }

    pub(crate) fn edit_episode_caption_pass(
        &mut self,
        revision: u64,
        edit: CaptionPassEdit,
    ) -> Result<(), String> {
        let mut episode = self
            .episode
            .as_deref()
            .cloned()
            .ok_or("Apply an approved episode first")?;
        let state = episode.publication.get_or_insert_with(Publication::default);
        match edit {
            CaptionPassEdit::Apply { pass, review } => {
                let checked = self.preview_episode_caption_pass(&pass, revision)?;
                if checked.review.as_deref() != Some(review.as_str()) {
                    return Err("Preview and approve this exact caption pass at the current revision before applying".into());
                }
                let program = self
                    .resolve_episode_program()?
                    .ok_or("Apply an approved episode first")?;
                let clip = program
                    .clips
                    .iter()
                    .find(|clip| clip.clip.id == pass.clip)
                    .ok_or("Unknown approved clip")?;
                let window = Window::for_clip(clip, program.clock);
                let basis = basis(self, clip, program.clock, window)?;
                state.passes.insert(
                    pass.clip.clone(),
                    SavedPass {
                        spec: pass,
                        basis,
                        correction_basis: digest(&checked.hidden_corrections),
                        uncovered: checked.uncovered,
                    },
                );
            }
            CaptionPassEdit::Clear { clip } => {
                state
                    .passes
                    .remove(&clip)
                    .ok_or("There is no saved caption pass for that clip")?;
            }
        }
        state.validate()?;
        self.episode = Some(Arc::new(episode));
        Ok(())
    }
}

pub(super) fn effective(
    doc: &Document,
    program: &EpisodeResolution,
    state: &Publication,
    generated: &[EpisodeCue],
) -> (
    Vec<PublicationCue>,
    Vec<CaptionPassStatus>,
    BTreeSet<String>,
) {
    let mut overrides = Vec::new();
    let mut statuses = Vec::new();
    let mut replaced = BTreeSet::new();
    for (id, pass) in &state.passes {
        let hidden = state.corrections_for(id);
        let result = resolve(doc, program, pass, generated, &hidden);
        let (state, reason) = match result {
            Ok(items) => {
                replaced.insert(id.clone());
                overrides.extend(items);
                ("active", None)
            }
            Err(reason) => ("stale", Some(reason)),
        };
        statuses.push(CaptionPassStatus {
            clip: id.clone(),
            state,
            reason,
            saved: pass.spec.clone(),
            hidden_corrections: hidden,
        });
    }
    (overrides, statuses, replaced)
}

fn resolve(
    doc: &Document,
    resolution: &EpisodeResolution,
    pass: &SavedPass,
    generated: &[EpisodeCue],
    hidden: &[RemovedOverride],
) -> Result<Vec<PublicationCue>, String> {
    let clip = resolution
        .clips
        .iter()
        .find(|clip| clip.clip.id == pass.spec.clip)
        .ok_or("The approved cut no longer contains this clip")?;
    let window = Window::for_clip(clip, resolution.clock);
    if basis(doc, clip, resolution.clock, window)? != pass.basis {
        return Err("The approved clip timing, source or transcript evidence changed".into());
    }
    pass.spec.validate_window(window, resolution.clock)?;
    if !acknowledged(&pass.spec, hidden)
        || digest(&hidden) != pass.correction_basis
        || uncovered(
            &local_cues(generated, &pass.spec.clip, window),
            &pass.spec.cues,
        ) != pass.uncovered
    {
        return Err("The generated coverage or hidden corrections changed".into());
    }
    let speed = speed(clip);
    let source_time = |time: u64| {
        let offset = time.saturating_sub(captions::sample_us(clip.start_sample));
        let span = (u128::from(offset) * u128::from(speed.numerator)
            / u128::from(speed.denominator)) as u64;
        (clip.clip.source.start_us + span).min(clip.clip.source.end_us)
    };
    Ok(pass
        .spec
        .cues
        .iter()
        .map(|cue| {
            let start = window.start + cue.start_us;
            let end = window.start + cue.end_us;
            PublicationCue {
                cue: EpisodeCue {
                    id: format!("pass:{}:{}", pass.spec.clip, cue.id),
                    clip: pass.spec.clip.clone(),
                    start_us: start,
                    end_us: end,
                    text: cue.text.clone(),
                    source: SourceRange {
                        recording: clip.clip.source.recording.clone(),
                        start_us: source_time(start),
                        end_us: source_time(end),
                    },
                    speaker: None,
                    estimated: false,
                },
                correction: None,
                reviewed_pass: true,
            }
        })
        .collect())
}
