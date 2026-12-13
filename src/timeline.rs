use serde::{Deserialize, Serialize};

use super::{Document, Layer, Shape, present};

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Timeline {
    pub(super) fps: f64,
    pub(super) frames: u32,
}

impl Timeline {
    fn validate(self) -> Result<(), String> {
        if !(1.0..=240.0).contains(&self.fps) {
            return Err("timeline fps must be finite and between 1 and 240".into());
        }
        if !(1..=1_000_000).contains(&self.frames) {
            return Err("timeline frame count must be between 1 and 1,000,000".into());
        }
        Ok(())
    }

    fn require_frame(self, frame: u32) -> Result<(), String> {
        if frame >= self.frames {
            return Err(format!(
                "frame {frame} is outside the timeline (0–{})",
                self.frames - 1
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Keyframe {
    pub(super) frame: u32,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) x: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) y: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) opacity: Option<f64>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum KeyProperty {
    X,
    Y,
    Opacity,
}

impl Keyframe {
    fn is_empty(self) -> bool {
        self.x.is_none() && self.y.is_none() && self.opacity.is_none()
    }

    fn validate(self, layer: &Layer) -> Result<(), String> {
        if self.is_empty() {
            return Err("a keyframe must set x, y, or opacity".into());
        }
        if self
            .opacity
            .is_some_and(|opacity| !(0.0..=1.0).contains(&opacity))
        {
            return Err("keyframe opacity must be between 0 and 1".into());
        }
        for (property, value, length) in [("x", self.x, layer.width), ("y", self.y, layer.height)] {
            if let Some(value) = value {
                let end = value + length;
                if !value.is_finite()
                    || !end.is_finite()
                    || (matches!(layer.kind, Shape::Raster) && end <= value)
                {
                    return Err(format!(
                        "keyframe {property} exceeds the layer coordinate range"
                    ));
                }
            }
        }
        Ok(())
    }

    fn merge(&mut self, incoming: Self) {
        self.x = incoming.x.or(self.x);
        self.y = incoming.y.or(self.y);
        self.opacity = incoming.opacity.or(self.opacity);
    }

    fn remove(&mut self, property: KeyProperty) -> Result<(), String> {
        let (name, value) = match property {
            KeyProperty::X => ("x", &mut self.x),
            KeyProperty::Y => ("y", &mut self.y),
            KeyProperty::Opacity => ("opacity", &mut self.opacity),
        };
        if value.take().is_none() {
            return Err(format!("keyframe {} has no {name} key", self.frame));
        }
        Ok(())
    }
}

impl Document {
    pub(super) fn require_timeline(&self) -> Result<Timeline, String> {
        self.timeline
            .ok_or_else(|| "document has no timeline".into())
    }

    pub(super) fn set_timeline(&mut self, timeline: Timeline) -> Result<(), String> {
        timeline.validate()?;
        for layer in &self.layers {
            if let Some(last) = layer.keyframes.last()
                && last.frame >= timeline.frames
            {
                return Err(format!(
                    "timeline would exclude keyframe {} on layer {:?}",
                    last.frame, layer.id
                ));
            }
        }
        self.timeline = Some(timeline);
        Ok(())
    }

    pub(super) fn set_key(&mut self, id: &str, key: Keyframe) -> Result<(), String> {
        let index = self.unlocked_index(id)?;
        self.require_timeline()?.require_frame(key.frame)?;
        let layer = &mut self.layers[index];
        key.validate(layer)?;
        match layer
            .keyframes
            .binary_search_by_key(&key.frame, |key| key.frame)
        {
            Ok(index) => layer.keyframes[index].merge(key),
            Err(index) => layer.keyframes.insert(index, key),
        }
        Ok(())
    }

    pub(super) fn remove_key(
        &mut self,
        id: &str,
        frame: u32,
        property: Option<KeyProperty>,
    ) -> Result<(), String> {
        let index = self.unlocked_index(id)?;
        self.require_timeline()?.require_frame(frame)?;
        let keys = &mut self.layers[index].keyframes;
        let index = keys
            .binary_search_by_key(&frame, |key| key.frame)
            .map_err(|_| format!("layer {id:?} has no keyframe at {frame}"))?;
        if let Some(property) = property {
            keys[index].remove(property)?;
            if !keys[index].is_empty() {
                return Ok(());
            }
        }
        keys.remove(index);
        Ok(())
    }

    pub(super) fn validate_timeline(&self) -> Result<(), String> {
        if let Some(timeline) = self.timeline {
            timeline.validate()?;
        }
        for layer in self
            .layers
            .iter()
            .filter(|layer| !layer.keyframes.is_empty())
        {
            let timeline = self.require_timeline()?;
            let mut previous = None;
            for key in &layer.keyframes {
                if previous.is_some_and(|previous| previous >= key.frame) {
                    return Err(format!(
                        "keyframes on layer {:?} must have strictly increasing frames",
                        layer.id
                    ));
                }
                timeline.require_frame(key.frame)?;
                key.validate(layer).map_err(|error| {
                    format!("keyframe {} on layer {:?}: {error}", key.frame, layer.id)
                })?;
                previous = Some(key.frame);
            }
        }
        Ok(())
    }

    /// Evaluates the zero-based frame of an explicit timeline.
    ///
    /// Each keyed channel interpolates independently and holds its endpoint
    /// values. The returned document keeps the timeline and keyframes.
    pub fn at_frame(&self, frame: u32) -> Result<Self, String> {
        self.require_timeline()?.require_frame(frame)?;
        let mut evaluated = self.clone();
        for layer in evaluated
            .layers
            .iter_mut()
            .filter(|layer| !layer.keyframes.is_empty())
        {
            let split = layer.keyframes.partition_point(|key| key.frame <= frame);
            let (before, after) = layer.keyframes.split_at(split);
            layer.x = sample(before, after, frame, |key| key.x).unwrap_or(layer.x);
            layer.y = sample(before, after, frame, |key| key.y).unwrap_or(layer.y);
            layer.opacity =
                sample(before, after, frame, |key| key.opacity).unwrap_or(layer.opacity);
        }
        evaluated.validate()?;
        Ok(evaluated)
    }
}

fn sample(
    before: &[Keyframe],
    after: &[Keyframe],
    frame: u32,
    property: impl Fn(&Keyframe) -> Option<f64>,
) -> Option<f64> {
    let value = |key: &Keyframe| property(key).map(|value| (key.frame, value));
    let previous = before.iter().rev().find_map(value);
    if let Some((last, value)) = previous
        && last == frame
    {
        return Some(value);
    }
    let next = after.iter().find_map(value);
    match (previous, next) {
        (Some((from, a)), Some((to, b))) => {
            let t = f64::from(frame - from) / f64::from(to - from);
            // Opposite-signed values may have a nonrepresentable difference.
            let value = if a.is_sign_negative() == b.is_sign_negative() {
                (b - a).mul_add(t, a)
            } else {
                a.mul_add(1.0 - t, b * t)
            };
            Some(value.clamp(a.min(b), a.max(b)))
        }
        (Some((_, value)), None) | (None, Some((_, value))) => Some(value),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use resvg::tiny_skia::Pixmap;
    use serde_json::{Value, json};

    use super::*;

    fn rectangle(id: &str) -> Value {
        json!({"op":"create","id":id,"kind":"rectangle","x":2,"y":4,"width":16,"height":12,"fill":"#ff6535"})
    }

    fn document() -> Document {
        let mut doc = Document::new(144, 96).unwrap();
        doc.edit(&[rectangle("badge")]).unwrap();
        doc
    }

    fn timeline() -> Value {
        json!({"op":"set_timeline","fps":12,"frames":24})
    }

    #[test]
    fn matches_the_reference_sampled_motion_and_opacity_in_png() {
        let mut doc = document();
        let static_svg = doc.svg().unwrap();
        doc.edit(&[
            timeline(),
            json!({"op":"set_key","id":"badge","frame":15,"x":104,"y":60,"opacity":0.25}),
            json!({"op":"set_key","id":"badge","frame":3,"x":8,"y":12,"opacity":1}),
        ])
        .unwrap();
        let source = doc.inspect();
        assert_eq!(doc.inspect()["timeline"], json!({"fps":12.0,"frames":24}));
        assert_eq!(doc.inspect()["layers"][0]["keyframes"][0]["frame"], 3);
        assert_eq!(doc.svg().unwrap(), static_svg);
        for (frame, x, y, opacity) in [
            (0, 8, 12, 1.0),
            (3, 8, 12, 1.0),
            (6, 32, 24, 0.8125),
            (9, 56, 36, 0.625),
            (12, 80, 48, 0.4375),
            (15, 104, 60, 0.25),
            (18, 104, 60, 0.25),
            (23, 104, 60, 0.25),
        ] {
            let sampled = doc.at_frame(frame).unwrap();
            let state = sampled.inspect();
            assert_eq!(state["layers"][0]["opacity"], opacity);
            assert_eq!(
                state["layers"][0]["keyframes"],
                source["layers"][0]["keyframes"]
            );
            assert_eq!(state["timeline"], source["timeline"]);
            let raster = Pixmap::decode_png(&sampled.render_png(None, 1, None).unwrap()).unwrap();
            assert_eq!((raster.width(), raster.height()), (144, 96));
            for py in 0..raster.height() {
                for px in 0..raster.width() {
                    let p = raster.pixel(px, py).unwrap();
                    if (x..x + 16).contains(&px) && (y..y + 12).contains(&py) {
                        for (actual, original) in [p.red(), p.green(), p.blue(), p.alpha()]
                            .into_iter()
                            .zip([255, 101, 53, 255])
                        {
                            let expected = (f64::from(original) * opacity).round() as u8;
                            assert!(
                                actual.abs_diff(expected) <= 1,
                                "frame {frame} pixel {px},{py}"
                            );
                        }
                    } else {
                        assert_eq!(p.alpha(), 0, "frame {frame} pixel {px},{py}");
                    }
                }
            }
        }
        assert!(doc.at_frame(24).is_err());
        assert_eq!(doc.inspect(), source);
    }

    #[test]
    fn channels_interpolate_independently_and_keys_merge_or_remove_by_property() {
        let mut doc = document();
        doc.edit(&[timeline(), json!({"op":"select","id":"badge"})])
            .unwrap();
        doc.edit(&[
            json!({"op":"set_key","id":"@selection","frame":3,"x":10}),
            json!({"op":"set_key","id":"@selection","frame":9,"opacity":0.25}),
            json!({"op":"set_key","id":"@selection","frame":15,"x":22}),
            json!({"op":"set_key","id":"@selection","frame":3,"y":40}),
            json!({"op":"set_key","id":"@selection","frame":3,"x":12}),
            json!({"op":"transform","id":"badge","matrix":[0,1,-1,0,80,4]}),
        ])
        .unwrap();
        let frame = doc.at_frame(9).unwrap();
        let state = frame.inspect();
        assert_eq!(state["layers"][0]["x"], 17.0);
        assert_eq!(state["layers"][0]["y"], 40.0);
        assert_eq!(state["layers"][0]["opacity"], 0.25);
        assert_eq!(frame.bounds("badge").unwrap().x, 28.0);
        assert_eq!(frame.bounds("badge").unwrap().y, 21.0);
        assert_eq!(state["layers"][0]["keyframes"].as_array().unwrap().len(), 3);
        assert_eq!(
            state["layers"][0]["keyframes"][0],
            json!({"frame":3,"x":12.0,"y":40.0})
        );
        doc.edit(&[
            json!({"op":"remove_key","id":"badge","frame":3,"property":"y"}),
            json!({"op":"remove_key","id":"badge","frame":9,"property":"opacity"}),
            json!({"op":"remove_key","id":"badge","frame":15}),
        ])
        .unwrap();
        let edited = doc.at_frame(22).unwrap().inspect();
        assert_eq!(
            edited["layers"][0]["keyframes"],
            json!([{"frame":3,"x":12.0}])
        );
        assert_eq!(edited["layers"][0]["x"], 12.0);
        assert_eq!(edited["layers"][0]["y"], 4.0);
        assert_eq!(edited["layers"][0]["opacity"], 1.0);
        doc.edit(&[json!({"op":"remove_key","id":"badge","frame":3})])
            .unwrap();
        assert!(doc.inspect()["layers"][0].get("keyframes").is_none());
    }

    #[test]
    fn locks_selection_and_animated_booleans_are_checked_atomically() {
        let mut doc = document();
        let source = doc.inspect();
        assert!(doc.at_frame(0).unwrap_err().contains("no timeline"));
        assert!(
            doc.edit(&[json!({"op":"set_key","id":"badge","frame":0,"x":2})])
                .is_err()
        );
        assert_eq!(doc.inspect(), source);
        doc.edit(&[
            timeline(),
            rectangle("other"),
            json!({"op":"select","id":"badge"}),
            json!({"op":"set_key","id":"badge","frame":20,"x":6}),
        ])
        .unwrap();
        let source = doc.inspect();
        for invalid in [
            json!({"op":"set_timeline","fps":12,"frames":20}),
            json!({"op":"set_timeline","fps":0,"frames":24}),
            json!({"op":"set_timeline","fps":241,"frames":24}),
            json!({"op":"set_timeline","fps":24,"frames":0}),
            json!({"op":"set_timeline","fps":24,"frames":1_000_001}),
            json!({"op":"set_key","id":"badge","frame":24,"x":6}),
            json!({"op":"set_key","id":"badge","frame":2,"opacity":-0.1}),
            json!({"op":"set_key","id":"badge","frame":2,"opacity":1.1}),
            json!({"op":"set_key","id":"badge","frame":2,"width":12}),
            json!({"op":"set_key","id":"badge","frame":2}),
            json!({"op":"set_key","id":"badge","frame":2,"x":null}),
            json!({"op":"remove_key","id":"badge","frame":20,"property":"y"}),
            json!({"op":"remove_key","id":"badge","frame":20,"property":"width"}),
            json!({"op":"remove_key","id":"badge","frame":20,"property":null}),
            json!({"op":"remove_key","id":"badge","frame":21}),
            json!({"op":"boolean","id":"combined","mode":"union","members":["badge","other"]}),
        ] {
            assert!(
                doc.edit(&[
                    json!({"op":"set_key","id":"@selection","frame":2,"x":8}),
                    invalid.clone(),
                ])
                .is_err(),
                "{invalid}"
            );
            assert_eq!(doc.inspect(), source);
        }
        doc.edit(&[
            json!({"op":"select","id":"other"}),
            json!({"op":"set_key","id":"@selection","frame":3,"y":8}),
            json!({"op":"duplicate","id":"badge","new_id":"copy"}),
            json!({"op":"set","id":"badge","locked":true}),
        ])
        .unwrap();
        let state = doc.inspect();
        assert_eq!(
            state["layers"][0]["keyframes"],
            state["layers"][2]["keyframes"]
        );
        assert!(state["layers"][1].get("keyframes").is_none());
        assert!(
            doc.edit(&[json!({"op":"set_key","id":"badge","frame":10,"x":2})])
                .unwrap_err()
                .contains("locked")
        );
        assert!(
            doc.edit(&[json!({"op":"remove_key","id":"badge","frame":3})])
                .unwrap_err()
                .contains("locked")
        );
        assert_eq!(doc.inspect(), state);
        doc.edit(&[
            json!({"op":"delete","id":"copy"}),
            json!({"op":"set","id":"badge","locked":false}),
            json!({"op":"remove_key","id":"badge","frame":20}),
            json!({"op":"set_timeline","fps":240,"frames":4}),
        ])
        .unwrap();
        assert_eq!(doc.at_frame(3).unwrap().inspect()["layers"][0]["y"], 8.0);
    }

    #[test]
    fn rejects_corrupt_serialized_keys_without_changing_legacy_schema() {
        let mut doc = document();
        let old = doc.inspect();
        assert!(old.get("timeline").is_none());
        assert!(old["layers"][0].get("keyframes").is_none());
        let legacy: Document = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(legacy.inspect(), old);

        doc.edit(&[
            timeline(),
            json!({"op":"set_key","id":"badge","frame":5,"y":8}),
        ])
        .unwrap();
        let saved = doc.inspect();
        for malformed in [
            json!(null),
            json!([{"frame":3,"x":2},{"frame":1,"y":1}]),
            json!([{"frame":3,"x":2},{"frame":3,"y":1}]),
            json!([{"frame":3}]),
            json!([{"frame":3,"x":null,"y":4}]),
            json!([{"frame":24,"x":2}]),
            json!([{"frame":-1,"x":2}]),
            json!([{"frame":0.5,"x":2}]),
            json!([{"frame":3,"opacity":2}]),
            json!([{"frame":3,"x":2,"width":8}]),
        ] {
            let mut corrupt = saved.clone();
            corrupt["layers"][0]["keyframes"] = malformed.clone();
            assert!(
                serde_json::from_value::<Document>(corrupt).is_err(),
                "{malformed}"
            );
        }
        for malformed in [
            json!({"fps":12,"frames":5}),
            json!({"fps":0,"frames":24}),
            json!({"fps":12,"frames":24,"id":"bad"}),
            json!(null),
        ] {
            let mut corrupt = saved.clone();
            corrupt["timeline"] = malformed.clone();
            assert!(
                serde_json::from_value::<Document>(corrupt).is_err(),
                "{malformed}"
            );
        }
        let mut untimed = saved.clone();
        untimed.as_object_mut().unwrap().remove("timeline");
        assert!(serde_json::from_value::<Document>(untimed).is_err());
        let reopened: Document = serde_json::from_value(saved).unwrap();
        assert_eq!(
            reopened.at_frame(3).unwrap().inspect()["layers"][0]["y"],
            8.0
        );
    }

    #[test]
    fn fractional_fps_round_trips_through_the_saved_document() {
        let mut doc = document();
        doc.edit(&[json!({"op":"set_timeline","fps":29.97,"frames":60})])
            .unwrap();
        let saved = serde_json::to_string(&doc).unwrap();
        assert!(saved.contains("\"fps\":29.97"));
        let restored: Document = serde_json::from_str(&saved).unwrap();
        assert_eq!(
            restored.inspect()["timeline"],
            json!({"fps":29.97,"frames":60})
        );
        assert_eq!(restored.at_frame(59).unwrap().inspect(), doc.inspect());
        for fps in [0.99, 240.01, -1.25] {
            assert!(
                doc.edit(&[json!({"op":"set_timeline","fps":fps,"frames":60})])
                    .is_err()
            );
        }
    }

    #[test]
    fn interpolation_handles_opposite_extreme_coordinates() {
        let mut doc = document();
        doc.edit(&[
            timeline(),
            json!({"op":"set_key","id":"badge","frame":0,"x":-1e308}),
            json!({"op":"set_key","id":"badge","frame":2,"x":1e308}),
        ])
        .unwrap();
        assert_eq!(doc.at_frame(1).unwrap().inspect()["layers"][0]["x"], 0.0);
    }
}
