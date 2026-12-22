use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Document, Entity, Geometry, MAX_ENTITIES, MIN_LENGTH_MM, Measure, Position, Sketch,
    arc::CircularArc, checked_id, coordinate, positive,
};

type Point = [f64; 2];
const MIN_SINE: f64 = 1e-8;
const MIN_SWEEP_DEGREES: f64 = 1e-9;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Direction {
    #[default]
    Counterclockwise,
    Clockwise,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Side {
    Left,
    Right,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Construction {
    ThreePoints {
        start: Point,
        through: Point,
        end: Point,
    },
    EndRadius {
        start: Point,
        end: Point,
        radius: f64,
        center_side: Side,
        #[serde(default)]
        direction: Direction,
    },
    CenterEndpoints {
        center: Point,
        start: Point,
        end: Point,
        #[serde(default)]
        direction: Direction,
    },
    CenterAngles {
        center: Point,
        radius: f64,
        start_angle: f64,
        sweep: f64,
    },
    CenterSweep {
        center: Point,
        start: Point,
        sweep: f64,
    },
    CenterChord {
        center: Point,
        start: Point,
        chord: f64,
        #[serde(default)]
        direction: Direction,
    },
    EndsSweep {
        start: Point,
        end: Point,
        sweep: f64,
    },
    EndsTangent {
        start: Point,
        end: Point,
        tangent: f64,
    },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SketchArcRequest {
    id: String,
    layer: String,
    construction: Construction,
}

fn difference(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn length(v: Point) -> f64 {
    v[0].hypot(v[1])
}

fn separation(v: Point) -> Result<f64, String> {
    let distance = length(v);
    if !distance.is_finite() || distance < MIN_LENGTH_MM {
        return Err(
            "Arc construction points must be distinct and at least 0.000001 mm apart".into(),
        );
    }
    Ok(distance)
}

fn angle(v: Point) -> f64 {
    v[1].atan2(v[0]).to_degrees().rem_euclid(360.0)
}

fn add_scaled(p: Point, v: Point, scale: f64) -> Point {
    [p[0] + scale * v[0], p[1] + scale * v[1]]
}

fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn signed_arc(
    center: Point,
    radius: f64,
    start: f64,
    sweep: f64,
) -> Result<(CircularArc, Direction), String> {
    if !start.is_finite() || !(MIN_SWEEP_DEGREES..360.0).contains(&sweep.abs()) {
        return Err(
            "Arc signed sweep magnitude must be at least 0.000000001 and less than 360 degrees"
                .into(),
        );
    }
    let start = start.rem_euclid(360.0);
    let (arc, direction) = if sweep.is_sign_negative() {
        (
            CircularArc::new(center, radius, start + sweep, -sweep)?,
            Direction::Clockwise,
        )
    } else {
        (
            CircularArc::new(center, radius, start, sweep)?,
            Direction::Counterclockwise,
        )
    };
    // DXF stores two canonical angles and reconstructs the positive sweep on import.
    let exchanged_sweep = (arc.end_angle() - arc.start_angle).rem_euclid(360.0);
    if !(MIN_SWEEP_DEGREES..=360.0 - MIN_SWEEP_DEGREES).contains(&exchanged_sweep) {
        return Err(
            "Arc sweep is too close to zero or a full turn after angle normalization".into(),
        );
    }
    let [start, end] = arc.endpoints();
    separation(difference(end, start))?;
    Ok((arc, direction))
}

fn through_ends(
    center: Point,
    radius: f64,
    start: Point,
    end: Point,
    direction: Direction,
) -> Result<(CircularArc, Direction), String> {
    separation(difference(end, start))?;
    let from = angle(difference(start, center));
    let to = angle(difference(end, center));
    let sweep = match direction {
        Direction::Counterclockwise => (to - from).rem_euclid(360.0),
        Direction::Clockwise => -(from - to).rem_euclid(360.0),
    };
    signed_arc(center, radius, from, sweep)
}

impl Construction {
    fn solve(&self, unit: f64) -> Result<(CircularArc, Direction), String> {
        let point = |[x, y]: Point| Ok::<_, String>([coordinate(x * unit)?, coordinate(y * unit)?]);
        let distance = |value| positive(value * unit);
        match *self {
            Self::ThreePoints {
                start,
                through,
                end,
            } => {
                let (start, through, end) = (point(start)?, point(through)?, point(end)?);
                let (a, b) = (difference(through, start), difference(end, start));
                let (a_len, b_len) = (separation(a)?, separation(b)?);
                separation(difference(end, through))?;
                let determinant = cross(a, b);
                if determinant.abs() <= MIN_SINE * a_len * b_len {
                    return Err("Arc construction points are collinear or nearly collinear".into());
                }
                let scale = 0.5 / determinant;
                let center = [
                    start[0] + scale * (a_len * a_len * b[1] - b_len * b_len * a[1]),
                    start[1] + scale * (a[0] * b_len * b_len - b[0] * a_len * a_len),
                ];
                let direction = if determinant > 0.0 {
                    Direction::Counterclockwise
                } else {
                    Direction::Clockwise
                };
                through_ends(
                    center,
                    length(difference(start, center)),
                    start,
                    end,
                    direction,
                )
            }
            Self::EndRadius {
                start,
                end,
                radius,
                center_side,
                direction,
            } => {
                let (start, end, radius) = (point(start)?, point(end)?, distance(radius)?);
                let v = difference(end, start);
                let chord = separation(v)?;
                let half = chord / 2.0;
                if radius < half {
                    return Err("Arc radius must be at least half the endpoint distance".into());
                }
                let offset = ((radius - half) * (radius + half)).sqrt();
                let sign = match center_side {
                    Side::Left => 1.0,
                    Side::Right => -1.0,
                };
                let center = add_scaled(
                    add_scaled(start, v, 0.5),
                    [-v[1], v[0]],
                    sign * offset / chord,
                );
                through_ends(center, radius, start, end, direction)
            }
            Self::CenterEndpoints {
                center,
                start,
                end,
                direction,
            } => {
                let (center, start, end) = (point(center)?, point(start)?, point(end)?);
                let radius = positive(length(difference(start, center)))?;
                let end_radius = positive(length(difference(end, center)))?;
                if (radius - end_radius).abs() > (radius * 1e-10).max(1e-9) {
                    return Err("Both arc endpoints must be equally distant from the center".into());
                }
                through_ends(center, radius, start, end, direction)
            }
            Self::CenterAngles {
                center,
                radius,
                start_angle,
                sweep,
            } => signed_arc(point(center)?, distance(radius)?, start_angle, sweep),
            Self::CenterSweep {
                center,
                start,
                sweep,
            } => {
                let center = point(center)?;
                let radial = difference(point(start)?, center);
                signed_arc(center, positive(length(radial))?, angle(radial), sweep)
            }
            Self::CenterChord {
                center,
                start,
                chord,
                direction,
            } => {
                let center = point(center)?;
                let radial = difference(point(start)?, center);
                let radius = positive(length(radial))?;
                let ratio = distance(chord)? / (2.0 * radius);
                if ratio > 1.0 {
                    return Err("Arc chord cannot exceed twice the radius".into());
                }
                let sweep = 2.0 * ratio.asin().to_degrees();
                let sweep = match direction {
                    Direction::Counterclockwise => sweep,
                    Direction::Clockwise => -sweep,
                };
                signed_arc(center, radius, angle(radial), sweep)
            }
            Self::EndsSweep { start, end, sweep } => {
                let (start, end) = (point(start)?, point(end)?);
                let v = difference(end, start);
                let chord = separation(v)?;
                let half_angle = (sweep / 2.0).to_radians();
                if !(MIN_SWEEP_DEGREES..360.0).contains(&sweep.abs())
                    || half_angle.sin().abs() < MIN_SINE
                {
                    return Err(
                        "Arc endpoint sweep is degenerate or too close to a full turn".into(),
                    );
                }
                let offset = half_angle.cos() / (2.0 * half_angle.sin());
                let center = add_scaled(add_scaled(start, v, 0.5), [-v[1], v[0]], offset);
                signed_arc(
                    center,
                    chord / (2.0 * half_angle.sin().abs()),
                    angle(difference(start, center)),
                    sweep,
                )
            }
            Self::EndsTangent {
                start,
                end,
                tangent,
            } => {
                let (start, end) = (point(start)?, point(end)?);
                let v = difference(end, start);
                let chord = separation(v)?;
                if !tangent.is_finite() {
                    return Err("Arc tangent angle must be finite".into());
                }
                let (sin, cos) = tangent.rem_euclid(360.0).to_radians().sin_cos();
                let normal = [-sin, cos];
                let dot = v[0] * normal[0] + v[1] * normal[1];
                if dot.abs() <= MIN_SINE * chord {
                    return Err("Arc start tangent must not be parallel or nearly parallel to the endpoint chord".into());
                }
                let radius = chord * chord / (2.0 * dot);
                let center = add_scaled(start, normal, radius);
                let direction = if radius > 0.0 {
                    Direction::Counterclockwise
                } else {
                    Direction::Clockwise
                };
                through_ends(center, radius.abs(), start, end, direction)
            }
        }
    }
}

impl Sketch {
    fn construct_arc(
        &self,
        request: &SketchArcRequest,
    ) -> Result<(CircularArc, Direction), String> {
        checked_id(&request.id)?;
        let layer = self.layer(&request.layer)?;
        if layer.locked || !layer.visible {
            return Err("Arc target layer must be visible and unlocked".into());
        }
        if self.entities.len() >= MAX_ENTITIES
            || self.entities.iter().any(|entity| entity.id == request.id)
        {
            return Err("Arc requires an unused entity ID within the sketch entity limit".into());
        }
        request.construction.solve(self.unit.mm())
    }

    pub(super) fn add_constructed_arc(&mut self, request: SketchArcRequest) -> Result<(), String> {
        let (arc, _) = self.construct_arc(&request)?;
        self.entities.push(Entity {
            id: request.id,
            layer: request.layer,
            geometry: Geometry::Arc {
                center: Position::XY(arc.center.map(Measure::Literal)),
                radius: Measure::Literal(arc.radius),
                start_angle: arc.start_angle,
                sweep_angle: arc.sweep_angle,
            },
        });
        Ok(())
    }
}

impl Document {
    pub(crate) fn preview_constructed_arc(
        &self,
        request: &SketchArcRequest,
    ) -> Result<Value, String> {
        let sketch = self.sketch.as_ref().ok_or("Create a Sculpt sketch first")?;
        let (arc, direction) = sketch.construct_arc(request)?;
        let stored_endpoints = arc.endpoints();
        let requested = match direction {
            Direction::Counterclockwise => stored_endpoints,
            Direction::Clockwise => [stored_endpoints[1], stored_endpoints[0]],
        };
        let scale = sketch.unit.mm();
        // Preview validates the candidate through the same entity edit as Apply.
        let mut candidate = self.clone();
        candidate.edit_sketch(super::SketchEdit::ConstructArc {
            request: request.clone(),
        })?;
        self.validate_sketch_edit(&candidate)?;
        Ok(json!({
            "id":request.id,"layer":request.layer,"input_unit":sketch.unit,
            "geometry":{"kind":"arc","arc":arc},"bounds_mm":arc.bounds(),
            "canonical_endpoints_mm":stored_endpoints,
            "direction":direction,"endpoints":requested.map(|p|p.map(|c|c/scale)),
            "center":arc.center.map(|c|c/scale),"radius":arc.radius/scale,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(point: Point, expected: Point) {
        assert!(
            length(difference(point, expected)) < 1e-9,
            "{point:?} != {expected:?}"
        );
    }

    fn construction(form: Value) -> (CircularArc, Direction) {
        serde_json::from_value::<Construction>(form)
            .unwrap()
            .solve(1.0)
            .unwrap()
    }

    #[test]
    fn construction_modes_resolve_analytic_circles_and_canonical_sweeps() {
        let (arc, direction) = construction(
            json!({"kind":"three_points","start":[8,0],"through":[0,-8],"end":[-8,0]}),
        );
        assert!(matches!(direction, Direction::Clockwise));
        // The circumcenter is computed using floating-point chord lengths.
        close(arc.center, [0.0, 0.0]);
        close(arc.endpoints()[0], [-8.0, 0.0]);
        close(arc.endpoints()[1], [8.0, 0.0]);
        close(arc.bounds()[0], [-8.0, -8.0]);
        close(arc.bounds()[1], [8.0, 0.0]);
        let (arc, _) = construction(
            json!({"kind":"end_radius","start":[0,0],"end":[8,0],"radius":5,"center_side":"right"}),
        );
        close(arc.center, [4.0, -3.0]);
        assert!(arc.sweep_angle > 180.0);
        let (arc, _) = construction(
            json!({"kind":"center_endpoints","start":[11,4],"center":[3,4],"end":[3,12]}),
        );
        assert!((arc.sweep_angle - 90.0).abs() < 1e-9);
        let (arc, _) = construction(
            json!({"kind":"center_angles","center":[2,3],"radius":4,"start_angle":-360,"sweep":90}),
        );
        assert_eq!(arc.endpoints(), [[6.0, 3.0], [2.0, 7.0]]);
        let (arc, _) =
            construction(json!({"kind":"center_sweep","center":[0,0],"start":[8,0],"sweep":-80}));
        assert_eq!(arc.start_angle, 280.0);
        let (arc, _) =
            construction(json!({"kind":"center_chord","center":[0,0],"start":[8,0],"chord":8}));
        assert!((arc.sweep_angle - 60.0).abs() < 1e-9);
        let (arc, _) =
            construction(json!({"kind":"ends_sweep","start":[0,0],"end":[8,0],"sweep":280}));
        close(arc.endpoints()[0], [0.0, 0.0]);
        close(arc.endpoints()[1], [8.0, 0.0]);
        let (arc, direction) =
            construction(json!({"kind":"ends_tangent","start":[0,0],"end":[8,0],"tangent":45}));
        assert!(matches!(direction, Direction::Clockwise));
        close(arc.center, [4.0, -4.0]);
        close(arc.endpoints()[0], [8.0, 0.0]);
        close(arc.endpoints()[1], [0.0, 0.0]);
    }

    #[test]
    fn rejects_arcs_that_collapse_after_angle_or_coordinate_normalization() {
        for (center, radius, start, sweep) in [
            ([900000.0, 900000.0], 1e-6, 0.0, 1e-9_f64),
            ([0.0, 0.0], 8.0, 270.0, 359.99999999999994),
            ([0.0, 0.0], 8.0, 270.0, -359.99999999999994),
            ([0.0, 0.0], 1_000_000.0, 36.0, 1e-9),
        ] {
            assert!(CircularArc::new(center, radius, start, sweep.abs()).is_ok());
            assert!(signed_arc(center, radius, start, sweep).is_err());
        }
        assert!(signed_arc([0.0, 0.0], 8.0, 270.0, 359.99).is_ok());
        assert!(signed_arc([0.0, 0.0], 8.0, 180.0, 0.01).is_ok());
    }

    #[test]
    fn arc_preview_and_apply_share_units_validation_and_identity() {
        let mut doc = Document::new(64, 48).unwrap();
        doc.edit(&[json!({"op":"edit_sketch","edit":{"action":"init","unit":"in"}})])
            .unwrap();
        let before = doc.inspect();
        let make = |form| {
            json!({"op":"edit_sketch","edit":{"action":"construct_arc","request":{
                "id":"curve","layer":"drawing","construction":form
            }}})
        };
        for form in [
            json!({"kind":"three_points","start":[0,0],"through":[2,1e-10],"end":[4,0]}),
            json!({"kind":"end_radius","start":[0,0],"end":[8,0],"radius":3.999,"center_side":"left"}),
            json!({"kind":"center_endpoints","center":[0,0],"start":[8,0],"end":[0,7]}),
            json!({"kind":"center_chord","center":[0,0],"start":[8,0],"chord":17}),
            json!({"kind":"ends_tangent","start":[0,0],"end":[8,0],"tangent":180}),
            json!({"kind":"center_angles","center":[1e9,0],"radius":8,"start_angle":0,"sweep":180}),
        ] {
            let edit = make(form);
            assert!(doc.preview_edit(edit.clone()).is_err());
            assert!(doc.edit(&[edit]).is_err());
            assert_eq!(doc.inspect(), before);
        }
        let edit = make(
            json!({"kind":"center_angles","center":[0,0],"radius":2,"start_angle":0,"sweep":180}),
        );
        let plan = doc.preview_edit(edit.clone()).unwrap();
        assert_eq!(doc.inspect(), before);
        assert_eq!(plan["input_unit"], "in");
        assert_eq!(plan["radius"], 2.0);
        assert_eq!(plan["geometry"]["arc"]["radius"], 50.8);
        doc.edit(std::slice::from_ref(&edit)).unwrap();
        assert!(doc.preview_edit(edit).is_err());
    }
}
