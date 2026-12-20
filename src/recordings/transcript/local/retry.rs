use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    MAX_EDGE_OVERHANG_US, RecordingSource, Segment, Transcript, TranscriptionAdjustments,
    normalize_fresh_chunk, whisper_output,
};

pub const RETRY_MAX_DEPTH: usize = 2;
pub const RETRY_MAX_SPLITS: usize = 128;
pub const RETRY_EXTRA_SECONDS: u64 = 30 * 60;
pub const RETRY_MIN_WINDOW_US: u64 = 1_000_000;
pub const RETRY_RAW_TIMESTAMP_LIMIT_US: u64 = 60_000_000;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Window {
    pub start_us: u64,
    pub end_us: u64,
}

impl Window {
    fn length(self) -> u64 {
        self.end_us - self.start_us
    }

    fn halves(self) -> Option<[Self; 2]> {
        let middle = self.start_us + self.length() / 2;
        (middle - self.start_us >= RETRY_MIN_WINDOW_US).then_some([
            Self {
                start_us: self.start_us,
                end_us: middle,
            },
            Self {
                start_us: middle,
                end_us: self.end_us,
            },
        ])
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Split {
    pub window: Window,
    pub overhang_us: u64,
    pub children: [Window; 2],
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Sentinel {
    /// Audio supplied to the engine.
    pub window: Window,
    /// Engine-reported timestamps translated to the source clock, including padding.
    pub start_us: u64,
    pub end_us: u64,
    pub text: String,
    pub word_count: usize,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Recovery {
    pub retries: Vec<Split>,
    pub removed_sentinels: Vec<Sentinel>,
}

impl Recovery {
    pub(super) fn append(&mut self, other: Self) {
        self.retries.extend(other.retries);
        self.removed_sentinels.extend(other.removed_sentinels);
    }
}

fn sentinel(text: &str) -> bool {
    matches!(text, "[BLANK_AUDIO]" | ">> [BLANK_AUDIO]")
}

fn is_removable(segment: &Segment) -> bool {
    if !sentinel(&segment.text) {
        return false;
    }
    let mut words = segment.words.iter().map(|word| word.text.as_str());
    // Word assembly may retain the prefix as a separate word. The full segment
    // text must carry the exact spaced spelling in either case.
    matches!(
        (
            segment.text.as_str(),
            words.next(),
            words.next(),
            words.next()
        ),
        (_, None, None, None)
            | ("[BLANK_AUDIO]", Some("[BLANK_AUDIO]"), None, None)
            | (">> [BLANK_AUDIO]", Some(">>"), Some("[BLANK_AUDIO]"), None)
            | (
                ">> [BLANK_AUDIO]",
                Some(">>[BLANK_AUDIO]" | ">> [BLANK_AUDIO]"),
                None,
                None
            )
    )
}

pub(super) fn decode(
    source: &RecordingSource,
    output: &Value,
    window: Window,
) -> Result<Fresh, String> {
    let items = output["transcription"]
        .as_array()
        .filter(|items| items.len() <= super::MAX_SEGMENTS && output.get("segments").is_none())
        .ok_or("Overhang recovery requires bounded fresh whisper.cpp transcription JSON")?;
    // The ordinary parser ignores empty event text. In recovery mode also
    // require every supplied segment event to carry valid bounded offsets.
    for item in items {
        let start = super::super::offsets(item, "from")?;
        let end = super::super::offsets(item, "to")?;
        let text = item["text"]
            .as_str()
            .ok_or("Missing transcript segment text")?;
        if start > end
            || end > RETRY_RAW_TIMESTAMP_LIMIT_US
            || start == end && !text.trim().is_empty()
        {
            return Err(
                "Invalid or unsafe raw whisper.cpp segment timestamps during recovery".into(),
            );
        }
        if sentinel(text.trim())
            && let Some(tokens) = item.get("tokens").filter(|tokens| !tokens.is_null())
        {
            for token in tokens
                .as_array()
                .filter(|tokens| tokens.len() <= super::MAX_WORDS)
                .ok_or("Invalid token array on blank-audio marker")?
            {
                let token_start = super::super::offsets(token, "from")?;
                let token_end = super::super::offsets(token, "to")?;
                if token_start > token_end || token_end > RETRY_RAW_TIMESTAMP_LIMIT_US {
                    return Err("Invalid token timestamps on blank-audio marker".into());
                }
                super::super::confidence(token, "p")?;
            }
        }
        if text.trim().is_empty()
            && !super::super::cpp_words(
                item,
                text,
                output["model"]["vocab"].as_u64(),
                Some((start, end)),
            )?
            .is_empty()
        {
            return Err("Empty whisper.cpp segment contains timed words".into());
        }
    }
    let (language, mut segments) = whisper_output(output, true)?;
    let mut raw = Transcript::segment_data(source, language.clone(), segments.clone())?;
    raw.duration_us = RETRY_RAW_TIMESTAMP_LIMIT_US;
    Transcript::validated_json(&raw)?;
    let removed = if segments.last().is_some_and(is_removable) {
        let marker = segments.pop().expect("checked terminal segment");
        Some(Sentinel {
            window,
            start_us: window.start_us + marker.start_us,
            end_us: window.start_us + marker.end_us,
            text: marker.text,
            word_count: marker.words.len(),
        })
    } else {
        None
    };
    Ok((language, segments, removed))
}

pub(super) type Fresh = (Option<String>, Vec<Segment>, Option<Sentinel>);

pub(super) struct Recovered {
    pub(super) language: Option<String>,
    pub(super) mixed_language: bool,
    pub(super) segments: Vec<Segment>,
    pub(super) adjustments: TranscriptionAdjustments,
    pub(super) recovery: Recovery,
}

pub(super) fn recover(
    source: &RecordingSource,
    window: Window,
    remaining: usize,
    mut decode: impl FnMut(Window) -> Result<Fresh, String>,
) -> Result<Recovered, String> {
    let mut result = Recovered {
        language: None,
        mixed_language: false,
        segments: Vec::new(),
        adjustments: TranscriptionAdjustments::default(),
        recovery: Recovery::default(),
    };
    result.visit(source, window, window.start_us, 0, remaining, &mut decode)?;
    if result.mixed_language {
        result.language = None;
    }
    Ok(result)
}

impl Recovered {
    fn visit(
        &mut self,
        source: &RecordingSource,
        window: Window,
        base: u64,
        depth: usize,
        remaining: usize,
        decode: &mut impl FnMut(Window) -> Result<Fresh, String>,
    ) -> Result<(), String> {
        let (language, mut segments, marker) = decode(window)?;
        self.recovery.removed_sentinels.extend(marker);
        let overhang_us = segments
            .iter()
            .map(|s| s.end_us.saturating_sub(window.length()))
            .max()
            .unwrap_or_default();
        if overhang_us > MAX_EDGE_OVERHANG_US {
            let children = window.halves()
                .filter(|_| depth < RETRY_MAX_DEPTH && self.recovery.retries.len() < remaining)
                .ok_or_else(|| format!(
                    "Speech exceeds the allowed 2-second overhang for audio chunk [{}, {}) microseconds ({} us overhang). The bounded retry limit was reached.",
                    window.start_us, window.end_us, overhang_us
                ))?;
            self.recovery.retries.push(Split {
                window,
                overhang_us,
                children,
            });
            for child in children {
                self.visit(source, child, base, depth + 1, remaining, decode)?;
            }
            return Ok(());
        }
        let adjustments = normalize_fresh_chunk(
            source,
            &language,
            &mut segments,
            window.start_us,
            window.end_us,
        )?;
        self.adjustments.accumulate(adjustments);
        if let Some(language) = &language {
            self.mixed_language |= self
                .language
                .as_ref()
                .is_some_and(|prior| prior != language);
            self.language = Some(language.clone());
        }
        let offset = window.start_us - base;
        for segment in &mut segments {
            if segment.language.is_none() {
                segment.language.clone_from(&language);
            }
            segment.start_us += offset;
            segment.end_us += offset;
            for word in &mut segment.words {
                word.start_us += offset;
                word.end_us += offset;
            }
        }
        self.segments.extend(segments);
        Ok(())
    }
}

pub(super) fn validate(
    recovery: &Recovery,
    window: Window,
    segments: &[Segment],
    mixed_language: bool,
    language: Option<&str>,
) -> Result<usize, String> {
    fn visit<'a>(
        window: Window,
        depth: usize,
        splits: &mut std::iter::Peekable<impl Iterator<Item = &'a Split>>,
        decoded: &mut Vec<Window>,
        leaves: &mut Vec<Window>,
    ) -> Option<()> {
        decoded.push(window);
        if let Some(split) = splits.next_if(|split| split.window == window) {
            if depth == RETRY_MAX_DEPTH
                || split.overhang_us <= MAX_EDGE_OVERHANG_US
                || split.overhang_us > RETRY_RAW_TIMESTAMP_LIMIT_US - window.length()
            {
                return None;
            }
            let children = window.halves()?;
            if split.children != children {
                return None;
            }
            for child in children {
                visit(child, depth + 1, splits, decoded, leaves)?;
            }
        } else {
            leaves.push(window);
        }
        Some(())
    }
    let invalid = || "Invalid transcription checkpoint recovery diagnostics".to_string();
    if recovery.retries.len() > (1 << RETRY_MAX_DEPTH) - 1
        || recovery.removed_sentinels.len() > 2 * recovery.retries.len() + 1
        || mixed_language && (language.is_some() || recovery.retries.is_empty())
    {
        return Err(invalid());
    }
    let mut decoded = Vec::new();
    let mut leaves = Vec::new();
    let mut splits = recovery.retries.iter().peekable();
    visit(window, 0, &mut splits, &mut decoded, &mut leaves).ok_or_else(invalid)?;
    if splits.next().is_some() {
        return Err(invalid());
    }
    let mut attempts = decoded.into_iter();
    for removed in &recovery.removed_sentinels {
        if !attempts.any(|attempt| attempt == removed.window)
            || !sentinel(&removed.text)
            || removed.word_count
                > if removed.text == "[BLANK_AUDIO]" {
                    1
                } else {
                    2
                }
            || removed.start_us < removed.window.start_us
            || removed.end_us <= removed.start_us
            || removed.end_us - removed.window.start_us > RETRY_RAW_TIMESTAMP_LIMIT_US
            || leaves.contains(&removed.window)
                && segments.iter().any(|segment| {
                    let start = window.start_us + segment.start_us;
                    let end = window.start_us + segment.end_us;
                    start >= removed.window.start_us
                        && end <= removed.window.end_us
                        && start > removed.start_us
                })
        {
            return Err(invalid());
        }
    }
    if segments.iter().any(|segment| {
        !leaves.iter().any(|leaf| {
            window.start_us + segment.start_us >= leaf.start_us
                && window.start_us + segment.end_us <= leaf.end_us
        })
    }) {
        return Err(invalid());
    }
    Ok(leaves.len())
}

#[cfg(test)]
mod tests {
    use super::super::tests::source;
    use super::*;
    use serde_json::json;

    fn marker() -> Value {
        json!({"text":" >> [BLANK_AUDIO] ","offsets":{"from":29860,"to":39860},"tokens":[
            {"text":" >", "offsets":{"from":29860,"to":29900}},
            {"text":">", "offsets":{"from":29900,"to":30000}},
            {"text":" ", "offsets":{"from":30000,"to":30000}},
            {"text":" [", "offsets":{"from":30000,"to":32000}},
            {"text":"BL", "offsets":{"from":32000,"to":33000}},
            {"text":"ANK_AUDIO]", "offsets":{"from":33000,"to":39860}}
        ]})
    }

    #[test]
    fn retry_recognizes_only_exact_tokenized_terminal_silence_marker() {
        let source = source(300_000_000);
        let window = Window {
            start_us: 240_000_000,
            end_us: 270_000_000,
        };
        let speech = json!({"text":"Finish reporting.", "offsets":{"from":28000,"to":29860}});
        let fixture = json!({"result":{"language":"en"},"transcription":[speech,marker()]});
        let (_, segments, marker_result) = decode(&source, &fixture, window).unwrap();
        assert_eq!(segments[0].text, "Finish reporting.");
        let marker_result = marker_result.unwrap();
        assert_eq!(marker_result.start_us, 269_860_000);
        assert_eq!(marker_result.end_us, 279_860_000);
        assert_eq!(marker_result.text, ">> [BLANK_AUDIO]");
        assert_eq!(marker_result.word_count, 2);
        let plain =
            json!({"transcription":[{"text":"[BLANK_AUDIO]","offsets":{"from":14800,"to":23760}}]});
        assert_eq!(
            decode(&source, &plain, window)
                .unwrap()
                .2
                .unwrap()
                .word_count,
            0
        );

        let mut embedded = fixture.clone();
        embedded["transcription"][1]["text"] = json!("A literal >> [BLANK_AUDIO] here");
        assert!(decode(&source, &embedded, window).unwrap().2.is_none());
        let mut nonterminal = fixture.clone();
        nonterminal["transcription"]
            .as_array_mut()
            .unwrap()
            .push(json!({"text":"More speech.","offsets":{"from":40000,"to":41000}}));
        assert!(decode(&source, &nonterminal, window).unwrap().2.is_none());
        let mut contradictory = fixture.clone();
        contradictory["transcription"][1]["tokens"][4]["text"] = json!(" words");
        assert!(decode(&source, &contradictory, window).unwrap().2.is_none());
        let mut invalid = fixture;
        invalid["transcription"][1]["tokens"][2]["offsets"]["to"] = json!(29999);
        assert!(decode(&source, &invalid, window).is_err());
        assert!(decode(&source, &json!({"segments":[]}), window).is_err());
    }

    #[test]
    fn retry_splits_only_large_overshoot_and_translates_accepted_words() {
        let source = source(300_000_000);
        let window = Window {
            start_us: 210_000_000,
            end_us: 240_000_000,
        };
        let mut visited = Vec::new();
        let result = recover(&source, window, RETRY_MAX_SPLITS, |attempt| {
            visited.push(attempt);
            let end = match attempt.length() {
                30_000_000 => 32020,
                15_000_000 => 16920,
                _ => 200,
            };
            let language = if attempt.start_us == window.start_us {
                "en"
            } else {
                "fr"
            };
            let input = json!({"result":{"language":language},"transcription":[{
                "text":"Sample","offsets":{"from":100,"to":end},"tokens":[
                    {"text":" Sample","offsets":{"from":100,"to":200}}
                ]
            }]});
            decode(&source, &input, attempt)
        })
        .unwrap();
        assert_eq!(
            visited,
            [
                window,
                Window {
                    start_us: 210_000_000,
                    end_us: 225_000_000
                },
                Window {
                    start_us: 225_000_000,
                    end_us: 240_000_000
                }
            ]
        );
        assert_eq!(result.recovery.retries[0].overhang_us, 2_020_000);
        assert_eq!(result.adjustments.clipped_segments, 2);
        assert!(result.mixed_language && result.language.is_none());
        assert_eq!(result.segments[0].words[0].start_us, 100_000);
        assert_eq!(result.segments[1].words[0].start_us, 15_100_000);
        assert_eq!(result.segments[1].language.as_deref(), Some("fr"));
        assert_eq!(
            validate(&result.recovery, window, &result.segments, true, None),
            Ok(2)
        );
        let mut contradictory = result.recovery;
        contradictory.retries[0].overhang_us = 2_000_000;
        assert!(validate(&contradictory, window, &result.segments, true, None).is_err());
    }

    #[test]
    fn retry_refuses_invalid_or_unresolved_attempts_with_bounded_recursion() {
        let source = source(30_000_000);
        let window = Window {
            start_us: 0,
            end_us: 30_000_000,
        };
        let mut visits = 0;
        let rejected = recover(&source, window, RETRY_MAX_SPLITS, |attempt| {
            visits += 1;
            let end = attempt.length() / 1000 + 2001;
            decode(
                &source,
                &json!({"transcription":[{"text":"Speech","offsets":{"from":0,"to":end}}]}),
                attempt,
            )
        })
        .err()
        .unwrap();
        assert_eq!(visits, 3);
        assert!(rejected.contains("bounded retry limit"));
        let mut invalid_visits = 0;
        assert!(
            recover(&source, window, RETRY_MAX_SPLITS, |attempt| {
                invalid_visits += 1;
                decode(
                    &source,
                    &json!({"transcription":[{"text":"Bad time","offsets":{"from":600,"to":500}}]}),
                    attempt,
                )
            })
            .is_err()
        );
        assert_eq!(invalid_visits, 1);
    }
}
