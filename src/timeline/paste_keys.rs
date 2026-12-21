use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{Document, KeyProperty, Keyframe, TimingCurve};

const MAX_KEYS: usize = 512;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VideoKeyPaste {
    pub source: String,
    pub destination: String,
    pub at: u32,
    keys: Vec<SelectedKey>,
    #[serde(default)]
    pub replace: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
struct SelectedKey {
    frame: u32,
    property: KeyProperty,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct KeyValue {
    value: f64,
    easing: Option<TimingCurve>,
}

impl KeyValue {
    fn from_key(key: &Keyframe, property: KeyProperty) -> Option<Self> {
        Some(Self {
            value: property.get(key)?,
            easing: property.easing(key).cloned(),
        })
    }
}

#[derive(Debug, Serialize)]
struct KeyPasteStep {
    property: KeyProperty,
    from: u32,
    to: u32,
    before: Option<KeyValue>,
    after: KeyValue,
    action: &'static str,
}

#[derive(Debug, Serialize)]
pub struct VideoKeyPasteReport {
    source: String,
    destination: String,
    source_origin: u32,
    destination_origin: u32,
    added: usize,
    overwritten: usize,
    unchanged: usize,
    can_apply: bool,
    reason: Option<&'static str>,
    keys: Vec<KeyPasteStep>,
}

struct Plan {
    index: usize,
    keys: Vec<Keyframe>,
    report: VideoKeyPasteReport,
}

impl Document {
    /// Reviews a revision-pinned selection of stored scalar key values.
    pub fn preview_video_key_paste(
        &self,
        edit: &VideoKeyPaste,
    ) -> Result<VideoKeyPasteReport, String> {
        Ok(self.plan_video_key_paste(edit)?.report)
    }

    fn require_key_paste_layer(&self, id: &str, index: usize) -> Result<(), String> {
        self.require_root_layer(id, "transfer animation keys on")?;
        let layer = &self.layers[index];
        if layer.guide
            || layer.adjustment.is_some()
            || layer.instance.is_some()
            || self.expressions.contains_key(id)
            || self.motion_controlled_layer(id)
            || self.has_motion_depth(id)
            || self.multicam.as_ref().is_some_and(|rig| rig.owns_layer(id))
        {
            return Err(format!(
                "Layer {id:?} must be an ordinary top-level layer without controllers, expressions, guides or composition instances"
            ));
        }
        Ok(())
    }

    fn plan_video_key_paste(&self, edit: &VideoKeyPaste) -> Result<Plan, String> {
        let timeline = self.require_timeline()?;
        timeline.require_frame(edit.at)?;
        let source = self.resolve_selection(&edit.source)?;
        let destination = self.resolve_selection(&edit.destination)?;
        let source_index = self.layer_index(source)?;
        let index = self.unlocked_index(destination)?;
        self.require_key_paste_layer(source, source_index)?;
        self.require_key_paste_layer(destination, index)?;
        let origin_layer = &self.layers[source_index];
        let target_layer = &self.layers[index];

        if !(1..=MAX_KEYS).contains(&edit.keys.len()) {
            return Err(format!("Select 1 to {MAX_KEYS} saved key channels"));
        }
        let selected: BTreeSet<_> = edit.keys.iter().copied().collect();
        if selected.len() != edit.keys.len() {
            return Err("Key selection contains a duplicate frame and property".into());
        }
        let origin = selected.first().expect("nonempty key selection").frame;
        let mut target: BTreeMap<_, _> = target_layer
            .keyframes
            .iter()
            .map(|key| (key.frame, key.clone()))
            .collect();
        let mut report = VideoKeyPasteReport {
            source: source.into(),
            destination: destination.into(),
            source_origin: origin,
            destination_origin: edit.at,
            added: 0,
            overwritten: 0,
            unchanged: 0,
            can_apply: false,
            reason: None,
            keys: Vec::with_capacity(selected.len()),
        };

        let position_path = [origin_layer, target_layer]
            .iter()
            .any(|layer| layer.keyframes.iter().any(|key| key.motion_path.is_some()));
        for SelectedKey { frame, property } in selected {
            timeline.require_frame(frame)?;
            if property == KeyProperty::Shape {
                return Err("Shape keys cannot be transferred as scalar animation".into());
            }
            if matches!(property, KeyProperty::X | KeyProperty::Y) && position_path {
                return Err(
                    "Position key transfer requires both layers to have no authored motion paths"
                        .into(),
                );
            }
            if matches!(property, KeyProperty::ScaleX | KeyProperty::ScaleY)
                && (origin_layer.keep_area || target_layer.keep_area)
            {
                return Err("Transfer scale keys after disabling Keep area on both layers".into());
            }

            let to = edit
                .at
                .checked_add(frame - origin)
                .filter(|&to| to < timeline.frames)
                .ok_or("Pasted key would be outside the timeline")?;
            if target_layer.span.is_some_and(|span| !span.contains(to)) {
                return Err(format!(
                    "Pasted key at frame {to} would be outside the destination layer's active span"
                ));
            }
            let after = origin_layer
                .keyframes
                .binary_search_by_key(&frame, |key| key.frame)
                .ok()
                .and_then(|i| KeyValue::from_key(&origin_layer.keyframes[i], property))
                .ok_or_else(|| {
                    format!(
                        "Layer {source:?} has no {} key at frame {frame}",
                        property.name()
                    )
                })?;
            let key = target.entry(to).or_insert_with(|| Keyframe {
                frame: to,
                ..Default::default()
            });
            let before = KeyValue::from_key(key, property);
            let action = if before.as_ref() == Some(&after) {
                report.unchanged += 1;
                "unchanged"
            } else if before.is_some() {
                report.overwritten += 1;
                "replace"
            } else {
                report.added += 1;
                "add"
            };
            *property.target(key) = Some(after.value);
            if let Some(curve) = &after.easing {
                *property.curve_mut(key.easing.get_or_insert_with(Default::default)) =
                    Some(curve.clone());
            } else if let Some(easing) = &mut key.easing {
                *property.curve_mut(easing) = None;
            }
            key.clear_linear_easing();
            key.validate(target_layer)?;
            report.keys.push(KeyPasteStep {
                property,
                from: frame,
                to,
                before,
                after,
                action,
            });
        }

        report.reason = if report.added + report.overwritten == 0 {
            Some("The destination already has all the selected keys and easing")
        } else if report.overwritten > 0 && !edit.replace {
            Some(
                "The paste would replace existing destination keys. Review the old values and explicitly allow replacement.",
            )
        } else {
            None
        };
        report.can_apply = report.reason.is_none();
        Ok(Plan {
            index,
            keys: target.into_values().collect(),
            report,
        })
    }

    pub(crate) fn paste_video_keys(&mut self, edit: &VideoKeyPaste) -> Result<(), String> {
        let plan = self.plan_video_key_paste(edit)?;
        if let Some(reason) = plan.report.reason {
            return Err(reason.into());
        }
        self.layers[plan.index].keyframes = plan.keys;
        self.layers[plan.index].shape_cache.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn fixture() -> Document {
        let mut doc = Document::new(100, 60).unwrap();
        doc.edit(&[
            json!({"op":"set_timeline","fps":12,"frames":20}),
            json!({"op":"create","kind":"rectangle","id":"source","x":4,"y":6,"width":14,"height":12,"fill":"#c75141"}),
            json!({"op":"create","kind":"rectangle","id":"destination","x":40,"y":20,"width":14,"height":12,"fill":"#456f9f"}),
            json!({"op":"set_span","id":"destination","start":6,"end":16}),
            json!({"op":"set_key","id":"source","frame":2,"x":16,"easing":{"x":"hold"}}),
            json!({"op":"set_key","id":"source","frame":4,"opacity":0.4}),
            json!({"op":"set_key","id":"source","frame":5,"x":29}),
            json!({"op":"set_key","id":"source","frame":8,"opacity":0.85}),
            json!({"op":"set_key","id":"destination","frame":7,"x":50,"y":21,"easing":{"x":"ease-out","y":"ease-in"}}),
            json!({"op":"set_key","id":"destination","frame":10,"x":100,"easing":{"x":[0.2,0.1,0.8,0.9]}}),
            json!({"op":"set_key","id":"destination","frame":12,"x":67}),
        ]).unwrap();
        doc
    }

    fn paste(replace: bool) -> VideoKeyPaste {
        serde_json::from_value(
            json!({"source":"source","destination":"destination","at":7,"replace":replace,
            "keys":[{"frame":8,"property":"opacity"},{"frame":5,"property":"x"},
                    {"frame":2,"property":"x"},{"frame":4,"property":"opacity"}]}),
        )
        .unwrap()
    }

    #[test]
    fn video_key_paste_preserves_shared_offset_curves_and_other_channels() {
        let mut doc = fixture();
        let before = doc.inspect();
        let blocked = doc.preview_video_key_paste(&paste(false)).unwrap();
        assert_eq!(
            (blocked.added, blocked.overwritten, blocked.unchanged),
            (2, 2, 0)
        );
        assert!(!blocked.can_apply);
        assert_eq!(
            blocked
                .keys
                .iter()
                .map(|key| (key.from, key.to))
                .collect::<Vec<_>>(),
            [(2, 7), (4, 9), (5, 10), (8, 13)]
        );
        assert!(
            doc.paste_video_keys(&paste(false))
                .unwrap_err()
                .contains("replace")
        );
        assert_eq!(doc.inspect(), before);
        let accepted = doc.preview_video_key_paste(&paste(true)).unwrap();
        assert!(accepted.can_apply);
        doc.paste_video_keys(&paste(true)).unwrap();
        let after = doc.inspect();
        assert_eq!(after["layers"][0], before["layers"][0]);
        assert!(doc.layers[1].keyframes[2].easing.is_none());
        let rows = after["layers"][1]["keyframes"].as_array().unwrap();
        assert_eq!(
            rows[0],
            json!({"frame":7,"x":16.0,"y":21.0,"easing":{"x":"hold","y":"ease-in"}})
        );
        assert_eq!(rows[1], json!({"frame":9,"opacity":0.4}));
        assert_eq!(rows[2], json!({"frame":10,"x":29.0}));
        assert_eq!(rows[3], json!({"frame":12,"x":67.0}));
        assert_eq!(rows[4], json!({"frame":13,"opacity":0.85}));
        let same = doc.preview_video_key_paste(&paste(true)).unwrap();
        assert_eq!(same.unchanged, 4);
        assert!(!same.can_apply);
    }

    #[test]
    fn video_key_paste_rejects_unavailable_ranges_and_keys() {
        let mut doc = fixture();
        let mut edit = paste(true);
        edit.at = 10;
        assert!(
            doc.preview_video_key_paste(&edit)
                .unwrap_err()
                .contains("active span")
        );
        edit.at = 18;
        assert!(
            doc.preview_video_key_paste(&edit)
                .unwrap_err()
                .contains("active span")
        );
        edit.at = 20;
        assert!(doc.preview_video_key_paste(&edit).is_err());
        edit.at = 7;
        edit.keys.push(edit.keys[0]);
        assert!(
            doc.preview_video_key_paste(&edit)
                .unwrap_err()
                .contains("duplicate")
        );
        edit.keys.pop();
        edit.keys[0].frame = 3;
        assert!(
            doc.preview_video_key_paste(&edit)
                .unwrap_err()
                .contains("no opacity key")
        );
        doc.edit(&[json!({"op":"set","id":"destination","locked":true})])
            .unwrap();
        assert!(
            doc.preview_video_key_paste(&paste(true))
                .unwrap_err()
                .contains("locked")
        );
    }
}
