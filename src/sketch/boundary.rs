use std::{collections::BTreeSet, sync::Arc};

use serde::{Deserialize, Serialize};

use super::{
    Entity, Geometry, MAX_ENTITIES, MIN_LENGTH_MM, Measure, Position, Sketch, checked_id,
    coordinate,
};
use crate::{Document, ProjectError, ProjectFile};

const MAX_BOUNDARIES: usize = 16;
const NEAR_PARALLEL: f64 = 1e-8;
const DEFAULT_PICK_TOLERANCE_MM: f64 = 0.001;
type Point = [f64; 2];

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SketchBoundaryKind {
    Trim,
    Extend,
}

/// A pick in the saved sketch unit against explicitly selected finite lines.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SketchBoundaryRequest {
    pub kind: SketchBoundaryKind,
    pub source: String,
    pub boundaries: Vec<String>,
    pub pick: Point,
    pub tolerance: Option<f64>,
    pub new_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
struct Line {
    from: Point,
    to: Point,
}

impl Line {
    fn literal(entity: &Entity) -> Result<Self, String> {
        let Geometry::Line { from, to } = &entity.geometry else {
            return Err(format!(
                "Boundary edits require straight lines. {:?} is not a line",
                entity.id
            ));
        };
        let literal = |point: &Position| match point {
            Position::XY([Measure::Literal(x), Measure::Literal(y)]) => Ok([*x, *y]),
            _ => Err(format!(
                "Line {:?} has a snapped or dimension-driven endpoint",
                entity.id
            )),
        };
        Ok(Self {
            from: literal(from)?,
            to: literal(to)?,
        })
    }

    fn direction(self) -> (Point, f64) {
        let [x, y] = sub(self.to, self.from);
        let length = x.hypot(y);
        ([x / length, y / length], length)
    }

    fn at(self, unit: Point, distance: f64) -> Point {
        std::array::from_fn(|i| unit[i].mul_add(distance, self.from[i]))
    }

    fn checked_geometry(self) -> Result<Geometry, String> {
        let position = |[x, y]: Point| {
            Ok::<_, String>(Position::XY([
                Measure::Literal(coordinate(x)?),
                Measure::Literal(coordinate(y)?),
            ]))
        };
        let [x, y] = sub(self.to, self.from);
        if x.hypot(y) < MIN_LENGTH_MM {
            return Err("Boundary edit would leave a negligible line".into());
        }
        Ok(Geometry::Line {
            from: position(self.from)?,
            to: position(self.to)?,
        })
    }
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn along(source: Line, direction: Point, edge: Line) -> Result<Option<f64>, String> {
    let (edge_direction, edge_len) = edge.direction();
    let delta = sub(edge.from, source.from);
    let denominator = cross(direction, edge_direction);
    let side = cross(direction, delta);
    if denominator.abs() < NEAR_PARALLEL {
        let other = cross(direction, sub(edge.to, source.from));
        if (side >= MIN_LENGTH_MM && other >= MIN_LENGTH_MM)
            || (side <= -MIN_LENGTH_MM && other <= -MIN_LENGTH_MM)
        {
            return Ok(None);
        }
        return Err(
            "Collinear or nearly parallel boundary has no stable unique intersection".into(),
        );
    }
    let on_edge = -side / denominator;
    // The convenience tolerance applies to the user pick, not to an
    // intersection beyond the finite edge.
    if on_edge < -MIN_LENGTH_MM || on_edge > edge_len + MIN_LENGTH_MM {
        return Ok(None);
    }
    Ok(Some(cross(delta, edge_direction) / denominator))
}

#[derive(Debug, Serialize)]
struct Piece {
    id: String,
    #[serde(flatten)]
    line_mm: Line,
}

#[derive(Debug, Serialize)]
pub(crate) struct SketchBoundaryPlan {
    kind: SketchBoundaryKind,
    source: String,
    layer: String,
    source_mm: Line,
    pick_mm: Point,
    affected_mm: Line,
    boundary_hits: Vec<String>,
    pieces_mm: Vec<Piece>,
}

impl ProjectFile {
    /// Plans a boundary operation at the requested revision without writing.
    pub fn preview_sketch_boundary(
        &self,
        revision: u64,
        request: &SketchBoundaryRequest,
    ) -> Result<serde_json::Value, ProjectError> {
        let before = self.read()?;
        if before.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: before.revision,
            });
        }
        let (plan, _) = before
            .document
            .plan_sketch_boundary(request)
            .map_err(ProjectError::InvalidEdit)?;
        Ok(serde_json::json!({"revision":revision,"plan":plan}))
    }
}

