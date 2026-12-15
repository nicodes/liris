use std::{
    collections::BTreeSet,
    ops::{Add, AddAssign},
};

use linesweeper::topology::WindingNumber;

use super::*;
use crate::compound::{CompoundMode, PathfinderMode};

pub(crate) const MAX_OPERANDS: usize = 8;
const MAX_REGIONS: usize = 64;
const MAX_FRAGMENT_BYTES: usize = 768 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Winding([i16; MAX_OPERANDS]);

impl Add for Winding {
    type Output = Self;

    fn add(mut self, other: Self) -> Self {
        self += other;
        self
    }
}

impl AddAssign for Winding {
    fn add_assign(&mut self, other: Self) {
        for (value, added) in self.0.iter_mut().zip(other.0) {
            *value += added;
        }
    }
}

impl WindingNumber for Winding {
    type Tag = usize;

    fn single(tag: usize, positive: bool) -> Self {
        let mut value = Self::default();
        value.0[tag] = if positive { 1 } else { -1 };
        value
    }

    fn of_tag(&self, tag: usize) -> Self {
        let mut value = Self::default();
        value.0[tag] = self.0[tag];
        value
    }
}

struct Regions {
    topology: Topology<Winding>,
    fill_rules: Vec<FillRule>,
    origin: Point,
    span: f64,
}

impl Regions {
    fn from_layers(layers: &[&Layer]) -> Result<Self, String> {
        if layers.is_empty() || layers.len() > MAX_OPERANDS {
            return Err(format!(
                "compound geometry accepts up to {MAX_OPERANDS} members"
            ));
        }
        let mut paths = Vec::with_capacity(layers.len());
        let mut joint = None;
        for layer in layers {
            let path =
                outline(layer).map_err(|error| format!("operand {:?}: {error}", layer.id))?;
            let bounds = control_bounds(&path)?;
            joint = Some(joint.map_or(bounds, |joint: Rect| joint.union(bounds)));
            paths.push((path, bounds));
        }
        let joint = joint.expect("at least one geometry");
        let origin = joint.origin();
        let span = joint.width().max(joint.height());
        if !span.is_finite() || span <= 0.0 {
            return Err("compound geometry exceeds the numeric range".into());
        }
        for ((path, bounds), layer) in paths.iter_mut().zip(layers) {
            if bounds.width().min(bounds.height()) / span < PRECISION * 4.0 {
                return Err(format!(
                    "operand {:?} has no area at the shared precision",
                    layer.id
                ));
            }
            for element in path.elements_mut() {
                *element = map_element(*element, |point| {
                    Point::new((point.x - origin.x) / span, (point.y - origin.y) / span)
                });
            }
        }
        let topology = Topology::from_paths(
            paths
                .iter()
                .enumerate()
                .map(|(index, (path, _))| (path, index)),
            PRECISION,
        )
        .map_err(|error| format!("invalid compound contours: {error:?}"))?;
        if topology.segment_indices().count() > MAX_TOPOLOGY_EDGES {
            return Err("compound intersections exceed the editable geometry limit".into());
        }
        let regions = Self {
            topology,
            fill_rules: layers.iter().map(|layer| layer.fill_rule).collect(),
            origin,
            span,
        };
        let mut covered = 0_u16;
        for edge in regions.topology.segment_indices() {
            let side = edge.first_half();
            covered |= regions.mask(regions.topology.winding_clockwise(side))
                ^ regions.mask(regions.topology.winding_counter_clockwise(side));
        }
        if covered != (1 << layers.len()) - 1 {
            return Err("every compound operand must enclose a region".into());
        }
        Ok(regions)
    }

    fn mask(&self, winding: &Winding) -> u16 {
        self.fill_rules
            .iter()
            .enumerate()
            .fold(0, |mask, (index, rule)| {
                let value = winding.0[index];
                let inside = match rule {
                    FillRule::Nonzero => value != 0,
                    FillRule::Evenodd => value % 2 != 0,
                };
                mask | (u16::from(inside) << index)
            })
    }

    fn contours(&self, predicate: impl Fn(u16) -> bool) -> Contours {
        self.topology
            .contours(|winding| predicate(self.mask(winding)))
    }

