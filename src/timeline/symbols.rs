use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    Change, Document, Group, Layer, Shape, default_stroke, default_stroke_width, present,
    presentation, valid_layer_id,
};

use super::{LayerSpan, Timeline, busiest_frame};

pub(crate) mod compositions;
pub(crate) mod detach;
mod expand;
pub(crate) mod scenes;

pub const MAX_SYMBOLS: usize = 64;
pub const MAX_SYMBOL_DEPTH: usize = 8;
pub const MAX_SYMBOL_NODES: usize = 4096;
pub const MAX_SYMBOL_FRAMES: u32 = 10_000;
pub const MAX_COMPOSITION_PIXELS: u64 = 36_000_000;
const MAX_LOCAL_LAYERS: usize = 128;
const MAX_SYMBOL_PATH_WORK: usize = 16 * 1024 * 1024;
const MAX_SCOPED_EDITS: usize = 64;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SymbolLibrary {
    definitions: BTreeMap<String, Definition>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Definition {
    name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    composition: bool,
    width: f64,
    height: f64,
    frames: u32,
    layers: Vec<Layer>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    groups: Vec<Group>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Instance {
    symbol: String,
    #[serde(default)]
    offset: u32,
    #[serde(default)]
    playback: Playback,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) source_origin: Option<i64>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Playback {
    #[default]
    Loop,
    Once,
    Hold,
}

impl Instance {
    fn frame_at(&self, frame: u32, start: u32, duration: u32) -> u32 {
        if let Some(origin) = self.source_origin {
            return (i64::from(frame) - origin).clamp(0, i64::from(duration - 1)) as u32;
        }
        let elapsed = frame.saturating_sub(start);
        match self.playback {
            Playback::Loop => {
                (u64::from(elapsed) + u64::from(self.offset)).rem_euclid(u64::from(duration)) as u32
            }
            Playback::Once => elapsed.saturating_add(self.offset).min(duration - 1),
            Playback::Hold => self.offset,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddSymbol {
    id: String,
    name: String,
    width: f64,
    height: f64,
    #[serde(default = "one_frame")]
    frames: u32,
    #[serde(default, deserialize_with = "present")]
    source: Option<String>,
}

fn one_frame() -> u32 {
    1
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetSymbol {
    id: String,
    #[serde(default, deserialize_with = "present")]
    name: Option<String>,
    #[serde(default, deserialize_with = "present")]
    frames: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlaceSymbol {
    id: String,
    symbol: String,
    x: f64,
    y: f64,
    #[serde(default)]
    offset: u32,
    #[serde(default)]
    playback: Playback,
    #[serde(default, deserialize_with = "present")]
    start: Option<u32>,
    #[serde(default, deserialize_with = "present")]
    end: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetSymbolInstance {
    pub(crate) id: String,
    #[serde(default, deserialize_with = "present")]
    symbol: Option<String>,
    #[serde(default, deserialize_with = "present")]
    offset: Option<u32>,
    #[serde(default, deserialize_with = "present")]
    playback: Option<Playback>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EditSymbol {
    id: String,
    changes: Vec<Value>,
}

fn valid_id(id: &str) -> bool {
    id.len() <= 96 && valid_layer_id(id)
}

#[derive(Clone, Copy, Default)]
struct Budget {
    nodes: usize,
    depth: usize,
    paths: usize,
    pixels: u64,
    peak: u64,
}

impl Budget {
    fn include(&mut self, child: Self, depth: usize) -> Result<(), String> {
        self.nodes += child.nodes;
        self.paths = self.paths.saturating_add(child.paths);
        self.peak = self.peak.max(child.peak);
        self.depth = self.depth.max(child.depth + depth);
        self.validate()
    }

    fn validate(self) -> Result<(), String> {
        if self.nodes > MAX_SYMBOL_NODES
            || self.depth > MAX_SYMBOL_DEPTH
            || self.paths > MAX_SYMBOL_PATH_WORK
            || self.pixels > MAX_COMPOSITION_PIXELS
        {
            return Err("nested artwork exceeds the depth, node, geometry or raster budget".into());
        }
        Ok(())
    }
}

impl SymbolLibrary {
    pub(crate) fn layers(&self) -> impl Iterator<Item = &Layer> {
        self.definitions
            .values()
            .flat_map(|definition| &definition.layers)
    }

    pub(crate) fn layers_mut(&mut self) -> impl Iterator<Item = &mut Layer> {
        self.definitions
            .values_mut()
            .flat_map(|definition| &mut definition.layers)
    }

    fn find(&self, id: &str) -> Result<&Definition, String> {
        self.definitions
            .get(id)
            .ok_or_else(|| format!("unknown symbol {id:?}"))
    }

    fn lookup(&self, instance: &Instance) -> Result<&Definition, String> {
        let definition = self.find(&instance.symbol)?;
        if definition.composition != instance.source_origin.is_some() {
            return Err(
                "composition and symbol instances require their respective placement controls"
                    .into(),
            );
        }
        if instance.offset >= definition.frames {
            return Err(format!(
                "symbol {:?} offset must be below {} frames",
                instance.symbol, definition.frames
            ));
        }
        Ok(definition)
    }

    fn budget(
        &self,
        id: &str,
        stack: &mut HashSet<String>,
        memo: &mut HashMap<String, Budget>,
    ) -> Result<Budget, String> {
        if let Some(&summary) = memo.get(id) {
            return Ok(summary);
        }
        if stack.len() >= MAX_SYMBOL_DEPTH || !stack.insert(id.into()) {
            return Err(format!(
                "symbol dependencies must be acyclic and at most {MAX_SYMBOL_DEPTH} levels deep"
            ));
        }
        let definition = self.find(id)?;
        let mut budget = Budget {
            nodes: definition.layers.len()
                + definition.groups.len()
                + usize::from(definition.composition),
            depth: 1,
            paths: definition
                .layers
                .iter()
                .map(|layer| {
                    let base = layer.d.as_ref().map_or(0, |path| path.as_str().len());
                    let animated = layer
                        .keyframes
                        .iter()
                        .filter_map(|key| key.shape.as_ref())
                        .map(|shape| shape.cost() * 192)
                        .max()
                        .unwrap_or(0);
                    base.max(animated)
                })
                .sum(),
            pixels: 0,
            peak: 0,
        };
        let mut shown = Vec::new();
        for (raster, span) in definition
            .layers
            .iter()
            .filter_map(|layer| Some((layer.raster.as_ref()?, layer.span)))
        {
            let pixels = u64::from(raster.width)
                * u64::from(raster.height)
                * if raster.mask.is_some() { 2 } else { 1 };
            shown.push((span, pixels));
            budget.peak = budget.peak.max(pixels);
        }
        budget.validate()?;
        for (instance, span) in definition
            .layers
            .iter()
            .filter_map(|layer| Some((layer.instance.as_ref()?, layer.span)))
        {
            self.lookup(instance)?;
            let child = self.budget(&instance.symbol, stack, memo)?;
            shown.push((span, child.pixels));
            budget.include(child, 1)?;
        }
        budget.pixels = busiest_frame(shown);
        budget.validate()?;
        stack.remove(id);
        memo.insert(id.into(), budget);
        Ok(budget)
    }
}

impl Definition {
    fn timeline(&self, fps: f64) -> Timeline {
        Timeline {
            fps,
            frames: self.frames,
        }
    }

    fn scope(&self, fps: f64) -> Result<Document, String> {
        let mut scope = Document::new_sized(self.width, self.height)?;
        scope.layers.clone_from(&self.layers);
        scope.groups.clone_from(&self.groups);
        scope.timeline = Some(self.timeline(fps));
        Ok(scope)
    }

    fn validate(&self, fps: f64) -> Result<(), String> {
        presentation::validate_name(&self.name)?;
        if self.name.trim().is_empty() || !(1..=MAX_SYMBOL_FRAMES).contains(&self.frames) {
            return Err(format!(
                "symbol requires a name and 1 to {MAX_SYMBOL_FRAMES} frames"
            ));
        }
        if self.layers.len() + self.groups.len() > MAX_LOCAL_LAYERS {
            return Err(format!(
                "symbol exceeds {MAX_LOCAL_LAYERS} local artwork nodes"
            ));
        }
        let scope = self.scope(fps)?;
        for layer in &scope.layers {
            if self.composition {
                compositions::require_composition_layer(layer)?;
            } else {
                require_local_layer(layer)?;
            }
            layer.validate()?;
        }
        scope.validate_hierarchy()?;
        scope.validate_symbol_masks()?;
        scope.validate_dash_work()?;
        scope.validate_motion_guides()?;
        scope.validate_timeline()
    }
}

fn require_local_layer(layer: &Layer) -> Result<(), String> {
    if layer.pattern.is_some() {
        return Err("Draw symbols cannot retain vector pattern bindings".into());
    }
    if !valid_id(&layer.id)
        || layer.raster.is_some()
        || layer.typography.is_some()
        || layer.fill_token.is_some()
        || layer.stroke_token.is_some()
    {
        return Err("symbol artwork supports bounded-ID vector layers or nested instances without external assets or color tokens; outline editable type first".into());
    }
    Ok(())
}

impl Document {
    pub(crate) fn picture_layers(&self) -> impl Iterator<Item = &Layer> {
        self.layers
            .iter()
            .chain(self.symbols.iter().flat_map(|library| library.layers()))
    }

    pub(crate) fn nested_raster_work(&self) -> Result<(u64, u64), String> {
        let Some(library) = self.symbols.as_deref() else {
            return Ok((0, 0));
        };
        let mut stage = Budget::default();
        let mut stack = HashSet::new();
        let mut memo = HashMap::new();
        let mut shown = Vec::new();
        for (instance, span) in self
            .layers
            .iter()
            .filter_map(|layer| Some((layer.instance.as_ref()?, layer.span)))
        {
            let budget = library.budget(&instance.symbol, &mut stack, &mut memo)?;
            shown.push((span, budget.pixels));
            stage.include(budget, 0)?;
        }
        stage.pixels = busiest_frame(shown);
        stage.validate()?;
        Ok((stage.pixels, stage.peak))
    }

    fn symbol_fps(&self) -> f64 {
        self.timeline.map_or(24.0, |timeline| timeline.fps)
    }

    fn symbols_library(&self) -> Result<&SymbolLibrary, String> {
        self.symbols
            .as_deref()
            .ok_or_else(|| "document has no symbol library".into())
    }

    fn symbols_mut(&mut self) -> &mut SymbolLibrary {
        Arc::make_mut(
            self.symbols
                .get_or_insert_with(|| Arc::new(SymbolLibrary::default())),
        )
    }

    pub(crate) fn validate_symbols(&self) -> Result<(), String> {
        let Some(library) = self.symbols.as_deref() else {
            return if self.layers.iter().any(|layer| layer.instance.is_some()) {
                Err("symbol instance requires a library".into())
            } else {
                Ok(())
            };
        };
        if library.definitions.len() > MAX_SYMBOLS {
            return Err(format!("symbol library exceeds {MAX_SYMBOLS} definitions"));
        }
        let fps = self.symbol_fps();
        let mut stored = 0;
        for (id, definition) in &library.definitions {
            if !valid_id(id) {
                return Err(format!("invalid symbol ID {id:?}"));
            }
            definition.validate(fps)?;
            stored += definition.layers.len() + definition.groups.len();
            if stored > MAX_SYMBOL_NODES {
                return Err("symbol library exceeds the stored artwork limit".into());
            }
        }
        let mut stack = HashSet::new();
        let mut memo = HashMap::new();
        for id in library.definitions.keys() {
            library.budget(id, &mut stack, &mut memo)?;
        }
        let mut stage = Budget::default();
        let mut shown = Vec::new();
        for (instance, span) in self
            .layers
            .iter()
            .filter_map(|layer| Some((layer.instance.as_ref()?, layer.span)))
        {
            library.lookup(instance)?;
            stage.nodes += 1;
            shown.push((span, memo[&instance.symbol].pixels));
            stage.include(memo[&instance.symbol], 0)?;
        }
        stage.pixels = busiest_frame(shown);
        stage.validate()?;
        self.validate_symbol_masks()?;
        for layer in self.layers.iter().chain(library.layers()) {
            if let Some(instance) = &layer.instance {
                let definition = library.lookup(instance)?;
                if instance.source_origin.is_some() {
                    compositions::composition_range(layer, instance, definition.frames)?;
                }
            }
        }
        Ok(())
    }

    fn validate_symbol_masks(&self) -> Result<(), String> {
        for group in &self.groups {
            if group.clip.as_ref().is_some_and(|id| {
                self.layers
                    .iter()
                    .any(|layer| layer.id == *id && layer.instance.is_some())
            }) {
                return Err("a symbol instance cannot act as a clip mask".into());
            }
        }
        Ok(())
    }

    pub fn read_symbols(&self) -> Value {
        let Some(library) = self.symbols.as_deref() else {
            return json!({"symbols":[],"instances":[]});
        };
        let mut uses = BTreeMap::<&str, usize>::new();
        for layer in self.layers.iter().chain(
            library
                .definitions
                .values()
                .flat_map(|definition| &definition.layers),
        ) {
            if let Some(instance) = &layer.instance {
                *uses.entry(&instance.symbol).or_default() += 1;
            }
        }
        let definitions = library.definitions.iter().map(|(id, symbol)| json!({
            "id":id,"name":symbol.name,"width":symbol.width,"height":symbol.height,"frames":symbol.frames,
            "layers":symbol.layers.len(),"composition":symbol.composition,"uses":uses.get(id.as_str()).copied().unwrap_or(0),
        })).collect::<Vec<_>>();
        let instances = self.layers.iter().filter_map(|layer| Some(json!({
            "id":layer.id,"instance":layer.instance.as_ref()?,"x":layer.x,"y":layer.y,"span":layer.span,
        }))).collect::<Vec<_>>();
        json!({"symbols":definitions,"instances":instances})
    }

    pub fn read_symbol(&self, id: &str) -> Result<Value, String> {
        let mut value = self
            .symbols_library()?
            .find(id)?
            .scope(self.symbol_fps())?
            .inspect();
        value["id"] = json!(id);
        value["name"] = json!(self.symbols_library()?.find(id)?.name);
        Ok(value)
    }

    pub(crate) fn add_symbol(&mut self, args: AddSymbol, composition: bool) -> Result<(), String> {
        let mut layers = Vec::new();
        if let Some(source) = args.source.as_deref() {
            let source = self.resolve_selection(source)?;
            let mut layer = self.layers[self.layer_index(source)?].clone();
            self.require_root_layer(source, "copy artwork to a symbol")?;
            layer.require_unlocked()?;
            if composition {
                compositions::require_composition_layer(&layer)?;
            } else {
                require_local_layer(&layer)?;
            }
            let bounds = self.bounds(source)?;
            let shifted = crate::groups::Matrix([1.0, 0.0, 0.0, 1.0, -bounds.x, -bounds.y])
                .compose(layer.transform.unwrap_or(crate::groups::Matrix::IDENTITY))?;
            layer.transform = (shifted != crate::groups::Matrix::IDENTITY).then_some(shifted);
            layer.track_locked = false;
            layers.push(layer);
        }
        let library = self.symbols_mut();
        if library.definitions.contains_key(&args.id) {
            return Err(format!("symbol {:?} already exists", args.id));
        }
        library.definitions.insert(
            args.id,
            Definition {
                name: args.name,
                composition,
                width: args.width,
                height: args.height,
                frames: args.frames,
                layers,
                groups: vec![],
            },
        );
        self.validate_symbols()
    }

    pub(crate) fn set_symbol(&mut self, args: SetSymbol) -> Result<(), String> {
        let definition = self
            .symbols_mut()
            .definitions
            .get_mut(&args.id)
            .ok_or_else(|| format!("unknown symbol {:?}", args.id))?;
        if let Some(name) = args.name {
            definition.name = name;
        }
        if let Some(frames) = args.frames {
            definition.frames = frames;
        }
        self.validate_symbols()
    }

    pub(crate) fn remove_symbol(&mut self, id: &str) -> Result<(), String> {
        let library = self.symbols_library()?;
        library.find(id)?;
        if self
            .layers
            .iter()
            .chain(library.definitions.values().flat_map(|def| &def.layers))
            .any(|layer| {
                layer
                    .instance
                    .as_ref()
                    .is_some_and(|instance| instance.symbol == id)
            })
        {
            return Err(format!("symbol {id:?} is still in use"));
        }
        let library = self.symbols_mut();
        library.definitions.remove(id);
        if library.definitions.is_empty() {
            self.symbols = None;
        }
        Ok(())
    }

    pub(crate) fn place_symbol(&mut self, args: PlaceSymbol) -> Result<(), String> {
        let instance = Instance {
            symbol: args.symbol,
            offset: args.offset,
            playback: args.playback,
            source_origin: None,
        };
        let span = match (args.start, args.end) {
            (Some(start), Some(end)) => {
                let span = LayerSpan { start, end };
                span.validate(self.require_timeline()?)?;
                Some(span)
            }
            (None, None) => None,
            _ => return Err("provide both instance start and exclusive end frames".into()),
        };
        self.append_instance(args.id, instance, args.x, args.y, span)
    }

    fn append_instance(
        &mut self,
        id: String,
        instance: Instance,
        x: f64,
        y: f64,
        span: Option<LayerSpan>,
    ) -> Result<(), String> {
        let definition = self.symbols_library()?.lookup(&instance)?;
        self.append(Layer {
            id: id.clone(),
            name: None,
            kind: Shape::Rectangle,
            x,
            y,
            width: definition.width,
            height: definition.height,
            opacity: 1.0,
            visible: true,
            blend: crate::Blend::Normal,
            fill: "none".into(),
            stroke: default_stroke(),
            stroke_width: default_stroke_width(),
            stroke_style: Default::default(),
            adjustment: None,
            clip_grade: None,
            fill_rule: Default::default(),
            fill_token: None,
            stroke_token: None,
            gradient: None,
            pattern: None,
            effects: Vec::new(),
            d: None,
            points: None,
            view_width: None,
            view_height: None,
            raster: None,
            typography: None,
            transform: None,
            onion: true,
            keep_area: false,
            guide: false,
            locked: false,
            track_locked: false,
            editorial_label: None,
            envelope: None,
            shape_cache: Default::default(),
            keyframes: vec![],
            span,
            instance: Some(instance),
        })?;
        self.selection = Some(id);
        Ok(())
    }

    pub(crate) fn set_symbol_instance(&mut self, args: SetSymbolInstance) -> Result<(), String> {
        let index = self.unlocked_index(&args.id)?;
        let mut instance = self.layers[index]
            .instance
            .clone()
            .filter(|instance| instance.source_origin.is_none())
            .ok_or("layer is not a graphic symbol instance")?;
        if let Some(symbol) = args.symbol {
            instance.symbol = symbol;
        }
        if let Some(offset) = args.offset {
            instance.offset = offset;
        }
        if let Some(playback) = args.playback {
            instance.playback = playback;
        }
        self.symbols_library()?.lookup(&instance)?;
        self.layers[index].instance = Some(instance);
        Ok(())
    }

    pub(crate) fn edit_symbol(&mut self, args: EditSymbol) -> Result<(), String> {
        if args.changes.is_empty() || args.changes.len() > MAX_SCOPED_EDITS {
            return Err(format!(
                "symbol edits require 1 to {MAX_SCOPED_EDITS} changes"
            ));
        }
        let definition = self.symbols_library()?.find(&args.id)?;
        let composition = definition.composition;
        let mut scope = definition.scope(self.symbol_fps())?;
        scope.symbols = self.symbols.clone();
        scope.assets = self.assets.clone();
        let edits = args
            .changes
            .iter()
            .flat_map(Change::parse_all)
            .map(|change| {
                let change = change.map_err(|error| error.to_string())?;
                if !(matches!(
                    change,
                    Change::Create { .. }
                        | Change::Move { .. }
                        | Change::MovePoint { .. }
                        | Change::Set { .. }
                        | Change::Duplicate { .. }
                        | Change::Delete { .. }
                        | Change::Reorder { .. }
                        | Change::SetKey { .. }
                        | Change::SetMotionPath(_)
                        | Change::SetGuide { .. }
                        | Change::DetachMotionGuide { .. }
                        | Change::ClearMotionPath { .. }
                        | Change::AddHint { .. }
                        | Change::MoveHint { .. }
                        | Change::RemoveHint { .. }
                        | Change::ClearHints { .. }
                        | Change::RemoveKey { .. }
                        | Change::SetSpan { .. }
                        | Change::ClearSpan { .. }
                        | Change::Transform { .. }
                        | Change::Group { .. }
                        | Change::Ungroup { .. }
                        | Change::Clip { .. }
                        | Change::Unclip { .. }
                        | Change::PlaceSymbol(_)
                        | Change::SetSymbolInstance(_)
                ) || (composition
                    && matches!(
                        change,
                        Change::ShiftDrawKeys(_)
                            | Change::PlaceComposition(_)
                            | Change::SetCompositionInstance(_)
                            | Change::Slip { .. }
                            | Change::MoveSpan { .. }
                            | Change::SplitLayer { .. }
                    )))
                {
                    return Err("unsupported scoped symbol edit".into());
                }
                Ok(change)
            });
        let edited = scope.edited_changes(edits)?;
        let definition = self
            .symbols_mut()
            .definitions
            .get_mut(&args.id)
            .expect("scope was loaded");
        definition.layers = edited.layers;
        definition.groups = edited.groups;
        self.validate_symbols()
    }
}

#[cfg(test)]
mod tests;

impl Instance {
    pub(crate) fn imported_graphic(
        symbol: String,
        offset: u32,
        playback: &str,
    ) -> Result<Self, String> {
        let playback = match playback {
            "loop" => Playback::Loop,
            "once" => Playback::Once,
            "hold" => Playback::Hold,
            _ => return Err("unsupported graphic import playback".into()),
        };
        Ok(Self {
            symbol,
            offset,
            playback,
            source_origin: None,
        })
    }
}

impl Document {
    pub(crate) fn attach_imported_graphics(
        &mut self,
        graphics: Vec<(String, String, f64, f64, Document)>,
    ) -> Result<(), String> {
        if graphics.is_empty() {
            return Ok(());
        }
        let mut definitions = BTreeMap::new();
        for (id, name, width, height, scope) in graphics {
            let frames = scope.require_timeline()?.frames;
            if definitions
                .insert(
                    id,
                    Definition {
                        name,
                        composition: false,
                        width,
                        height,
                        frames,
                        layers: scope.layers,
                        groups: scope.groups,
                    },
                )
                .is_some()
            {
                return Err("duplicate imported graphic ID".into());
            }
        }
        self.symbols = Some(Arc::new(SymbolLibrary { definitions }));
        self.validate_symbols()
    }
}
