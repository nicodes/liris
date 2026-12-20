//! Copy or clear saved object effects while checking the existing playback schedule.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Document, Effect, MAX_EFFECTS, Playback, Slide, Start};

const MAX_TARGETS: usize = 16;

/// A single reviewed animation change on one slide.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlideTimingEdit {
    pub slide: String,
    pub action: Action,
}

/// An effect copy or explicit clearing of all of one slide's object effects.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Copy {
        source: String,
        targets: Vec<String>,
    },
    Clear,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
struct EventClock<'a> {
    object: &'a str,
    kind: super::EffectKind,
    group: usize,
    at_ms: u32,
    duration_ms: u32,
    timeline_ms: u32,
}

fn clocks(playback: &Playback) -> Vec<EventClock<'_>> {
    let mut start = 0;
    let offsets = playback
        .groups()
        .into_iter()
        .map(|duration| {
            let at = start;
            start += duration + 250;
            at
        })
        .collect::<Vec<_>>();
    playback
        .events()
        .into_iter()
        .map(|event| EventClock {
            object: event.object,
            kind: event.kind,
            group: event.group,
            at_ms: event.at_ms,
            duration_ms: event.duration_ms,
            timeline_ms: offsets[event.group] + event.at_ms,
        })
        .collect()
}

fn positions(effects: &[Effect], id: &str) -> Vec<usize> {
    effects
        .iter()
        .enumerate()
        .filter_map(|(i, effect)| (effect.object == id).then_some(i))
        .collect()
}

fn require_object(slide: &Slide, id: &str) -> Result<(), String> {
    if slide.objects.iter().any(|item| item.id == id) {
        Ok(())
    } else {
        Err(format!("Unknown object {id:?} on this slide"))
    }
}

struct Plan {
    playback: Playback,
    changes: Value,
}

impl Plan {
    fn build(slide: &Slide, action: &Action) -> Result<Self, String> {
        let before = &slide.playback;
        let mut playback = before.clone();
        let changes = match action {
            Action::Clear => {
                if playback.effects.is_empty() {
                    return Err("This slide already has no object effects".into());
                }
                playback.effects.clear();
                json!({"kind":"clear","removed":before.effects.len()})
            }
            Action::Copy { source, targets } => {
                require_object(slide, source)?;
                if targets.is_empty() || targets.len() > MAX_TARGETS {
                    return Err("Choose 1–16 destination objects from the same slide".into());
                }
                let picked = positions(&before.effects, source);
                if picked.is_empty() {
                    return Err("The source object has no saved effects".into());
                }
                if picked.windows(2).any(|pair| {
                    pair[1] != pair[0] + 1 && before.effects[pair[1]].start != Start::OnClick
                }) {
                    return Err(
                        "The source depends on other objects’ effects between its own effects"
                            .into(),
                    );
                }
                let sequence: Vec<_> = picked.into_iter().map(|i| &before.effects[i]).collect();
                let lead = sequence[0].start;
                let mut selected = BTreeSet::new();
                let mut delete = BTreeSet::new();
                let mut replace = BTreeMap::new();
                let mut append = Vec::new();
                let mut report = Vec::new();
                for id in targets {
                    require_object(slide, id)?;
                    if id == source || !selected.insert(id.as_str()) {
                        return Err(
                            "Destinations must be distinct and exclude the source object".into(),
                        );
                    }
                    let found = positions(&before.effects, id);
                    if found.windows(2).any(|pair| pair[1] != pair[0] + 1) {
                        return Err(format!(
                            "Destination {id:?} has effects interleaved with other objects"
                        ));
                    }
                    if lead != Start::OnClick && found.is_empty() {
                        return Err("A source that starts relative to another effect needs an existing destination timing slot".into());
                    }
                    let effects = sequence
                        .iter()
                        .map(|item| Effect {
                            object: id.clone(),
                            ..(**item).clone()
                        })
                        .collect::<Vec<_>>();
                    let placement = if let Some(&i) = found.first() {
                        replace.insert(i, effects);
                        "replace-in-place"
                    } else {
                        append.extend(effects);
                        "append"
                    };
                    report.push(json!({"object":id,"placement":placement,"removed":found.len(),"copied":sequence.len()}));
                    delete.extend(found);
                }
                let count = before.effects.len() - delete.len() + sequence.len() * targets.len();
                if count > MAX_EFFECTS {
                    return Err(
                        "This copy would exceed the slide limit of 32 object effects".into(),
                    );
                }
                let mut effects = Vec::with_capacity(count);
                for (i, old) in before.effects.iter().enumerate() {
                    if let Some(replacement) = replace.remove(&i) {
                        effects.extend(replacement);
                    }
                    if !delete.contains(&i) {
                        effects.push(old.clone());
                    }
                }
                effects.extend(append);
                if effects == before.effects {
                    return Err(
                        "The destination already has the reviewed effects and timing".into(),
                    );
                }
                playback.effects = effects;
                let protected = |event: &EventClock<'_>| !selected.contains(event.object);
                let before_clock = clocks(before);
                let after_clock = clocks(&playback);
                if !before_clock
                    .iter()
                    .filter(|event| protected(event))
                    .eq(after_clock.iter().filter(|event| protected(event)))
                {
                    return Err("Copying would retime another object's scheduled effect. Choose a different destination or timing slot".into());
                }
                if lead != Start::OnClick {
                    for id in targets {
                        let original = before_clock
                            .iter()
                            .find(|event| event.object == id)
                            .expect("existing destination");
                        let copied = after_clock
                            .iter()
                            .find(|event| event.object == id)
                            .expect("copied destination");
                        if (original.group, original.at_ms, original.timeline_ms)
                            != (copied.group, copied.at_ms, copied.timeline_ms)
                        {
                            return Err(format!(
                                "Relative start would change the existing trigger time for {id:?}"
                            ));
                        }
                    }
                }
                json!({"kind":"copy","source":source,"targets":report})
            }
        };
        playback.validate(slide)?;
        Ok(Self { playback, changes })
    }
}

