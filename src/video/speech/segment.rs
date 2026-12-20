use std::collections::BTreeMap;

use liris::{
    Document, ProjectEdit, ProjectError, ProjectFile,
    recordings::{
        RecordingEdit,
        transcript::{Segment, SegmentCorrection, SegmentId, WordId},
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const DISPLAY_LIMIT: usize = 32;
const SEGMENT_WORD_LIMIT: usize = 128;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Read {
    recording: String,
    segment: SegmentId,
    word: Option<WordId>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    recording: String,
    patch: SegmentCorrection,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Apply {
    correction: Request,
    review: String,
}

fn selected<'a>(doc: &'a Document, recording: &str, id: SegmentId) -> Result<&'a Segment, String> {
    doc.recording(recording)?
        .transcript
        .as_ref()
        .ok_or("This recording has no transcript")?
        .segment(id)
}

fn header(segment: &Segment) -> Value {
    json!({"id":segment.id,"start_us":segment.start_us,"end_us":segment.end_us,
        "text":segment.text,"word_count":segment.words.len()})
}

pub(super) fn read(doc: &Document, revision: u64, request: Read) -> Result<Value, ProjectError> {
    let segment =
        selected(doc, &request.recording, request.segment).map_err(ProjectError::InvalidEdit)?;
    let offset = request
        .word
        .map(|id| {
            segment
                .words
                .iter()
                .position(|word| word.id == id)
                .map(|position| {
                    position
                        .saturating_sub(SEGMENT_WORD_LIMIT / 2)
                        .min(segment.words.len().saturating_sub(SEGMENT_WORD_LIMIT))
                })
                .ok_or_else(|| {
                    ProjectError::InvalidEdit(
                        "This word does not belong to the requested transcript segment".into(),
                    )
                })
        })
        .transpose()?
        .unwrap_or(0);
    let words = &segment.words[offset..(offset + SEGMENT_WORD_LIMIT).min(segment.words.len())];
    Ok(
        json!({"revision":revision,"recording":request.recording,"segment":header(segment),"words":words,"word_offset":offset,"focus_word":request.word}),
    )
}

fn differences(mut before: BTreeMap<String, Value>, after: BTreeMap<String, Value>) -> Value {
    let mut count = 0;
    let mut rows = Vec::new();
    let mut add = |id, prior: Value, next: Value| {
        if prior != next {
            count += 1;
            if rows.len() < DISPLAY_LIMIT {
                rows.push(json!({"id":id,"before":prior,"after":next}));
            }
        }
    };
    for (id, next) in after {
        let prior = before.remove(&id).unwrap_or(Value::Null);
        add(id, prior, next);
    }
    for (id, prior) in before {
        add(id, prior, Value::Null);
    }
    json!({"count":count,"shown":rows})
}

#[derive(Default)]
struct Dependencies {
    captions: BTreeMap<String, Value>,
    graphics: BTreeMap<String, Value>,
}

impl Dependencies {
    fn read(doc: &Document) -> Result<Self, String> {
        if doc.resolve_episode_program()?.is_none() {
            return Ok(Self::default());
        }
        let publication = doc.preview_episode_publication()?;
        let mut captions: BTreeMap<_, _> = publication
            .cues
            .into_iter()
            .map(|cue| (cue.cue.id.clone(), json!(cue)))
            .collect();
        captions.extend(
            publication
                .removed_corrections
                .into_iter()
                .map(|cue| (cue.id, json!({"removed_correction":cue.text}))),
        );
        let graphics = if doc.episode_graphics().is_empty() {
            BTreeMap::new()
        } else {
            doc.inspect_episode_graphics()?
                .into_iter()
                .map(|status| {
                    (
                        status.item.spec.id,
                        json!({"range":status.range,"diagnostics":status.diagnostics}),
                    )
                })
                .collect()
        };
        Ok(Self { captions, graphics })
    }
}

pub(super) fn preview(
    doc: &Document,
    revision: u64,
    request: &Request,
) -> Result<Value, ProjectError> {
    let invalid = ProjectError::InvalidEdit;
    let original = selected(doc, &request.recording, request.patch.segment).map_err(invalid)?;
    let edited = doc
        .preview_transcript_segment_correction(&request.recording, request.patch.clone())
        .map_err(invalid)?;
    let updated = selected(&edited, &request.recording, request.patch.segment).map_err(invalid)?;
    let before = Dependencies::read(doc).map_err(invalid)?;
    let after = Dependencies::read(&edited).map_err(invalid)?;
    let words = original
        .words
        .iter()
        .zip(&updated.words)
        .filter(|(old, new)| old != new)
        .map(|(old, new)| json!({"id":old.id,"before":old,"after":new}))
        .collect::<Vec<_>>();
    let mut result = json!({"revision":revision,"recording":request.recording,
        "before":header(original),"after":header(updated),"words":words,
        "captions":differences(before.captions,after.captions),
        "graphics":differences(before.graphics,after.graphics),
        "cut_timing_changed":false});
    let source = doc.recording(&request.recording).map_err(invalid)?;
    let payload =
        serde_json::to_vec(&(request, source, &result)).map_err(|e| invalid(e.to_string()))?;
    result["review"] = json!(format!("{:x}", Sha256::digest(payload)));
    Ok(result)
}

pub(super) fn apply(
    project: &ProjectFile,
    doc: &Document,
    revision: u64,
    apply: Apply,
) -> Result<Value, ProjectError> {
    let review = preview(doc, revision, &apply.correction)?;
    if review["review"].as_str() != Some(apply.review.as_str()) {
        return Err(ProjectError::InvalidEdit(
            "Preview this exact segment correction before applying".into(),
        ));
    }
    let Request {
        recording,
        patch: correction,
    } = apply.correction;
    let id = correction.segment;
    let saved = project.update(
        Some(revision),
        ProjectEdit::Recording(RecordingEdit::CorrectTranscriptSegment {
            id: recording,
            correction,
        }),
    )?;
    Ok(json!({"revision":saved.revision,"segment":id}))
}
