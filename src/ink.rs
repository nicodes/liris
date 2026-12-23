//! Drawn lines: paths written as points, and strokes whose width changes.
//!
//! The project keeps the points and the settings of the stroke. The renderer
//! makes the filled shape each time, so a line stays a line.

use kurbo::{Affine, BezPath, Shape as _, Vec2};
use std::fmt::Write;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    Blend, Document, FillRule, Group, Layer, Matrix, PathData, Shape, SvgGeometryPaint,
    default_stroke, default_stroke_width, gradient::SvgPaintIds, groups::Hierarchy,
    stroke_style::StrokeStyle,
};

mod outline;
pub(crate) mod points;
use points::PointPath;

/// Maximum pairs in a custom stroke profile.
pub const MAX_PROFILE_STOPS: usize = 64;
const MAX_WIDTH_FACTOR: f64 = 100.0;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum NamedProfile {
    Taper,
    TaperStart,
    TaperEnd,
}

/// Part of the stroke width along the line, by name or as pairs.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub(crate) enum Profile {
    Named(NamedProfile),
    Stops(Vec<[f64; 2]>),
}

impl<'de> Deserialize<'de> for Profile {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let parsed = if value.is_array() {
            serde_json::from_value(value).map(Self::Stops)
        } else {
            serde_json::from_value(value).map(Self::Named)
        };
        parsed.map_err(|_| serde::de::Error::custom(
            "stroke profile must be taper, taper-start, taper-end, or pairs of position and width such as [[0,0],[0.4,1],[1,0]]",
        ))
    }
}

/// Direction towards the light in the layer's own coordinates.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StrokeLight {
    from: [f64; 2],
    amount: f64,
}

/// A second line on the lit part of an outline. It ends in points.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StrokeEdge {
    color: String,
    width: f64,
    /// Direction towards the light. Without it, the direction of `light`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    from: Option<[f64; 2]>,
    /// Distance from the middle of the outline to the outside.
    #[serde(default, skip_serializing_if = "zero")]
    offset: f64,
}

impl StrokeEdge {
    pub(crate) fn scale(&mut self, factor: f64) {
        self.width *= factor;
        self.offset *= factor;
    }
}

fn direction([x, y]: [f64; 2]) -> Option<Vec2> {
    let from = Vec2::new(x, y);
    (from.is_finite() && from.hypot() >= 1e-9).then(|| from / from.hypot())
}

impl Profile {
    fn at(&self, part: f64) -> f64 {
        match self {
            Self::Named(NamedProfile::Taper) => {
                let to_end = (2.0 * part - 1.0).abs().min(1.0);
                1.0 - to_end.powf(2.2)
            }
            Self::Named(NamedProfile::TaperStart) => 1.0 - (1.0 - part).max(0.0).powf(1.7),
            Self::Named(NamedProfile::TaperEnd) => 1.0 - part.min(1.0).powf(1.7),
            Self::Stops(stops) => outline::interpolate(stops, part),
        }
    }

    fn peak(&self) -> f64 {
        match self {
            Self::Named(_) => 1.0,
            Self::Stops(stops) => stops.iter().map(|stop| stop[1]).fold(0.0, f64::max),
        }
    }
}

impl StrokeStyle {
    /// Whether the width changes along the line, or the line has an edge.
    pub(crate) fn varies(&self) -> bool {
        self.profile.is_some() || self.pressure > 0.0 || self.light.is_some() || self.edge.is_some()
    }

