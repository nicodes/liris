use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Document, Pattern, Placement, SEQUENCE_MAX_NOTES, SEQUENCE_MAX_PATTERNS, Sequence, present,
    valid_layer_id,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MakePatternUnique {
    id: String,
    new_id: String,
    #[serde(default, deserialize_with = "present")]
    name: Option<String>,
}

struct Plan<'a> {
    index: usize,
    placement: &'a Placement,
    source: &'a Pattern,
    siblings: Vec<&'a Placement>,
    other_layouts: Vec<(&'a str, &'a str, &'a Placement)>,
    name: &'a str,
}

impl Document {
    pub(crate) fn preview_make_pattern_unique(
        &self,
        edit: &MakePatternUnique,
    ) -> Result<Value, String> {
        let sequence = self
            .audio
            .as_ref()
            .and_then(|audio| audio.sequence.as_ref())
            .ok_or("The project has no Beats playlist")?;
        let plan = sequence.plan_unique(edit)?;
        let mut report = json!({
            "op":"make_pattern_unique",
            "placement":plan.placement,
            "original_pattern":{"id":plan.source.id,"name":plan.source.name},
            "new_pattern":{"id":edit.new_id,"name":plan.name,"bars":plan.source.bars,
                "ticks":plan.source.ticks(),"take_ticks":plan.source.take_ticks},
            "unchanged_placements":plan.siblings,
            "note_ids":plan.source.notes.iter().map(|note| &note.id).collect::<Vec<_>>()
        });
        if !plan.other_layouts.is_empty() {
            report["unchanged_other_arrangements"] =
                json!(plan.other_layouts.iter().map(|(id,name,placement)|
                json!({"id":id,"name":name,"placement":placement})).collect::<Vec<_>>());
        }
        Ok(report)
    }
}

impl Sequence {
    fn plan_unique<'a>(&'a self, edit: &'a MakePatternUnique) -> Result<Plan<'a>, String> {
        let index = self.placement_index(&edit.id)?;
        let placement = &self.placements[index];
        let source = &self.patterns[self.pattern_index(&placement.pattern)?];
        if self.has_joined_fragment(index, source)? {
            return Err("This placement still shares a split seam. Detaching it into another pattern can cut held notes or tails. Change the fragment's placement geometry or track explicitly before making it unique.".into());
        }
        if !valid_layer_id(&edit.new_id) {
            return Err(format!("Invalid new pattern ID {:?}", edit.new_id));
        }
        if self
            .patterns
            .iter()
            .any(|pattern| pattern.id == edit.new_id)
            || self.placements.iter().any(|item| item.id == edit.new_id)
        {
            return Err(format!(
                "The new pattern ID {:?} is already used by a pattern or placement",
                edit.new_id
            ));
        }
        let name = edit.name.as_deref().unwrap_or(&edit.new_id);
        super::validate_pattern_name(name)?;
        let siblings: Vec<_> = self
            .placements
            .iter()
            .filter(|item| item.id != placement.id && item.pattern == placement.pattern)
            .collect();
        let other_layouts = self
            .inactive_pattern_placements(&source.id)
            .collect::<Vec<_>>();
        if siblings.is_empty() && other_layouts.is_empty() {
            return Err(format!(
                "Placement {:?} already has an independent pattern",
                placement.id
            ));
        }
        if self.patterns.len() >= SEQUENCE_MAX_PATTERNS {
            return Err(format!(
                "Making this pattern independent would exceed the {SEQUENCE_MAX_PATTERNS} pattern limit"
            ));
        }
        if self
            .patterns
            .iter()
            .map(|pattern| pattern.notes.len())
            .sum::<usize>()
            + source.notes.len()
            > SEQUENCE_MAX_NOTES
        {
            return Err(format!(
                "Making this pattern independent would exceed the {SEQUENCE_MAX_NOTES} note limit"
            ));
        }
        Ok(Plan {
            index,
            placement,
            source,
            siblings,
            other_layouts,
            name,
        })
    }

