use std::{collections::BTreeSet, sync::Arc};

use serde::{Deserialize, Serialize};

use super::{
    Geometry, MIN_LENGTH_MM, Measure, Position, Sketch, arc::CircularArc, coordinate,
    solve::ResolvedGeometry,
};
use crate::{Document, ProjectError, ProjectFile, Snapshot};

type Point = [f64; 2];
const EDGE_EPSILON_MM: f64 = 1e-8;
const MOVE_EPSILON_MM: f64 = 1e-7;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SketchWindowMode {
    Enclosed,
    Crossing,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SketchWindowRequest {
    pub mode: SketchWindowMode,
    pub corners: [Point; 2],
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SketchWindowMoveRequest {
    pub selection: SketchWindowRequest,
    pub delta: Point,
}

#[derive(Clone, Copy)]
struct Window {
    lo: Point,
    hi: Point,
}

impl Window {
    fn new(corners: [Point; 2], scale: f64) -> Result<Self, String> {
        let [[x, y], [u, v]] = corners;
        let [x, y, u, v] = [
            coordinate(x * scale)?,
            coordinate(y * scale)?,
            coordinate(u * scale)?,
            coordinate(v * scale)?,
        ];
        if (x - u).abs() < MIN_LENGTH_MM || (y - v).abs() < MIN_LENGTH_MM {
            return Err("A selection window needs nonzero width and height".into());
        }
        Ok(Self {
            lo: [x.min(u), y.min(v)],
            hi: [x.max(u), y.max(v)],
        })
    }

    fn includes(self, point: Point) -> bool {
        (0..2).all(|axis| {
            point[axis] >= self.lo[axis] - EDGE_EPSILON_MM
                && point[axis] <= self.hi[axis] + EDGE_EPSILON_MM
        })
    }

    fn overlaps_bounds(self, [lo, hi]: [Point; 2]) -> bool {
        (0..2).all(|axis| {
            lo[axis] <= self.hi[axis] + EDGE_EPSILON_MM
                && hi[axis] >= self.lo[axis] - EDGE_EPSILON_MM
        })
    }

    fn line(self, from: Point, to: Point) -> bool {
        let mut enter = 0.0_f64;
        let mut exit = 1.0_f64;
        for axis in 0..2 {
            let d = to[axis] - from[axis];
            let lo = self.lo[axis] - EDGE_EPSILON_MM;
            let hi = self.hi[axis] + EDGE_EPSILON_MM;
            if d == 0.0 {
                if from[axis] < lo || from[axis] > hi {
                    return false;
                }
                continue;
            }
            let a = (lo - from[axis]) / d;
            let b = (hi - from[axis]) / d;
            enter = enter.max(a.min(b));
            exit = exit.min(a.max(b));
        }
        enter <= exit
    }

    fn circle(self, center: Point, radius: f64) -> bool {
        let near: Point = std::array::from_fn(|axis| {
            center[axis] - center[axis].clamp(self.lo[axis], self.hi[axis])
        });
        let far: Point = std::array::from_fn(|axis| {
            (center[axis] - self.lo[axis])
                .abs()
                .max((center[axis] - self.hi[axis]).abs())
        });
        near[0].hypot(near[1]) <= radius + EDGE_EPSILON_MM
            && far[0].hypot(far[1]) >= radius - EDGE_EPSILON_MM
    }

    fn arc(self, arc: CircularArc) -> bool {
        if arc
            .endpoints()
            .into_iter()
            .any(|point| self.includes(point))
        {
            return true;
        }
        // For each window edge, intersect its supporting line with the
        // circle, then check both the finite edge and the actual arc sweep.
        for axis in 0..2 {
            let other = 1 - axis;
            for edge in [self.lo[axis], self.hi[axis]] {
                let distance = (edge - arc.center[axis]).abs();
                if distance > arc.radius + EDGE_EPSILON_MM {
                    continue;
                }
                let offset = ((arc.radius - distance).max(0.0) * (arc.radius + distance)).sqrt();
                for value in [-offset, offset] {
                    let mut point = arc.center;
                    point[axis] = edge;
                    point[other] += value;
                    if self.includes(point) {
                        let angle = (point[1] - arc.center[1])
                            .atan2(point[0] - arc.center[0])
                            .to_degrees();
                        let turn = (angle - arc.start_angle).rem_euclid(360.0);
                        if turn <= arc.sweep_angle + 1e-9 || turn >= 360.0 - 1e-9 {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    fn selects(self, geometry: ResolvedGeometry, mode: SketchWindowMode) -> bool {
        let [lo, hi] = geometry.bounds();
        if self.includes(lo) && self.includes(hi) {
            return true;
        }
        if matches!(mode, SketchWindowMode::Enclosed) || !self.overlaps_bounds([lo, hi]) {
            return false;
        }
        match geometry {
            ResolvedGeometry::Line { from, to } => self.line(from, to),
            ResolvedGeometry::Rectangle { .. } => {
                let corners = [lo, [hi[0], lo[1]], hi, [lo[0], hi[1]]];
                (0..4).any(|i| self.line(corners[i], corners[(i + 1) % 4]))
            }
            ResolvedGeometry::Circle { center, radius } => self.circle(center, radius),
            ResolvedGeometry::Arc { arc } => self.arc(arc),
        }
    }
}

#[derive(Debug, Serialize)]
struct WindowMatch {
    id: String,
    layer: String,
    locked: bool,
    geometry_mm: ResolvedGeometry,
}

#[derive(Debug, Serialize)]
struct Selection {
    mode: SketchWindowMode,
    corners_mm: [Point; 2],
    entities: Vec<WindowMatch>,
}

#[derive(Debug, Serialize)]
struct Moved {
    id: String,
    geometry_mm: ResolvedGeometry,
}

#[derive(Debug, Serialize)]
pub(crate) struct SketchWindowMovePlan {
    selection: Selection,
    delta_mm: Point,
    after: Vec<Moved>,
}

impl ProjectFile {
    fn window_snapshot(&self, revision: u64) -> Result<Snapshot, ProjectError> {
        let snapshot = self.read()?;
        if snapshot.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        Ok(snapshot)
    }

    /// Reads a window selection at the requested revision without modifying it.
    pub fn read_sketch_window(
        &self,
        revision: u64,
        request: &SketchWindowRequest,
    ) -> Result<serde_json::Value, ProjectError> {
        let snapshot = self.window_snapshot(revision)?;
        let selection = snapshot
            .document
            .sketch()
            .and_then(|sketch| sketch.window_selection(request))
            .map_err(ProjectError::InvalidEdit)?;
        Ok(serde_json::json!({"revision":revision,"selection":selection}))
    }

    /// Validates the proposed selection move without modifying the project.
    pub fn preview_sketch_window_move(
        &self,
        revision: u64,
        request: &SketchWindowMoveRequest,
    ) -> Result<serde_json::Value, ProjectError> {
        let snapshot = self.window_snapshot(revision)?;
        let (plan, _) = snapshot
            .document
            .plan_sketch_window_move(request)
            .map_err(ProjectError::InvalidEdit)?;
        Ok(serde_json::json!({"revision":revision,"plan":plan}))
    }
}

impl Document {
    pub(crate) fn plan_sketch_window_move(
        &self,
        request: &SketchWindowMoveRequest,
    ) -> Result<(SketchWindowMovePlan, Self), String> {
        let (plan, edited) = self.sketch()?.plan_window_move(request)?;
        let mut candidate = self.clone();
        candidate.sketch = Some(Arc::new(edited));
        self.validate_sketch_edit(&candidate)?;
        Ok((plan, candidate))
    }
}

impl Sketch {
    fn window_selection(&self, request: &SketchWindowRequest) -> Result<Selection, String> {
        let window = Window::new(request.corners, self.unit.mm())?;
        let mut entities = Vec::new();
        for entity in self.resolve()? {
            let layer = self.layer(&entity.layer)?;
            if layer.visible && window.selects(entity.geometry, request.mode) {
                entities.push(WindowMatch {
                    id: entity.id.clone(),
                    layer: entity.layer.clone(),
                    locked: layer.locked,
                    geometry_mm: entity.geometry,
                });
            }
        }
        Ok(Selection {
            mode: request.mode,
            corners_mm: [window.lo, window.hi],
            entities,
        })
    }

    fn plan_window_move(
        &self,
        request: &SketchWindowMoveRequest,
    ) -> Result<(SketchWindowMovePlan, Self), String> {
        let selection = self.window_selection(&request.selection)?;
        if selection.entities.is_empty() {
            return Err("No visible sketch entities match this window".into());
        }
        if let Some(entity) = selection.entities.iter().find(|entity| entity.locked) {
            return Err(format!(
                "Selected entity {:?} is on locked layer {:?}; no entities moved",
                entity.id, entity.layer
            ));
        }
        let [x, y] = request.delta;
        let delta = [
            coordinate(x * self.unit.mm())?,
            coordinate(y * self.unit.mm())?,
        ];
        if delta[0].hypot(delta[1]) < MIN_LENGTH_MM {
            return Err("Enter a nonzero sketch move".into());
        }
        let ids: BTreeSet<_> = selection
            .entities
            .iter()
            .map(|entity| entity.id.as_str())
            .collect();
        if self.parallel_constraints.iter().any(|constraint| {
            ids.contains(constraint.driver.as_str()) || ids.contains(constraint.follower.as_str())
        }) {
            return Err(
                "Resolve parallel constraints on the selected geometry before moving it".into(),
            );
        }
        let mut edited = self.clone();
        for entity in edited
            .entities
            .iter_mut()
            .filter(|entity| ids.contains(entity.id.as_str()))
        {
            if self.details.references_move_source(&entity.id) {
                return Err(format!(
                    "Entity {:?} has dependent measurements, blocks or hatches. Resolve those details first",
                    entity.id
                ));
            }
            let translate = |position: &mut Position| {
                move_position(position, &ids, delta)
                    .map_err(|error| format!("Entity {:?}: {error}", entity.id))
            };
            match &mut entity.geometry {
                Geometry::Line { from, to } => {
                    translate(from)?;
                    translate(to)?;
                }
                Geometry::Rectangle { origin, .. } => translate(origin)?,
                Geometry::Circle { center, .. } | Geometry::Arc { center, .. } => {
                    translate(center)?
                }
            }
        }
        edited.solved.take();
        edited.detail_scene.take();
        let mut after = Vec::with_capacity(ids.len());
        for (before, moved) in self.resolve()?.iter().zip(edited.resolve()?) {
            if !ids.contains(before.id.as_str()) {
                if before.geometry != moved.geometry {
                    return Err(format!(
                        "Entity {:?} outside the window depends on the selection",
                        before.id
                    ));
                }
                continue;
            }
            let correct_shift = before
                .geometry
                .bounds()
                .into_iter()
                .zip(moved.geometry.bounds())
                .all(|(a, b)| {
                    (0..2).all(|axis| (a[axis] + delta[axis] - b[axis]).abs() <= MOVE_EPSILON_MM)
                });
            if !correct_shift {
                return Err(format!(
                    "Entity {:?} cannot follow the full requested translation",
                    before.id
                ));
            }
            after.push(Moved {
                id: moved.id.clone(),
                geometry_mm: moved.geometry,
            });
        }
        Ok((
            SketchWindowMovePlan {
                selection,
                delta_mm: delta,
                after,
            },
            edited,
        ))
    }
}

fn move_position(
    position: &mut Position,
    ids: &BTreeSet<&str>,
    delta: Point,
) -> Result<(), String> {
    match position {
        Position::Snap(snap) if !ids.contains(snap.entity.as_str()) => Err(format!(
            "its position is anchored to {:?} outside the window",
            snap.entity
        )),
        Position::Snap(_) => Ok(()),
        Position::XY(axes) => {
            for (measure, shift) in axes.iter_mut().zip(delta) {
                if shift == 0.0 {
                    continue;
                }
                match measure {
                    Measure::Literal(value) => *value = coordinate(*value + shift)?,
                    Measure::Driven(_) => {
                        return Err("its position is driven along a moved axis".into());
                    }
                }
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ProjectEdit, SketchUnit};
    use serde_json::{Value, json};

    fn window(a: Point, b: Point) -> Window {
        Window::new([a, b], 1.0).unwrap()
    }

    #[test]
    fn outlines_use_actual_intersections_and_include_boundary_contact() {
        use ResolvedGeometry::*;
        let crossing = SketchWindowMode::Crossing;
        let enclosed = SketchWindowMode::Enclosed;
        let circle = Circle {
            center: [0.0, 0.0],
            radius: 5.0,
        };
        assert!(!window([0.0, 0.0], [1.0, 1.0]).selects(circle, crossing));
        assert!(window([7.0, 1.0], [5.0, -1.0]).selects(circle, crossing));
        assert!(window([5.0, 5.0], [-5.0, -5.0]).selects(circle, enclosed));
        assert!(!window([3.6, 3.6], [4.9, 4.9]).selects(circle, crossing));
        let rectangle = Rectangle {
            origin: [20.0, -6.0],
            width: 12.0,
            height: 12.0,
        };
        assert!(!window([24.0, -1.0], [26.0, 1.0]).selects(rectangle, crossing));
        assert!(window([31.0, -1.0], [33.0, 1.0]).selects(rectangle, crossing));
        let arc = Arc {
            arc: CircularArc::new([12.0, 0.0], 5.0, 320.0, 80.0).unwrap(),
        };
        assert!(!window([6.0, -1.0], [8.0, 1.0]).selects(arc, crossing));
        assert!(window([16.9, -1.0], [17.1, 1.0]).selects(arc, crossing));
        assert!(window([17.0, 0.0], [18.0, 0.4]).selects(arc, crossing));
        assert!(!window([15.8, -3.2], [16.1, 3.2]).selects(arc, enclosed));
        let line = Line {
            from: [-1.0, 8.0],
            to: [8.0, -1.0],
        };
        assert!(!window([0.0, 0.0], [2.0, 2.0]).selects(line, crossing));
        assert!(window([0.0, 5.0], [3.0, 7.0]).selects(line, crossing));
        assert!(Window::new([[0.0, 0.0], [0.0, 1.0]], 1.0).is_err());
    }

    fn edit(value: Value) -> Value {
        json!({"op":"edit_sketch","edit":value})
    }

    fn item(id: &str, layer: &str, geometry: Value) -> Value {
        edit(json!({"action":"add_entity","id":id,"layer":layer,"geometry":geometry}))
    }

    #[test]
    fn group_move_keeps_internal_snaps_and_sizes_and_can_undo() {
        let mut doc = Document::new_sketch(SketchUnit::Centimetres).unwrap();
        doc.edit(&[
            edit(json!({"action":"add_dimension","id":"width","value":2})),
            item("plate","drawing",json!({"kind":"rectangle","origin":[1,1],"width":{"dimension":"width"},"height":2})),
            item("bore","drawing",json!({"kind":"circle","center":{"entity":"plate","feature":"center"},"radius":0.3})),
            item("coincident","drawing",json!({"kind":"circle","center":[2,2],"radius":0.3})),
            item("outside","drawing",json!({"kind":"line","from":[8,8],"to":[9,8]})),
        ]).unwrap();
        let request = SketchWindowMoveRequest {
            selection: SketchWindowRequest {
                mode: SketchWindowMode::Enclosed,
                corners: [[4.0, 4.0], [0.0, 0.0]],
            },
            delta: [1.0, -1.0],
        };
        let (plan, after) = doc.plan_sketch_window_move(&request).unwrap();
        assert_eq!(plan.delta_mm, [10.0, -10.0]);
        assert_eq!(
            plan.selection
                .entities
                .iter()
                .map(|hit| hit.id.as_str())
                .collect::<Vec<_>>(),
            ["plate", "bore", "coincident"]
        );
        assert_eq!(
            plan.after[1].geometry_mm,
            ResolvedGeometry::Circle {
                center: [30.0, 10.0],
                radius: 3.0
            }
        );
        let saved = after.sketch_state().unwrap();
        assert_eq!(
            saved["entities"][0]["geometry"]["width"]["dimension"],
            "width"
        );
        assert_eq!(
            saved["entities"][1]["geometry"]["center"]["entity"],
            "plate"
        );

        let path = std::env::temp_dir().join(format!("liris-window-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let temp = Cleanup(path);
        let target = temp.0.join("draft.json");
        let file = ProjectFile::new(&target);
        file.create(doc.clone()).unwrap();
        let original = std::fs::read(&target).unwrap();
        file.read_sketch_window(0, &request.selection).unwrap();
        file.preview_sketch_window_move(0, &request).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), original);
        assert!(
            file.update(Some(2), ProjectEdit::SketchWindowMove(request.clone()))
                .is_err()
        );
        assert_eq!(
            file.update(Some(0), ProjectEdit::SketchWindowMove(request))
                .unwrap()
                .document
                .sketch_state()
                .unwrap(),
            saved
        );
        assert_eq!(
            file.update(Some(1), ProjectEdit::Undo)
                .unwrap()
                .document
                .sketch_state()
                .unwrap(),
            doc.sketch_state().unwrap()
        );
    }

    #[test]
    fn visibility_locks_and_external_dependents_keep_the_move_atomic() {
        let mut doc = Document::new_sketch(SketchUnit::Millimetres).unwrap();
        doc.edit(&[
            edit(json!({"action":"add_layer","id":"hidden","name":"Hidden"})),
            edit(json!({"action":"add_layer","id":"locked","name":"Locked"})),
            item("selected","drawing",json!({"kind":"line","from":[0,0],"to":[5,0]})),
            item("hidden-line","hidden",json!({"kind":"line","from":[0,0],"to":[5,0]})),
            item("locked-line","locked",json!({"kind":"line","from":[0,1],"to":[5,1]})),
            item("outside","drawing",json!({"kind":"circle","center":{"entity":"selected","feature":"end","offset":[20,0]},"radius":1})),
            edit(json!({"action":"set_layer","id":"hidden","visible":false})),
            edit(json!({"action":"set_layer","id":"locked","locked":true})),
        ]).unwrap();
        let request = SketchWindowMoveRequest {
            selection: SketchWindowRequest {
                mode: SketchWindowMode::Crossing,
                corners: [[-1.0, -1.0], [6.0, 2.0]],
            },
            delta: [0.0, 5.0],
        };
        let selected = doc
            .sketch()
            .unwrap()
            .window_selection(&request.selection)
            .unwrap();
        assert_eq!(
            selected
                .entities
                .iter()
                .map(|hit| (&*hit.id, hit.locked))
                .collect::<Vec<_>>(),
            [("selected", false), ("locked-line", true)]
        );
        let before = doc.sketch_state().unwrap();
        assert!(
            doc.plan_sketch_window_move(&request)
                .err()
                .unwrap()
                .contains("locked layer")
        );
        assert_eq!(doc.sketch_state().unwrap(), before);
        doc.edit(&[edit(
            json!({"action":"set_layer","id":"locked","locked":false}),
        )])
        .unwrap();
        assert!(
            doc.plan_sketch_window_move(&request)
                .err()
                .unwrap()
                .contains("outside the window depends")
        );
    }
}
