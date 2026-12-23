use std::collections::{HashMap, HashSet};

use crate::{
    Blend, Document, Group, Layer,
    groups::{Hierarchy, Matrix},
};

use super::SymbolLibrary;

struct Expander<'a> {
    library: &'a SymbolLibrary,
    fps: f64,
    assets: &'a crate::raster::Assets,
    ids: HashSet<String>,
    next_id: usize,
    poses: HashMap<(&'a str, u32), Document>,
}

impl Expander<'_> {
    fn next_id(&mut self) -> String {
        loop {
            self.next_id += 1;
            let id = format!("_expanded_symbol_{}", self.next_id);
            if self.ids.insert(id.clone()) {
                return id;
            }
        }
    }

    fn expand(&mut self, scene: &mut Document, frame: u32) -> Result<(), String> {
        let mut layers = Vec::new();
        for mut layer in std::mem::take(&mut scene.layers) {
            let Some(instance) = layer.instance.take() else {
                layers.push(layer);
                continue;
            };
            if !layer.visible
                || layer.opacity == 0.0
                || layer.span.is_some_and(|span| !span.contains(frame))
            {
                layers.push(layer);
                continue;
            }
            let definition = self.library.lookup(&instance)?;
            let start = layer.span.map_or(0, |span| span.start);
            let local = instance.frame_at(frame, start, definition.frames);
            let id = self
                .library
                .definitions
                .get_key_value(&instance.symbol)
                .expect("symbol exists")
                .0
                .as_str();
            if !self.poses.contains_key(&(id, local)) {
                let mut scope = definition.scope(self.fps)?;
                scope.assets = self.assets.clone();
                let mut sampled = scope.at_frame(local)?;
                sampled.layers.retain(|layer| !layer.guide);
                self.poses.insert((id, local), sampled);
            }
            let mut source = self.poses[&(id, local)].clone();
            let mut members = self.remap(&mut source)?;
            if members.is_empty() {
                layers.push(layer);
                continue;
            }
            self.expand(&mut source, local)?;
            for child in &mut source.layers {
                child.keyframes.clear();
                child.span = None;
                // Footage keeps its clock: the evaluated index names the picture to decode.
                if let Some(raster) = child
                    .raster
                    .as_mut()
                    .filter(|raster| raster.footage.is_none())
                {
                    raster.asset = raster.display_asset().to_owned();
                    raster.sequence = None;
                    raster.sampled_frame = None;
                }
            }
            for group in &mut source.groups {
                group.keyframes.clear();
            }
            let clip = definition.composition.then(|| {
                let mut mask = layer.clone();
                mask.id = self.next_id();
                mask.x = 0.0;
                mask.y = 0.0;
                mask.width = definition.width;
                mask.height = definition.height;
                mask.opacity = 1.0;
                mask.transform = None;
                mask.keyframes.clear();
                mask.span = None;
                members.push(mask.id.clone());
                source.layers.push(mask);
                members.last().expect("mask was added").clone()
            });
            let transform = instance_transform(&layer, definition)?;
            layers.extend(source.layers);
            scene.groups.extend(source.groups);
            scene
                .groups
                .push(group_from_instance(layer, members, transform, clip));
        }
        scene.layers = layers;
        Ok(())
    }

    fn remap(&mut self, source: &mut Document) -> Result<Vec<String>, String> {
        let ids = source
            .layers
            .iter()
            .map(|layer| &layer.id)
            .chain(source.groups.iter().map(|group| &group.id))
            .map(|id| (id.clone(), self.next_id()))
            .collect::<HashMap<_, _>>();
        let roots = Hierarchy::new(source)?
            .roots(source)?
            .into_iter()
            .map(|root| ids[root].clone())
            .collect();
        for layer in &mut source.layers {
            layer.id = ids[&layer.id].clone();
        }
        for group in &mut source.groups {
            group.id = ids[&group.id].clone();
            for member in &mut group.members {
                *member = ids[member].clone();
            }
            if let Some(clip) = &mut group.clip {
                *clip = ids[clip].clone();
            }
        }
        Ok(roots)
    }
}

pub(super) fn instance_transform(
    layer: &Layer,
    definition: &super::Definition,
) -> Result<Matrix, String> {
    layer.transform.unwrap_or(Matrix::IDENTITY).compose(Matrix([
        layer.width / definition.width,
        0.0,
        0.0,
        layer.height / definition.height,
        layer.x,
        layer.y,
    ]))
}

pub(super) fn group_from_instance(
    layer: Layer,
    members: Vec<String>,
    transform: Matrix,
    clip: Option<String>,
) -> Group {
    Group {
        keyframes: Vec::new(),
        effects: layer.effects,
        envelope: None,
        object_blend: None,
        id: layer.id,
        members,
        transform,
        blend: if clip.is_none() && layer.blend == Blend::Normal && layer.opacity == 1.0 {
            Blend::PassThrough
        } else {
            layer.blend
        },
        clip,
        frame: None,
        frame_items: Default::default(),
        name: layer.name,
        opacity: layer.opacity,
        visible: layer.visible,
    }
}

impl Document {
    pub(crate) fn symbol_changes_at(&self, layer: &Layer, frame: u32) -> bool {
        let Some(instance) = &layer.instance else {
            return false;
        };
        let start = layer.span.map_or(0, |span| span.start);
        if frame <= start || layer.span.is_some_and(|span| frame >= span.end) {
            return false;
        }
        let Ok(definition) = self
            .symbols_library()
            .and_then(|library| library.lookup(instance))
        else {
            return true;
        };
        instance.frame_at(frame, start, definition.frames)
            != instance.frame_at(frame - 1, start, definition.frames)
    }

    pub(crate) fn has_symbol_instances(&self) -> bool {
        self.layers.iter().any(|layer| layer.instance.is_some())
    }

    pub(crate) fn expanded_symbols(&self) -> Result<Self, String> {
        let library = self.symbols_library()?;
        let ids = self
            .layers
            .iter()
            .map(|layer| layer.id.clone())
            .chain(self.groups.iter().map(|group| group.id.clone()))
            .collect();
        let mut expander = Expander {
            library,
            fps: self.symbol_fps(),
            assets: &self.assets,
            ids,
            next_id: 0,
            poses: HashMap::new(),
        };
        let mut expanded = self.clone();
        expander.expand(&mut expanded, self.symbol_frame.unwrap_or(0))?;
        expanded.symbols = None;
        expanded.draw_scenes = None;
        expanded.selection = None;
        expanded.tracks = None;
        Ok(expanded)
    }

    /// Renders one symbol frame in its own viewport with nested placements resolved.
    pub fn symbol_svg(&self, id: &str, frame: u32) -> Result<String, String> {
        let mut doc = self.symbols_library()?.find(id)?.scope(self.symbol_fps())?;
        doc.symbols = self.symbols.clone();
        doc.assets = self.assets.clone();
        doc.at_frame(frame)?.svg()
    }

    /// Reports the immediate symbol frame for every visible instance in the sampled scene.
    pub(crate) fn sampled_symbol_frames(&self, frame: u32) -> Result<Vec<(String, u32)>, String> {
        if !self.has_symbol_instances() {
            return Ok(vec![]);
        }
        let library = self.symbols_library()?;
        self.layers
            .iter()
            .filter(|layer| layer.visible)
            .filter_map(|layer| {
                let instance = layer.instance.as_ref()?;
                Some(library.lookup(instance).map(|symbol| {
                    let start = layer.span.map_or(0, |span| span.start);
                    (
                        layer.id.clone(),
                        instance.frame_at(frame, start, symbol.frames),
                    )
                }))
            })
            .collect()
    }
}