impl Document {
    pub(crate) fn plan_sketch_boundary(
        &self,
        request: &SketchBoundaryRequest,
    ) -> Result<(SketchBoundaryPlan, Self), String> {
        let sketch = self.sketch.as_ref().ok_or("Create a Sculpt sketch first")?;
        let (plan, edited) = sketch.plan_boundary(request)?;
        let mut candidate = self.clone();
        candidate.sketch = Some(Arc::new(edited));
        self.validate_sketch_edit(&candidate)?;
        Ok((plan, candidate))
    }
}

impl Sketch {
    fn boundary_input(&self, id: &str) -> Result<(usize, Line), String> {
        let index = self
            .entities
            .iter()
            .position(|entity| entity.id == id)
            .ok_or_else(|| format!("Unknown sketch entity {id:?}"))?;
        let entity = &self.entities[index];
        let layer = self.layer(&entity.layer)?;
        if !layer.visible || layer.locked {
            return Err(format!(
                "Sketch layer {:?} must be visible and unlocked",
                layer.id
            ));
        }
        if self
            .parallel_constraints
            .iter()
            .any(|constraint| constraint.follower == id)
        {
            return Err(format!("Line {id:?} has a parallel constraint"));
        }
        Ok((index, Line::literal(entity)?))
    }

    fn split_id(&self, supplied: Option<&str>) -> Result<String, String> {
        if self.entities.len() >= MAX_ENTITIES {
            return Err(format!("Sketch supports at most {MAX_ENTITIES} entities"));
        }
        let used = |id: &str| self.entities.iter().any(|entity| entity.id == id);
        if let Some(id) = supplied {
            checked_id(id)?;
            if used(id) {
                return Err(format!("Sketch entity {id:?} already exists"));
            }
            return Ok(id.to_owned());
        }
        if !used("trim-piece") {
            return Ok("trim-piece".into());
        }
        Ok((2..=MAX_ENTITIES)
            .map(|i| format!("trim-piece-{i}"))
            .find(|id| !used(id))
            .expect("a bounded sketch has a free split ID"))
    }

