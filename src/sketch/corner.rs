use super::{
    Entity, Geometry, MAX_ENTITIES, MIN_LENGTH_MM, Measure, Position, Sketch, arc::CircularArc,
    checked_id, positive, solve::ResolvedGeometry,
};
use crate::{Document, ProjectError, ProjectFile};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

type Point = [f64; 2];

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SketchCornerTreatment {
    Fillet {
        radius: f64,
    },
    Chamfer {
        first_distance: f64,
        second_distance: f64,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SketchCornerRequest {
    pub first: String,
    pub second: String,
    pub id: String,
    pub treatment: SketchCornerTreatment,
}

#[derive(Debug, Serialize)]
struct TrimmedLine {
    id: String,
    from: Point,
    to: Point,
}

#[derive(Debug, Serialize)]
pub(crate) struct SketchCornerPlan<'a> {
    first: TrimmedLine,
    second: TrimmedLine,
    corner_mm: Point,
    contacts_mm: [Point; 2],
    connector: ResolvedGeometry,
    id: String,
    layer: &'a str,
}

impl ProjectFile {
    pub fn preview_sketch_corner(
        &self,
        revision: u64,
        request: &SketchCornerRequest,
    ) -> Result<serde_json::Value, ProjectError> {
        let before = self.read()?;
        if before.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: before.revision,
            });
        }
        let (plan, _) = before
            .document
            .plan_sketch_corner(request)
            .map_err(ProjectError::InvalidEdit)?;
        Ok(serde_json::json!({"revision":revision,"plan":plan}))
    }
}

impl Document {
    pub(crate) fn plan_sketch_corner<'a>(
        &'a self,
        request: &SketchCornerRequest,
    ) -> Result<(SketchCornerPlan<'a>, Self), String> {
        let sketch = self.sketch.as_ref().ok_or("Create a Sculpt sketch first")?;
        let (plan, edited) = sketch.plan_corner(request)?;
        let mut candidate = self.clone();
        candidate.sketch = Some(Arc::new(edited));
        self.validate_sketch_edit(&candidate)?;
        Ok((plan, candidate))
    }
}

#[derive(Clone, Copy)]
struct Leg<'a> {
    entity: &'a Entity,
    points: [Point; 2],
}

impl<'a> Leg<'a> {
    fn new(sketch: &'a Sketch, id: &str) -> Result<Self, String> {
        let entity = sketch
            .entities
            .iter()
            .find(|entity| entity.id == id)
            .ok_or_else(|| format!("Unknown sketch entity {id:?}"))?;
        let layer = sketch.layer(&entity.layer)?;
        if layer.locked || !layer.visible {
            return Err(format!(
                "Sketch layer {:?} must be visible and unlocked",
                layer.id
            ));
        }
        let Geometry::Line { from, to } = &entity.geometry else {
            return Err(format!(
                "Corner treatments require straight lines. {id:?} is not a line"
            ));
        };
        let literal = |position: &Position| match position {
            Position::XY([Measure::Literal(x), Measure::Literal(y)]) => Ok([*x, *y]),
            _ => Err(format!(
                "Line {id:?} uses a snapped or dimension-driven endpoint"
            )),
        };
        Ok(Self {
            entity,
            points: [literal(from)?, literal(to)?],
        })
    }

    fn trimmed(self, endpoint: usize, contact: Point) -> TrimmedLine {
        let mut points = self.points;
        points[endpoint] = contact;
        TrimmedLine {
            id: self.entity.id.clone(),
            from: points[0],
            to: points[1],
        }
    }
}