impl Document {
    /// Rehearses all timing checks and shows click groups and deterministic timeline times.
    pub fn preview_slide_timing(&self, edit: &SlideTimingEdit) -> Result<Value, String> {
        let deck = self
            .docs
            .as_ref()
            .and_then(|docs| docs.deck.as_ref())
            .ok_or("document has no slide deck")?;
        let slide = &deck.slides[deck.index(&edit.slide)?];
        let plan = Plan::build(slide, &edit.action)?;
        Ok(json!({
            "slide":edit.slide,"changes":plan.changes,"transition":slide.playback.transition,
            "before":{"effects":slide.playback.effects,"events":clocks(&slide.playback),"group_duration_ms":slide.playback.groups()},
            "after":{"effects":plan.playback.effects,"events":clocks(&plan.playback),"group_duration_ms":plan.playback.groups()},
            "timeline_note":"Timeline times use the deterministic preview clock with 250 ms between click groups.",
        }))
    }

    pub(crate) fn edit_slide_timing(&mut self, edit: &SlideTimingEdit) -> Result<(), String> {
        let deck = self.deck_mut()?;
        let index = deck.index(&edit.slide)?;
        let slide = &mut deck.slides[index];
        let plan = Plan::build(slide, &edit.action)?;
        slide.playback = plan.playback;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PowerPointFormat;

    fn rectangle(slide: &str, id: &str, x: u32) -> Value {
        json!({"op":"edit_slide_links","edit":{"action":"add-rectangle","slide":slide,"id":id,
            "name":id,"bounds":[x,100,120,80],"fill":"#4275a9"}})
    }

    fn fixture() -> Document {
        let mut doc = Document::new_docs().unwrap();
        doc.edit(&[
            json!({"op":"add_slide","id":"opening","layout":"blank"}),
            rectangle("opening","source",40),rectangle("opening","target",190),
            rectangle("opening","protected",340),rectangle("opening","fresh",490),
            json!({"op":"add_slide","id":"spare","layout":"blank","after":"opening"}),
            rectangle("spare","control",30),
            json!({"op":"set_slide_playback","id":"spare","playback":{
                "effects":[{"object":"control","kind":"appear","start":"on-click","duration_ms":0}]}}),
        ]).unwrap();
        doc
    }

    fn effects(doc: &mut Document, events: Value) {
        doc.edit(&[json!({"op":"set_slide_playback","id":"opening","playback":{
            "transition":{"kind":"fade","duration_ms":450,"on_click":false,"advance_after_ms":3000},
            "effects":events,
        }})]).unwrap();
    }

    fn editable(action: Value) -> SlideTimingEdit {
        serde_json::from_value(json!({"slide":"opening","action":action})).unwrap()
    }

    fn paired(target_duration: u32) -> Value {
        json!([
            {"object":"source","kind":"fade-in","start":"on-click","duration_ms":400,"delay_ms":100},
            {"object":"source","kind":"pulse","start":"after-previous","duration_ms":300,"delay_ms":40},
            {"object":"target","kind":"fade-out","start":"on-click","duration_ms":target_duration,"delay_ms":40},
            {"object":"protected","kind":"pulse","start":"on-click","duration_ms":220,"delay_ms":75},
        ])
    }

    #[test]
    fn copy_replaces_in_place_appends_fresh_and_preserves_both_clocks() {
        let mut doc = fixture();
        effects(&mut doc, paired(800));
        let target = json!({"kind":"copy","source":"source","targets":["target","fresh"]});
        let stable = doc.inspect();
        let spec = editable(target.clone());
        let plan = doc.preview_slide_timing(&spec).unwrap();
        assert_eq!(doc.inspect(), stable);
        assert_eq!(
            plan["changes"]["targets"][0]["placement"],
            "replace-in-place"
        );
        assert_eq!(plan["changes"]["targets"][1]["placement"], "append");
        assert_eq!(plan["after"]["events"][4], plan["before"]["events"][3]);
        assert_eq!(plan["after"]["events"][4]["timeline_ms"], 2505);
        assert_eq!(plan["after"]["events"][3]["at_ms"], 540);
        doc.edit(&[json!({"op":"edit_slide_timing","edit":{"slide":"opening","action":target}})])
            .unwrap();
        let saved = doc.read_slide_playback("opening").unwrap();
        assert_eq!(saved["playback"]["effects"], plan["after"]["effects"]);
        assert_eq!(saved["playback"]["transition"], plan["transition"]);
        let encoded = doc
            .export_powerpoint(false, PowerPointFormat::Presentation)
            .unwrap();
        let reloaded = Document::from_pptx(&encoded).unwrap();
        assert_eq!(
            reloaded.read_slide_playback("slide-1").unwrap()["group_duration_ms"],
            saved["group_duration_ms"]
        );
        let spare = doc.read_slide_playback("spare").unwrap();
        doc.edit(&[
            json!({"op":"edit_slide_timing","edit":{"slide":"opening","action":{"kind":"clear"}}}),
        ])
        .unwrap();
        let cleared = doc.read_slide_playback("opening").unwrap();
        assert_eq!(cleared["playback"]["effects"], json!([]));
        assert_eq!(
            cleared["playback"]["transition"],
            saved["playback"]["transition"]
        );
        assert_eq!(doc.read_slide_playback("spare").unwrap(), spare);
    }

    #[test]
    fn preview_and_commit_refuse_retiming_or_interleaved_dependencies() {
        let mut doc = fixture();
        effects(&mut doc, paired(801));
        let saved = doc.inspect();
        let target = json!({"kind":"copy","source":"source","targets":["target"]});
        assert!(
            doc.preview_slide_timing(&editable(target.clone()))
                .unwrap_err()
                .contains("retime")
        );
        assert!(
            doc.edit(&[
                json!({"op":"edit_slide_timing","edit":{"slide":"opening","action":target}})
            ])
            .is_err()
        );
        assert_eq!(doc.inspect(), saved);
        effects(
            &mut doc,
            json!([
                {"object":"source","kind":"pulse","start":"on-click","duration_ms":300},
                {"object":"protected","kind":"pulse","start":"on-click","duration_ms":220},
                {"object":"source","kind":"pulse","start":"after-previous","duration_ms":200}
            ]),
        );
        let copy = editable(json!({"kind":"copy","source":"source","targets":["fresh"]}));
        assert!(
            doc.preview_slide_timing(&copy)
                .unwrap_err()
                .contains("depends")
        );
        effects(
            &mut doc,
            json!([
                {"object":"source","kind":"pulse","start":"on-click","duration_ms":300},
                {"object":"protected","kind":"pulse","start":"on-click","duration_ms":220},
                {"object":"source","kind":"pulse","start":"on-click","duration_ms":200}
            ]),
        );
        assert_eq!(
            doc.preview_slide_timing(&copy).unwrap()["after"]["effects"]
                .as_array()
                .unwrap()
                .len(),
            5
        );
    }

    #[test]
    fn relative_start_is_supported_when_the_existing_trigger_time_is_unchanged() {
        let mut doc = fixture();
        effects(
            &mut doc,
            json!([
                {"object":"protected","kind":"appear","start":"on-click","duration_ms":0},
                {"object":"source","kind":"pulse","start":"with-previous","duration_ms":300,"delay_ms":100},
                {"object":"target","kind":"fade-out","start":"with-previous","duration_ms":300}
            ]),
        );
        // The target was based on the same effective start of its predecessor.
        let copy = editable(json!({"kind":"copy","source":"source","targets":["target"]}));
        assert!(
            doc.preview_slide_timing(&copy)
                .unwrap_err()
                .contains("trigger time")
        );
        effects(
            &mut doc,
            json!([
                {"object":"protected","kind":"appear","start":"on-click","duration_ms":0},
                {"object":"source","kind":"pulse","start":"with-previous","duration_ms":300},
                {"object":"target","kind":"fade-out","start":"with-previous","duration_ms":300}
            ]),
        );
        assert_eq!(
            doc.preview_slide_timing(&copy).unwrap()["after"]["events"][2]["at_ms"],
            0
        );
        let fresh = editable(json!({"kind":"copy","source":"source","targets":["fresh"]}));
        assert!(
            doc.preview_slide_timing(&fresh)
                .unwrap_err()
                .contains("existing destination")
        );
    }
}
