//! Editable Draw envelopes and their shared path evaluation.

use kurbo::{Affine, BezPath, CubicBez, Line, ParamCurve, PathEl, Point, Rect, Shape as _, Vec2};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Blend, Document, FillRule, Layer, Matrix, PathData, Shape, groups::Hierarchy};

mod group;
mod pins;
pub(super) use group::GroupEnvelope;
pub use pins::MAX_ENVELOPE_PINS;
use pins::{Pin, PinField};

const MAX_AXIS: usize = 4;
const MAX_SOURCE_SEGMENTS: usize = 4_096;
const MAX_RESULT_SEGMENTS: usize = 16_384;
const MAX_ENVELOPES: usize = 16;
const MAX_COORDINATE: f64 = 4_000_000.0;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Envelope {
    rows: usize,
    columns: usize,
    points: Vec<MeshPoint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pins: Vec<Pin>,
}

/// The box whose sides are the unit of a mesh.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Area {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl Area {
    fn of(layer: &Layer) -> Self {
        Self {
            x: layer.x,
            y: layer.y,
            width: layer.width,
            height: layer.height,
        }
    }

    /// From drawing units to parts of the area.
    fn enter(&self) -> Affine {
        Affine::scale_non_uniform(self.width.recip(), self.height.recip())
            * Affine::translate((-self.x, -self.y))
    }

    fn leave(&self) -> Affine {
        Affine::translate((self.x, self.y)) * Affine::scale_non_uniform(self.width, self.height)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct MeshPoint {
    position: [f64; 2],
    #[serde(default, skip_serializing_if = "empty_handles")]
    handles: [Option<[f64; 2]>; 4],
}

fn empty_handles(handles: &[Option<[f64; 2]>; 4]) -> bool {
    handles.iter().all(Option::is_none)
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Handle {
    Right,
    Left,
    Down,
    Up,
}

impl Handle {
    const ALL: [Self; 4] = [Self::Right, Self::Left, Self::Down, Self::Up];

    fn index(self) -> usize {
        self as usize
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum EnvelopeEdit {
    Create {
        id: String,
        rows: usize,
        columns: usize,
        /// How far the middle rises, as a part of the width. Below 0 it hangs down.
        #[serde(default)]
        bend: f64,
    },
    SetPoint {
        id: String,
        index: usize,
        x: f64,
        y: f64,
        handle: Option<Handle>,
    },
    AddPin {
        id: String,
        pin: String,
        u: f64,
        v: f64,
    },
    MovePin {
        id: String,
        pin: String,
        x: f64,
        y: f64,
    },
    RemovePin {
        id: String,
        pin: String,
    },
    Release {
        id: String,
        outline: Option<String>,
    },
    Expand {
        id: String,
    },
}

impl EnvelopeEdit {
    pub(super) fn edits_pins(&self) -> bool {
        matches!(
            self,
            Self::AddPin { .. } | Self::MovePin { .. } | Self::RemovePin { .. }
        )
    }

    pub(super) fn id_mut(&mut self) -> &mut String {
        match self {
            Self::Create { id, .. }
            | Self::SetPoint { id, .. }
            | Self::AddPin { id, .. }
            | Self::MovePin { id, .. }
            | Self::RemovePin { id, .. }
            | Self::Release { id, .. }
            | Self::Expand { id } => id,
        }
    }
}

impl Document {
    /// Whether the document retains any live Draw envelopes.
    pub fn has_draw_envelopes(&self) -> bool {
        self.layers.iter().any(|layer| layer.envelope.is_some()) || self.has_group_envelopes()
    }

    /// Returns one envelope, its editable control points and evaluated outline.
    pub fn draw_envelope(&self, id: &str) -> Result<Value, String> {
        let id = self.resolve_selection(id)?;
        if let Some(index) = self.group_with_id(id) {
            return self.inspect_group_envelope(index);
        }
        let layer = &self.layers[self.layer_index(id)?];
        let envelope = layer
            .envelope
            .as_ref()
            .ok_or("layer has no Draw envelope")?;
        envelope.inspect(layer)
    }

    pub(super) fn validate_envelope_count(&self) -> Result<(), String> {
        if self
            .layers
            .iter()
            .filter(|layer| layer.envelope.is_some())
            .count()
            + self
                .groups
                .iter()
                .filter(|group| group.envelope.is_some())
                .count()
            > MAX_ENVELOPES
        {
            return Err(format!(
                "a drawing can store up to {MAX_ENVELOPES} live envelopes"
            ));
        }
        Ok(())
    }

    pub(super) fn validate_envelopes(&self) -> Result<(), String> {
        self.validate_envelope_count()?;
        for layer in &self.layers {
            layer.validate_envelope()?;
        }
        self.validate_group_envelopes()
    }

    pub(super) fn inspect_envelopes(&self) -> Result<Value, String> {
        let mut report = serde_json::Map::new();
        for layer in &self.layers {
            if let Some(envelope) = &layer.envelope {
                report.insert(layer.id.clone(), envelope.inspect(layer)?);
            }
        }
        Ok(Value::Object(report))
    }

    pub(super) fn project_envelopes(&self) -> Result<Self, String> {
        let mut projected = self.clone();
        for layer in &mut projected.layers {
            if let Some(path) = layer.envelope_geometry()? {
                *layer = projected_layer(layer, path);
            }
        }
        projected.project_group_envelopes()?;
        Ok(projected)
    }

    pub(super) fn edit_envelope(&mut self, mut edit: EnvelopeEdit) -> Result<(), String> {
        if let Some(index) = self.group_with_id(edit.id_mut()) {
            return self.edit_group_envelope(index, edit);
        }
        let index = self.unlocked_index(edit.id_mut())?;
        let layer = &self.layers[index];
        if self.component_incompatible_compound_node(&layer.id) {
            return Err("release or expand the live compound before editing its envelope".into());
        }
        match edit {
            EnvelopeEdit::Create {
                rows,
                columns,
                bend,
                ..
            } => {
                if layer.envelope.is_some() {
                    return Err("layer already has a Draw envelope".into());
                }
                let source = source_path(layer)?;
                let bounds = path_bounds(&source)?;
                let mut envelope = Envelope::new(rows, columns, bounds)?;
                envelope.bend(bend, bounds, Area::of(layer))?;
                self.layers[index].envelope = Some(envelope);
            }
            EnvelopeEdit::SetPoint { .. }
            | EnvelopeEdit::AddPin { .. }
            | EnvelopeEdit::MovePin { .. }
            | EnvelopeEdit::RemovePin { .. } => {
                let area = Area::of(layer);
                self.layers[index]
                    .envelope
                    .as_mut()
                    .ok_or("layer has no Draw envelope")?
                    .edit_mesh(edit, area)?;
            }
            EnvelopeEdit::Release { id, outline } => {
                let envelope = layer
                    .envelope
                    .as_ref()
                    .ok_or("layer has no Draw envelope")?;
                if let Some(outline) = outline {
                    let mut frame =
                        projected_layer(layer, envelope.projected_perimeter(Area::of(layer))?);
                    frame.id = outline.clone();
                    frame.name = None;
                    frame.fill = "none".into();
                    frame.fill_token = None;
                    frame.fill_rule = FillRule::Nonzero;
                    frame.stroke = "#6A6A6A".into();
                    frame.stroke_width = 1.0;
                    frame.stroke_style = Default::default();
                    frame.opacity = 1.0;
                    frame.blend = Blend::normal();
                    let tree = Hierarchy::new(self)?;
                    let parent = tree.parents.get(id.as_str()).copied();
                    self.append(frame)?;
                    let frame = self.layers.pop().expect("appended envelope outline");
                    self.layers.insert(index + 1, frame);
                    if let Some(parent) = parent {
                        let members = &mut self.groups[parent].members;
                        let at = members
                            .iter()
                            .position(|member| *member == id)
                            .expect("indexed member");
                        members.insert(at + 1, outline);
                    }
                }
                self.layers[index].envelope = None;
            }
            EnvelopeEdit::Expand { .. } => {
                let path = layer
                    .envelope_geometry()?
                    .ok_or("layer has no Draw envelope")?;
                self.layers[index] = projected_layer(layer, path);
            }
        }
        self.selection = Some(self.layers[index].id.clone());
        Ok(())
    }
}

impl Layer {
    pub(super) fn envelope_geometry(&self) -> Result<Option<PathData>, String> {
        self.envelope
            .as_ref()
            .map(|envelope| envelope.project(self))
            .transpose()
    }

    pub(super) fn projected_envelope_layer(&self) -> Result<Option<Self>, String> {
        Ok(self
            .envelope_geometry()?
            .map(|path| projected_layer(self, path)))
    }

    pub(super) fn validate_envelope(&self) -> Result<(), String> {
        if let Some(envelope) = &self.envelope {
            envelope.validate(Area::of(self))?;
            envelope.project(self)?;
            if !envelope.pins.is_empty() {
                envelope.projected_perimeter(Area::of(self))?;
            }
        }
        Ok(())
    }
}

fn bounded(value: f64) -> bool {
    value.is_finite() && value.abs() <= MAX_COORDINATE
}

/// The layer with a bent path, given in the width and height of the layer.
fn projected_layer(layer: &Layer, path: PathData) -> Layer {
    let mut result = layer.clone();
    result.detach_points();
    result.kind = Shape::Path;
    result.typography = None;
    result.envelope = None;
    let view = [layer.view_width, layer.view_height].map(|side| side.unwrap_or_default());
    if view.iter().all(|side| *side > 0.0)
        && view != [layer.width, layer.height]
        && layer.stroke != "none"
        && let Ok(mut scaled) = BezPath::from_svg(path.as_str())
    {
        // The scale of the layer also scales its stroke.
        scaled.apply_affine(Affine::scale_non_uniform(
            view[0] / layer.width,
            view[1] / layer.height,
        ));
        if let Ok(scaled) = PathData::try_from(scaled.to_svg()) {
            result.d = Some(scaled);
            return result;
        }
    }
    result.d = Some(path);
    result.view_width = Some(layer.width);
    result.view_height = Some(layer.height);
    result
}

/// Why an envelope cannot bend this layer.
fn unbendable(layer: &Layer) -> Option<&'static str> {
    if matches!(layer.kind, Shape::Raster) || layer.instance.is_some() {
        Some("is a picture or a symbol; an envelope bends shapes and text")
    } else if layer.adjustment.is_some() || layer.guide {
        Some("draws nothing; an envelope bends shapes and text")
    } else if layer.pattern.is_some() {
        Some("has a pattern fill; an envelope needs a color or a gradient")
    } else if !layer.keyframes.is_empty() || layer.span.is_some() || layer.has_title_keys() {
        Some("is animated; animate the group around it instead")
    } else if layer.fill == "none" && layer.gradient.is_none() && layer.stroke == "none" {
        Some("has no fill and no stroke")
    } else {
        None
    }
}

fn source_path(layer: &Layer) -> Result<BezPath, String> {
    if let Some(reason) = unbendable(layer) {
        return Err(format!("envelope: layer {:?} {reason}", layer.id));
    }
    let mut source = layer.clone();
    source.transform = None;
    let mut path = source.fixed_stroke_path(Matrix::IDENTITY)?;
    check_source(path.elements().len())?;
    path.apply_affine(Area::of(layer).enter());
    Ok(path)
}

fn check_source(segments: usize) -> Result<(), String> {
    if segments > MAX_SOURCE_SEGMENTS {
        return Err(format!(
            "envelope sources support up to {MAX_SOURCE_SEGMENTS} path commands"
        ));
    }
    Ok(())
}

fn path_bounds(path: &BezPath) -> Result<Rect, String> {
    let bounds = path.bounding_box();
    if ![bounds.x0, bounds.y0, bounds.x1, bounds.y1]
        .into_iter()
        .all(bounded)
        || bounds.width() <= 1e-8
        || bounds.height() <= 1e-8
    {
        return Err("envelope source needs bounded geometry with positive width and height".into());
    }
    Ok(bounds)
}

fn point(pair: [f64; 2]) -> Point {
    Point::new(pair[0], pair[1])
}

fn pair(point: Point) -> [f64; 2] {
    [point.x, point.y]
}

impl Envelope {
    fn new(rows: usize, columns: usize, bounds: Rect) -> Result<Self, String> {
        if !(1..=MAX_AXIS).contains(&rows) || !(1..=MAX_AXIS).contains(&columns) {
            return Err(format!(
                "envelope rows and columns must be integers from 1 to {MAX_AXIS}"
            ));
        }
        let mut points = Vec::new();
        for row in 0..=rows {
            for column in 0..=columns {
                points.push(MeshPoint {
                    position: [
                        bounds.x0 + bounds.width() * column as f64 / columns as f64,
                        bounds.y0 + bounds.height() * row as f64 / rows as f64,
                    ],
                    handles: [None; 4],
                });
            }
        }
        Ok(Self {
            rows,
            columns,
            points,
            pins: Vec::new(),
        })
    }

    /// Lifts the middle of the mesh into an even arch. The sides stay upright.
    fn bend(&mut self, bend: f64, bounds: Rect, area: Area) -> Result<(), String> {
        if bend == 0.0 {
            return Ok(());
        }
        if !(-1.0..=1.0).contains(&bend) || self.columns < 2 {
            return Err("bend needs a number from -1 to 1 and at least 2 columns".into());
        }
        let columns = self.columns as f64;
        let lift = bend * bounds.width() * area.width / area.height;
        let stride = self.columns + 1;
        // A free end follows the curve and not the line to its neighbor.
        let reach = [bounds.width() / columns / 3.0, -lift * 4.0 / columns / 3.0];
        for (index, item) in self.points.iter_mut().enumerate() {
            let column = index % stride;
            let u = column as f64 / columns;
            item.position[1] -= lift * (1.0 - (2.0 * u - 1.0).powi(2));
            if column == 0 {
                item.handles[Handle::Right.index()] = Some(reach);
            } else if column == self.columns {
                item.handles[Handle::Left.index()] = Some([-reach[0], reach[1]]);
            }
        }
        Ok(())
    }

    /// Changes one control point or pin. Coordinates are in drawing units.
    fn edit_mesh(&mut self, edit: EnvelopeEdit, area: Area) -> Result<(), String> {
        let place = |x: f64, y: f64| {
            if bounded(x) && bounded(y) {
                Ok(area.enter() * Point::new(x, y))
            } else {
                Err("envelope control coordinates exceed their allowed range")
            }
        };
        match edit {
            EnvelopeEdit::SetPoint {
                index,
                x,
                y,
                handle,
                ..
            } => self.set_point(index, place(x, y)?, handle),
            EnvelopeEdit::AddPin { pin, u, v, .. } => self.add_pin(pin, [u, v]),
            EnvelopeEdit::MovePin { pin, x, y, .. } => self.move_pin(&pin, pair(place(x, y)?)),
            EnvelopeEdit::RemovePin { pin, .. } => self.remove_pin(&pin),
            _ => unreachable!("the caller handles edits of the whole envelope"),
        }
    }

    fn validate(&self, area: Area) -> Result<(), String> {
        if !(1..=MAX_AXIS).contains(&self.rows)
            || !(1..=MAX_AXIS).contains(&self.columns)
            || self.points.len() != (self.rows + 1) * (self.columns + 1)
        {
            return Err("invalid Draw envelope grid".into());
        }
        for (index, item) in self.points.iter().enumerate() {
            for (value, handle) in item.handles.iter().zip(Handle::ALL) {
                if value.is_some() && self.neighbor(index, handle).is_none() {
                    return Err("envelope handle points outside the grid".into());
                }
            }
            let position = point(item.position);
            let controls = item
                .handles
                .iter()
                .flatten()
                .map(|offset| position + point(*offset).to_vec2());
            for control in std::iter::once(position).chain(controls) {
                let display = display_point(area, control);
                if !bounded(display[0]) || !bounded(display[1]) {
                    return Err("envelope control coordinates exceed their allowed range".into());
                }
            }
        }
        // Prevent collapsed and folded patches. Sample the interior as well as the edges.
        let step = 0.001;
        for row in 0..self.rows {
            for column in 0..self.columns {
                let patch = self.patch(row, column);
                for i in 0..=8 {
                    for j in 0..=8 {
                        let (u, v) = (i as f64 / 8.0, j as f64 / 8.0);
                        let dx =
                            patch.eval((u + step).min(1.0), v) - patch.eval((u - step).max(0.0), v);
                        let dy =
                            patch.eval(u, (v + step).min(1.0)) - patch.eval(u, (v - step).max(0.0));
                        if dx.cross(dy) <= 1e-16 {
                            return Err("envelope edit folds or collapses a mesh patch".into());
                        }
                    }
                }
            }
        }
        if !self.pins.is_empty() {
            for pin in &self.pins {
                pins::validate_target(area, point(pin.position))?;
            }
            let warp = self.warp()?;
            const SAMPLES: usize = 24;
            let cells = (0..=SAMPLES).flat_map(|row| {
                (0..=SAMPLES).map(move |col| {
                    Point::new(col as f64 / SAMPLES as f64, row as f64 / SAMPLES as f64)
                })
            });
            let pin_neighborhoods = self.pins.iter().flat_map(|pin| {
                let [u, v] = pin.source;
                [-0.02_f64, 0.0, 0.02].into_iter().flat_map(move |dy| {
                    [-0.02_f64, 0.0, 0.02].into_iter().map(move |dx| {
                        Point::new((u + dx).clamp(0.0, 1.0), (v + dy).clamp(0.0, 1.0))
                    })
                })
            });
            for sample in cells.chain(pin_neighborhoods) {
                let (u, v) = (sample.x, sample.y);
                pins::validate_target(area, warp.eval(sample))?;
                let dx = warp.eval(Point::new((u + step).min(1.0), v))
                    - warp.eval(Point::new((u - step).max(0.0), v));
                let dy = warp.eval(Point::new(u, (v + step).min(1.0)))
                    - warp.eval(Point::new(u, (v - step).max(0.0)));
                if dx.cross(dy) <= 1e-16 {
                    return Err("Envelope pin edit folds or collapses the mesh".into());
                }
            }
        }
        Ok(())
    }

    fn add_pin(&mut self, id: String, source: [f64; 2]) -> Result<(), String> {
        if self.pins.len() >= MAX_ENVELOPE_PINS {
            return Err(format!(
                "An envelope supports at most {MAX_ENVELOPE_PINS} pins"
            ));
        }
        pins::validate_pin_id(&id)?;
        pins::validate_source(source)?;
        let position = pair(self.warp()?.eval(point(source)));
        self.pins.push(Pin {
            id,
            source,
            position,
        });
        Ok(())
    }

    fn pin_index(&self, id: &str) -> Result<usize, String> {
        self.pins
            .iter()
            .position(|pin| pin.id == id)
            .ok_or_else(|| format!("Unknown envelope pin {id:?}"))
    }

    fn move_pin(&mut self, id: &str, position: [f64; 2]) -> Result<(), String> {
        let index = self.pin_index(id)?;
        self.pins[index].position = position;
        Ok(())
    }

    fn remove_pin(&mut self, id: &str) -> Result<(), String> {
        let index = self.pin_index(id)?;
        self.pins.remove(index);
        Ok(())
    }

    fn set_point(
        &mut self,
        index: usize,
        position: Point,
        handle: Option<Handle>,
    ) -> Result<(), String> {
        if index >= self.points.len() {
            return Err("envelope point index is out of range".into());
        }
        if let Some(handle) = handle {
            if self.neighbor(index, handle).is_none() {
                return Err("envelope handle points outside the grid".into());
            }
            let offset = position - self.position(index);
            self.points[index].handles[handle.index()] = Some([offset.x, offset.y]);
        } else {
            self.points[index].position = pair(position);
        }
        Ok(())
    }

    fn position(&self, index: usize) -> Point {
        point(self.points[index].position)
    }

    fn neighbor(&self, index: usize, handle: Handle) -> Option<usize> {
        let stride = self.columns + 1;
        let (row, column) = (index / stride, index % stride);
        match handle {
            Handle::Right if column < self.columns => Some(index + 1),
            Handle::Left if column > 0 => Some(index - 1),
            Handle::Down if row < self.rows => Some(index + stride),
            Handle::Up if row > 0 => Some(index - stride),
            _ => None,
        }
    }

    fn control(&self, index: usize, handle: Handle) -> Option<Point> {
        let next = self.position(self.neighbor(index, handle)?);
        let anchor = self.position(index);
        if let Some(offset) = self.points[index].handles[handle.index()] {
            return Some(anchor + point(offset).to_vec2());
        }
        let opposite = match handle {
            Handle::Right => Handle::Left,
            Handle::Left => Handle::Right,
            Handle::Down => Handle::Up,
            Handle::Up => Handle::Down,
        };
        let tangent = self
            .neighbor(index, opposite)
            .map_or(next - anchor, |prior| (next - self.position(prior)) * 0.5);
        Some(anchor + tangent / 3.0)
    }

    fn edge(&self, a: usize, b: usize, outgoing: Handle, incoming: Handle) -> CubicBez {
        CubicBez::new(
            self.position(a),
            self.control(a, outgoing).expect("adjacent node"),
            self.control(b, incoming).expect("adjacent node"),
            self.position(b),
        )
    }

    fn patch(&self, row: usize, column: usize) -> Patch {
        let tl = row * (self.columns + 1) + column;
        let tr = tl + 1;
        let bl = tl + self.columns + 1;
        let br = bl + 1;
        Patch {
            top: self.edge(tl, tr, Handle::Right, Handle::Left),
            bottom: self.edge(bl, br, Handle::Right, Handle::Left),
            left: self.edge(tl, bl, Handle::Down, Handle::Up),
            right: self.edge(tr, br, Handle::Down, Handle::Up),
        }
    }

    fn grid(&self) -> BezPath {
        let mut path = BezPath::new();
        let stride = self.columns + 1;
        for row in 0..=self.rows {
            path.move_to(self.position(row * stride));
            for column in 0..self.columns {
                let a = row * stride + column;
                append_curve(&mut path, self.edge(a, a + 1, Handle::Right, Handle::Left));
            }
        }
        for column in 0..=self.columns {
            path.move_to(self.position(column));
            for row in 0..self.rows {
                let a = row * stride + column;
                append_curve(
                    &mut path,
                    self.edge(a, a + stride, Handle::Down, Handle::Up),
                );
            }
        }
        path
    }

    fn perimeter(&self) -> BezPath {
        let mut path = BezPath::new();
        path.move_to(self.position(0));
        for column in 0..self.columns {
            append_curve(&mut path, self.patch(0, column).top);
        }
        for row in 0..self.rows {
            append_curve(&mut path, self.patch(row, self.columns - 1).right);
        }
        for column in (0..self.columns).rev() {
            append_curve(
                &mut path,
                reversed(self.patch(self.rows - 1, column).bottom),
            );
        }
        for row in (0..self.rows).rev() {
            append_curve(&mut path, reversed(self.patch(row, 0).left));
        }
        path.close_path();
        path
    }

    fn warp(&self) -> Result<Warp<'_>, String> {
        let patches = (0..self.rows)
            .flat_map(|row| (0..self.columns).map(move |column| self.patch(row, column)))
            .collect::<Vec<_>>();
        let field = PinField::new(&self.pins, |point| {
            eval_patches(&patches, self.rows, self.columns, point)
        })?;
        Ok(Warp {
            patches,
            rows: self.rows,
            columns: self.columns,
            field,
        })
    }

    fn projected_perimeter(&self, area: Area) -> Result<PathData, String> {
        if self.pins.is_empty() {
            return area_path(&self.perimeter(), area);
        }
        let projected = self.warp()?;
        let warp = |p| projected.eval(p);
        let mut fitter = CurveFit {
            path: BezPath::new(),
            warp,
            pixel_scale: Vec2::new(area.width, area.height),
        };
        let corners = [
            Point::ORIGIN,
            Point::new(1.0, 0.0),
            Point::new(1.0, 1.0),
            Point::new(0.0, 1.0),
        ];
        fitter.path.move_to(warp(corners[0]));
        for i in 0..corners.len() {
            fitter.line(corners[i], corners[(i + 1) % corners.len()])?;
        }
        fitter.path.close_path();
        area_path(&fitter.path, area)
    }

    fn project(&self, layer: &Layer) -> Result<PathData, String> {
        let source = source_path(layer)?;
        let area = Area::of(layer);
        let bent = bend_path(
            &self.warp()?,
            &source,
            path_bounds(&source)?,
            area,
            layer.stroke == "none",
        )?;
        area_path(&bent, area)
    }

    fn inspect(&self, layer: &Layer) -> Result<Value, String> {
        let mut report = self.inspect_mesh(Area::of(layer))?;
        report["id"] = json!(layer.id);
        report["path"] = json!(self.project(layer)?);
        report["source_kind"] = json!(layer.kind);
        report["source_path"] = json!(layer.d);
        Ok(report)
    }

    fn inspect_mesh(&self, area: Area) -> Result<Value, String> {
        let points: Vec<_> = (0..self.points.len())
            .map(|index| {
                let [x, y] = display_point(area, self.position(index));
                let handles = Handle::ALL
                    .map(|handle| self.control(index, handle).map(|p| display_point(area, p)));
                json!({"index":index,"x":x,"y":y,"handles":handles})
            })
            .collect();
        let mut report = json!({"rows":self.rows,"columns":self.columns,"points":points,
            "grid":area_path(&self.grid(),area)?});
        if !self.pins.is_empty() {
            let warp = self.warp()?;
            report["pins"] = json!(
                self.pins
                    .iter()
                    .map(|pin| {
                        json!({"id":pin.id,"source":pin.source,
                    "target":display_point(area, point(pin.position)),
                    "actual":display_point(area, warp.eval(point(pin.source)))})
                    })
                    .collect::<Vec<_>>()
            );
            report["pin_perimeter"] = json!(self.projected_perimeter(area)?);
        }
        Ok(report)
    }
}

/// Bends a path given in parts of the area. `bounds` is the part that the mesh covers.
fn bend_path(
    projection: &Warp<'_>,
    source: &BezPath,
    bounds: Rect,
    area: Area,
    close: bool,
) -> Result<BezPath, String> {
    let warp = |p: Point| {
        let u = ((p.x - bounds.x0) / bounds.width()).clamp(0.0, 1.0);
        let v = ((p.y - bounds.y0) / bounds.height()).clamp(0.0, 1.0);
        projection.eval(Point::new(u, v))
    };
    let mut fitter = CurveFit {
        path: BezPath::new(),
        warp: &warp,
        pixel_scale: Vec2::new(area.width, area.height),
    };
    let (mut current, mut start) = (Point::ORIGIN, Point::ORIGIN);
    let mut open = false;
    for &element in source.elements() {
        // An unclosed fill has a straight last side, which bends too.
        let ends = close && matches!(element, PathEl::MoveTo(_));
        if open && (ends || matches!(element, PathEl::ClosePath)) {
            fitter.line(current, start)?;
            fitter.path.close_path();
            current = start;
            open = false;
        }
        match element {
            PathEl::MoveTo(p) => {
                (current, start) = (p, p);
                fitter.path.move_to(warp(p));
                open = true;
            }
            PathEl::LineTo(p) => {
                fitter.line(current, p)?;
                current = p;
            }
            PathEl::QuadTo(c, p) => {
                fitter.curve(kurbo::QuadBez::new(current, c, p).raise())?;
                current = p;
            }
            PathEl::CurveTo(a, b, p) => {
                fitter.curve(CubicBez::new(current, a, b, p))?;
                current = p;
            }
            PathEl::ClosePath => {}
        }
    }
    if open && close {
        fitter.line(current, start)?;
        fitter.path.close_path();
    }
    Ok(fitter.path)
}

struct Warp<'a> {
    rows: usize,
    columns: usize,
    patches: Vec<Patch>,
    field: PinField<'a>,
}

impl Warp<'_> {
    fn eval(&self, uv: Point) -> Point {
        self.field
            .apply(uv, eval_patches(&self.patches, self.rows, self.columns, uv))
    }
}

