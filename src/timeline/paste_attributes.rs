//! Reviewed transfer of static picture attributes without replacing a clip's media.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Artboard, Document, Layer, groups::Matrix};

const MAX_TARGETS: usize = 24;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Group {
    Framing,
    Opacity,
    Blend,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VideoAttributePaste {
    pub source: String,
    targets: Vec<String>,
    groups: Vec<Group>,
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
        if group != Group::Blend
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
            || !Artboard::is_valid_id(&request.source)
        {
            return Err(format!(
                "Choose 1 to {MAX_TARGETS} distinct target IDs other than the source"
            ));
        }
        if groups.is_empty() || groups.len() != request.groups.len() {
            return Err("Choose at least one distinct attribute group".into());
        }
        let source = self.attribute_layer(&request.source)?;
        let source_raster = source.raster.as_ref().expect("verified picture");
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
            let aspect_matches = u64::from(source_raster.width) * u64::from(target_raster.height)
                == u64::from(source_raster.height) * u64::from(target_raster.width);
            let destination = &mut candidate.layers[self.layer_index(id)?];
            let mut values = BTreeMap::new();
            let mut rejected = false;
            let mut changed = false;
            for &group in &groups {
                let reason = self
                    .attribute_dependency(source, group)
                    .or_else(|| self.attribute_dependency(target, group))
                    .or(if group == Group::Framing && !aspect_matches {
                        Some("Framing requires the same source aspect ratio")
                    } else {
                        None
                    });
                if let Some(reason) = reason {
                    values.insert(group, json!({"status":"blocked","reason":reason}));
                    rejected = true;
                    continue;
                }
                let (before, after, different) = match group {
                    Group::Framing => {
                        let (before, after) = (Framing::from(target), Framing::from(source));
                        after.install(destination);
                        (json!(before), json!(after), before != after)
                    }
                    Group::Opacity => {
                        destination.opacity = source.opacity;
                        (
                            json!(target.opacity),
                            json!(source.opacity),
                            target.opacity != source.opacity,
                        )
                    }
                    Group::Blend => {
                        destination.blend = source.blend;
                        (
                            json!(target.blend),
                            json!(source.blend),
                            target.blend != source.blend,
                        )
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
        }
        Ok(AttributeReview {
            report: json!({"source":request.source,"groups":groups,"targets":rows,"can_apply":can_apply,"changed_targets":count,
                "scope":"Timing, source assets and handles, audio, tracks, masks, effects and unselected keys remain saved as before. The composited effect of each property depends on the target shot and its surrounding layers."}),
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