    pub(crate) fn validate_ink(&self) -> Result<(), String> {
        if let Some(Profile::Stops(stops)) = &self.profile
            && (!(2..=MAX_PROFILE_STOPS).contains(&stops.len())
                || stops.windows(2).any(|pair| pair[0][0] >= pair[1][0])
                || stops.iter().any(|&[position, width]| {
                    !(0.0..=1.0).contains(&position) || !(0.0..=MAX_WIDTH_FACTOR).contains(&width)
                })
                || stops.iter().all(|stop| stop[1] == 0.0))
        {
            return Err(format!(
                "a stroke profile needs 2 to {MAX_PROFILE_STOPS} pairs, with rising positions from 0 to 1 and widths from 0 to {MAX_WIDTH_FACTOR}"
            ));
        }
        if !(0.0..=1.0).contains(&self.pressure) {
            return Err("stroke pressure must be from 0 to 1".into());
        }
        if let Some(light) = &self.light {
            if !(0.0..=1.0).contains(&light.amount) || direction(light.from).is_none() {
                return Err("stroke light needs a direction in from, such as [-1,-1] for the upper left, and an amount from 0 to 1".into());
            }
        }
        if let Some(edge) = &self.edge {
            if !crate::valid_hex_paint(&edge.color) {
                return Err("stroke edge needs a color as #RGB or #RRGGBB".into());
            }
            if !(edge.width.is_finite() && edge.width > 0.0 && edge.offset.is_finite()) {
                return Err(
                    "stroke edge needs a positive width, and its offset must be a number".into(),
                );
            }
            if self.edge_direction().is_none() {
                return Err("stroke edge needs the direction of the light in from, such as [-1,-1] for the upper left, or a light with it".into());
            }
        }
        if self.varies() {
            self.require_plain_line()?;
        }
        Ok(())
    }

    fn edge_direction(&self) -> Option<Vec2> {
        let light = self.light.as_ref().map(|light| light.from);
        self.edge.as_ref()?.from.or(light).and_then(direction)
    }

    fn require_plain_line(&self) -> Result<(), String> {
        if !self.dashes.is_empty() {
            return Err("a stroke whose width changes cannot have dashes".into());
        }
        if self.scaling != crate::stroke_style::StrokeScaling::Transform {
            return Err("a stroke whose width changes needs scaling transform".into());
        }
        Ok(())
    }
}

pub(crate) fn zero(value: &f64) -> bool {
    *value == 0.0
}

pub(crate) fn no_seed(value: &u32) -> bool {
    *value == 0
}

impl Layer {
    /// Whether the renderer must make the shape of the stroke itself.
    pub(crate) fn has_ink(&self) -> bool {
        self.stroke != "none"
            && (self.stroke_style.varies()
                || self.points.as_ref().is_some_and(PointPath::has_widths))
    }

    pub(crate) fn validate_ink(&self) -> Result<(), String> {
        let Some(points) = &self.points else {
            return Ok(());
        };
        if !matches!(self.kind, Shape::Path) {
            return Err(format!("layer {:?} has points but is not a path", self.id));
        }
        if points.has_widths() {
            self.stroke_style.require_plain_line()?;
        }
        Ok(())
    }

    /// Upper limit of the width, as a part of `stroke_width`.
    pub(crate) fn ink_reach(&self) -> f64 {
        if !self.has_ink() {
            return 1.0;
        }
        let style = &self.stroke_style;
        let points = self.points.as_ref().map_or(1.0, PointPath::peak);
        let line = style.profile.as_ref().map_or(1.0, Profile::peak)
            * points
            * (1.0 + style.pressure)
            * (1.0 + style.light.as_ref().map_or(0.0, |light| light.amount));
        let edge = style.edge.as_ref().map_or(0.0, |edge| {
            (edge.width + 2.0 * edge.offset.abs()) / self.stroke_width
        });
        line.max(edge)
    }

    /// The line's filled shape in the coordinates of the layer's geometry.
    pub(crate) fn ink_outline(&self) -> Result<BezPath, String> {
        let path = self.geometry_path();
        let style = &self.stroke_style;
        let plain = style.kurbo(self.stroke_width, 1.0);
        let profile = |part: f64| {
            style
                .profile
                .as_ref()
                .map_or(1.0, |profile| profile.at(part))
        };
        let nib = outline::Nib {
            width: self.stroke_width,
            profile: &profile,
            pressure: style.pressure,
            seed: style.seed,
            light: style.light.as_ref().map(|light| {
                let from = Vec2::new(light.from[0], light.from[1]);
                (from / from.hypot(), light.amount)
            }),
            cap: plain.start_cap,
            join: plain.join,
            miter_limit: style.miter_limit,
        };
        let anchors = self
            .points
            .as_ref()
            .map_or_else(Vec::new, PointPath::widths);
        let outline = outline::outline(&path, &anchors, &nib);
        if !outline.is_finite() {
            return Err(format!(
                "the stroke of layer {:?} exceeds numeric limits",
                self.id
            ));
        }
        Ok(outline)
    }