fn eval_patches(patches: &[Patch], rows: usize, columns: usize, uv: Point) -> Point {
    let px = uv.x * columns as f64;
    let py = uv.y * rows as f64;
    let col = (px as usize).min(columns - 1);
    let row = (py as usize).min(rows - 1);
    patches[row * columns + col].eval(px - col as f64, py - row as f64)
}

fn display_point(area: Area, p: Point) -> [f64; 2] {
    [area.x + p.x * area.width, area.y + p.y * area.height]
}

struct Patch {
    top: CubicBez,
    bottom: CubicBez,
    left: CubicBez,
    right: CubicBez,
}

impl Patch {
    fn eval(&self, u: f64, v: f64) -> Point {
        let horizontal = self.top.eval(u).lerp(self.bottom.eval(u), v);
        let vertical = self.left.eval(v).lerp(self.right.eval(v), u);
        let corners = self
            .top
            .p0
            .lerp(self.top.p3, u)
            .lerp(self.bottom.p0.lerp(self.bottom.p3, u), v);
        horizontal + (vertical - corners)
    }
}

fn reversed(curve: CubicBez) -> CubicBez {
    CubicBez::new(curve.p3, curve.p2, curve.p1, curve.p0)
}

fn append_curve(path: &mut BezPath, curve: CubicBez) {
    path.curve_to(curve.p1, curve.p2, curve.p3);
}

