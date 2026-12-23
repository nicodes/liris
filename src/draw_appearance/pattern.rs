//! Self-contained swatches built from editable vector tile artwork.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fmt::Write,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    Blend, Document, Layer, Shape, SvgGeometryPaint, SvgPaintIds,
    bounds::{Extent, layer_extent, parent_transform},
    groups::{Group, Hierarchy, Matrix, Node},
    presentation, valid_layer_id,
};

use super::pattern_key;

pub const MAX_DRAW_PATTERNS: usize = 32;
const MAX_TILE_MEMBERS: usize = 24;
const MAX_TILE_BYTES: usize = 256 * 1024;
const MIN_TILE_SIDE: f64 = 0.25;
const MAX_TILE_SIDE: f64 = 4096.0;
const MAX_TILE_COPIES: usize = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum TileLayout {
    #[default]
    Grid,
    BrickRow,
    BrickColumn,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PatternTile {
    pub(crate) name: String,
    pub(crate) width: f64,
    pub(crate) height: f64,
    #[serde(default)]
    pub(crate) layout: TileLayout,
    #[serde(default = "half")]
    pub(crate) offset: f64,
    pub(crate) art: Vec<Layer>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PatternFill {
    pub(crate) pattern: String,
    #[serde(default = "identity", skip_serializing_if = "is_identity")]
    pub(crate) transform: Matrix,
}

fn identity() -> Matrix {
    Matrix::IDENTITY
}
fn is_identity(value: &Matrix) -> bool {
    *value == Matrix::IDENTITY
}
fn half() -> f64 {
    0.5
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Create {
    id: String,
    name: Option<String>,
    pub(super) members: Vec<String>,
    width: Option<f64>,
    height: Option<f64>,
    origin: Option<[f64; 2]>,
    #[serde(default)]
    layout: TileLayout,
    #[serde(default = "half")]
    offset: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Settings {
    id: String,
    name: Option<String>,
    width: Option<f64>,
    height: Option<f64>,
    layout: Option<TileLayout>,
    offset: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Replacement {
    id: String,
    pub(super) members: Vec<String>,
    origin: Option<[f64; 2]>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Place {
    pattern: String,
    id: String,
    x: f64,
    y: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Bind {
    pub(super) id: String,
    pattern: String,
    transform: Option<Matrix>,
}

impl PatternFill {
    pub(crate) fn validate(&self) -> Result<(), String> {
        pattern_key(&self.pattern)?;
        self.transform.validate()?;
        let [a, b, c, d, x, y] = self.transform.0;
        if a.hypot(b).max(c.hypot(d)) > 100.0
            || a.hypot(b).min(c.hypot(d)) < 0.001
            || x.abs() > 1_000_000.0
            || y.abs() > 1_000_000.0
        {
            return Err(
                "pattern placement exceeds its supported scale or coordinate limits".into(),
            );
        }
        Ok(())
    }
}

impl PatternTile {
    pub(super) fn inspect(&self, id: &str, document: &Document) -> Value {
        json!({
            "id":id,"name":self.name,"width":self.width,"height":self.height,
            "layout":self.layout,"offset":self.offset,"artwork":self.art.len(),
            "bindings":document.layers.iter().filter(|layer| layer.pattern.as_ref().is_some_and(|fill|fill.pattern==id))
                .map(|layer|&layer.id).collect::<Vec<_>>(),
        })
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        name(&self.name)?;
        if !(MIN_TILE_SIDE..=MAX_TILE_SIDE).contains(&self.width)
            || !(MIN_TILE_SIDE..=MAX_TILE_SIDE).contains(&self.height)
            || !(0.0..=1.0).contains(&self.offset)
        {
            return Err("vector pattern sides must be from 0.25 to 4096 px and brick offset must be from 0 to 1".into());
        }
        if self.art.is_empty() || self.art.len() > MAX_TILE_MEMBERS {
            return Err(format!(
                "a vector tile needs 1 to {MAX_TILE_MEMBERS} pieces of artwork"
            ));
        }
        if self
            .art
            .iter()
            .filter_map(|layer| layer.d.as_ref())
            .map(|path| path.as_str().len())
            .sum::<usize>()
            > MAX_TILE_BYTES
        {
            return Err("vector tile path data exceeds the supported size".into());
        }
        for layer in &self.art {
            check_motif(layer)?;
            layer.validate()?;
        }
        let extent = self.art_bounds()?;
        let [left, top] = extent.min;
        let [right, bottom] = extent.max;
        if left < -self.width * 3.0
            || top < -self.height * 3.0
            || right > self.width * 4.0
            || bottom > self.height * 4.0
        {
            return Err("tile artwork extends beyond the supported neighboring tiles".into());
        }
        self.offsets(&extent)?;
        Ok(())
    }

    pub(crate) fn art_bounds(&self) -> Result<Extent, String> {
        let mut bounds = Extent::empty();
        for layer in &self.art {
            let extent = layer_extent(layer, Matrix::IDENTITY)?;
            let [a, b, c, d, _, _] = layer.transform.unwrap_or(Matrix::IDENTITY).0;
            let stroke = if layer.stroke == "none" {
                0.0
            } else {
                // Include miter joins and the largest local-axis scale in seam coverage.
                let stretch = a.hypot(b).max(c.hypot(d));
                layer.stroke_width
                    * layer.ink_reach()
                    * stretch
                    * layer.stroke_style.miter_limit.max(2.0)
                    / 2.0
            };
            bounds.include([extent.min[0] - stroke, extent.min[1] - stroke])?;
            bounds.include([extent.max[0] + stroke, extent.max[1] + stroke])?;
        }
        Ok(bounds)
    }

    pub(crate) fn period(&self) -> [f64; 2] {
        match self.layout {
            TileLayout::Grid => [self.width, self.height],
            TileLayout::BrickRow => [self.width, self.height * 2.0],
            TileLayout::BrickColumn => [self.width * 2.0, self.height],
        }
    }

    pub(crate) fn offsets(&self, art: &Extent) -> Result<Vec<[f64; 2]>, String> {
        let [w, h] = self.period();
        let next = match self.layout {
            TileLayout::Grid => None,
            TileLayout::BrickRow => Some([self.width * self.offset, self.height]),
            TileLayout::BrickColumn => Some([self.width, self.height * self.offset]),
        };
        let mut placements = Vec::new();
        for [phase_x, phase_y] in std::iter::once([0.0, 0.0]).chain(next) {
            let first_x = (-art.max[0] - phase_x) / w;
            let first_y = (-art.max[1] - phase_y) / h;
            let last_x = (w - art.min[0] - phase_x) / w;
            let last_y = (h - art.min[1] - phase_y) / h;
            let x0 = first_x.floor().max(-16.0) as i32;
            let y0 = first_y.floor().max(-16.0) as i32;
            let x1 = last_x.ceil().min(16.0) as i32;
            let y1 = last_y.ceil().min(16.0) as i32;
            for row in (y0..=y1).rev() {
                for column in (x0..=x1).rev() {
                    let x = f64::from(column) * w + phase_x;
                    let y = f64::from(row) * h + phase_y;
                    if x + art.max[0] > 0.0
                        && x + art.min[0] < w
                        && y + art.max[1] > 0.0
                        && y + art.min[1] < h
                    {
                        placements.push([x, y]);
                        if placements.len() > MAX_TILE_COPIES {
                            return Err(
                                "vector pattern needs too many overlapping tile copies".into()
                            );
                        }
                    }
                }
            }
        }
        Ok(placements)
    }
}

impl Document {
    pub(super) fn create_draw_pattern(&mut self, edit: Create) -> Result<(), String> {
        pattern_key(&edit.id)?;
        if self.patterns.contains_key(&edit.id) || self.patterns.len() >= MAX_DRAW_PATTERNS {
            return Err("vector pattern ID already exists or the pattern library is full".into());
        }
        let (mut art, bounds, frame) = capture(self, &edit.members)?;
        let width = edit
            .width
            .unwrap_or_else(|| frame.map_or(bounds.max[0] - bounds.min[0], |frame| frame[2]));
        let height = edit
            .height
            .unwrap_or_else(|| frame.map_or(bounds.max[1] - bounds.min[1], |frame| frame[3]));
        let origin = edit.origin.unwrap_or_else(|| {
            frame.map_or_else(
                || centered(&bounds, width, height),
                |frame| [frame[0], frame[1]],
            )
        });
        normalize(&mut art, origin)?;
        let tile = PatternTile {
            name: edit.name.unwrap_or_else(|| edit.id.clone()),
            width,
            height,
            layout: edit.layout,
            offset: edit.offset,
            art,
        };
        tile.validate()?;
        self.patterns.insert(edit.id, tile);
        Ok(())
    }

    pub(super) fn replace_draw_pattern(&mut self, edit: Replacement) -> Result<(), String> {
        let (mut art, bounds, frame) = capture(self, &edit.members)?;
        let tile = self
            .patterns
            .get_mut(&edit.id)
            .ok_or("unknown vector pattern")?;
        if let Some([_, _, width, height]) = frame {
            tile.width = width;
            tile.height = height;
        }
        let origin = if let Some(origin) = edit.origin {
            origin
        } else if let Some([x, y, _, _]) = frame {
            [x, y]
        } else {
            let mut previous = Extent::empty();
            for layer in &tile.art {
                previous.include(layer_extent(layer, Matrix::IDENTITY)?.min)?;
            }
            [
                bounds.min[0] - previous.min[0],
                bounds.min[1] - previous.min[1],
            ]
        };
        normalize(&mut art, origin)?;
        tile.art = art;
        tile.validate()
    }

    pub(super) fn set_draw_pattern(&mut self, edit: Settings) -> Result<(), String> {
        let tile = self
            .patterns
            .get_mut(&edit.id)
            .ok_or("unknown vector pattern")?;
        if let Some(name) = edit.name {
            tile.name = name;
        }
        if let Some(width) = edit.width {
            tile.width = width;
        }
        if let Some(height) = edit.height {
            tile.height = height;
        }
        if let Some(layout) = edit.layout {
            tile.layout = layout;
        }
        if let Some(offset) = edit.offset {
            tile.offset = offset;
        }
        tile.validate()
    }

    pub(super) fn place_draw_pattern(&mut self, edit: Place) -> Result<(), String> {
        if !edit.x.is_finite()
            || !edit.y.is_finite()
            || !valid_layer_id(&edit.id)
            || edit.id.len() > 96
        {
            return Err("tile artwork needs a valid ID and finite placement coordinates".into());
        }
        let tile = self
            .patterns
            .get(&edit.pattern)
            .ok_or("unknown vector pattern")?;
        let hierarchy = Hierarchy::new(self)?;
        if hierarchy.nodes.contains_key(edit.id.as_str()) {
            return Err("tile artwork ID is already used".into());
        }
        let mut placed = Vec::with_capacity(tile.art.len() + 1);
        let (x, y) = (edit.x - tile.width / 2.0, edit.y - tile.height / 2.0);
        let frame: Layer=serde_json::from_value(json!({
            "id":format!("{}-tile",edit.id),"kind":"rectangle","name":"Tile boundary",
            "x":x,"y":y,"width":tile.width,"height":tile.height,"fill":"none","stroke":"none","opacity":1,
            "visible":true,"locked":false
        })).map_err(|error|error.to_string())?;
        placed.push(frame);
        let placement = Matrix([1.0, 0.0, 0.0, 1.0, x, y]);
        for (index, source) in tile.art.iter().enumerate() {
            let mut layer = source.clone();
            layer.id = format!("{}-{}", edit.id, index + 1);
            let transform = placement.compose(layer.transform.unwrap_or(Matrix::IDENTITY))?;
            layer.transform = (transform != Matrix::IDENTITY).then_some(transform);
            placed.push(layer);
        }
        if placed
            .iter()
            .any(|layer| hierarchy.nodes.contains_key(layer.id.as_str()))
        {
            return Err("tile artwork would reuse an existing layer ID".into());
        }
        let members = placed
            .iter()
            .map(|layer| layer.id.clone())
            .collect::<Vec<_>>();
        self.selection = members.last().cloned();
        for layer in placed {
            self.append(layer)?;
        }
        self.groups.push(Group {
            keyframes: Vec::new(),
            effects: Vec::new(),
            envelope: None,
            object_blend: None,
            id: edit.id,
            members,
            transform: Matrix::IDENTITY,
            clip: None,
            frame: None,
            frame_items: BTreeMap::new(),
            name: Some("Pattern tile artwork".into()),
            blend: Blend::PassThrough,
            opacity: 1.0,
            visible: true,
        });
        Ok(())
    }

    pub(super) fn bind_draw_pattern(&mut self, edit: Bind) -> Result<(), String> {
        if !self.patterns.contains_key(&edit.pattern) {
            return Err("unknown vector pattern".into());
        }
        let index = self.unlocked_index(&edit.id)?;
        let layer = &mut self.layers[index];
        let transform = edit
            .transform
            .or_else(|| layer.pattern.as_ref().map(|binding| binding.transform))
            .unwrap_or(Matrix::IDENTITY);
        let binding = PatternFill {
            pattern: edit.pattern,
            transform,
        };
        binding.validate()?;
        layer.gradient = None;
        layer.fill_token = None;
        layer.pattern = Some(binding);
        Ok(())
    }

    pub(super) fn remove_draw_pattern(&mut self, id: &str) -> Result<(), String> {
        if self.layers.iter().any(|layer| {
            layer
                .pattern
                .as_ref()
                .is_some_and(|fill| fill.pattern == id)
        }) {
            return Err("clear the vector pattern from its bound layers before removing it".into());
        }
        self.patterns.remove(id).ok_or("unknown vector pattern")?;
        Ok(())
    }

    pub(crate) fn write_pattern_defs(
        &self,
        out: &mut String,
        visible: &HashSet<&str>,
    ) -> Result<BTreeMap<String, String>, String> {
        let mut bindings = BTreeMap::new();
        let used = self
            .layers
            .iter()
            .map(|layer| layer.id.as_str())
            .chain(self.groups.iter().map(|group| group.id.as_str()))
            .collect::<HashSet<_>>();
        let appearances = self
            .layers
            .iter()
            .filter(|layer| visible.contains(layer.id.as_str()))
            .filter_map(|layer| layer.pattern.as_ref().map(|binding| (layer, binding)))
            .collect::<Vec<_>>();
        if appearances.is_empty() {
            return Ok(bindings);
        }
        out.push_str("  <defs>\n");
        let mut tiles = BTreeMap::new();
        let art_paints = SvgPaintIds::default();
        for (layer, binding) in appearances {
            let tile = &self.patterns[&binding.pattern];
            let next = tiles.len();
            let source = match tiles.entry(binding.pattern.as_str()) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let id = available_svg_id(&used, format!("_liris_tile_art_{next}"));
                    writeln!(out, "    <g id=\"{id}\">").unwrap();
                    for art in &tile.art {
                        art.write_svg_geometry(
                            out,
                            &art_paints,
                            SvgGeometryPaint::Tile,
                            Matrix::IDENTITY,
                        )?;
                    }
                    out.push_str("    </g>\n");
                    entry.insert(id)
                }
            };
            let id = available_svg_id(&used, format!("_liris_pattern_{}", bindings.len()));
            let [width, height] = tile.period();
            let layout = match tile.layout {
                TileLayout::Grid => "grid",
                TileLayout::BrickRow => "brick-row",
                TileLayout::BrickColumn => "brick-column",
            };
            write!(out,"    <pattern id=\"{id}\" patternUnits=\"userSpaceOnUse\" width=\"{width}\" height=\"{height}\" data-liris-tile=\"{source}\" data-liris-swatch=\"{}\" data-liris-layout=\"{layout}\" data-liris-width=\"{}\" data-liris-height=\"{}\" data-liris-offset=\"{}\"",binding.pattern,tile.width,tile.height,tile.offset).unwrap();
            super::super::presentation::write_name(Some(&tile.name), out);
            if binding.transform != Matrix::IDENTITY {
                out.push_str(" patternTransform=\"");
                binding.transform.write_svg(out);
                out.push('"');
            }
            out.push_str(">\n");
            for [x, y] in tile.offsets(&tile.art_bounds()?)? {
                writeln!(out, "      <use href=\"#{source}\" x=\"{x}\" y=\"{y}\"/>").unwrap();
            }
            out.push_str("    </pattern>\n");
            bindings.insert(layer.id.clone(), id);
        }
        out.push_str("  </defs>\n");
        Ok(bindings)
    }
}

fn available_svg_id(used: &HashSet<&str>, mut id: String) -> String {
    while used.contains(id.as_str()) {
        id.push('_');
    }
    id
}

type Captured = (Vec<Layer>, Extent, Option<[f64; 4]>);

fn capture(doc: &Document, requested: &[String]) -> Result<Captured, String> {
    if requested.is_empty() || requested.len() > MAX_TILE_MEMBERS {
        return Err(format!(
            "select 1 to {MAX_TILE_MEMBERS} pieces of vector tile artwork"
        ));
    }
    let hierarchy = Hierarchy::new(doc)?;
    let mut leaves = BTreeSet::new();
    let mut groups = HashSet::new();
    for id in requested {
        collect(doc, &hierarchy, id, &mut groups, &mut leaves)?;
    }
    let mut art = Vec::new();
    let mut total = Extent::empty();
    let mut frame = None;
    for (_, layer) in doc
        .layers
        .iter()
        .enumerate()
        .filter(|(index, _)| leaves.contains(index))
    {
        check_motif(layer)?;
        let parent = parent_transform(doc, &hierarchy, &layer.id)?;
        let extent = layer_extent(layer, parent)?;
        if art.is_empty()
            && frame.is_none()
            && matches!(layer.kind, Shape::Rectangle)
            && layer.fill == "none"
            && layer.stroke == "none"
        {
            let transform = parent.compose(layer.transform.unwrap_or(Matrix::IDENTITY))?;
            if transform.0[1] == 0.0 && transform.0[2] == 0.0 {
                frame = Some([
                    extent.min[0],
                    extent.min[1],
                    extent.max[0] - extent.min[0],
                    extent.max[1] - extent.min[1],
                ]);
                continue;
            }
        }
        total.include(extent.min)?;
        total.include(extent.max)?;
        let mut copy = layer.clone();
        let matrix = parent.compose(layer.transform.unwrap_or(Matrix::IDENTITY))?;
        copy.transform = (matrix != Matrix::IDENTITY).then_some(matrix);
        copy.fill_token = None;
        copy.stroke_token = None;
        copy.locked = false;
        copy.track_locked = false;
        art.push(copy);
    }
    if art.is_empty() {
        return Err("a vector tile needs painted vector artwork".into());
    }
    Ok((art, total, frame))
}

fn collect(
    doc: &Document,
    tree: &Hierarchy<'_>,
    id: &str,
    groups: &mut HashSet<String>,
    leaves: &mut BTreeSet<usize>,
) -> Result<(), String> {
    if doc.component_incompatible_compound_node(id) {
        return Err("expand Draw compounds before copying them into pattern tiles".into());
    }
    match tree.nodes.get(id) {
        Some(Node::Layer(index)) => {
            if !leaves.insert(*index) || leaves.len() > MAX_TILE_MEMBERS {
                return Err("tile artwork selection overlaps or exceeds its layer limit".into());
            }
        }
        Some(Node::Group(index)) => {
            let group = &doc.groups[*index];
            if !groups.insert(id.to_owned())
                || group.clip.is_some()
                || group.opacity != 1.0
                || !group.visible
                || !group.blend.is_pass_through()
            {
                return Err("tile groups must use ordinary visible vector geometry without clipping or group compositing".into());
            }
            for member in &group.members {
                collect(doc, tree, member, groups, leaves)?;
            }
        }
        None => return Err(format!("unknown vector tile source {id:?}")),
    }
    Ok(())
}

fn normalize(art: &mut [Layer], origin: [f64; 2]) -> Result<(), String> {
    if origin
        .into_iter()
        .any(|value| !value.is_finite() || value.abs() > 1_000_000.0)
    {
        return Err("vector tile origin exceeds the supported coordinate range".into());
    }
    let translation = Matrix([1.0, 0.0, 0.0, 1.0, -origin[0], -origin[1]]);
    for layer in art {
        let matrix = translation.compose(layer.transform.unwrap_or(Matrix::IDENTITY))?;
        layer.transform = (matrix != Matrix::IDENTITY).then_some(matrix);
    }
    Ok(())
}

fn centered(bounds: &Extent, width: f64, height: f64) -> [f64; 2] {
    [
        bounds.min[0] + (bounds.max[0] - bounds.min[0] - width) / 2.0,
        bounds.min[1] + (bounds.max[1] - bounds.min[1] - height) / 2.0,
    ]
}

fn name(name: &str) -> Result<(), String> {
    presentation::validate_name(name)?;
    if name.trim().is_empty() {
        return Err("a vector pattern requires a name".into());
    }
    Ok(())
}

pub(crate) fn check_motif(layer: &Layer) -> Result<(), String> {
    if !layer.visible
        || matches!(layer.kind, Shape::Raster)
        || layer.gradient.is_some()
        || layer.pattern.is_some()
        || !layer.effects.is_empty()
        || layer.typography.is_some()
        || layer.instance.is_some()
        || layer.span.is_some()
        || !layer.keyframes.is_empty()
        || !layer.blend.is_normal()
        || layer.uses_document_stroke()
    {
        return Err(format!(
            "tile layer {:?} needs visible, static vector geometry with basic solid paints",
            layer.id
        ));
    }
    Ok(())
}
