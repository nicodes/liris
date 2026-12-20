use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{
    Entity, Geometry, MAX_ENTITIES, MIN_LENGTH_MM, Measure, Position, Sketch, arc::CircularArc,
    checked_id, coordinate, positive, solve::ResolvedGeometry,
};
use crate::{Document, ProjectError, ProjectFile};

type Point = [f64; 2];

/// Copies a source primitive to a fixed offset on the side containing a point.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SketchOffsetRequest {
    pub source: String,
    pub id: String,
    pub distance: f64,
    pub side: Point,
    pub layer: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct SketchOffsetPlan<'a> {
    source: &'a str,
    source_geometry: ResolvedGeometry,
    id: &'a str,
    layer: &'a str,
    geometry: ResolvedGeometry,
    side_mm: Point,
    distance_mm: f64,
    association: &'static str,
}

impl ProjectFile {
    /// Plans an offset against a specific revision without writing to disk.
    pub fn preview_sketch_offset(
        &self,
        revision: u64,
        request: &SketchOffsetRequest,
    ) -> Result<serde_json::Value, ProjectError> {
        let before = self.read()?;
        if before.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: before.revision,
            });
        }
        let (plan, _) = before
            .document
            .plan_sketch_offset(request)
            .map_err(ProjectError::InvalidEdit)?;
        Ok(serde_json::json!({"revision":revision,"plan":plan}))
    }
}

impl Document {
    pub(crate) fn plan_sketch_offset<'a>(
        &'a self,
        request: &'a SketchOffsetRequest,
    ) -> Result<(SketchOffsetPlan<'a>, Self), String> {
        let sketch = self.sketch.as_ref().ok_or("Create a Sculpt sketch first")?;
        let (plan, edited) = sketch.plan_offset(request)?;
        let mut candidate = self.clone();
        candidate.sketch = Some(Arc::new(edited));
        self.validate_sketch_edit(&candidate)?;
        Ok((plan, candidate))
    }
}

impl Sketch {
    fn plan_offset<'a>(
        &'a self,
        request: &'a SketchOffsetRequest,
    ) -> Result<(SketchOffsetPlan<'a>, Self), String> {
        checked_id(&request.id)?;
        if self.entities.len() >= MAX_ENTITIES {
            return Err(format!("Sketch supports at most {MAX_ENTITIES} entities"));
        }
        if self.entities.iter().any(|entity| entity.id == request.id) {
            return Err(format!("Sketch entity {:?} already exists", request.id));
        }
        let source = self
            .resolve()?
            .iter()
            .find(|entity| entity.id == request.source)
            .ok_or_else(|| format!("Unknown sketch entity {:?}", request.source))?;
        let layer = self.layer(request.layer.as_deref().unwrap_or(&source.layer))?;
        for candidate in [self.layer(&source.layer)?, layer] {
            if candidate.locked || !candidate.visible {
                return Err(format!(
                    "Sketch layer {:?} must be visible and unlocked",
                    candidate.id
                ));
            }
        }
        let scale = self.unit.mm();
        let distance_mm = positive(request.distance * scale)?;
        let [x, y] = request.side;
        let side_mm = [coordinate(x * scale)?, coordinate(y * scale)?];
        let geometry = offset_geometry(source.geometry, side_mm, distance_mm)?;
        let plan = SketchOffsetPlan {
            source: &source.id,
            source_geometry: source.geometry,
            id: &request.id,
            layer: &layer.id,
            geometry,
            side_mm,
            distance_mm,
            association: "independent",
        };
        let mut edited = self.clone();
        edited.entities.push(Entity {
            id: request.id.clone(),
            layer: layer.id.clone(),
            geometry: literal_geometry(geometry),
        });
        edited.solved.take();
        edited.detail_scene.take();
        Ok((plan, edited))
    }
}