    fn plan_boundary(
        &self,
        request: &SketchBoundaryRequest,
    ) -> Result<(SketchBoundaryPlan, Self), String> {
        if !(1..=MAX_BOUNDARIES).contains(&request.boundaries.len()) {
            return Err(format!("Choose 1–{MAX_BOUNDARIES} boundary lines"));
        }
        let ids: BTreeSet<_> = request.boundaries.iter().map(String::as_str).collect();
        if ids.len() != request.boundaries.len() || ids.contains(request.source.as_str()) {
            return Err("Choose distinct boundary lines, excluding the source".into());
        }
        let (source_index, source) = self.boundary_input(&request.source)?;
        if self
            .parallel_constraints
            .iter()
            .any(|constraint| constraint.driver == request.source)
            || self.references_boundary_source(&request.source)
        {
            return Err("Resolve dependent snaps, dimensions, blocks or parallel constraints before editing this source line".into());
        }
        let (direction, length) = source.direction();
        let scale = self.unit.mm();
        let [x, y] = request.pick;
        let pick = [coordinate(x * scale)?, coordinate(y * scale)?];
        let tolerance = request
            .tolerance
            .map_or(DEFAULT_PICK_TOLERANCE_MM, |t| t * scale);
        if !(0.0..=10.0).contains(&tolerance) {
            return Err(
                "Pick tolerance must be between zero and 10 mm in the current sketch unit".into(),
            );
        }
        let delta = sub(pick, source.from);
        if cross(direction, delta).abs() > tolerance.max(MIN_LENGTH_MM) {
            return Err(
                "Pick a point on the source line or its extension, within the pick tolerance"
                    .into(),
            );
        }
        let pick_distance = dot(delta, direction);
        let mut hits = Vec::with_capacity(ids.len());
        for id in ids {
            let (_, edge) = self.boundary_input(id)?;
            if let Some(distance) = along(source, direction, edge)? {
                hits.push((distance, id));
            }
        }
        hits.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(b.1)));
        hits.dedup_by(|a, b| a.0 == b.0);
        if hits
            .windows(2)
            .any(|pair| pair[1].0 - pair[0].0 < MIN_LENGTH_MM)
        {
            return Err("Selected boundary intersections are too close to distinguish".into());
        }
        let (affected, retained, used) = match request.kind {
            SketchBoundaryKind::Trim => trim(source, direction, length, pick_distance, &hits)?,
            SketchBoundaryKind::Extend => extend(source, direction, length, pick_distance, &hits)?,
        };

        let entity = &self.entities[source_index];
        let mut edited = self.clone();
        edited.entities[source_index].geometry = retained[0].checked_geometry()?;
        let mut pieces = vec![Piece {
            id: entity.id.clone(),
            line_mm: retained[0],
        }];
        if let Some(&line) = retained.get(1) {
            let id = self.split_id(request.new_id.as_deref())?;
            edited.entities.insert(
                source_index + 1,
                Entity {
                    id: id.clone(),
                    layer: entity.layer.clone(),
                    geometry: line.checked_geometry()?,
                },
            );
            pieces.push(Piece { id, line_mm: line });
        } else if request.new_id.is_some() {
            return Err("A new entity ID is only used when Trim leaves two pieces".into());
        }
        edited.solved.take();
        edited.detail_scene.take();
        Ok((
            SketchBoundaryPlan {
                kind: request.kind,
                source: entity.id.clone(),
                layer: entity.layer.clone(),
                source_mm: source,
                pick_mm: pick,
                affected_mm: affected,
                boundary_hits: used.into_iter().map(str::to_owned).collect(),
                pieces_mm: pieces,
            },
            edited,
        ))
    }

    fn references_boundary_source(&self, id: &str) -> bool {
        let references = |position: &Position| position.references_either([id; 2]);
        self.entities.iter().any(|entity| match &entity.geometry {
            Geometry::Line { from, to } => references(from) || references(to),
            Geometry::Rectangle { origin, .. } => references(origin),
            Geometry::Circle { center, .. } | Geometry::Arc { center, .. } => references(center),
        }) || self.details.references_corner_lines([id; 2])
    }
}

type Hit<'a> = (f64, &'a str);
type PlanGeometry<'a> = (Line, Vec<Line>, Vec<&'a str>);

fn trim<'a>(
    source: Line,
    direction: Point,
    length: f64,
    pick: f64,
    hits: &[Hit<'a>],
) -> Result<PlanGeometry<'a>, String> {
    if pick <= MIN_LENGTH_MM || pick >= length - MIN_LENGTH_MM {
        return Err("Pick an interior portion of the source line to remove".into());
    }
    let cuts: Vec<_> = hits
        .iter()
        .copied()
        .filter(|(at, _)| *at > MIN_LENGTH_MM && *at < length - MIN_LENGTH_MM)
        .collect();
    if cuts.is_empty() {
        return Err("No selected boundary crosses the interior of this line".into());
    }
    if cuts
        .iter()
        .any(|(at, _)| (at - pick).abs() <= MIN_LENGTH_MM)
    {
        return Err("Pick between intersections, away from the cutting point".into());
    }
    let after = cuts.partition_point(|(at, _)| *at < pick);
    let left = after.checked_sub(1).map(|i| cuts[i]);
    let right = cuts.get(after).copied();
    let removed = Line {
        from: left.map_or(source.from, |(at, _)| source.at(direction, at)),
        to: right.map_or(source.to, |(at, _)| source.at(direction, at)),
    };
    let mut retained = Vec::with_capacity(2);
    if left.is_some() {
        retained.push(Line {
            from: source.from,
            to: removed.from,
        });
    }
    if right.is_some() {
        retained.push(Line {
            from: removed.to,
            to: source.to,
        });
    }
    Ok((
        removed,
        retained,
        [left, right]
            .into_iter()
            .flatten()
            .map(|(_, id)| id)
            .collect(),
    ))
}