/// A path in drawing units that starts at the corner of the area.
fn area_path(path: &BezPath, area: Area) -> Result<PathData, String> {
    let scaled = Affine::scale_non_uniform(area.width, area.height) * path.clone();
    PathData::try_from(scaled.to_svg())
}

struct CurveFit<F> {
    path: BezPath,
    warp: F,
    pixel_scale: Vec2,
}

impl<F: Fn(Point) -> Point> CurveFit<F> {
    fn line(&mut self, start: Point, end: Point) -> Result<(), String> {
        if start != end {
            let line = Line::new(start, end);
            self.curve(CubicBez::new(
                start,
                line.eval(1.0 / 3.0),
                line.eval(2.0 / 3.0),
                end,
            ))?;
        }
        Ok(())
    }

    fn curve(&mut self, curve: CubicBez) -> Result<(), String> {
        self.fit(curve.subsegment(0.0..0.5), 0)?;
        self.fit(curve.subsegment(0.5..1.0), 0)
    }

    fn fit(&mut self, curve: CubicBez, depth: usize) -> Result<(), String> {
        if self.path.elements().len() >= MAX_RESULT_SEGMENTS {
            return Err("envelope result exceeds the path complexity limit".into());
        }
        let sample = |t| (self.warp)(curve.eval(t));
        let (a, d) = (sample(0.0), sample(1.0));
        let (b, c) = (sample(1.0 / 3.0), sample(2.0 / 3.0));
        let first = (b - a) * 3.0 - (c - a) * 1.5 + (d - a) / 3.0;
        let second = (c - a) * 3.0 - (b - a) * 1.5 - (d - a) * (5.0 / 6.0);
        let fitted = CubicBez::new(a, a + first, a + second, d);
        let fine = [1.0 / 6.0, 0.5, 5.0 / 6.0].into_iter().all(|t| {
            let distance = fitted.eval(t) - sample(t);
            (distance.x * self.pixel_scale.x).hypot(distance.y * self.pixel_scale.y) <= 0.05
        });
        if fine {
            append_curve(&mut self.path, fitted);
            Ok(())
        } else if depth == 8 {
            Err("envelope cannot be evaluated within the geometry budget".into())
        } else {
            self.fit(curve.subsegment(0.0..0.5), depth + 1)?;
            self.fit(curve.subsegment(0.5..1.0), depth + 1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_keeps_unwarped_source_and_projects_shared_output() {
        let source = r##"<svg xmlns="http://www.w3.org/2000/svg" width="240" height="180"><path id="signal" fill="#296f9d" d="M 30 40 L 210 40 L 210 130 L 30 130 Z M 55 60 Q 115 50 165 90 Q 135 115 60 112 Z" fill-rule="evenodd"/></svg>"##;
        let mut doc = Document::from_svg(source).unwrap();
        let original = doc.svg().unwrap();
        let apply = |doc: &mut Document, edit| doc.edit(&[json!({"op":"envelope","edit":edit})]);
        apply(
            &mut doc,
            json!({"action":"create","id":"signal","rows":2,"columns":2}),
        )
        .unwrap();
        let mesh = doc.draw_envelope("signal").unwrap();
        assert_eq!(mesh["points"][4]["x"], 120.0);
        assert_eq!(mesh["points"][4]["y"], 85.0);
        apply(
            &mut doc,
            json!({"action":"set_point","id":"signal","index":1,"x":120,"y":18}),
        )
        .unwrap();
        let first = doc.bounds("signal").unwrap();
        assert!((first.y - 18.0).abs() < 0.05);
        let svg = doc.svg().unwrap();
        let png = doc.render_png(None, 1, None).unwrap();
        let stored = serde_json::to_vec(&doc).unwrap();
        let mut restored: Document = serde_json::from_slice(&stored).unwrap();
        apply(&mut restored, json!({"action":"expand","id":"signal"})).unwrap();
        assert_eq!(restored.svg().unwrap(), svg);
        assert_eq!(restored.render_png(None, 1, None).unwrap(), png);
        assert!(!restored.has_draw_envelopes());
        assert!(
            apply(
                &mut doc,
                json!({"action":"set_point","id":"signal","index":1,"x":120,"y":180})
            )
            .is_err()
        );
        assert_eq!(doc.svg().unwrap(), svg);
        apply(&mut doc, json!({"action":"release","id":"signal"})).unwrap();
        assert_eq!(doc.svg().unwrap(), original);
    }
}

#[cfg(test)]
mod pin_tests {
    use super::*;

    fn edit(doc: &mut Document, change: Value) -> Result<(), String> {
        doc.edit(&[json!({"op":"envelope","edit":change})])
    }

    fn specimen() -> Document {
        let mut doc = Document::new(168, 126).unwrap();
        doc.edit(&[
            json!({"op":"create","kind":"rectangle","id":"panel","x":12,"y":24,
                "width":96,"height":72,"fill":"#e5625a"}),
            json!({"op":"envelope","edit":{"action":"create","id":"panel","rows":3,"columns":4}}),
        ])
        .unwrap();
        doc
    }

    #[test]
    fn pins_interpolate_exactly_and_addition_does_not_change_the_warp() {
        let mut doc = specimen();
        let original = doc.svg().unwrap();
        edit(
            &mut doc,
            json!({"action":"add_pin","id":"panel","pin":"hold","u":0.25,"v":0.5}),
        )
        .unwrap();
        edit(
            &mut doc,
            json!({"action":"add_pin","id":"panel","pin":"bend","u":0.625,"v":0.5}),
        )
        .unwrap();
        assert_eq!(doc.svg().unwrap(), original);
        edit(
            &mut doc,
            json!({"action":"move_pin","id":"panel","pin":"bend","x":72,"y":38}),
        )
        .unwrap();
        let bent = doc.svg().unwrap();
        assert_ne!(bent, original);
        let report = doc.draw_envelope("panel").unwrap();
        let held = report["pins"][0]["target"].as_array().unwrap();
        assert_eq!(held.len(), 2);
        // The nominal point comes from evaluating a cubic mesh patch.
        for (coordinate, expected) in held.iter().zip([36.0, 60.0]) {
            let coordinate = coordinate.as_f64().unwrap();
            assert!((coordinate - expected).abs() <= 2.0 * f64::EPSILON * expected);
        }
        assert_eq!(report["pins"][1]["target"], json!([72.0, 38.0]));
        assert_eq!(report["pins"][0]["actual"], report["pins"][0]["target"]);
        assert_eq!(report["pins"][1]["actual"], report["pins"][1]["target"]);

        edit(
            &mut doc,
            json!({"action":"add_pin","id":"panel","pin":"hold-bend","u":0.72,"v":0.66}),
        )
        .unwrap();
        assert_eq!(doc.svg().unwrap(), bent);
        edit(
            &mut doc,
            json!({"action":"remove_pin","id":"panel","pin":"hold-bend"}),
        )
        .unwrap();
        assert_eq!(doc.svg().unwrap(), bent);

        doc.edit(&[json!({"op":"transform","id":"panel","matrix":[0.84,0.13,-0.12,0.93,16,7]})])
            .unwrap();
        let transformed = doc.svg().unwrap();
        let pixels = doc.render_png(None, 1, None).unwrap();
        let serialized = serde_json::to_vec(&doc).unwrap();
        let mut reopened: Document = serde_json::from_slice(&serialized).unwrap();
        let reloaded = reopened.draw_envelope("panel").unwrap();
        assert_eq!(reloaded["pins"], report["pins"]);
        assert_eq!(reopened.svg().unwrap(), transformed);
        edit(&mut reopened, json!({"action":"expand","id":"panel"})).unwrap();
        assert_eq!(reopened.svg().unwrap(), transformed);
        assert_eq!(reopened.render_png(None, 1, None).unwrap(), pixels);
    }

    #[test]
    fn folded_and_conflicting_pin_edits_leave_previous_geometry_intact() {
        let mut doc = specimen();
        edit(
            &mut doc,
            json!({"action":"add_pin","id":"panel","pin":"hold","u":0.25,"v":0.5}),
        )
        .unwrap();
        let original = serde_json::to_vec(&doc).unwrap();
        for (change, message) in [
            (
                json!({"action":"add_pin","id":"panel","pin":"edge","u":0,"v":0.5}),
                "interior",
            ),
            (
                json!({"action":"add_pin","id":"panel","pin":"hold","u":0.85,"v":0.5}),
                "Duplicate",
            ),
            (
                json!({"action":"add_pin","id":"panel","pin":"nearby","u":0.26,"v":0.51}),
                "too close",
            ),
            (
                json!({"action":"move_pin","id":"panel","pin":"hold","x":36,"y":-1000}),
                "folds",
            ),
        ] {
            let error = edit(&mut doc, change).unwrap_err();
            assert!(error.contains(message), "{error}");
            assert_eq!(serde_json::to_vec(&doc).unwrap(), original);
        }
    }
}