impl Sketch {
    fn plan_corner<'a>(
        &'a self,
        request: &SketchCornerRequest,
    ) -> Result<(SketchCornerPlan<'a>, Self), String> {
        if request.first == request.second {
            return Err("Choose two different lines".into());
        }
        checked_id(&request.id)?;
        if self.entities.len() >= MAX_ENTITIES {
            return Err(format!("Sketch supports at most {MAX_ENTITIES} entities"));
        }
        if self.entities.iter().any(|entity| entity.id == request.id) {
            return Err(format!("Sketch entity {:?} already exists", request.id));
        }
        if self.parallel_constraints.iter().any(|constraint| {
            constraint.follower == request.first || constraint.follower == request.second
        }) {
            return Err("Remove the parallel constraint before treating this corner".into());
        }
        let a = Leg::new(self, &request.first)?;
        let b = Leg::new(self, &request.second)?;
        let references =
            |position: &Position| position.references_either([&request.first, &request.second]);
        if self.entities.iter().any(|entity| match &entity.geometry {
            Geometry::Line { from, to } => references(from) || references(to),
            Geometry::Rectangle { origin, .. } => references(origin),
            Geometry::Circle { center, .. } | Geometry::Arc { center, .. } => references(center),
        }) || self
            .details
            .references_corner_lines([&request.first, &request.second])
        {
            return Err(
                "Resolve dependent snaps, measurements or blocks before treating this corner"
                    .into(),
            );
        }
        let common = [(0, 0), (0, 1), (1, 0), (1, 1)]
            .into_iter()
            .find(|&(i, j)| a.points[i] == b.points[j])
            .ok_or("The lines must share an endpoint")?;
        let origin = a.points[common.0];
        let [u, v] = [
            difference(a.points[1 - common.0], origin),
            difference(b.points[1 - common.1], origin),
        ];
        let lengths = [u[0].hypot(u[1]), v[0].hypot(v[1])];
        let u = u.map(|value| value / lengths[0]);
        let v = v.map(|value| value / lengths[1]);
        let cross = u[0] * v[1] - u[1] * v[0];
        if cross.abs() < 1e-8 {
            return Err("Collinear or nearly collinear lines cannot form a corner".into());
        }
        let theta = cross.abs().atan2(u[0] * v[0] + u[1] * v[1]);
        let scale = self.unit.mm();
        let (distances, radius) = match request.treatment {
            SketchCornerTreatment::Fillet { radius } => {
                let radius = positive(radius * scale)?;
                ([radius / (theta / 2.0).tan(); 2], Some(radius))
            }
            SketchCornerTreatment::Chamfer {
                first_distance,
                second_distance,
            } => (
                [
                    positive(first_distance * scale)?,
                    positive(second_distance * scale)?,
                ],
                None,
            ),
        };
        if distances
            .into_iter()
            .zip(lengths)
            .any(|(distance, length)| distance < MIN_LENGTH_MM || length - distance < MIN_LENGTH_MM)
        {
            return Err("Corner treatment must leave a nonzero segment on both lines".into());
        }
        let contacts = [
            offset(origin, u, distances[0]),
            offset(origin, v, distances[1]),
        ];
        let connector = if let Some(radius) = radius {
            let normal = [-u[1] * cross.signum(), u[0] * cross.signum()];
            let center = offset(contacts[0], normal, radius);
            let start = if cross > 0.0 {
                contacts[1]
            } else {
                contacts[0]
            };
            let heading = difference(start, center);
            ResolvedGeometry::Arc {
                arc: CircularArc::new(
                    center,
                    radius,
                    heading[1].atan2(heading[0]).to_degrees(),
                    180.0 - theta.to_degrees(),
                )?,
            }
        } else {
            ResolvedGeometry::Line {
                from: contacts[0],
                to: contacts[1],
            }
        };
        let plan = SketchCornerPlan {
            first: a.trimmed(common.0, contacts[0]),
            second: b.trimmed(common.1, contacts[1]),
            corner_mm: origin,
            contacts_mm: contacts,
            connector,
            id: request.id.clone(),
            layer: &a.entity.layer,
        };
        let mut edited = self.clone();
        for trim in [&plan.first, &plan.second] {
            let line = edited
                .entities
                .iter_mut()
                .find(|entity| entity.id == trim.id)
                .expect("the corner planner checked both lines");
            line.geometry = line_geometry(trim.from, trim.to);
        }
        edited.entities.push(Entity {
            id: request.id.clone(),
            layer: plan.layer.into(),
            geometry: match connector {
                ResolvedGeometry::Line { from, to } => line_geometry(from, to),
                ResolvedGeometry::Arc { arc } => Geometry::Arc {
                    center: literal(arc.center),
                    radius: Measure::Literal(arc.radius),
                    start_angle: arc.start_angle,
                    sweep_angle: arc.sweep_angle,
                },
                _ => unreachable!("corner connector is a straight line or circular arc"),
            },
        });
        edited.solved.take();
        edited.detail_scene.take();
        Ok((plan, edited))
    }
}

impl Position {
    pub(in crate::sketch) fn references_either(&self, ids: [&str; 2]) -> bool {
        matches!(self, Position::Snap(reference) if ids.contains(&reference.entity.as_str()))
    }
}

fn difference(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn offset(origin: Point, direction: Point, length: f64) -> Point {
    [
        origin[0] + length * direction[0],
        origin[1] + length * direction[1],
    ]
}

fn literal(point: Point) -> Position {
    Position::XY(point.map(Measure::Literal))
}

fn line_geometry(from: Point, to: Point) -> Geometry {
    Geometry::Line {
        from: literal(from),
        to: literal(to),
    }
}