fn extend<'a>(
    source: Line,
    direction: Point,
    length: f64,
    pick: f64,
    hits: &[Hit<'a>],
) -> Result<PlanGeometry<'a>, String> {
    if (pick - length * 0.5).abs() <= MIN_LENGTH_MM {
        return Err("Pick toward the start or end, away from the midpoint".into());
    }
    let start = pick < length * 0.5;
    let endpoint = if start { 0.0 } else { length };
    if hits
        .iter()
        .any(|(at, _)| (at - endpoint).abs() <= MIN_LENGTH_MM)
    {
        return Err("The picked end already touches a selected boundary".into());
    }
    let hit = if start {
        hits.iter().rev().find(|(at, _)| *at < -MIN_LENGTH_MM)
    } else {
        hits.iter().find(|(at, _)| *at > length + MIN_LENGTH_MM)
    };
    let &(at, id) = hit.ok_or("No selected finite boundary ahead of the picked end")?;
    let point = source.at(direction, at);
    let (affected, updated) = if start {
        (
            Line {
                from: point,
                to: source.from,
            },
            Line {
                from: point,
                to: source.to,
            },
        )
    } else {
        (
            Line {
                from: source.to,
                to: point,
            },
            Line {
                from: source.from,
                to: point,
            },
        )
    };
    Ok((affected, vec![updated], vec![id]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ProjectEdit, SketchUnit};
    use serde_json::{Value, json};

    fn change(edit: Value) -> Value {
        json!({"op":"edit_sketch","edit":edit})
    }

    fn line(id: &str, from: Point, to: Point) -> Value {
        change(json!({
            "action":"add_entity","layer":"drawing","id":id,"geometry":{"kind":"line","from":from,"to":to}
        }))
    }

    fn drawing() -> Document {
        let mut drawing = Document::new_sketch(SketchUnit::Millimetres).unwrap();
        drawing
            .edit(&[
                line("source", [-8.0, 0.0], [25.0, 0.0]),
                line("low", [4.0, -9.0], [4.0, 12.0]),
                line("high", [18.0, 8.0], [18.0, -7.0]),
                line("beyond", [40.0, -4.0], [40.0, 3.0]),
                line("short", [30.0, 2.0], [30.0, 7.0]),
            ])
            .unwrap();
        drawing
    }

    fn request(kind: SketchBoundaryKind, pick: Point, edges: &[&str]) -> SketchBoundaryRequest {
        SketchBoundaryRequest {
            kind,
            source: "source".to_owned(),
            boundaries: edges.iter().map(|id| id.to_string()).collect(),
            pick,
            tolerance: None,
            new_id: None,
        }
    }

    fn reject(doc: &Document, request: &SketchBoundaryRequest, error: &str) {
        assert!(
            doc.plan_sketch_boundary(request)
                .err()
                .unwrap()
                .contains(error),
            "{request:?}"
        );
    }

    #[test]
    fn trim_keeps_direction_and_first_id_and_undoes_both_pieces() {
        let original = drawing();
        let requested = request(SketchBoundaryKind::Trim, [10.0, 0.0], &["high", "low"]);
        let (plan, after) = original.plan_sketch_boundary(&requested).unwrap();
        assert_eq!(plan.boundary_hits, ["low", "high"]);
        assert_eq!(
            plan.affected_mm,
            Line {
                from: [4.0, 0.0],
                to: [18.0, 0.0]
            }
        );
        assert_eq!(plan.pieces_mm[0].id, "source");
        assert_eq!(plan.pieces_mm[1].id, "trim-piece");
        assert_eq!(
            plan.pieces_mm[1].line_mm,
            Line {
                from: [18.0, 0.0],
                to: [25.0, 0.0]
            }
        );
        assert_eq!(
            after.sketch_state().unwrap()["entities"][2],
            original.sketch_state().unwrap()["entities"][1]
        );

        let directory =
            std::env::temp_dir().join(format!("liris-boundary-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let cleanup = Cleanup(directory);
        let path = cleanup.0.join("drawing.json");
        let file = ProjectFile::new(&path);
        file.create(original.clone()).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(file.preview_sketch_boundary(0, &requested).is_ok());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert!(
            file.update(Some(1), ProjectEdit::SketchBoundary(requested.clone()))
                .is_err()
        );
        let saved = file
            .update(Some(0), ProjectEdit::SketchBoundary(requested))
            .unwrap();
        assert_eq!(
            saved.document.sketch_state().unwrap(),
            after.sketch_state().unwrap()
        );
        let undo = file.update(Some(1), ProjectEdit::Undo).unwrap();
        assert_eq!(
            undo.document.sketch_state().unwrap(),
            original.sketch_state().unwrap()
        );

        let mut reversed = drawing();
        reversed.edit(&[change(json!({
            "action":"set_entity","id":"source","geometry":{"kind":"line","from":[25,0],"to":[-8,0]}
        }))]).unwrap();
        let (plan, _) = reversed
            .plan_sketch_boundary(&request(
                SketchBoundaryKind::Trim,
                [10.0, 0.0],
                &["low", "high"],
            ))
            .unwrap();
        assert_eq!(
            plan.pieces_mm[0].line_mm,
            Line {
                from: [25.0, 0.0],
                to: [18.0, 0.0]
            }
        );
        assert_eq!(
            plan.pieces_mm[1].line_mm,
            Line {
                from: [4.0, 0.0],
                to: [-8.0, 0.0]
            }
        );
    }

    #[test]
    fn finite_edges_and_ambiguous_or_touched_picks_are_guarded() {
        let mut doc = drawing();
        let extended = request(
            SketchBoundaryKind::Extend,
            [48.0, 0.0],
            &["short", "beyond"],
        );
        let (plan, _) = doc.plan_sketch_boundary(&extended).unwrap();
        assert_eq!(plan.boundary_hits, ["beyond"]);
        assert_eq!(plan.pieces_mm[0].line_mm.to, [40.0, 0.0]);
        reject(
            &doc,
            &request(SketchBoundaryKind::Extend, [48.0, 0.0], &["short"]),
            "No selected finite boundary",
        );
        reject(
            &doc,
            &request(SketchBoundaryKind::Extend, [8.5, 0.0], &["beyond"]),
            "midpoint",
        );
        reject(
            &doc,
            &request(SketchBoundaryKind::Trim, [4.0, 0.0], &["low", "high"]),
            "between intersections",
        );
        reject(
            &doc,
            &request(SketchBoundaryKind::Trim, [10.0, 0.0], &["low", "low"]),
            "distinct",
        );
        reject(
            &doc,
            &request(SketchBoundaryKind::Trim, [10.0, 0.0], &["source"]),
            "distinct",
        );
        doc.edit(&[
            line("touch", [25.0, -2.0], [25.0, 3.0]),
            line("collinear", [26.0, 0.0], [40.0, 0.0]),
        ])
        .unwrap();
        reject(
            &doc,
            &request(
                SketchBoundaryKind::Extend,
                [30.0, 0.0],
                &["touch", "beyond"],
            ),
            "already touches",
        );
        reject(
            &doc,
            &request(
                SketchBoundaryKind::Extend,
                [30.0, 0.0],
                &["collinear", "beyond"],
            ),
            "Collinear",
        );
    }

    #[test]
    fn holds_snaps_measurements_parallel_drivers_and_locked_layers() {
        let ask = request(SketchBoundaryKind::Trim, [10.0, 0.0], &["low", "high"]);
        let mut snap = drawing();
        snap.edit(&[change(json!({
            "action":"add_entity","layer":"drawing","id":"datum","geometry":{
                "kind":"circle","center":{"entity":"source","feature":"end"},"radius":1
            }
        }))])
        .unwrap();
        reject(&snap, &ask, "dependent");

        let mut measure = drawing();
        measure
            .edit(&[change(json!({
                "action":"detail","edit":{"action":"set_measurement","id":"length","spec":{
                    "kind":"aligned","from":{"entity":"source","feature":"start"},
                    "to":{"entity":"source","feature":"end"},"layer":"drawing","offset":2
                }}
            }))])
            .unwrap();
        reject(&measure, &ask, "dependent");
        let mut follower = drawing();
        follower
            .edit(&[change(json!({
                "action":"set_parallel","driver":"source","follower":"short","anchor":"start"
            }))])
            .unwrap();
        reject(&follower, &ask, "parallel");
        let mut locked = drawing();
        locked
            .edit(&[change(
                json!({"action":"set_layer","id":"drawing","locked":true}),
            )])
            .unwrap();
        reject(&locked, &ask, "unlocked");
    }
}
