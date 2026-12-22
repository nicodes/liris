//! Authored placement fragments retain a playback seam only while provenance
//! and both sides' placement geometry agree.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Document, Pattern, Placement, PlayedSpan, SEQUENCE_MAX_BARS, SEQUENCE_MAX_PLACEMENTS,
    SEQUENCE_TICKS_PER_BAR, Sequence, valid_layer_id,
};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Continuity {
    group: String,
    outer_offset: u32,
    outer_end: u32,
    untrimmed: bool,
}

struct ContinuityGroup<'a> {
    meta: &'a Continuity,
    pattern: &'a str,
    track: u32,
    origin: i64,
    ranges: Vec<(u32, u32)>,
}

impl Document {
    pub(crate) fn is_recorded_pattern_placement(&self, id: &str) -> bool {
        let Some(sequence) = self
            .audio
            .as_ref()
            .and_then(|audio| audio.sequence.as_ref())
        else {
            return false;
        };
        sequence
            .placement_index(id)
            .and_then(|index| sequence.pattern_index(&sequence.placements[index].pattern))
            .is_ok_and(|index| sequence.patterns[index].take_ticks.is_some())
    }

    pub(crate) fn preview_split_placement(
        &self,
        id: &str,
        new_id: &str,
        at: u32,
    ) -> Result<Value, String> {
        let audio = self
            .audio
            .as_ref()
            .ok_or("The project has no Beats playlist")?;
        let original = audio
            .sequence
            .as_ref()
            .ok_or("The project has no Beats playlist")?;
        let index = original.placement_index(id)?;
        let placement = &original.placements[index];
        let pattern = &original.patterns[original.pattern_index(&placement.pattern)?];
        let mut candidate = original.clone();
        candidate.end.take();
        candidate.split_placement(id, new_id.to_owned(), at)?;
        candidate.end(audio.sample_rate)?;
        let span = original.continuous_span_at(index, pattern)?;
        let mut crossing = Vec::new();
        original.pattern_notes(pattern, span, true, &mut |event| {
            if event.start < at && event.start + event.length > at {
                crossing.push(event.note.id.clone());
            }
            Ok(())
        })?;
        let authored = pattern.take_ticks.is_none();
        Ok(json!({
            "op":"split_placement",
            "kind":if authored {"authored"} else {"recorded_take"},
            "at":at,
            "before":placement,
            "left":candidate.placements[index],
            "right":candidate.placements[index+1],
            "crossing_note_ids":crossing,
            "sustain":if authored {"continues_without_retrigger"} else {"ends_and_retriggers"},
            "outer_trim":span.trim
        }))
    }
}

impl Sequence {
    pub(super) fn split_placement(
        &mut self,
        id: &str,
        new_id: String,
        at: u32,
    ) -> Result<(), String> {
        let index = self.placement_index(id)?;
        let placement = &self.placements[index];
        let pattern = &self.patterns[self.pattern_index(&placement.pattern)?];
        if pattern.take_ticks.is_some() {
            return self.split_take(id, new_id, at);
        }
        let span = placement.span(pattern)?;
        if at <= span.start || at >= span.end() {
            return Err("Split tick must be strictly inside the authored placement".into());
        }
        if !valid_layer_id(&new_id)
            || self.placements.iter().any(|item| item.id == new_id)
            || self.patterns.iter().any(|item| item.id == new_id)
        {
            return Err("Split requires a valid unused placement ID".into());
        }
        if self.placements.len() >= SEQUENCE_MAX_PLACEMENTS {
            return Err(format!(
                "Splitting would exceed the {SEQUENCE_MAX_PLACEMENTS} placement limit"
            ));
        }
        let provenance = placement.continuity.clone().unwrap_or_else(|| {
            let group = (1..)
                .map(|i| format!("pattern-split-{i}"))
                .find(|id| {
                    self.placements.iter().all(|item| {
                        item.continuity
                            .as_ref()
                            .is_none_or(|meta| meta.group != *id)
                    })
                })
                .expect("available continuity group ID");
            Continuity {
                group,
                outer_offset: span.offset,
                outer_end: span.offset + span.length,
                untrimmed: !span.trim,
            }
        });
        let mut right = placement.clone();
        right.id = new_id;
        right.start = at;
        right.offset += at - span.start;
        right.length = Some(span.end() - at);
        right.continuity = Some(provenance.clone());
        self.placements[index].length = Some(at - span.start);
        self.placements[index].continuity = Some(provenance);
        self.placements.insert(index + 1, right);
        Ok(())
    }

