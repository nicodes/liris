//! Reviewed transfer of static picture attributes without replacing a clip's media.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Artboard, ClipGradePreset, Document, Layer, groups::Matrix};

const MAX_TARGETS: usize = 24;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Group {
    Framing,
    Opacity,
    Blend,
    Grade,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VideoAttributePaste {
    #[serde(default)]
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    preset: Option<ClipGradePreset>,
    targets: Vec<String>,
    groups: Vec<Group>,
}

impl VideoAttributePaste {
    /// Create a grade-only transfer from portable settings.
    pub fn from_preset(preset: ClipGradePreset, targets: Vec<String>) -> Self {
        Self {
            source: String::new(),
            preset: Some(preset),
            targets,
            groups: vec![Group::Grade],
        }
    }
}

#[derive(Clone, Copy, PartialEq, Serialize)]
struct Framing {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    transform: Option<Matrix>,
}

impl From<&Layer> for Framing {
    fn from(layer: &Layer) -> Self {
        Self {
            x: layer.x,
            y: layer.y,
            width: layer.width,
            height: layer.height,
            transform: layer.transform,
        }
    }
}

impl Framing {
    fn install(self, target: &mut Layer) {
        target.x = self.x;
        target.y = self.y;
        target.width = self.width;
        target.height = self.height;
        target.transform = self.transform;
    }
}

pub(crate) struct AttributeReview {
    pub report: Value,
    pub candidate: Option<Document>,
}

impl Document {
    fn attribute_layer(&self, id: &str) -> Result<&Layer, String> {
        self.require_root_layer(id, "transfer picture attributes on")?;
        let layer = &self.layers[self.layer_index(id)?];
        let raster = layer
            .raster
            .as_ref()
            .ok_or("Choose a saved raster picture clip")?;
        if raster.is_smart()
            || layer.guide
            || layer.instance.is_some()
            || layer.adjustment.is_some()
            || self.multicam.as_ref().is_some_and(|rig| rig.owns_layer(id))
        {
            return Err(
                "Choose an ordinary raster clip outside multicam, symbols and guides".into(),
            );
        }
        layer
            .span
            .ok_or("Choose a picture with an explicit timed cut")?
            .validate(self.require_timeline()?)?;
        Ok(layer)
    }

    fn attribute_dependency(&self, layer: &Layer, group: Group) -> Option<&'static str> {
        let id = layer.id.as_str();
        if matches!(group, Group::Framing | Group::Opacity)
            && (self.expressions.contains_key(id)
                || (group == Group::Framing
                    && (self.motion_controlled_layer(id) || self.has_motion_depth(id))))
        {
            return Some(
                "A controller, depth channel or expression can override the selected group",
            );
        }
        match group {
            Group::Framing
                if layer.keyframes.iter().any(|key| {
                    key.x.is_some()
                        || key.y.is_some()
                        || key.rotation.is_some()
                        || key.scale_x.is_some()
                        || key.scale_y.is_some()
                        || key.anchor_x.is_some()
                        || key.anchor_y.is_some()
                        || key.shape.is_some()
                        || key.motion_path.is_some()
                }) =>
            {
                Some("Framing is keyed or follows a path. Use the separate animation key workflow")
            }
            Group::Opacity if layer.keyframes.iter().any(|key| key.opacity.is_some()) => {
                Some("Opacity is keyed. Use the separate animation key workflow")
            }
            _ => None,
        }
    }

    pub(crate) fn review_video_attributes(
        &self,
        request: &VideoAttributePaste,
    ) -> Result<AttributeReview, String> {
        let targets: BTreeSet<_> = request.targets.iter().map(String::as_str).collect();
        let groups: BTreeSet<_> = request.groups.iter().copied().collect();
        if targets.is_empty()
            || targets.len() > MAX_TARGETS
            || targets.len() != request.targets.len()
            || targets.contains(request.source.as_str())
            || targets.iter().any(|id| !Artboard::is_valid_id(id))
            || (!request.source.is_empty() && !Artboard::is_valid_id(&request.source))
        {
            return Err(format!(
                "Choose 1 to {MAX_TARGETS} distinct target IDs other than the source"
            ));
        }
        if groups.is_empty() || groups.len() != request.groups.len() {
            return Err("Choose at least one distinct attribute group".into());
        }
        let source = match (request.source.as_str(), &request.preset) {
            ("", Some(preset)) if groups == BTreeSet::from([Group::Grade]) => {
                preset.grade()?;
                None
            }
            (id, None) if !id.is_empty() => Some(self.attribute_layer(id)?),
            _ => {
                return Err(
                    "Choose one saved clip, or one portable preset and only the grade group".into(),
                );
            }
        };
        let source_grade = if groups.contains(&Group::Grade) {
            if let Some(source) = source {
                self.require_grade_clip(source)?;
                Some(source.clip_grade.unwrap_or_default())
            } else {
                request
                    .preset
                    .as_ref()
                    .map(ClipGradePreset::grade)
                    .transpose()?
            }
        } else {
            None
        };
        let mut candidate = self.clone();
        let mut rows = BTreeMap::new();
        let mut blocked = false;
        let mut count = 0;
        for id in targets {
            let target = match self.attribute_layer(id).and_then(|layer| {
                layer.require_unlocked()?;
                Ok(layer)
            }) {
                Ok(layer) => layer,
                Err(reason) => {
                    rows.insert(id, json!({"status":"blocked","reason":reason}));
                    blocked = true;
                    continue;
                }
            };
            let target_raster = target.raster.as_ref().expect("verified picture");
            let aspect_matches =
                source
                    .and_then(|layer| layer.raster.as_ref())
                    .is_none_or(|raster| {
                        u64::from(raster.width) * u64::from(target_raster.height)
                            == u64::from(raster.height) * u64::from(target_raster.width)
                    });
            let destination = &mut candidate.layers[self.layer_index(id)?];
            let mut values = BTreeMap::new();
            let mut rejected = false;
            let mut changed = false;
            for &group in &groups {
                let reason = if group == Group::Grade {
                    self.require_grade_clip(target).err()
                } else {
                    source
                        .and_then(|source| self.attribute_dependency(source, group))
                        .or_else(|| self.attribute_dependency(target, group))
                        .or((group == Group::Framing && !aspect_matches)
                            .then_some("Framing requires the same source aspect ratio"))
                        .map(str::to_owned)
                };
                if let Some(reason) = reason {
                    values.insert(group, json!({"status":"blocked","reason":reason}));
                    rejected = true;
                    continue;
                }
                let (before, after, different) = match group {
                    Group::Framing => {
                        let source = source.expect("framing uses a verified source clip");
                        let (before, after) = (Framing::from(target), Framing::from(source));
                        after.install(destination);
                        (json!(before), json!(after), before != after)
                    }
                    Group::Opacity => {
                        let source = source.expect("opacity uses a verified source clip");
                        destination.opacity = source.opacity;
                        (
                            json!(target.opacity),
                            json!(source.opacity),
                            target.opacity != source.opacity,
                        )
                    }
                    Group::Blend => {
                        let source = source.expect("blend uses a verified source clip");
                        destination.blend = source.blend;
                        (
                            json!(target.blend),
                            json!(source.blend),
                            target.blend != source.blend,
                        )
                    }
                    Group::Grade => {
                        let before = target.clip_grade.unwrap_or_default();
                        let after = source_grade.expect("verified grade");
                        if before != after {
                            destination.clip_grade = (!after.is_neutral()).then_some(after);
                        }
                        (json!(before), json!(after), before != after)
                    }
                };
                changed |= different;
                values.insert(group,json!({"before":before,"after":after,"status":if different {"replace"} else {"unchanged"}}));
            }
            blocked |= rejected;
            count += usize::from(changed && !rejected);
            let span = target.span.expect("verified cut");
            let dependency = self.has_motion_through_dependency(id)
                || target_raster.mask.is_some()
                || !target.effects.is_empty()
                || !target.keyframes.is_empty();
            rows.insert(id,json!({"status":if rejected {"blocked"} else if changed {"replace"} else {"unchanged"},
                "start":span.start,"end":span.end,"groups":values,
                "appearance_dependency":dependency,
                "linked_audio":self.has_linked_audio(id)}));
        }
        let can_apply = !blocked && count > 0;
        if can_apply {
            candidate.validate()?;
            if groups.contains(&Group::Grade) {
                candidate.validate_grade_library_work()?;
            }
        }
        let mut report = json!({"source":request.source,"groups":groups,"targets":rows,"can_apply":can_apply,"changed_targets":count,
                "scope":"Timing, source assets and handles, audio, tracks, masks, effects and unselected keys remain saved as before. The composited effect of each property depends on the target shot and its surrounding layers."});
        if let Some(preset) = &request.preset {
            report["preset"] = json!(preset);
        }
        Ok(AttributeReview {
            report,
            candidate: can_apply.then_some(candidate),
        })
    }

    pub(crate) fn attribute_frame(&self, frame: u32) -> Result<Vec<u8>, String> {
        let evaluated = self.at_frame(frame)?;
        let boards = evaluated.artboards();
        let board = &boards[0];
        let scale = 1.0_f64.min(960.0 / board.width).min(540.0 / board.height);
        if scale == 1.0 {
            evaluated.render_png(None, 1, None)
        } else {
            evaluated.render_artwork_view_png(&board.id, scale)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{png_render::encode_png, raster::SequencePlacement};

    fn picture(doc: &mut Document, id: &str, start: u32, red: u8, x: f64) {
        let png = encode_png(2, 1, [red, 70, 100, 255].repeat(2)).unwrap();
        doc.apply_sequence(
            SequencePlacement::new(
                &[
                    ("frame-0.png".into(), png.clone()),
                    ("frame-1.png".into(), png),
                ],
                id,
                start,
                x,
                0.0,
            )
            .unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn group_paste_preserves_source_and_time_and_refuses_one_blocked_target() {
        let mut doc = Document::new(12, 8).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":24,"frames":10})])
            .unwrap();
        picture(&mut doc, "source", 0, 220, 3.0);
        picture(&mut doc, "one", 2, 30, 0.0);
        picture(&mut doc, "two", 4, 80, 7.0);
        doc.edit(&[
            json!({"op":"set","id":"source","opacity":0.65}),
            json!({"op":"set_key","id":"two","frame":4,"x":7}),
        ])
        .unwrap();
        let request = VideoAttributePaste {
            source: "source".into(),
            preset: None,
            targets: vec!["one".into(), "two".into()],
            groups: vec![Group::Framing, Group::Opacity],
        };
        let blocked = doc.review_video_attributes(&request).unwrap();
        assert!(!blocked.report["can_apply"].as_bool().unwrap());
        assert!(blocked.candidate.is_none());
        assert_eq!(blocked.report["targets"]["one"]["status"], "replace");
        assert_eq!(
            blocked.report["targets"]["two"]["groups"]["framing"]["status"],
            "blocked"
        );
        let request = VideoAttributePaste {
            groups: vec![Group::Opacity],
            ..request
        };
        let after = doc
            .review_video_attributes(&request)
            .unwrap()
            .candidate
            .unwrap();
        assert_eq!(after.layers[1].opacity, 0.65);
        assert_eq!(after.layers[2].opacity, 0.65);
        let before_view = doc.inspect();
        let after_view = after.inspect();
        for index in 1..3 {
            for property in ["raster", "span", "keyframes", "x", "y", "width", "height"] {
                assert_eq!(
                    before_view["layers"][index][property],
                    after_view["layers"][index][property]
                );
            }
        }
        assert_ne!(
            doc.attribute_frame(2).unwrap(),
            after.attribute_frame(2).unwrap()
        );
    }
}

#[cfg(test)]
mod grade_tests {
    use super::*;
    use crate::{png_render::encode_png, raster::Placement};

    #[test]
    fn portable_grade_applies_only_color_and_keeps_untargeted_grades() {
        let mut doc = Document::new(20, 12).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":24,"frames":12})])
            .unwrap();
        let png = encode_png(2, 1, [80, 110, 120, 255].repeat(2)).unwrap();
        for (id, start, x) in [("first", 0, 9.0), ("second", 4, 2.0), ("neighbor", 8, 7.0)] {
            doc.apply_raster(Placement::new(&png, id, x, 0.0).unwrap())
                .unwrap();
            doc.edit(&[json!({"op":"set_span","id":id,"start":start,"end":start+4})])
                .unwrap();
        }
        doc.edit(&[json!({"op":"set_clip_grade","id":"neighbor","saturation":35})])
            .unwrap();
        let preset = ClipGradePreset::from_json(
            br#"{"version":1,"name":"Cloud break","exposure":0.5,"contrast":20,"saturation":80}"#,
        )
        .unwrap();
        let request =
            VideoAttributePaste::from_preset(preset, vec!["second".into(), "first".into()]);
        let plan = doc.review_video_attributes(&request).unwrap();
        assert_eq!(plan.report["changed_targets"], 2);
        let edited = plan.candidate.unwrap();
        assert_eq!(edited.inspect()["layers"][0]["x"], 9.0);
        assert_eq!(edited.inspect()["layers"][1]["x"], 2.0);
        assert_eq!(
            edited.read_clip_grade("neighbor").unwrap(),
            doc.read_clip_grade("neighbor").unwrap()
        );
        assert_ne!(
            edited.attribute_frame(4).unwrap(),
            doc.attribute_frame(4).unwrap()
        );
        assert_eq!(
            edited.attribute_frame(8).unwrap(),
            doc.attribute_frame(8).unwrap()
        );
    }
}
