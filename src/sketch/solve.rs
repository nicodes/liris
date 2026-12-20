use std::collections::HashMap;

use serde::Serialize;
use serde_json::{Value, json};

use super::{arc::CircularArc, *};

type Point = [f64; 2];

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum ResolvedGeometry {
    Line {
        from: Point,
        to: Point,
    },
    Rectangle {
        origin: Point,
        width: f64,
        height: f64,
    },
    Circle {
        center: Point,
        radius: f64,
    },
    Arc {
        arc: CircularArc,
    },
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct ResolvedEntity {
    pub(super) id: String,
    pub(super) layer: String,
    pub(super) geometry: ResolvedGeometry,
    pub(super) snaps: Vec<Snap>,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(super) struct Snap {
    feature: Feature,
    point: Point,
}

impl ResolvedGeometry {
    pub(super) fn line_vector(self) -> Option<Point> {
        match self {
            Self::Line { from, to } => Some([to[0] - from[0], to[1] - from[1]]),
            _ => None,
        }
    }

    pub(super) fn point(self, feature: Feature) -> Option<Point> {
        use Feature::*;
        match self {
            Self::Line { from, to } => match feature {
                Start => Some(from),
                End => Some(to),
                Midpoint => Some([(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0]),
                _ => None,
            },
            Self::Rectangle {
                origin: [x, y],
                width,
                height,
            } => {
                let (right, top) = (x + width, y + height);
                let (middle_x, middle_y) = (x + width / 2.0, y + height / 2.0);
                match feature {
                    BottomLeft => Some([x, y]),
                    BottomRight => Some([right, y]),
                    TopLeft => Some([x, top]),
                    TopRight => Some([right, top]),
                    Center => Some([middle_x, middle_y]),
                    North => Some([middle_x, top]),
                    South => Some([middle_x, y]),
                    East => Some([right, middle_y]),
                    West => Some([x, middle_y]),
                    _ => None,
                }
            }
            Self::Arc { arc } => match feature {
                Start => Some(arc.point(arc.start_angle)),
                End => Some(arc.point(arc.end_angle())),
                Midpoint => Some(arc.point(arc.start_angle + arc.sweep_angle / 2.0)),
                Center => Some(arc.center),
                _ => None,
            },
            Self::Circle {
                center: [x, y],
                radius,
            } => match feature {
                Center => Some([x, y]),
                North => Some([x, y + radius]),
                South => Some([x, y - radius]),
                East => Some([x + radius, y]),
                West => Some([x - radius, y]),
                _ => None,
            },
        }
    }

    pub(super) fn bounds(self) -> [Point; 2] {
        match self {
            Self::Line {
                from: [x, y],
                to: [u, v],
            } => [[x.min(u), y.min(v)], [x.max(u), y.max(v)]],
            Self::Rectangle {
                origin: [x, y],
                width,
                height,
            } => [[x, y], [x + width, y + height]],
            Self::Circle {
                center: [x, y],
                radius,
            } => [[x - radius, y - radius], [x + radius, y + radius]],
            Self::Arc { arc } => arc.bounds(),
        }
    }

    fn snaps(self) -> Vec<Snap> {
        use Feature::*;
        [
            Start,
            End,
            Midpoint,
            BottomLeft,
            BottomRight,
            TopLeft,
            TopRight,
            Center,
            North,
            South,
            East,
            West,
        ]
        .into_iter()
        .filter_map(|feature| self.point(feature).map(|point| Snap { feature, point }))
        .collect()
    }
}

pub(super) fn resolve(sketch: &Sketch) -> Result<Vec<ResolvedEntity>, String> {
    if !(1..=MAX_LAYERS).contains(&sketch.layers.len())
        || sketch.dimensions.len() > MAX_DIMENSIONS
        || sketch.entities.len() > MAX_ENTITIES
    {
        return Err("sketch exceeds the layer, dimension, or entity count limit".into());
    }
    let mut layers = HashMap::new();
    for layer in &sketch.layers {
        checked_id(&layer.id)?;
        checked_name(&layer.name)?;
        checked_color(&layer.color)?;
        if layers.insert(layer.id.as_str(), layer).is_some() {
            return Err(format!("duplicate sketch layer {:?}", layer.id));
        }
    }
    let mut dimensions = HashMap::new();
    for dimension in &sketch.dimensions {
        checked_id(&dimension.id)?;
        checked_name(&dimension.name)?;
        positive(dimension.value_mm)?;
        if dimensions
            .insert(dimension.id.as_str(), dimension.value_mm)
            .is_some()
        {
            return Err(format!("duplicate sketch dimension {:?}", dimension.id));
        }
    }
    let mut entities = HashMap::new();
    for (index, entity) in sketch.entities.iter().enumerate() {
        checked_id(&entity.id)?;
        if !layers.contains_key(entity.layer.as_str()) {
            return Err(format!(
                "sketch entity {:?} refers to unknown layer {:?}",
                entity.id, entity.layer
            ));
        }
        if entities.insert(entity.id.as_str(), index).is_some() {
            return Err(format!("duplicate sketch entity {:?}", entity.id));
        }
    }
    let parallels = super::parallel::ParallelConstraint::index(sketch, &entities)?;
    let mut solver = Solver {
        sketch,
        parallels,
        dimensions,
        entities,
        memo: vec![None; sketch.entities.len()],
        visiting: vec![false; sketch.entities.len()],
    };
    sketch
        .entities
        .iter()
        .enumerate()
        .map(|(i, entity)| {
            let solved = solver
                .resolve(i, 0)
                .map_err(|error| format!("sketch entity {:?}: {error}", entity.id))?;
            let geometry = solved.geometry;
            Ok(ResolvedEntity {
                id: entity.id.clone(),
                layer: entity.layer.clone(),
                geometry,
                snaps: geometry.snaps(),
            })
        })
        .collect()
}

struct Solver<'a> {
    sketch: &'a Sketch,
    dimensions: HashMap<&'a str, f64>,
    parallels: HashMap<usize, (usize, &'a super::parallel::ParallelConstraint)>,
    entities: HashMap<&'a str, usize>,
    memo: Vec<Option<Solved>>,
    visiting: Vec<bool>,
}

#[derive(Clone, Copy)]
struct Solved {
    geometry: ResolvedGeometry,
    dependencies: usize,
}

impl Solver<'_> {
    fn resolve(&mut self, index: usize, depth: usize) -> Result<Solved, String> {
        if self.visiting[index] {
            return Err(format!(
                "circular snap or parallel reference to {:?}",
                self.sketch.entities[index].id
            ));
        }
        let cached = self.memo[index];
        if depth + cached.map_or(0, |solved| solved.dependencies) >= MAX_DEPENDENCY_DEPTH {
            return Err(format!(
                "sketch dependency depth exceeds {MAX_DEPENDENCY_DEPTH}"
            ));
        }
        if let Some(solved) = cached {
            return Ok(solved);
        }
        self.visiting[index] = true;
        let sketch = self.sketch;
        let mut dependencies = 0;
        let geometry = match &sketch.entities[index].geometry {
            Geometry::Line { from, to } => {
                let from = self.position(from, depth, &mut dependencies)?;
                let to = self.position(to, depth, &mut dependencies)?;
                let length = distance(from, to);
                if length < MIN_LENGTH_MM {
                    return Err("line endpoints must be distinct".into());
                }
                if let Some(&(driver, relation)) = self.parallels.get(&index) {
                    let solved = self.resolve(driver, depth + 1)?;
                    dependencies = dependencies.max(solved.dependencies + 1);
                    let vector = solved
                        .geometry
                        .line_vector()
                        .ok_or("Parallel driver must be a line")?;
                    relation.align(from, to, length, vector)
                } else {
                    ResolvedGeometry::Line { from, to }
                }
            }
            Geometry::Rectangle {
                origin,
                width,
                height,
            } => ResolvedGeometry::Rectangle {
                origin: self.position(origin, depth, &mut dependencies)?,
                width: positive(self.measure(width)?)?,
                height: positive(self.measure(height)?)?,
            },
            Geometry::Circle { center, radius } => ResolvedGeometry::Circle {
                center: self.position(center, depth, &mut dependencies)?,
                radius: positive(self.measure(radius)?)?,
            },
            Geometry::Arc {
                center,
                radius,
                start_angle,
                sweep_angle,
            } => ResolvedGeometry::Arc {
                arc: CircularArc::new(
                    self.position(center, depth, &mut dependencies)?,
                    self.measure(radius)?,
                    *start_angle,
                    *sweep_angle,
                )?,
            },
        };
        for value in geometry.bounds().into_iter().flatten() {
            coordinate(value)?;
        }
        self.visiting[index] = false;
        let solved = Solved {
            geometry,
            dependencies,
        };
        self.memo[index] = Some(solved);
        Ok(solved)
    }

    fn measure(&self, measure: &Measure) -> Result<f64, String> {
        let value = match measure {
            Measure::Literal(value) => *value,
            Measure::Driven(Driven { dimension, scale }) => {
                let size = self
                    .dimensions
                    .get(dimension.as_str())
                    .ok_or_else(|| format!("unknown sketch dimension {dimension:?}"))?;
                size * scale
            }
        };
        coordinate(value)
    }

    fn position(
        &mut self,
        input: &Position,
        depth: usize,
        dependencies: &mut usize,
    ) -> Result<Point, String> {
        match input {
            Position::XY([x, y]) => Ok([self.measure(x)?, self.measure(y)?]),
            Position::Snap(SnapRef {
                entity,
                feature,
                offset: [dx, dy],
            }) => {
                let &index = self
                    .entities
                    .get(entity.as_str())
                    .ok_or_else(|| format!("unknown snap entity {entity:?}"))?;
                let solved = self.resolve(index, depth + 1)?;
                *dependencies = (*dependencies).max(solved.dependencies + 1);
                let [x, y] = solved.geometry.point(*feature).ok_or_else(|| {
                    format!("snap feature {feature:?} is unavailable on {entity:?}")
                })?;
                Ok([
                    coordinate(x + self.measure(dx)?)?,
                    coordinate(y + self.measure(dy)?)?,
                ])
            }
        }
    }
}

fn distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

pub(super) fn nearest(
    sketch: &Sketch,
    point: Point,
    tolerance: f64,
) -> Result<Option<Value>, String> {
    let unit = sketch.unit.mm();
    let mut best = None::<(&ResolvedEntity, Snap, f64)>;
    for entity in sketch.resolve()? {
        if !sketch.layer(&entity.layer)?.visible {
            continue;
        }
        for &snap in &entity.snaps {
            let distance = distance(snap.point, point);
            if distance <= tolerance && best.is_none_or(|(_, _, nearest)| distance < nearest) {
                best = Some((entity, snap, distance));
            }
        }
    }
    Ok(best.map(|(entity, snap, distance)| {
        json!({
            "entity":entity.id,
            "feature":snap.feature,
            "point":snap.point.map(|coordinate| coordinate / unit),
            "distance":distance / unit,
        })
    }))
}

pub(super) fn protect_locked(before: &Sketch, after: &Sketch) -> Result<(), String> {
    let locked = |id: &str| {
        before.layer(id).is_ok_and(|layer| layer.locked)
            && after.layer(id).is_ok_and(|layer| layer.locked)
    };
    if !before
        .layers
        .iter()
        .any(|layer| layer.locked && locked(&layer.id))
    {
        return Ok(());
    }
    let after_by_id: HashMap<_, _> = after
        .resolve()?
        .iter()
        .map(|entity| (entity.id.as_str(), entity))
        .collect();
    for earlier in before
        .resolve()?
        .iter()
        .filter(|entity| locked(&entity.layer))
    {
        if after_by_id
            .get(earlier.id.as_str())
            .is_none_or(|later| earlier.geometry != later.geometry || earlier.layer != later.layer)
        {
            return Err(format!(
                "sketch edit changes geometry on locked layer {:?}",
                earlier.layer
            ));
        }
    }
    Ok(())
}