    pub(super) fn validate_continuities(&self, placements: &[Placement]) -> Result<(), String> {
        let mut groups = BTreeMap::new();
        for item in placements {
            let Some(meta) = &item.continuity else {
                continue;
            };
            let pattern = &self.patterns[self.pattern_index(&item.pattern)?];
            let span = item.span(pattern)?;
            if !valid_layer_id(&meta.group)
                || meta.outer_offset >= meta.outer_end
                || meta.outer_end > SEQUENCE_MAX_BARS * SEQUENCE_TICKS_PER_BAR
                || (meta.untrimmed
                    && (meta.outer_offset != 0
                        || !meta.outer_end.is_multiple_of(SEQUENCE_TICKS_PER_BAR)))
                || pattern.take_ticks.is_some()
                || item.length.is_none()
                || span.offset < meta.outer_offset
                || span.offset + span.length > meta.outer_end
                || span.length >= meta.outer_end - meta.outer_offset
            {
                return Err(format!(
                    "Invalid split provenance on placement {:?}",
                    item.id
                ));
            }
            let origin = i64::from(span.start) - i64::from(span.offset);
            let group = groups
                .entry(meta.group.as_str())
                .or_insert_with(|| ContinuityGroup {
                    meta,
                    pattern: &item.pattern,
                    track: span.track,
                    origin,
                    ranges: Vec::new(),
                });
            if group.meta != meta
                || group.pattern != item.pattern
                || group.track != span.track
                || group.origin != origin
            {
                return Err(format!(
                    "Conflicting split provenance in group {:?}",
                    meta.group
                ));
            }
            group.ranges.push((span.offset, span.offset + span.length));
        }
        for mut group in groups.into_values() {
            group.ranges.sort_unstable();
            if group.ranges.windows(2).any(|pair| pair[0].1 > pair[1].0) {
                return Err("Split fragments have overlapping source intervals".into());
            }
        }
        Ok(())
    }

    fn joins(left: &Placement, span: PlayedSpan, right: &Placement, next: PlayedSpan) -> bool {
        left.continuity.is_some()
            && left.continuity == right.continuity
            && left.pattern == right.pattern
            && span.track == next.track
            && span.muted == next.muted
            && span.end() == next.start
            && span.offset + span.length == next.offset
    }

    fn effective_trim(placement: &Placement, pattern: &Pattern, span: &mut PlayedSpan) {
        if let Some(meta) = &placement.continuity {
            span.trim = !(meta.untrimmed
                && span.offset == 0
                && span.length == meta.outer_end
                && span.length == pattern.ticks());
        }
    }

    fn continuous_span_at(&self, index: usize, pattern: &Pattern) -> Result<PlayedSpan, String> {
        let placement = &self.placements[index];
        let mut span = placement.span(pattern)?;
        for left in self.placements[..index].iter().rev() {
            if left.pattern != placement.pattern {
                break;
            }
            let preceding = left.span(pattern)?;
            if !Self::joins(left, preceding, placement, span) {
                break;
            }
            span.start = preceding.start;
            span.offset = preceding.offset;
            span.length += preceding.length;
        }
        for right in &self.placements[index + 1..] {
            if right.pattern != placement.pattern {
                break;
            }
            let following = right.span(pattern)?;
            if !Self::joins(placement, span, right, following) {
                break;
            }
            span.length += following.length;
        }
        Self::effective_trim(placement, pattern, &mut span);
        Ok(span)
    }