    /// The filled shape of the edge, in the same coordinates as `ink_outline`.
    pub(crate) fn edge_outline(&self) -> Result<Option<(&str, BezPath)>, String> {
        let (Some(edge), Some(towards)) =
            (&self.stroke_style.edge, self.stroke_style.edge_direction())
        else {
            return Ok(None);
        };
        let shape = outline::edge(&self.geometry_path(), towards, edge.width, edge.offset);
        if !shape.is_finite() {
            return Err(format!(
                "the edge of layer {:?} exceeds numeric limits",
                self.id
            ));
        }
        Ok((!shape.is_empty()).then_some((edge.color.as_str(), shape)))
    }

    /// Path geometry before the layer's own scale and transform.
    fn geometry_path(&self) -> BezPath {
        match self.kind {
            Shape::Path => {
                crate::stroke_style::fixed::bez_path(self.d.as_ref().expect("validated path"))
            }
            Shape::Ellipse => kurbo::Ellipse::new(
                (self.x + self.width / 2.0, self.y + self.height / 2.0),
                (self.width / 2.0, self.height / 2.0),
                0.0,
            )
            .to_path(self.width.max(self.height) * 1e-5),
            Shape::Rectangle | Shape::Raster => {
                kurbo::Rect::new(self.x, self.y, self.x + self.width, self.y + self.height)
                    .to_path(1e-8)
            }
        }
    }

    /// The matrix from the geometry of a path to its layer.
    pub(crate) fn view_matrix(&self) -> Matrix {
        match (self.view_width, self.view_height) {
            (Some(width), Some(height)) => Matrix([
                self.width / width,
                0.0,
                0.0,
                self.height / height,
                self.x,
                self.y,
            ]),
            _ => Matrix::IDENTITY,
        }
    }

    pub(crate) fn ink_bounds(&self, parent: Matrix) -> Result<kurbo::Rect, String> {
        let world = parent
            .compose(self.transform.unwrap_or(Matrix::IDENTITY))?
            .compose(self.view_matrix())?;
        let world = Affine::new(world.0);
        let line = (world * self.ink_outline()?).bounding_box();
        Ok(match self.edge_outline()? {
            Some((_, edge)) => line.union((world * edge).bounding_box()),
            None => line,
        })
    }

    /// Writes the layer's paint with its stroke as a filled shape.
    pub(crate) fn write_svg_ink(
        &self,
        output: &mut String,
        paints: &SvgPaintIds,
        paint: SvgGeometryPaint,
        parent: Matrix,
    ) -> Result<(), String> {
        let filled = self.fill != "none" || self.pattern.is_some();
        if paint == SvgGeometryPaint::Stroke || !filled && self.stroke_style.edge.is_none() {
            return self.write_ink_path(output, paint);
        }
        let _ = write!(output, "  <g opacity=\"{}\"", self.opacity);
        if paint == SvgGeometryPaint::Layer {
            self.blend.write_layer(output);
        }
        output.push_str(">\n");
        if filled {
            self.write_svg_geometry(output, paints, SvgGeometryPaint::Fill, parent)?;
        }
        self.write_ink_path(output, SvgGeometryPaint::Stroke)?;
        output.push_str("  </g>\n");
        Ok(())
    }

    fn write_ink_path(&self, output: &mut String, paint: SvgGeometryPaint) -> Result<(), String> {
        output.push_str("  <path");
        if paint == SvgGeometryPaint::Layer {
            let _ = write!(output, " id=\"{}\"", self.id);
        }
        self.write_ink_shape(output, &self.ink_outline()?)?;
        if paint == SvgGeometryPaint::Layer {
            crate::presentation::write_name(self.name.as_deref(), output);
            self.blend.write_layer(output);
        }
        let _ = write!(output, " fill=\"{}\"", self.stroke);
        if paint != SvgGeometryPaint::Stroke {
            let _ = write!(output, " opacity=\"{}\"", self.opacity);
        }
        output.push_str("/>\n");
        if paint == SvgGeometryPaint::Stroke
            && let Some((color, edge)) = self.edge_outline()?
        {
            output.push_str("  <path");
            self.write_ink_shape(output, &edge)?;
            let _ = writeln!(output, " fill=\"{color}\"/>");
        }
        Ok(())
    }

