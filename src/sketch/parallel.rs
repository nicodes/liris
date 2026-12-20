use std::collections::HashMap;

use super::{Geometry, Measure, Position, Sketch, solve::ResolvedGeometry};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Anchor {
    Start,
    End,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Direction {
    Same,
    Opposite,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ParallelConstraint {
    pub(super) follower: String,
    pub(super) driver: String,
    anchor: Anchor,
    direction: Direction,
}

impl ParallelConstraint {
    pub(super) fn index<'a>(
        sketch: &'a Sketch,
        entities: &HashMap<&str, usize>,
    ) -> Result<HashMap<usize, (usize, &'a Self)>, String> {
        if sketch.parallel_constraints.len() > sketch.entities.len() {
            return Err("Too many sketch parallel constraints".into());
        }
        let mut constraints = HashMap::new();
        for constraint in &sketch.parallel_constraints {
            let entity_index = |id: &str| {
                entities
                    .get(id)
                    .copied()
                    .ok_or_else(|| format!("Unknown parallel line {id:?}"))
            };
            let follower = entity_index(&constraint.follower)?;
            let driver = entity_index(&constraint.driver)?;
            if follower == driver {
                return Err("Choose different driver and follower lines".into());
            }
            if !matches!(sketch.entities[driver].geometry, Geometry::Line { .. }) {
                return Err(format!(
                    "Parallel driver {:?} must be a line",
                    constraint.driver
                ));
            }
            let Geometry::Line { from, to } = &sketch.entities[follower].geometry else {
                return Err(format!(
                    "Parallel follower {:?} must be a line",
                    constraint.follower
                ));
            };
            let free = match constraint.anchor {
                Anchor::Start => to,
                Anchor::End => from,
            };
            if !matches!(
                free,
                Position::XY([Measure::Literal(_), Measure::Literal(_)])
            ) {
                return Err(format!(
                    "The free endpoint of parallel follower {:?} must use literal coordinates",
                    constraint.follower
                ));
            }
            if constraints.insert(follower, (driver, constraint)).is_some() {
                return Err(format!(
                    "Parallel follower {:?} already has a driver",
                    constraint.follower
                ));
            }
        }
        Ok(constraints)
    }

    pub(super) fn align(
        &self,
        from: [f64; 2],
        to: [f64; 2],
        length: f64,
        [dx, dy]: [f64; 2],
    ) -> ResolvedGeometry {
        let signed_length = match self.direction {
            Direction::Same => length,
            Direction::Opposite => -length,
        };
        let scale = signed_length / dx.hypot(dy);
        let (from, to) = match self.anchor {
            Anchor::Start => (from, [from[0] + dx * scale, from[1] + dy * scale]),
            Anchor::End => ([to[0] - dx * scale, to[1] - dy * scale], to),
        };
        ResolvedGeometry::Line { from, to }
    }
}

impl Sketch {
    pub(super) fn set_parallel(
        &mut self,
        follower: String,
        driver: String,
        anchor: Anchor,
        direction: Option<Direction>,
    ) -> Result<(), String> {
        if driver == follower {
            return Err("Choose different driver and follower lines".into());
        }
        let follower_index = self.entity_index(&follower)?;
        let driver_index = self.entity_index(&driver)?;
        self.require_unlocked(&self.entities[follower_index].layer)?;
        let direction = if let Some(direction) = direction {
            direction
        } else {
            let resolved = self.resolve()?;
            let [dx, dy] = resolved[driver_index]
                .geometry
                .line_vector()
                .ok_or_else(|| format!("Parallel driver {driver:?} must be a line"))?;
            let [x, y] = resolved[follower_index]
                .geometry
                .line_vector()
                .ok_or_else(|| format!("Parallel follower {follower:?} must be a line"))?;
            if dx * x + dy * y < 0.0 {
                Direction::Opposite
            } else {
                Direction::Same
            }
        };
        let constraint = ParallelConstraint {
            follower,
            driver,
            anchor,
            direction,
        };
        if let Some(existing) = self
            .parallel_constraints
            .iter_mut()
            .find(|existing| existing.follower == constraint.follower)
        {
            *existing = constraint;
        } else {
            self.parallel_constraints.push(constraint);
        }
        Ok(())
    }

    pub(super) fn clear_parallel(&mut self, follower: &str) -> Result<(), String> {
        let index = self.entity_index(follower)?;
        self.require_unlocked(&self.entities[index].layer)?;
        let Some(constraint) = self
            .parallel_constraints
            .iter()
            .position(|entry| entry.follower == follower)
        else {
            return Err(format!("Line {follower:?} has no parallel constraint"));
        };
        let anchor = self.parallel_constraints[constraint].anchor;
        let ResolvedGeometry::Line { from, to } = self.resolve()?[index].geometry else {
            return Err(format!("Parallel follower {follower:?} must be a line"));
        };
        let Geometry::Line {
            from: authored_from,
            to: authored_to,
        } = &mut self.entities[index].geometry
        else {
            return Err(format!("Parallel follower {follower:?} must be a line"));
        };
        // Bake the free grip only. A snapped or dimension-driven anchor stays editable.
        let literal = |point: [f64; 2]| Position::XY(point.map(Measure::Literal));
        match anchor {
            Anchor::Start => *authored_to = literal(to),
            Anchor::End => *authored_from = literal(from),
        }
        self.parallel_constraints.remove(constraint);
        Ok(())
    }
}
