use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Document, Layer};

pub const MAX_MOTION_CONTROLLERS: usize = 32;
pub const MAX_CONTROLLER_KEYS: usize = 128;
pub const MAX_CONTROLLER_LINKS: usize = 256;
pub const MAX_CONTROLLER_COORDINATE: f64 = 1_000_000.0;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Controllers {
    tracks: BTreeMap<String, Track>,
    links: BTreeMap<String, Link>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Track {
    keys: Vec<Key>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Link {
    controller: String,
    attachment_frame: u32,
    origin: [f64; 2],
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Key {
    frame: u32,
    position: [f64; 2],
    #[serde(default)]
    interpolation: Interpolation,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Interpolation {
    #[default]
    Linear,
    Hold,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ControllerEdit {
    Add {
        id: String,
    },
    Remove {
        id: String,
    },
    SetKey {
        id: String,
        key: Key,
    },
    RemoveKey {
        id: String,
        frame: u32,
    },
    Attach {
        id: String,
        layer: String,
        frame: u32,
    },
    Detach {
        layer: String,
        frame: u32,
    },
}

fn validate_controller_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || id.len() > 64
        || !id.bytes().next().is_some_and(|c| c.is_ascii_alphabetic())
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return Err("Controller IDs must start with a letter and use up to 64 ASCII letters, digits, hyphens or underscores.".into());
    }
    Ok(())
}

fn validate_position(position: [f64; 2]) -> Result<(), String> {
    if position
        .iter()
        .all(|v| v.abs() <= MAX_CONTROLLER_COORDINATE)
    {
        Ok(())
    } else {
        Err(format!(
            "Controller coordinates must be finite and between -{MAX_CONTROLLER_COORDINATE} and {MAX_CONTROLLER_COORDINATE} px."
        ))
    }
}

impl Track {
    fn sample(&self, frame: u32) -> [f64; 2] {
        let split = self.keys.partition_point(|key| key.frame <= frame);
        match (
            split.checked_sub(1).and_then(|i| self.keys.get(i)),
            self.keys.get(split),
        ) {
            (None, None) => [0.0, 0.0],
            (Some(key), None) | (None, Some(key)) => key.position,
            (Some(left), Some(right)) => {
                if left.frame == frame || matches!(left.interpolation, Interpolation::Hold) {
                    return left.position;
                }
                let t = f64::from(frame - left.frame) / f64::from(right.frame - left.frame);
                std::array::from_fn(|i| {
                    (right.position[i] - left.position[i]).mul_add(t, left.position[i])
                })
            }
        }
    }
}

impl Controllers {
    fn track(&self, id: &str) -> Result<&Track, String> {
        self.tracks
            .get(id)
            .ok_or_else(|| format!("Unknown motion controller {id:?}."))
    }

    fn offset(&self, link: &Link, frame: u32) -> Result<[f64; 2], String> {
        let position = self.track(&link.controller)?.sample(frame);
        Ok([position[0] - link.origin[0], position[1] - link.origin[1]])
    }
}

impl Document {
    /// Returns whether the editable project stores any motion controller tracks.
    pub fn has_motion_controllers(&self) -> bool {
        self.motion_controllers.is_some()
    }

    pub(crate) fn motion_controlled_layer(&self, id: &str) -> bool {
        self.motion_controllers
            .as_ref()
            .is_some_and(|state| state.links.contains_key(id))
    }

    pub(crate) fn has_animated_motion_controller_links(&self) -> bool {
        self.motion_controllers.as_ref().is_some_and(|state| {
            state.tracks.iter().any(|(id, track)| {
                track
                    .keys
                    .windows(2)
                    .any(|keys| keys[0].position != keys[1].position)
                    && state.links.values().any(|link| link.controller == *id)
            })
        })
    }

    pub(crate) fn copy_motion_controller_link(&mut self, from: &str, to: &str) {
        if let Some(state) = &mut self.motion_controllers
            && let Some(link) = state.links.get(from).cloned()
        {
            std::sync::Arc::make_mut(state)
                .links
                .insert(to.to_owned(), link);
        }
    }

    fn controller_target(&self, id: &str) -> Result<&Layer, String> {
        let layer = &self.layers[self.layer_index(id)?];
        self.require_root_layer(id, "attach a motion controller to")?;
        if layer.instance.is_some()
            || layer.envelope.is_some()
            || layer.adjustment.is_some()
            || layer.guide
            || layer.transform.is_some()
            || layer.keep_area
            || layer.keyframes.iter().any(|key| {
                key.rotation.is_some()
                    || key.scale_x.is_some()
                    || key.scale_y.is_some()
                    || key.anchor_x.is_some()
                    || key.anchor_y.is_some()
                    || key.motion_path.is_some()
            })
            || self.expressions.contains_key(id)
            || self.has_motion_depth(id)
            || self.multicam.as_ref().is_some_and(|rig| rig.owns_layer(id))
        {
            return Err(format!(
                "Layer {id:?} requires plain top-level 2D coordinates for a motion controller. Detach before adding a transform, depth, expression, or motion path."
            ));
        }
        Ok(layer)
    }

    pub(crate) fn validate_motion_controllers(&self) -> Result<(), String> {
        let Some(controllers) = &self.motion_controllers else {
            return Ok(());
        };
        let timeline = self.require_timeline()?;
        if self.artboards().len() != 1 {
            return Err("Motion controllers require one composition artboard.".into());
        }
        if controllers.tracks.is_empty()
            || controllers.tracks.len() > MAX_MOTION_CONTROLLERS
            || controllers.links.len() > MAX_CONTROLLER_LINKS
        {
            return Err("The document exceeds the motion controller or link limit.".into());
        }
        for (id, track) in &controllers.tracks {
            validate_controller_id(id)?;
            if track.keys.len() > MAX_CONTROLLER_KEYS
                || !track
                    .keys
                    .windows(2)
                    .all(|keys| keys[0].frame < keys[1].frame)
            {
                return Err("Controller keys must be bounded and strictly frame-ordered.".into());
            }
            for key in &track.keys {
                timeline.require_frame(key.frame)?;
                validate_position(key.position)?;
            }
        }
        for (id, link) in &controllers.links {
            self.controller_target(id)?;
            controllers.track(&link.controller)?;
            timeline.require_frame(link.attachment_frame)?;
            validate_position(link.origin)?;
        }
        Ok(())
    }

    pub(crate) fn edit_motion_controller(&mut self, edit: ControllerEdit) -> Result<(), String> {
        let timeline = self.require_timeline()?;
        let mut controllers = self
            .motion_controllers
            .as_deref()
            .cloned()
            .unwrap_or_default();
        match edit {
            ControllerEdit::Add { id } => {
                validate_controller_id(&id)?;
                if controllers.tracks.contains_key(&id) {
                    return Err(format!("Motion controller {id:?} already exists."));
                }
                controllers.tracks.insert(id, Track { keys: Vec::new() });
            }
            ControllerEdit::Remove { id } => {
                if controllers.links.values().any(|link| link.controller == id) {
                    return Err(
                        "Detach all picture layers before removing their motion controller.".into(),
                    );
                }
                controllers.track(&id)?;
                controllers.tracks.remove(&id);
            }
            ControllerEdit::SetKey { id, key } => {
                timeline.require_frame(key.frame)?;
                validate_position(key.position)?;
                self.require_unlocked_controller_targets(&controllers, &id)?;
                let track = controllers.tracks.get_mut(&id).expect("controller checked");
                match track
                    .keys
                    .binary_search_by_key(&key.frame, |saved| saved.frame)
                {
                    Ok(i) => track.keys[i] = key,
                    Err(i) => track.keys.insert(i, key),
                }
            }
            ControllerEdit::RemoveKey { id, frame } => {
                self.require_unlocked_controller_targets(&controllers, &id)?;
                let track = controllers.tracks.get_mut(&id).expect("controller checked");
                let index = track
                    .keys
                    .binary_search_by_key(&frame, |saved| saved.frame)
                    .map_err(|_| "No controller key at that frame.")?;
                track.keys.remove(index);
            }
            ControllerEdit::Attach { id, layer, frame } => {
                timeline.require_frame(frame)?;
                self.controller_target(&layer)?.require_unlocked()?;
                if controllers.links.contains_key(&layer) {
                    return Err("Detach the layer from its current controller first.".into());
                }
                let origin = controllers.track(&id)?.sample(frame);
                controllers.links.insert(
                    layer,
                    Link {
                        controller: id,
                        attachment_frame: frame,
                        origin,
                    },
                );
            }
            ControllerEdit::Detach { layer, frame } => {
                timeline.require_frame(frame)?;
                self.controller_target(&layer)?.require_unlocked()?;
                let link = controllers
                    .links
                    .remove(&layer)
                    .ok_or("Layer has no motion controller.")?;
                let [dx, dy] = controllers.offset(&link, frame)?;
                let index = self.layer_index(&layer)?;
                let picture = &mut self.layers[index];
                picture.x += dx;
                picture.y += dy;
                for key in &mut picture.keyframes {
                    key.x = key.x.map(|x| x + dx);
                    key.y = key.y.map(|y| y + dy);
                }
            }
        }
        self.motion_controllers = (!controllers.tracks.is_empty()).then(|| controllers.into());
        self.validate_motion_controllers()
    }

    fn require_unlocked_controller_targets(
        &self,
        controllers: &Controllers,
        id: &str,
    ) -> Result<(), String> {
        controllers.track(id)?;
        for (layer, link) in &controllers.links {
            if link.controller == id {
                self.controller_target(layer)?.require_unlocked()?;
            }
        }
        Ok(())
    }

    pub(crate) fn evaluate_motion_controllers(&mut self, frame: u32) -> Result<(), String> {
        if let Some(controllers) = &self.motion_controllers {
            for layer in &mut self.layers {
                if let Some(link) = controllers.links.get(&layer.id) {
                    let [dx, dy] = controllers.offset(link, frame)?;
                    layer.x += dx;
                    layer.y += dy;
                }
            }
        }
        Ok(())
    }

    /// Reads the saved controller tracks and optional evaluated positions and layer offsets.
    pub fn inspect_motion_controllers(&self, frame: Option<u32>) -> Result<Value, String> {
        if let Some(frame) = frame {
            self.require_timeline()?.require_frame(frame)?;
        }
        let Some(controllers) = &self.motion_controllers else {
            return Ok(json!({"tracks":{},"links":{},"sample":null}));
        };
        let sample = frame
            .map(|frame| {
                let tracks: BTreeMap<_, _> = controllers
                    .tracks
                    .iter()
                    .map(|(id, track)| (id, track.sample(frame)))
                    .collect();
                let offsets: BTreeMap<_, _> = controllers
                    .links
                    .iter()
                    .map(|(id, link)| Ok((id, controllers.offset(link, frame)?)))
                    .collect::<Result<_, String>>()?;
                Ok::<_, String>(json!({"frame":frame,"tracks":tracks,"offsets":offsets}))
            })
            .transpose()?;
        Ok(json!({"tracks":controllers.tracks,"links":controllers.links,"sample":sample}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(kind: Value) -> Value {
        json!({"op":"edit_motion_controller","edit":kind})
    }

    fn key(frame: u32, x: f64) -> Value {
        edit(json!({"kind":"set_key","id":"rail","key":{"frame":frame,"position":[x,0]}}))
    }

    fn fixture() -> Document {
        let mut doc = Document::new(96, 54).unwrap();
        doc.edit(&[
            json!({"op":"set_timeline","fps":12,"frames":16}),
            json!({"op":"create","id":"badge","kind":"rectangle","x":16,"y":20,"width":16,"height":12,"fill":"#e86438"}),
            edit(json!({"kind":"add","id":"rail"})),
            key(2, 40.0),
            key(10, 68.0),
            edit(json!({"kind":"attach","id":"rail","layer":"badge","frame":2})),
        ]).unwrap();
        doc
    }

    fn centers(doc: &Document) -> Vec<f64> {
        [2, 4, 6, 8, 10]
            .into_iter()
            .map(|f| {
                doc.sample_frame(f).unwrap()["layers"][0]["x"]
                    .as_f64()
                    .unwrap()
                    + 8.0
            })
            .collect()
    }

    #[test]
    fn editable_controller_translation_survives_document_roundtrip_and_is_visible_in_the_renderer()
    {
        let original = fixture();
        assert_eq!(centers(&original), [24.0, 31.0, 38.0, 45.0, 52.0]);
        let mut doc: Document =
            serde_json::from_value(serde_json::to_value(&original).unwrap()).unwrap();
        doc.edit(&[key(10, 52.0)]).unwrap();
        assert_eq!(centers(&doc), [24.0, 27.0, 30.0, 33.0, 36.0]);
        assert_eq!(
            doc.inspect_motion_controllers(Some(6)).unwrap()["sample"]["offsets"]["badge"],
            json!([6.0, 0.0])
        );
        let plane = |frame| {
            resvg::tiny_skia::Pixmap::decode_png(
                &doc.at_frame(frame)
                    .unwrap()
                    .render_png(None, 1, None)
                    .unwrap(),
            )
            .unwrap()
        };
        assert_eq!(plane(2).pixel(17, 25).unwrap().alpha(), 255);
        assert_eq!(plane(10).pixel(17, 25).unwrap().alpha(), 0);
        assert_eq!(plane(10).pixel(38, 25).unwrap().alpha(), 255);
    }

    #[test]
    fn controller_attachment_duplicate_split_and_detach_preserve_placement() {
        let mut doc = fixture();
        doc.edit(&[
            json!({"op":"set_key","id":"badge","frame":2,"x":16}),
            json!({"op":"set_key","id":"badge","frame":10,"x":28}),
            json!({"op":"duplicate","id":"badge","new_id":"copy"}),
            json!({"op":"split_layer","id":"copy","new_id":"tail","frame":6}),
        ])
        .unwrap();
        let before = doc.at_frame(8).unwrap().render_png(None, 1, None).unwrap();
        doc.edit(&[
            edit(json!({"kind":"detach","layer":"badge","frame":8})),
            edit(json!({"kind":"detach","layer":"copy","frame":8})),
            edit(json!({"kind":"detach","layer":"tail","frame":8})),
            edit(json!({"kind":"remove","id":"rail"})),
        ])
        .unwrap();
        assert_eq!(
            before,
            doc.at_frame(8).unwrap().render_png(None, 1, None).unwrap()
        );
        assert!(doc.inspect().get("motion_controllers").is_none());
        assert_eq!(doc.layers[0].keyframes[0].x, Some(37.0));
        assert_eq!(doc.layers[0].keyframes[1].x, Some(49.0));
    }

    #[test]
    fn controller_refusals_do_not_mutate_saved_projects() {
        let mut doc = fixture();
        let before = serde_json::to_value(&doc).unwrap();
        for change in [
            edit(json!({"kind":"remove","id":"rail"})),
            edit(json!({"kind":"attach","id":"rail","layer":"badge","frame":0})),
            edit(json!({"kind":"attach","id":"rail","layer":"rail","frame":0})),
            edit(json!({"kind":"attach","id":"missing","layer":"badge","frame":0})),
            edit(json!({"kind":"add","id":"rail"})),
            key(0, MAX_CONTROLLER_COORDINATE + 1.0),
            key(16, 0.0),
            json!({"op":"set_key","id":"badge","frame":3,"rotation":10}),
            json!({"op":"set_key","id":"badge","frame":3,"scale_x":2}),
            json!({"op":"edit_motion","edit":{"kind":"set_depth_key","layer":"badge","key":{"frame":0,"value":2}}}),
            json!({"op":"delete","id":"badge"}),
            json!({"op":"set_timeline","fps":12,"frames":10}),
        ] {
            assert!(doc.edit(std::slice::from_ref(&change)).is_err(), "{change}");
            assert_eq!(serde_json::to_value(&doc).unwrap(), before);
        }
        doc.edit(&[json!({"op":"set","id":"badge","locked":true})])
            .unwrap();
        assert!(doc.edit(&[key(10, 52.0)]).is_err());
        assert!(doc.require_no_motion_exchange().is_err());
        let mut file = before;
        file["motion_controllers"]["links"]["badge"]["controller"] = json!("missing");
        assert!(serde_json::from_value::<Document>(file).is_err());
    }
}