    fn write_ink_shape(&self, output: &mut String, shape: &BezPath) -> Result<(), String> {
        let data = points::path_data(shape);
        let _ = write!(output, " d=\"{data}\" transform=\"");
        self.transform
            .unwrap_or(Matrix::IDENTITY)
            .compose(self.view_matrix())?
            .write_svg(output);
        output.push('"');
        Ok(())
    }

    /// Paints the stroke of a clip mask over the clipped artwork.
    pub(crate) fn write_ink_mask(&self, output: &mut String) -> Result<(), String> {
        let _ = write!(output, "  <g opacity=\"{}\"", self.opacity);
        self.blend.write_layer(output);
        output.push_str(">\n");
        self.write_ink_path(output, SvgGeometryPaint::Stroke)?;
        output.push_str("  </g>\n");
        Ok(())
    }

    /// The stroke as an ordinary filled path.
    fn ink_layer(&self) -> Result<Self, String> {
        let mut ink = self.filled_shape(&self.ink_outline()?, &self.stroke)?;
        ink.fill_token = self.stroke_token.clone();
        Ok(ink)
    }

    /// The edge as an ordinary filled path.
    fn edge_layer(&self) -> Result<Option<Self>, String> {
        self.edge_outline()?
            .map(|(color, shape)| self.filled_shape(&shape, color))
            .transpose()
    }

    /// A path in the place of this layer, with only a fill.
    fn filled_shape(&self, shape: &BezPath, color: &str) -> Result<Self, String> {
        let data = points::path_data(shape);
        let mut ink = self.clone();
        if !matches!(self.kind, Shape::Path) {
            ink.kind = Shape::Path;
            (ink.x, ink.y) = (0.0, 0.0);
            (ink.view_width, ink.view_height) = (Some(self.width), Some(self.height));
        }
        ink.d = Some(PathData::try_from(data)?);
        ink.points = None;
        ink.typography = None;
        ink.fill = color.to_owned();
        ink.fill_token = None;
        ink.fill_rule = FillRule::Nonzero;
        ink.gradient = None;
        ink.pattern = None;
        ink.stroke = default_stroke();
        ink.stroke_width = default_stroke_width();
        ink.stroke_token = None;
        ink.stroke_style = StrokeStyle::default();
        Ok(ink)
    }

    /// Replaces the written points, and the path data that they give.
    pub(crate) fn write_points(&mut self, points: PointPath) -> Result<(), String> {
        self.d = Some(PathData::try_from(points.data())?);
        self.points = Some(points);
        Ok(())
    }

    /// Forgets points that no longer describe the path. An edit of the path
    /// data itself turns the layer into an ordinary path.
    fn settle_points(&mut self) {
        let Some(points) = &self.points else {
            return;
        };
        let current = self.d.as_ref().is_some_and(|data| {
            let expected = points.data();
            data.as_str() == expected || same_path(data, &expected)
        });
        if !current {
            self.detach_points();
        }
    }

    /// Keeps the look of a line when its points are gone.
    pub(crate) fn detach_points(&mut self) {
        if let Some(points) = self.points.take()
            && self.stroke_style.profile.is_none()
            && let Some(stops) = points.profile_stops()
        {
            self.stroke_style.profile = Some(Profile::Stops(stops));
        }
    }
}

/// Compares numbers, because the last digit can differ between processors.
fn same_path(data: &PathData, expected: &str) -> bool {
    let Ok(expected) = PathData::try_from(expected.to_owned()) else {
        return false;
    };
    let (a, b) = (data.segments(), expected.segments());
    let largest = b
        .iter()
        .flat_map(|segment| &segment.coordinates)
        .map(|coordinate| coordinate.value.abs())
        .fold(1e-6, f64::max);
    a.len() == b.len()
        && a.iter().zip(&b).all(|(a, b)| {
            a.command == b.command
                && a.coordinates
                    .iter()
                    .zip(&b.coordinates)
                    .all(|(a, b)| (a.value - b.value).abs() <= largest * 1e-5)
        })
}

impl Document {
    pub(crate) fn settle_points(&mut self) {
        for layer in &mut self.layers {
            layer.settle_points();
        }
    }

    /// Whether a stroke in the drawing changes its width.
    pub(crate) fn has_ink(&self) -> bool {
        self.layers.iter().any(Layer::has_ink)
    }