    pub(super) fn has_joined_fragment(
        &self,
        index: usize,
        pattern: &Pattern,
    ) -> Result<bool, String> {
        let placement = &self.placements[index];
        Ok(placement.continuity.is_some()
            && self.continuous_span_at(index, pattern)?.length != placement.span(pattern)?.length)
    }

    pub(super) fn visit_placement_spans(
        &self,
        placements: &[Placement],
        mut visit: impl FnMut(&Pattern, PlayedSpan) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut pending: Option<(&Placement, &Pattern, PlayedSpan)> = None;
        for item in placements {
            let pattern = &self.patterns[self.pattern_index(&item.pattern)?];
            let span = item.span(pattern)?;
            if let Some((previous, source, mut prior)) = pending {
                if Self::joins(previous, prior, item, span) {
                    prior.length += span.length;
                    pending = Some((previous, source, prior));
                    continue;
                }
                Self::effective_trim(previous, source, &mut prior);
                visit(source, prior)?;
            }
            pending = Some((item, pattern, span));
        }
        if let Some((previous, source, mut prior)) = pending {
            Self::effective_trim(previous, source, &mut prior);
            visit(source, prior)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{
        BeatSample, BeatSampleOptions, MidiOptions, MidiSplit, MidiTiming, SamplePlayback,
        WavDepth, tests::tone,
    };

    fn fixture(other: bool) -> Document {
        let mut doc = Document::new(16, 16).unwrap();
        doc.edit(&[
            json!({"op":"set_tempo","bpm":120,"swing":0.625}),
            json!({"op":"add_pattern","id":"phrase"}),
            json!({"op":"add_note","pattern":"phrase","id":"before","voice":"keys","start":24,"length":40,"key":60}),
            json!({"op":"add_note","pattern":"phrase","id":"early","voice":"keys","start":42,"length":16,"key":62}),
            json!({"op":"add_note","pattern":"phrase","id":"held","voice":"keys","start":72,"length":48,"key":65,"pan":-0.4}),
            json!({"op":"add_note","pattern":"phrase","id":"late","voice":"keys","start":112,"length":30,"key":67}),
            json!({"op":"add_note","pattern":"phrase","id":"sample-tail","voice":"hat","start":61,"length":2,"key":60}),
            json!({"op":"place_pattern","id":"main","pattern":"phrase","start":101,"track":1,"offset":37,"length":82}),
        ]).unwrap();
        let sample = BeatSample::new(
            &tone(1, 48000, 20000),
            "hat",
            BeatSampleOptions {
                name: "Original sample".into(),
                root_key: 60,
                playback: SamplePlayback::OneShot,
            },
        )
        .unwrap();
        doc.apply_beat_sample(sample).unwrap();
        if other {
            doc.edit(&[
                json!({"op":"place_pattern","id":"other","pattern":"phrase","start":81,"track":3}),
            ])
            .unwrap();
        }
        doc
    }

    fn rendered(doc: &Document) -> Vec<Vec<u8>> {
        let bounce = |start, end| {
            doc.bounce_wav_with_depth(Some(start), Some(end), WavDepth::Float32)
                .unwrap()
        };
        let midi = |timing| {
            doc.export_midi(MidiOptions {
                timing,
                split: MidiSplit::Single,
                ..MidiOptions::default()
            })
            .unwrap()
        };
        vec![
            bounce(0, 60000),
            bounce(38499, 45751),
            midi(MidiTiming::Written),
            midi(MidiTiming::Played),
        ]
    }

    #[test]
    fn trimmed_split_and_second_split_preserve_midi_and_pcm_across_reopened_seams() {
        let mut doc = fixture(true);
        let before = rendered(&doc);
        let change = json!({"op":"split_placement","id":"main","new_id":"right","at":154});
        let plan = doc.preview_edit(change.clone()).unwrap();
        assert_eq!(plan["crossing_note_ids"], json!(["held"]));
        assert_eq!(plan["left"]["length"], 53);
        assert_eq!(plan["right"]["offset"], 90);
        assert_eq!(plan["right"]["length"], 29);
        assert_eq!(plan["left"]["pattern"], plan["right"]["pattern"]);
        doc.edit(&[change]).unwrap();
        assert_eq!(rendered(&doc), before);
        doc.edit(&[json!({"op":"split_placement","id":"right","new_id":"last","at":174})])
            .unwrap();
        let serialized = serde_json::to_vec(&doc).unwrap();
        let reopened: Document = serde_json::from_slice(&serialized).unwrap();
        assert_eq!(rendered(&reopened), before);
        assert_eq!(
            reopened.inspect()["audio"]["sequence"]["patterns"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            reopened.inspect()["audio"]["sequence"]["placements"][3]["id"],
            "other"
        );
        assert_eq!(
            reopened.inspect()["audio"]["sequence"]["placements"][3]["track"],
            3
        );
        let mut malformed = serde_json::to_value(&doc).unwrap();
        malformed["audio"]["sequence"]["placements"][1]["track"] = json!(5);
        assert!(
            serde_json::from_value::<Document>(malformed)
                .err()
                .unwrap()
                .to_string()
                .contains("Conflicting split provenance")
        );
    }

    #[test]
    fn opening_a_seam_changes_the_range_without_retrigger_and_unmute_can_restore_it() {
        let mut doc = fixture(false);
        let initial = rendered(&doc);
        doc.edit(&[json!({"op":"split_placement","id":"main","new_id":"right","at":154})])
            .unwrap();
        assert!(
            doc.edit(&[json!({"op":"make_pattern_unique","id":"right","new_id":"fork"})])
                .unwrap_err()
                .contains("held notes")
        );
        doc.edit(&[json!({"op":"set_placement","id":"right","muted":true})])
            .unwrap();
        let cut = rendered(&doc);
        assert_ne!(cut, initial);
        doc.edit(&[json!({"op":"set_placement","id":"right","muted":false})])
            .unwrap();
        assert_eq!(rendered(&doc), initial);
        doc.edit(&[json!({"op":"set_placement","id":"right","track":3})])
            .unwrap();
        assert!(
            doc.inspect()["audio"]["sequence"]["placements"][1]
                .get("continuity")
                .is_none()
        );
        doc.edit(&[json!({"op":"set_placement","id":"right","track":1})])
            .unwrap();
        assert_ne!(rendered(&doc), initial);
        doc.edit(&[json!({"op":"remove_placement","id":"right"})])
            .unwrap();
        // Deletion shortens the song's MIDI end-of-track marker. Its
        // surviving sound is the same as muting the removed right fragment.
        assert_eq!(rendered(&doc)[..2], cut[..2]);

        let mut plain = fixture(false);
        plain.edit(&[
            json!({"op":"set_placement","id":"main","length":53}),
            json!({"op":"place_pattern","id":"adjacent","pattern":"phrase","start":154,"track":1,"offset":90,"length":29}),
        ]).unwrap();
        assert_ne!(rendered(&plain), initial);
    }

    #[test]
    fn untrimmed_split_keeps_outer_swing_and_checks_the_cut() {
        let mut doc = Document::new(16, 16).unwrap();
        doc.edit(&[
            json!({"op":"set_tempo","bpm":120,"swing":1}),
            json!({"op":"add_pattern","id":"one"}),
            json!({"op":"add_note","pattern":"one","id":"late","voice":"keys","start":360,"length":24,"key":72}),
            json!({"op":"place_pattern","id":"left","pattern":"one","start":0}),
            json!({"op":"place_pattern","id":"other","pattern":"one","start":420,"track":3,"muted":true}),
        ]).unwrap();
        let before = rendered(&doc);
        for (id, at) in [("tail", 0), ("tail", 384), ("other", 363)] {
            let error = doc
                .edit(&[json!({"op":"split_placement","id":"left","new_id":id,"at":at})])
                .unwrap_err();
            assert!(error.contains("strictly inside") || error.contains("unused"));
        }
        doc.edit(&[json!({"op":"split_placement","id":"left","new_id":"tail","at":363})])
            .unwrap();
        assert_eq!(rendered(&doc), before);
    }
}