    pub(super) fn make_pattern_unique(&mut self, edit: &MakePatternUnique) -> Result<(), String> {
        let plan = self.plan_unique(edit)?;
        let index = plan.index;
        // Note IDs are scoped to a pattern and also seed built-in percussion.
        // Keeping them preserves note identity and playback at the revised placement.
        let mut copy = plan.source.clone();
        copy.id.clone_from(&edit.new_id);
        copy.name = plan.name.to_owned();
        self.patterns.push(copy);
        self.placements[index].pattern.clone_from(&edit.new_id);
        self.placements[index].continuity = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{MidiCapture, MidiOptions, WavDepth};

    fn before_and_after(doc: &Document) -> (Vec<u8>, Vec<u8>) {
        (
            doc.export_midi(MidiOptions::default()).unwrap(),
            doc.bounce_wav_with_depth(Some(3_200), Some(64_000), WavDepth::Float32)
                .unwrap(),
        )
    }

    #[test]
    fn only_the_selected_placement_rebinds_and_percussion_playback_is_byte_identical() {
        let mut doc = Document::new(16, 16).unwrap();
        doc.edit(&[
            json!({"op":"set_tempo","bpm":120,"swing":0.5}),
            json!({"op":"add_pattern","id":"phrase","name":"Étude"}),
            json!({"op":"add_note","pattern":"phrase","id":"pitched","voice":"keys","start":24,"length":28,"key":64,"velocity":0.73,"pan":0.4}),
            json!({"op":"add_note","pattern":"phrase","id":"seeded","voice":"hat","start":48,"length":41,"velocity":0.8,"pan":-0.75}),
            json!({"op":"place_pattern","id":"first","pattern":"phrase","start":7,"track":2,"muted":true}),
            json!({"op":"place_pattern","id":"middle","pattern":"phrase","start":97,"track":7,"offset":19,"length":71}),
            json!({"op":"place_pattern","id":"last","pattern":"phrase","start":192,"track":5}),
        ]).unwrap();
        let source = doc.inspect();
        let sound = before_and_after(&doc);
        let change =
            json!({"op":"make_pattern_unique","id":"middle","new_id":"variant","name":"Variation"});
        let preview = doc.preview_edit(change.clone()).unwrap();
        assert_eq!(
            preview["placement"],
            source["audio"]["sequence"]["placements"][1]
        );
        assert_eq!(preview["note_ids"], json!(["pitched", "seeded"]));
        assert_eq!(
            preview["unchanged_placements"],
            json!([
                source["audio"]["sequence"]["placements"][0],
                source["audio"]["sequence"]["placements"][2]
            ])
        );
        assert_eq!(doc.inspect(), source);

        doc.edit(&[change]).unwrap();
        assert_eq!(before_and_after(&doc), sound);
        let edited = doc.inspect();
        let pattern = &edited["audio"]["sequence"]["patterns"];
        assert_eq!(pattern[0], source["audio"]["sequence"]["patterns"][0]);
        assert_eq!(pattern[0]["notes"], pattern[1]["notes"]);
        let placement = &edited["audio"]["sequence"]["placements"];
        let mut expected = source["audio"]["sequence"]["placements"].clone();
        expected[1]["pattern"] = json!("variant");
        assert_eq!(*placement, expected);

        doc.edit(&[json!({"op":"set_note","pattern":"variant","id":"pitched","key":71})])
            .unwrap();
        let independent = doc.inspect();
        assert_eq!(independent["audio"]["sequence"]["patterns"][0], pattern[0]);
        assert_ne!(before_and_after(&doc), sound);
    }

    #[test]
    fn captured_take_keeps_its_nonbar_duration_and_swing_exemption() {
        let mut doc = Document::new(16, 16).unwrap();
        doc.edit(&[json!({"op":"set_tempo","bpm":120,"swing":1})])
            .unwrap();
        let capture = MidiCapture::read(
            br#"{"type":"message","frame":6000,"data":[144,60,99]}
{"type":"message","frame":9000,"data":[128,60,0]}
{"type":"stop","frame":23750}
"#
            .as_slice(),
        )
        .unwrap()
        .unwrap();
        let take = doc.prepare_midi_take("take", capture, 0, 2).unwrap();
        doc.apply_midi_take(take).unwrap();
        doc.edit(&[json!({"op":"place_pattern","id":"later","pattern":"take","start":150,"track":3,"offset":6,"length":70})]).unwrap();
        let before = before_and_after(&doc);
        let change = json!({"op":"make_pattern_unique","id":"later","new_id":"take-copy"});
        let plan = doc.preview_edit(change.clone()).unwrap();
        assert_eq!(plan["new_pattern"]["take_ticks"], 95);
        doc.edit(&[change]).unwrap();
        assert_eq!(
            doc.inspect()["audio"]["sequence"]["patterns"][1]["take_ticks"],
            95
        );
        assert_eq!(before_and_after(&doc), before);
    }

    #[test]
    fn conflicts_invalid_names_already_unique_and_pattern_limit_refuse_atomically() {
        let mut doc = Document::new(16, 16).unwrap();
        doc.edit(&[
            json!({"op":"add_pattern","id":"source"}),
            json!({"op":"place_pattern","id":"one","pattern":"source","start":0}),
        ])
        .unwrap();
        let attempt =
            |id, name| json!({"op":"make_pattern_unique","id":"one","new_id":id,"name":name});
        let before = doc.inspect();
        assert!(
            doc.edit(&[attempt("new", "Copy")])
                .unwrap_err()
                .contains("already has an independent pattern")
        );
        assert_eq!(doc.inspect(), before);
        doc.edit(&[
            json!({"op":"place_pattern","id":"two","pattern":"source","start":96,"muted":true}),
        ])
        .unwrap();
        let before = doc.inspect();
        for (id, name, error) in [
            ("two", "Copy", "already used"),
            ("source", "Copy", "already used"),
            ("bad id", "Copy", "Invalid new pattern ID"),
            ("new", " ", "pattern name"),
        ] {
            let change = attempt(id, name);
            assert!(
                doc.preview_edit(change.clone())
                    .unwrap_err()
                    .contains(error)
            );
            assert!(doc.edit(&[change]).unwrap_err().contains(error));
            assert_eq!(doc.inspect(), before);
        }
        let fill = (1..SEQUENCE_MAX_PATTERNS)
            .map(|i| json!({"op":"add_pattern","id":format!("fill-{i}")}))
            .collect::<Vec<_>>();
        doc.edit(&fill).unwrap();
        let before = doc.inspect();
        assert!(
            doc.edit(&[attempt("overflow", "Copy")])
                .unwrap_err()
                .contains("pattern limit")
        );
        assert_eq!(doc.inspect(), before);
    }
}
