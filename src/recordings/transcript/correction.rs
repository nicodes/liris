use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::{Segment, SegmentId, Transcript, WordId};

const MAX_WORD_EDITS: usize = 128;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SegmentCorrection {
    pub segment: SegmentId,
    #[serde(default, deserialize_with = "crate::present")]
    pub start_us: Option<u64>,
    #[serde(default, deserialize_with = "crate::present")]
    pub end_us: Option<u64>,
    #[serde(default, deserialize_with = "crate::present")]
    pub text: Option<String>,
    #[serde(default)]
    pub words: Vec<WordCorrection>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WordCorrection {
    pub id: WordId,
    #[serde(default, deserialize_with = "crate::present")]
    pub start_us: Option<u64>,
    #[serde(default, deserialize_with = "crate::present")]
    pub end_us: Option<u64>,
    #[serde(default, deserialize_with = "crate::present")]
    pub text: Option<String>,
}

impl Transcript {
    pub fn segment(&self, id: SegmentId) -> Result<&Segment, String> {
        self.segments()
            .iter()
            .find(|segment| segment.id == id)
            .ok_or_else(|| "Unknown transcript segment ID for this recording".into())
    }

    pub fn correct_segment(&self, correction: SegmentCorrection) -> Result<Self, String> {
        if correction.words.len() > MAX_WORD_EDITS {
            return Err("Correct up to 128 existing words per segment edit".into());
        }
        let original = self.segment(correction.segment)?;
        let mut updated = original.clone();
        updated.start_us = correction.start_us.unwrap_or(updated.start_us);
        updated.end_us = correction.end_us.unwrap_or(updated.end_us);
        if let Some(text) = correction.text {
            updated.text = text;
        }
        let mut seen = HashSet::new();
        for edit in correction.words {
            if !seen.insert(edit.id) {
                return Err("Each word ID may be corrected once".into());
            }
            let word = updated
                .words
                .iter_mut()
                .find(|word| word.id == edit.id)
                .ok_or("Every corrected word must belong to the selected segment")?;
            let before = word.clone();
            word.start_us = edit.start_us.unwrap_or(word.start_us);
            word.end_us = edit.end_us.unwrap_or(word.end_us);
            if (word.start_us, word.end_us) != (before.start_us, before.end_us)
                && word.start_us >= word.end_us
            {
                return Err("A manually timed word needs a positive duration".into());
            }
            if let Some(text) = edit.text {
                word.text = text;
            }
            if *word != before {
                word.confidence = None;
            }
        }
        if &updated == original {
            return Err("The correction does not change the selected transcript segment".into());
        }
        updated.confidence = None;
        let mut data = (*self.data).clone();
        let current = data
            .segments
            .iter_mut()
            .find(|segment| segment.id == updated.id)
            .expect("the correction originated in this transcript");
        *current = updated;
        Self::new(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> Transcript {
        serde_json::from_value(json!({
            "format":1,"source_sha256":"a".repeat(64),"duration_us":20000,"audio_stream":1,
            "segments":[
                {"id":1,"start_us":100,"end_us":4000,"text":"The light.","confidence":0.9,
                 "words":[{"id":1,"start_us":100,"end_us":900,"text":"The","confidence":0.8},
                          {"id":2,"start_us":2000,"end_us":3200,"text":"light.","confidence":0.9}]},
                {"id":2,"start_us":5500,"end_us":8000,"text":"Door closes."},
            ]
        }))
        .unwrap()
    }

    fn patch(value: serde_json::Value) -> SegmentCorrection {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn segment_timing_preserves_omitted_words_identity_and_unrelated_segments() {
        let original = fixture();
        let updated = original
            .correct_segment(patch(json!({
                "segment":1,"start_us":150,"text":"The lamp.",
                "words":[{"id":1,"start_us":150},{"id":2,"text":"lamp."}]
            })))
            .unwrap();
        let segment = updated.segment(SegmentId(1)).unwrap();
        assert_eq!(segment.start_us, 150);
        assert_eq!(segment.end_us, 4000);
        assert_eq!(segment.text, "The lamp.");
        assert_eq!(segment.confidence, None);
        assert_eq!(segment.words[0].id, WordId(1));
        assert_eq!(segment.words[0].text, "The");
        assert_eq!(segment.words[0].end_us, 900);
        assert_eq!(segment.words[1].end_us, 3200);
        assert_eq!(segment.words[1].confidence, None);
        assert_eq!(updated.segments()[1], original.segments()[1]);
        assert_eq!(original.segments()[0].text, "The light.");
    }

    #[test]
    fn invalid_partial_word_ranges_are_atomic_and_wordless_segments_remain_editable() {
        let transcript = fixture();
        for value in [
            json!({"segment":1,"end_us":3000}),
            json!({"segment":1,"words":[{"id":2,"start_us":3200}]}),
            json!({"segment":1,"words":[{"id":2,"text":"a"},{"id":2,"text":"b"}]}),
            json!({"segment":2,"words":[{"id":1,"end_us":500}]}),
            json!({"segment":2,"start_us":1000,"end_us":22000}),
            json!({"segment":1,"start_us":100}),
        ] {
            assert!(transcript.correct_segment(patch(value)).is_err());
        }
        let wordless = transcript
            .correct_segment(patch(json!({
                "segment":2,"start_us":5800,"end_us":8500,"text":"Door shuts."
            })))
            .unwrap();
        let segment = wordless.segment(SegmentId(2)).unwrap();
        assert_eq!((segment.start_us, segment.end_us), (5800, 8500));
        assert!(segment.words.is_empty());
        assert_eq!(segment.text, "Door shuts.");
    }
}
