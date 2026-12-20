use std::collections::HashSet;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Document, Layer, present};

mod unpack;
pub(crate) use unpack::UnpackComposition;

use super::{
    Definition, EditSymbol, Instance, LayerSpan, MAX_LOCAL_LAYERS, MAX_SYMBOL_FRAMES, Playback,
    valid_id,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Precompose {
    id: String,
    name: String,
    instance: String,
    layers: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlaceComposition {
    id: String,
    composition: String,
    start: u32,
    #[serde(default, deserialize_with = "present")]
    end: Option<u32>,
    #[serde(default)]
    source_in: u32,
    #[serde(default)]
    x: f64,
    #[serde(default)]
    y: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetCompositionInstance {
    pub(crate) id: String,
    #[serde(default, deserialize_with = "present")]
    start: Option<u32>,
    #[serde(default, deserialize_with = "present")]
    end: Option<u32>,
    #[serde(default, deserialize_with = "present")]
    source_in: Option<u32>,
}

pub(super) fn require_composition_layer(layer: &Layer) -> Result<(), String> {
    if layer.pattern.is_some() || !layer.effects.is_empty() {
        return Err(
            "Video compositions cannot retain Draw vector pattern bindings or live filters".into(),
        );
    }
    if !valid_id(&layer.id)
        || layer.typography.is_some()
        || layer.fill_token.is_some()
        || layer.stroke_token.is_some()
        || layer
            .raster
            .as_ref()
            .is_some_and(|raster| raster.is_smart())
    {
        return Err("composition layers support vectors, stills and picture sequences without live text, Smart Objects or color tokens".into());
    }
    Ok(())
}

pub(crate) fn composition_range(
    layer: &Layer,
    instance: &Instance,
    frames: u32,
) -> Result<(u32, u32), String> {
    let span = layer
        .span
        .ok_or("composition instances require a timed span")?;
    let origin = instance
        .source_origin
        .ok_or("composition instance requires a source origin")?;
    let valid = |frame: u32| {
        i64::from(frame)
            .checked_sub(origin)
            .and_then(|value| u32::try_from(value).ok())
    };
    let (Some(start), Some(end)) = (valid(span.start), valid(span.end)) else {
        return Err(format!(
            "composition layer {:?} range must stay within its source",
            layer.id
        ));
    };
    if start >= end || end > frames {
        return Err(format!(
            "composition layer {:?} range must stay within its {frames} source frames",
            layer.id
        ));
    }
    Ok((start, end))
}

impl Document {
    pub(crate) fn composition_bounds(&self, instance: &Instance) -> Result<(i64, i64), String> {
        let start = instance
            .source_origin
            .ok_or("composition instance requires a source origin")?;
        let end = start
            .checked_add(i64::from(self.composition_frames(&instance.symbol)?))
            .ok_or("composition source range overflows")?;
        Ok((start, end))
    }

    pub(crate) fn composition_frames(&self, id: &str) -> Result<u32, String> {
        let definition = self.symbols_library()?.find(id)?;
        if !definition.composition {
            return Err(format!("{id:?} is a graphic symbol, not a composition"));
        }
        Ok(definition.frames)
    }

    pub(crate) fn composition_source_span(
        &self,
        layer: &Layer,
    ) -> Result<Option<(u32, u32)>, String> {
        let Some(instance) = layer
            .instance
            .as_ref()
            .filter(|instance| instance.source_origin.is_some())
        else {
            return Ok(None);
        };
        let source = self.composition_frames(&instance.symbol)?;
        composition_range(layer, instance, source).map(Some)
    }

    pub fn read_compositions(&self) -> Value {
        let value = self.read_symbols();
        json!({
            "compositions":value["symbols"].as_array().into_iter().flatten()
                .filter(|definition| definition["composition"] == true).collect::<Vec<_>>(),
            "instances": self.layers.iter().filter_map(|layer| {
                let instance=layer.instance.as_ref()?.source_origin?;
                let range=self.composition_source_span(layer).ok().flatten()?;
                Some(json!({"id":layer.id,"composition":layer.instance.as_ref()?.symbol,
                    "span":layer.span,"source_origin":instance,"source_in":range.0,"source_out":range.1,
                    "locked":layer.locked||layer.track_locked}))
            }).collect::<Vec<_>>(),
        })
    }

    pub fn composition_svg(&self, id: &str, frame: u32) -> Result<String, String> {
        self.composition_frames(id)?;
        self.symbol_svg(id, frame)
    }

    pub(crate) fn set_composition(&mut self, args: super::SetSymbol) -> Result<(), String> {
        self.composition_frames(&args.id)?;
        self.set_symbol(args)
    }

    pub(crate) fn remove_composition(&mut self, id: &str) -> Result<(), String> {
        self.composition_frames(id)?;
        self.remove_symbol(id)
    }

    pub fn read_composition(&self, id: &str) -> Result<Value, String> {
        self.composition_frames(id)?;
        let definition = self.symbols_library()?.find(id)?;
        let mut scope = definition.scope(self.symbol_fps())?;
        scope.assets = self.assets.clone();
        scope.symbols = self.symbols.clone();
        let mut info = scope.inspect();
        info.as_object_mut()
            .expect("inspection is an object")
            .remove("symbols");
        info["id"] = json!(id);
        info["name"] = json!(definition.name);
        info["lanes"] = scope.video_lanes()?;
        Ok(info)
    }

    pub(crate) fn precompose(&mut self, args: Precompose) -> Result<(), String> {
        let stage = self.require_timeline()?;
        if !valid_id(&args.id)
            || !valid_id(&args.instance)
            || args.layers.is_empty()
            || args.layers.len() > MAX_LOCAL_LAYERS
        {
            return Err("precompose requires valid composition and instance IDs and 1 to 128 picture layers".into());
        }
        if self
            .symbols
            .as_ref()
            .is_some_and(|library| library.definitions.contains_key(&args.id))
        {
            return Err(format!("definition {:?} already exists", args.id));
        }
        if self.layers.iter().any(|layer| layer.id == args.instance)
            || self.groups.iter().any(|group| group.id == args.instance)
        {
            return Err(format!(
                "composition instance ID {:?} is already used",
                args.instance
            ));
        }
        let mut indices = Vec::new();
        let mut seen = HashSet::new();
        let mut start = stage.frames;
        let mut end = 0;
        for id in &args.layers {
            let id = self.resolve_selection(id)?;
            if !seen.insert(id) {
                return Err(format!("duplicate precompose layer {id:?}"));
            }
            if self
                .expressions
                .get(id)
                .is_some_and(|state| state.has_level_links())
            {
                return Err(format!(
                    "Unlink audio level controls from {id:?} before precomposing it"
                ));
            }
            self.require_root_layer(id, "precompose")?;
            let index = self.unlocked_index(id)?;
            let layer = &self.layers[index];
            require_composition_layer(layer)?;
            if self.has_linked_audio(id) {
                return Err(format!(
                    "precompose picture {id:?} requires unlinking its audio first"
                ));
            }
            let span = layer.span.unwrap_or(LayerSpan {
                start: 0,
                end: stage.frames,
            });
            start = start.min(span.start);
            end = end.max(span.end);
            if let Some((first, last)) = layer.keyframe_extent() {
                start = start.min(first);
                end = end.max(last + 1);
            }
            indices.push(index);
        }
        indices.sort_unstable();
        let first = indices[0];
        if indices
            .iter()
            .enumerate()
            .any(|(offset, index)| *index != first + offset)
        {
            return Err("precompose layers must be a contiguous group of top-level picture layers in paint order".into());
        }
        if end - start > MAX_SYMBOL_FRAMES {
            return Err(format!(
                "composition timeline exceeds {MAX_SYMBOL_FRAMES} frames"
            ));
        }
        if self
            .interactions
            .iter()
            .any(|interaction| seen.contains(interaction.id.as_str()))
        {
            return Err("precompose cannot move layers with prototype interactions".into());
        }
        let width = self.width;
        let height = self.height;
        let last = first + indices.len();
        let layers = self
            .layers
            .drain(first..last)
            .map(|mut layer| {
                if let Some(span) = &mut layer.span {
                    span.start -= start;
                    span.end -= start;
                }
                for key in &mut layer.keyframes {
                    key.frame -= start;
                }
                if let Some(sequence) = layer
                    .raster
                    .as_mut()
                    .and_then(|raster| raster.sequence.as_mut())
                {
                    sequence.start -= i64::from(start);
                }
                if let Some(origin) = layer
                    .instance
                    .as_mut()
                    .and_then(|instance| instance.source_origin.as_mut())
                {
                    *origin -= i64::from(start);
                }
                layer.track_locked = false;
                layer
            })
            .collect();
        self.symbols_mut().definitions.insert(
            args.id.clone(),
            Definition {
                name: args.name,
                composition: true,
                width,
                height,
                frames: end - start,
                layers,
                groups: vec![],
            },
        );
        self.place_composition(PlaceComposition {
            id: args.instance,
            composition: args.id,
            start,
            end: Some(end),
            source_in: 0,
            x: 0.0,
            y: 0.0,
        })?;
        self.layers[first..].rotate_right(1);
        Ok(())
    }

    pub(crate) fn place_composition(&mut self, args: PlaceComposition) -> Result<(), String> {
        let timeline = self.require_timeline()?;
        let frames = self.composition_frames(&args.composition)?;
        if args.source_in >= frames {
            return Err("composition source-in is outside its timeline".into());
        }
        let end = args.end.unwrap_or(
            args.start
                .saturating_add(frames - args.source_in)
                .min(timeline.frames),
        );
        let span = LayerSpan {
            start: args.start,
            end,
        };
        span.validate(timeline)?;
        let instance = Instance {
            symbol: args.composition,
            offset: 0,
            playback: Playback::Once,
            source_origin: Some(i64::from(args.start) - i64::from(args.source_in)),
        };
        self.append_instance(args.id, instance, args.x, args.y, Some(span))?;
        let layer = self.layers.last().expect("composition layer was appended");
        composition_range(
            layer,
            layer
                .instance
                .as_ref()
                .expect("composition reference was appended"),
            frames,
        )?;
        Ok(())
    }

    pub(crate) fn set_composition_instance(
        &mut self,
        args: SetCompositionInstance,
    ) -> Result<(), String> {
        let index = self.unlocked_index(&args.id)?;
        let timeline = self.require_timeline()?;
        let layer = &self.layers[index];
        let mut instance = layer
            .instance
            .clone()
            .filter(|instance| instance.source_origin.is_some())
            .ok_or("layer is not a composition instance")?;
        let frames = self.composition_frames(&instance.symbol)?;
        let current = layer
            .span
            .ok_or("composition instances require a timed span")?;
        let span = LayerSpan {
            start: args.start.unwrap_or(current.start),
            end: args.end.unwrap_or(current.end),
        };
        span.validate(timeline)?;
        if let Some(source_in) = args.source_in {
            instance.source_origin = Some(i64::from(span.start) - i64::from(source_in));
        }
        let layer = &mut self.layers[index];
        layer.span = Some(span);
        layer.instance = Some(instance);
        composition_range(
            layer,
            layer
                .instance
                .as_ref()
                .expect("updated composition instance"),
            frames,
        )?;
        Ok(())
    }

    pub(crate) fn edit_composition(&mut self, args: EditSymbol) -> Result<(), String> {
        self.composition_frames(&args.id)?;
        self.edit_symbol(args)
    }
}

#[cfg(test)]
mod tests;