    fn islands(
        &self,
        contours: Contours,
        paint: usize,
        fragments: &mut Vec<(usize, Geometry)>,
    ) -> Result<(), String> {
        for tree in contours.grouped() {
            for shell in tree.iter().copied().filter(|index| contours[*index].outer) {
                if fragments.len() == MAX_REGIONS {
                    return Err("pathfinder result has too many separate regions".into());
                }
                let holes = tree
                    .iter()
                    .copied()
                    .filter(|index| contours[*index].parent == Some(shell));
                let elements = std::iter::once(shell)
                    .chain(holes)
                    .flat_map(|index| contours[index].path.elements().iter().copied());
                fragments.push((paint, geometry_elements(elements, self.origin, self.span)?));
            }
        }
        Ok(())
    }
}

pub(crate) fn compound(
    layers: &[&Layer],
    modes: &[CompoundMode],
) -> Result<Option<Geometry>, String> {
    if layers.is_empty() {
        return Ok(None);
    }
    catch_unwind(|| {
        let regions = Regions::from_layers(layers)?;
        let contours = regions.contours(|mask| {
            let mut inside = mask & 1 != 0;
            for (index, mode) in modes.iter().enumerate().skip(1) {
                let member = mask & (1 << index) != 0;
                inside = match mode {
                    CompoundMode::Add => inside || member,
                    CompoundMode::Subtract => inside && !member,
                    CompoundMode::Intersect => inside && member,
                    CompoundMode::Exclude => inside != member,
                };
            }
            inside
        });
        if contours.is_empty() {
            Ok(None)
        } else {
            geometry(contours, regions.origin, regions.span).map(Some)
        }
    })
    .map_err(|_| "compound geometry could not be resolved at the shared precision".to_owned())?
}

pub(crate) fn pathfinder(
    layers: &[&Layer],
    mode: PathfinderMode,
) -> Result<Vec<(usize, Geometry)>, String> {
    catch_unwind(|| {
        let regions = Regions::from_layers(layers)?;
        let mut fragments = Vec::new();
        let front = layers.len() - 1;
        match mode {
            PathfinderMode::Divide => {
                let mut masks = BTreeSet::new();
                for edge in regions.topology.segment_indices() {
                    let side = edge.first_half();
                    masks.insert(regions.mask(regions.topology.winding_clockwise(side)));
                    masks.insert(regions.mask(regions.topology.winding_counter_clockwise(side)));
                }
                masks.remove(&0);
                if masks.len() > MAX_REGIONS {
                    return Err("pathfinder result has too many separate regions".into());
                }
                for mask in masks {
                    let paint = topmost(mask).expect("nonempty region");
                    regions.islands(
                        regions.contours(|region| region == mask),
                        paint,
                        &mut fragments,
                    )?;
                }
            }
            PathfinderMode::Trim | PathfinderMode::Crop => {
                let stop = if matches!(mode, PathfinderMode::Crop) {
                    front
                } else {
                    front + 1
                };
                for paint in 0..stop {
                    let contours = regions.contours(|mask| {
                        if matches!(mode, PathfinderMode::Crop) {
                            mask & (1 << front) != 0 && topmost(mask & !(1 << front)) == Some(paint)
                        } else {
                            topmost(mask) == Some(paint)
                        }
                    });
                    regions.islands(contours, paint, &mut fragments)?;
                }
            }
        }
        if fragments
            .iter()
            .map(|(_, fragment)| fragment.data.len())
            .sum::<usize>()
            > MAX_FRAGMENT_BYTES
        {
            return Err("Pathfinder output exceeds the combined fragment size limit".into());
        }
        fragments.sort_by_key(|(paint, _)| *paint);
        if fragments.is_empty() {
            return Err("pathfinder result is empty".into());
        }
        Ok(fragments)
    })
    .map_err(|_| "pathfinder geometry could not be resolved at the shared precision".to_owned())?
}

fn topmost(mask: u16) -> Option<usize> {
    (mask != 0).then(|| u16::BITS as usize - 1 - mask.leading_zeros() as usize)
}
