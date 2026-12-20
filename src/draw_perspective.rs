use std::{collections::BTreeMap, fmt::Write};

use serde::{Deserialize, Serialize};

use crate::{Document, Layer, ProjectError, ProjectFile, Shape, path::PathData};

pub const MAX_PERSPECTIVE_PATH_COMMANDS: usize = 1024;
const MAX_ATTACHMENTS: usize = 256;
const MAX_COORDINATE: f64 = 65_536.0;
const EPSILON: f64 = 1e-6;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DrawPlane {
    #[default]
    Left,
    Right,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DrawPerspectiveGrid {
    pub origin: [f64; 2],
    pub horizon: f64,
    pub left_vp: f64,
    pub right_vp: f64,
    pub cell: f64,
    pub visible: bool,
    pub plane: DrawPlane,
}

impl DrawPerspectiveGrid {
    fn normal(doc: &Document) -> Result<Self, String> {
        let boards = doc.artboards();
        let board = &boards[0];
        let center = board.x + board.width * 0.5;
        let grid = Self {
            origin: [center, board.y + board.height * 0.78],
            horizon: board.y + board.height * 0.42,
            left_vp: center - board.width * 0.48,
            right_vp: center + board.width * 0.48,
            cell: (board.height * 0.05).max(1.0),
            visible: true,
            plane: DrawPlane::Left,
        };
        grid.validate()?;
        Ok(grid)
    }

    fn validate(&self) -> Result<(), String> {
        if ![
            self.origin[0],
            self.origin[1],
            self.horizon,
            self.left_vp,
            self.right_vp,
        ]
        .into_iter()
        .all(valid_coordinate)
        {
            return Err(format!(
                "Grid coordinates must be within ±{MAX_COORDINATE} pixels"
            ));
        }
        if !(1.0..=10000.0).contains(&self.cell)
            || self.origin[0] - self.left_vp < 1.0
            || self.right_vp - self.origin[0] < 1.0
            || self.origin[1] - self.horizon < 1.0
        {
            return Err("Grid requires separated vanishing points on opposite sides of the origin, a horizon above the origin, and a cell of 1–10000 pixels".into());
        }
        Ok(())
    }

    fn attachment(&self, plane: DrawPlane) -> PerspectiveAttachment {
        let vanishing_x = match plane {
            DrawPlane::Left => self.left_vp,
            DrawPlane::Right => self.right_vp,
        };
        PerspectiveAttachment {
            plane,
            vanishing_x,
            horizon: self.horizon,
            origin_x: self.origin[0],
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PerspectiveAttachment {
    plane: DrawPlane,
    vanishing_x: f64,
    horizon: f64,
    origin_x: f64,
}

impl PerspectiveAttachment {
    fn validate(self) -> Result<(), String> {
        if ![self.vanishing_x, self.horizon, self.origin_x]
            .into_iter()
            .all(valid_coordinate)
            || match self.plane {
                DrawPlane::Left => self.origin_x - self.vanishing_x < 1.0,
                DrawPlane::Right => self.vanishing_x - self.origin_x < 1.0,
            }
        {
            return Err("Invalid saved perspective plane calibration".into());
        }
        Ok(())
    }

    fn plane_point(self, [x, y]: [f64; 2]) -> Result<[f64; 2], String> {
        let divisor = self.vanishing_x - x;
        if ![x, y].into_iter().all(valid_coordinate)
            || divisor.abs() < EPSILON
            || divisor.signum() != (self.vanishing_x - self.origin_x).signum()
        {
            return Err("Point crosses or touches the plane's vanishing line".into());
        }
        Ok([(x - self.origin_x) / divisor, (y - self.horizon) / divisor])
    }

    fn screen_point(self, [u, v]: [f64; 2]) -> Result<[f64; 2], String> {
        if 1.0 + u < EPSILON {
            return Err("Move would cross the perspective singularity".into());
        }
        let x = (self.origin_x + self.vanishing_x * u) / (1.0 + u);
        let y = self.horizon + (self.vanishing_x - x) * v;
        if ![x, y].into_iter().all(valid_coordinate) {
            return Err("Projected path exceeds the supported pixel coordinates".into());
        }
        Ok([x, y])
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DrawPerspective {
    grid: DrawPerspectiveGrid,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    attachments: BTreeMap<String, PerspectiveAttachment>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum DrawPerspectiveEdit {
    Normal,
    Grid {
        grid: DrawPerspectiveGrid,
    },
    Attach {
        id: String,
        #[serde(default)]
        plane: Option<DrawPlane>,
    },
    Move {
        id: String,
        from: [f64; 2],
        to: [f64; 2],
    },
    Release {
        id: String,
    },
}

#[derive(Debug, Serialize)]
pub struct DrawProjection {
    pub id: String,
    pub plane: DrawPlane,
    pub bounds: [f64; 4],
    pub points: Vec<[f64; 2]>,
    pub path: String,
}

impl ProjectFile {
    pub fn preview_draw_perspective(
        &self,
        revision: u64,
        edit: &DrawPerspectiveEdit,
    ) -> Result<DrawProjection, ProjectError> {
        let snapshot = self.read()?;
        if snapshot.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        snapshot
            .document
            .draw_projection(edit)
            .map(|(projection, _)| projection)
            .map_err(ProjectError::InvalidEdit)
    }
}

impl Document {
    pub(crate) fn edit_draw_perspective(
        &mut self,
        edit: &DrawPerspectiveEdit,
    ) -> Result<(), String> {
        match edit {
            DrawPerspectiveEdit::Normal => {
                self.set_draw_grid(DrawPerspectiveGrid::normal(self)?)?
            }
            DrawPerspectiveEdit::Grid { grid } => self.set_draw_grid(grid.clone())?,
            DrawPerspectiveEdit::Release { id } => {
                self.unlocked_index(id)?;
                self.draw_perspective
                    .as_mut()
                    .and_then(|state| state.attachments.remove(id))
                    .ok_or("This layer has no perspective attachment")?;
            }
            DrawPerspectiveEdit::Attach { .. } | DrawPerspectiveEdit::Move { .. } => {
                let (projection, attachment) = self.draw_projection(edit)?;
                let index = self.unlocked_index(&projection.id)?;
                let [x, y, width, height] = projection.bounds;
                let layer = &mut self.layers[index];
                layer.x = x;
                layer.y = y;
                layer.width = width;
                layer.height = height;
                layer.view_width = Some(width);
                layer.view_height = Some(height);
                layer.d = Some(PathData::try_from(projection.path)?);
                self.draw_perspective
                    .as_mut()
                    .expect("projection required a grid")
                    .attachments
                    .insert(projection.id, attachment);
            }
        }
        self.validate()
    }

    fn set_draw_grid(&mut self, grid: DrawPerspectiveGrid) -> Result<(), String> {
        grid.validate()?;
        if let Some(state) = self.draw_perspective.as_mut() {
            state.grid = grid;
        } else {
            self.draw_perspective = Some(DrawPerspective {
                grid,
                attachments: BTreeMap::new(),
            });
        }
        Ok(())
    }

    fn draw_projection(
        &self,
        edit: &DrawPerspectiveEdit,
    ) -> Result<(DrawProjection, PerspectiveAttachment), String> {
        let state = self
            .draw_perspective
            .as_ref()
            .ok_or("Set a Draw perspective grid first")?;
        let (id, attachment, movement) = match edit {
            DrawPerspectiveEdit::Attach { id, plane } => {
                if state.attachments.contains_key(id) {
                    return Err("Release this path before projecting it again".into());
                }
                if state.attachments.len() >= MAX_ATTACHMENTS {
                    return Err("Perspective attachment budget exceeded".into());
                }
                (
                    id,
                    state.grid.attachment(plane.unwrap_or(state.grid.plane)),
                    None,
                )
            }
            DrawPerspectiveEdit::Move { id, from, to } => {
                let attachment = *state
                    .attachments
                    .get(id)
                    .ok_or("Attach this path before moving it in perspective")?;
                let [u0, v0] = attachment.plane_point(*from)?;
                let [u1, v1] = attachment.plane_point(*to)?;
                (id, attachment, Some([u1 - u0, v1 - v0]))
            }
            _ => return Err("Preview accepts only attach or move".into()),
        };
        self.require_root_layer(id, "project")?;
        let layer = &self.layers[self.unlocked_index(id)?];
        let (commands, points) = source_path(layer)?;
        let bounds = path_bounds(&points)?;
        let projected = points
            .into_iter()
            .map(|point| {
                if let Some([du, dv]) = movement {
                    let [u, v] = attachment.plane_point(point)?;
                    attachment.screen_point([u + du, v + dv])
                } else {
                    attach_point(attachment, bounds, point)
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        let bounds = path_bounds(&projected)?;
        let mut points_iter = projected.iter();
        let mut path = String::new();
        for command in commands {
            if !path.is_empty() {
                path.push(' ');
            }
            path.push(char::from(command));
            if command != b'Z' {
                let [x, y] = points_iter.next().expect("one point per path command");
                write!(&mut path, " {} {}", x - bounds[0], y - bounds[1]).unwrap();
            }
        }
        Ok((
            DrawProjection {
                id: id.clone(),
                plane: attachment.plane,
                bounds,
                points: projected,
                path,
            },
            attachment,
        ))
    }

    pub(crate) fn validate_draw_perspective(&self) -> Result<(), String> {
        let Some(state) = &self.draw_perspective else {
            return Ok(());
        };
        state.grid.validate()?;
        if state.attachments.len() > MAX_ATTACHMENTS {
            return Err("Perspective attachment budget exceeded".into());
        }
        for (id, attachment) in &state.attachments {
            attachment.validate()?;
            if !matches!(self.layers[self.layer_index(id)?].kind, Shape::Path) {
                return Err(format!(
                    "Perspective attachment {id:?} must refer to a vector path"
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn has_draw_attachment(&self, id: &str) -> bool {
        self.draw_perspective
            .as_ref()
            .is_some_and(|state| state.attachments.contains_key(id))
    }

    pub(crate) fn remove_draw_attachment(&mut self, id: &str) {
        if let Some(state) = self.draw_perspective.as_mut() {
            state.attachments.remove(id);
        }
    }
}

fn valid_coordinate(value: f64) -> bool {
    (-MAX_COORDINATE..=MAX_COORDINATE).contains(&value)
}

fn source_path(layer: &Layer) -> Result<(Vec<u8>, Vec<[f64; 2]>), String> {
    if !matches!(layer.kind, Shape::Path)
        || layer.transform.is_some()
        || layer.typography.is_some()
        || layer.instance.is_some()
        || layer.gradient.is_some()
        || layer.pattern.is_some()
        || !layer.effects.is_empty()
        || !layer.keyframes.is_empty()
        || layer.span.is_some()
        || layer.guide
        || layer.view_width != Some(layer.width)
        || layer.view_height != Some(layer.height)
    {
        return Err("Perspective requires an untransformed straight path with ordinary fill and stroke, native path scale, and no text, live effects or animation".into());
    }
    let data = layer
        .d
        .as_ref()
        .ok_or("Perspective requires a vector path")?;
    let segments = data
        .bounded_segments(MAX_PERSPECTIVE_PATH_COMMANDS)
        .map_err(|error| format!("Cannot project path: {error}"))?;
    let mut commands = Vec::new();
    let mut points = Vec::new();
    for segment in segments {
        commands.push(segment.command);
        match segment.command {
            b'M' | b'L' => points.push([
                layer.x + segment.coordinates[0].value,
                layer.y + segment.coordinates[1].value,
            ]),
            b'Z' => {}
            _ => return Err("Perspective does not support curved path segments".into()),
        }
    }
    Ok((commands, points))
}

fn path_bounds(points: &[[f64; 2]]) -> Result<[f64; 4], String> {
    let mut min = [f64::INFINITY; 2];
    let mut max = [f64::NEG_INFINITY; 2];
    for [x, y] in points.iter().copied() {
        if !valid_coordinate(x) || !valid_coordinate(y) {
            return Err("Path points exceed the supported perspective coordinates".into());
        }
        min = [min[0].min(x), min[1].min(y)];
        max = [max[0].max(x), max[1].max(y)];
    }
    let width = max[0] - min[0];
    let height = max[1] - min[1];
    if width < 1.0 || height < 1.0 {
        return Err("Perspective path needs width and height of at least one pixel".into());
    }
    Ok([min[0], min[1], width, height])
}

fn attach_point(
    plane: PerspectiveAttachment,
    [left, top, width, height]: [f64; 4],
    [x, y]: [f64; 2],
) -> Result<[f64; 2], String> {
    let right = left + width;
    let [_, top_v] = plane.plane_point([left, top])?;
    let [_, bottom_v] = plane.plane_point([right, top + height])?;
    let from_vp = plane.vanishing_x - left;
    let to_vp = plane.vanishing_x - right;
    if (bottom_v - top_v) * from_vp < EPSILON {
        return Err("The two anchor rays would invert or collapse this path".into());
    }
    let u = (x - left) / width;
    let v = (y - top) / height;
    let weight = from_vp / to_vp;
    let px = (left * (1.0 - u) + right * weight * u) / (1.0 - u + weight * u);
    let py = plane.horizon + (plane.vanishing_x - px) * (top_v * (1.0 - v) + bottom_v * v);
    if !valid_coordinate(px) || !valid_coordinate(py) {
        return Err("Projected path exceeds the supported pixel coordinates".into());
    }
    Ok([px, py])
}