    /// Path data of each changing stroke, for an editor that draws the layers. A stroke with an
    /// edge gives `line`, `edge` and `color`.
    pub fn ink_outlines(&self) -> Result<Value, String> {
        if self.has_draw_envelopes() {
            return self.project_envelopes()?.ink_outlines();
        }
        let mut outlines = Map::new();
        for layer in self.layers.iter().filter(|layer| layer.has_ink()) {
            let line = points::path_data(&layer.ink_outline()?);
            let ink = match layer.edge_outline()? {
                Some((color, edge)) => {
                    json!({"line":line,"edge":points::path_data(&edge),"color":color})
                }
                None => json!(line),
            };
            outlines.insert(layer.id.clone(), ink);
        }
        Ok(Value::Object(outlines))
    }

    /// A copy with filled shapes in place of changing strokes, for formats that
    /// know only strokes of one width.
    pub(crate) fn project_ink(&self) -> Result<Self, String> {
        let mut projected = self.clone();
        for layer in self.layers.iter().filter(|layer| layer.has_ink()) {
            if layer.keyframes.iter().any(|key| key.shape.is_some()) {
                return Err(format!(
                    "layer {:?} animates its shape below a stroke whose width changes; export rendered frames",
                    layer.id
                ));
            }
            let ink = layer.ink_layer()?;
            let edge = layer.edge_layer()?;
            let index = projected.layer_index(&layer.id)?;
            if layer.fill == "none" && layer.pattern.is_none() && edge.is_none() {
                projected.layers[index] = ink;
            } else {
                projected.split_ink(index, ink, edge)?;
            }
        }
        Ok(projected)
    }

    /// Puts the fill, the ink and the edge of one layer in a group with its place,
    /// opacity and blend.
    fn split_ink(
        &mut self,
        index: usize,
        mut ink: Layer,
        mut edge: Option<Layer>,
    ) -> Result<(), String> {
        let id = self.layers[index].id.clone();
        if self
            .groups
            .iter()
            .any(|group| group.clip.as_deref() == Some(id.as_str()))
        {
            return Err(format!(
                "outline the stroke of clip mask {id:?} before this export"
            ));
        }
        let (ink_id, edge_id, group_id, parent) = {
            let hierarchy = Hierarchy::new(self)?;
            let free = |suffix: &str| {
                (0..)
                    .map(|n| {
                        if n == 0 {
                            format!("{id}-{suffix}")
                        } else {
                            format!("{id}-{suffix}-{n}")
                        }
                    })
                    .find(|name| !hierarchy.nodes.contains_key(name.as_str()))
                    .expect("an unused name exists")
            };
            (
                free("ink"),
                free("edge"),
                free("drawn"),
                hierarchy.parents.get(id.as_str()).copied(),
            )
        };
        let layer = &mut self.layers[index];
        let group = Group {
            id: group_id.clone(),
            members: [id.clone(), ink_id.clone()]
                .into_iter()
                .chain(edge.is_some().then(|| edge_id.clone()))
                .collect(),
            object_blend: None,
            transform: Matrix::IDENTITY,
            clip: None,
            frame: None,
            frame_items: Default::default(),
            name: None,
            // A plain layer needs no picture of its own for the two parts.
            blend: if layer.blend == Blend::Normal && layer.opacity == 1.0 {
                Blend::PassThrough
            } else {
                layer.blend
            },
            opacity: layer.opacity,
            visible: true,
            keyframes: Vec::new(),
            effects: Vec::new(),
            envelope: None,
        };
        layer.stroke = default_stroke();
        layer.stroke_token = None;
        layer.stroke_style = StrokeStyle::default();
        layer.points = None;
        ink.id = ink_id;
        ink.name = None;
        if let Some(edge) = &mut edge {
            edge.id = edge_id;
            edge.name = None;
        }
        for layer in [layer, &mut ink].into_iter().chain(&mut edge) {
            layer.blend = Blend::Normal;
            layer.opacity = 1.0;
        }
        self.layers
            .splice(index + 1..index + 1, [ink].into_iter().chain(edge));
        if let Some(parent) = parent {
            let parent = &mut self.groups[parent];
            if let Some(member) = parent.members.iter_mut().find(|member| **member == id) {
                *member = group_id.clone();
            }
            if let Some(rule) = parent.frame_items.remove(&id) {
                parent.frame_items.insert(group_id, rule);
            }
        }
        self.groups.push(group);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