fn offset_geometry(
    geometry: ResolvedGeometry,
    [x, y]: Point,
    distance: f64,
) -> Result<ResolvedGeometry, String> {
    use ResolvedGeometry::*;
    Ok(match geometry {
        Line { from, to } => {
            let [dx, dy] = [to[0] - from[0], to[1] - from[1]];
            let length = dx.hypot(dy);
            let normal = [-dy / length, dx / length];
            let side = (x - from[0]) * normal[0] + (y - from[1]) * normal[1];
            let shift = offset_side(side, distance)?;
            let translate = |p: Point| [p[0] + normal[0] * shift, p[1] + normal[1] * shift];
            Line {
                from: translate(from),
                to: translate(to),
            }
        }
        Circle { center, radius } => Circle {
            center,
            radius: offset_radius(center, radius, [x, y], distance)?,
        },
        Arc { arc } => Arc {
            arc: CircularArc::new(
                arc.center,
                offset_radius(arc.center, arc.radius, [x, y], distance)?,
                arc.start_angle,
                arc.sweep_angle,
            )?,
        },
        Rectangle {
            origin: [left, bottom],
            width,
            height,
        } => {
            let side = (left - x)
                .max(x - (left + width))
                .max(bottom - y)
                .max(y - (bottom + height));
            let shift = offset_side(side, distance)?;
            Rectangle {
                origin: [left - shift, bottom - shift],
                width: positive(width + 2.0 * shift)
                    .map_err(|_| "Offset rectangle width collapses or exceeds the size limit")?,
                height: positive(height + 2.0 * shift)
                    .map_err(|_| "Offset rectangle height collapses or exceeds the size limit")?,
            }
        }
    })
}

fn offset_side(side: f64, distance: f64) -> Result<f64, String> {
    if side.abs() <= MIN_LENGTH_MM {
        return Err("Choose a side point away from the source boundary".into());
    }
    Ok(distance.copysign(side))
}

fn offset_radius(center: Point, radius: f64, [x, y]: Point, distance: f64) -> Result<f64, String> {
    let side = (x - center[0]).hypot(y - center[1]) - radius;
    positive(radius + offset_side(side, distance)?)
        .map_err(|_| "Offset radius collapses or exceeds the size limit".into())
}

fn literal_geometry(geometry: ResolvedGeometry) -> Geometry {
    use Measure::Literal;
    let position = |p: Point| Position::XY(p.map(Literal));
    match geometry {
        ResolvedGeometry::Line { from, to } => Geometry::Line {
            from: position(from),
            to: position(to),
        },
        ResolvedGeometry::Circle { center, radius } => Geometry::Circle {
            center: position(center),
            radius: Literal(radius),
        },
        ResolvedGeometry::Arc { arc } => Geometry::Arc {
            center: position(arc.center),
            radius: Literal(arc.radius),
            start_angle: arc.start_angle,
            sweep_angle: arc.sweep_angle,
        },
        ResolvedGeometry::Rectangle {
            origin,
            width,
            height,
        } => Geometry::Rectangle {
            origin: position(origin),
            width: Literal(width),
            height: Literal(height),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offset_rejects_boundary_picks_and_inward_collapse() {
        let line = ResolvedGeometry::Line {
            from: [0.0, 0.0],
            to: [20.0, 0.0],
        };
        assert!(offset_geometry(line, [40.0, 0.0], 2.0).is_err());
        assert_eq!(
            offset_geometry(line, [40.0, -3.0], 2.0).unwrap(),
            ResolvedGeometry::Line {
                from: [0.0, -2.0],
                to: [20.0, -2.0],
            }
        );
        let rectangle = ResolvedGeometry::Rectangle {
            origin: [2.0, 3.0],
            width: 8.0,
            height: 4.0,
        };
        assert!(offset_geometry(rectangle, [3.0, 4.0], 2.0).is_err());
        assert!(offset_geometry(rectangle, [10.0, 4.0], 1.0).is_err());
        assert_eq!(
            offset_geometry(rectangle, [10.0, 8.0], 1.0).unwrap(),
            ResolvedGeometry::Rectangle {
                origin: [1.0, 2.0],
                width: 10.0,
                height: 6.0,
            }
        );
    }
}
