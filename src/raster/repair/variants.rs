use crate::raster::heal_solver::{Equation, MAX_SWEEPS, relax};

use super::{
    Color, FULL_PATCH, Point, Region, Repair, RepairMethod, Work, matching::Patch,
    structure::Structure,
};

const TEXTURE_SIZE: i32 = 8;
const TEXTURE_STRIDE: i32 = TEXTURE_SIZE / 2;
const MAX_TEXTURE_SAMPLES: usize = 128;
const MAX_PERIOD: usize = 16;
enum Guidance {
    Arc(super::arc::Guide),
    Patch(Patch, Region),
    Texture {
        samples: [Vec<TextureSample>; 2],
        structure: Option<Structure>,
    },
    Tone,
}

struct TextureSample {
    origin: Point,
    mean: Color,
}

impl Repair<'_> {
    pub(super) fn fill_guided_arc(
        &self,
        context: Region,
        points: [[f64; 2]; 3],
        output: &mut [u8],
        opacity: f64,
        work: &mut Work<'_>,
    ) -> Result<bool, String> {
        let model = super::arc::Guide::fit(self, context, points, work)?;
        self.diffuse(output, opacity, Guidance::Arc(model), work)
    }

    pub(super) fn fill_with_method(
        &self,
        method: RepairMethod,
        preserve_edges: bool,
        output: &mut [u8],
        opacity: f64,
        work: &mut Work<'_>,
    ) -> Result<bool, String> {
        let Some(bounds) = self.covered_bounds(self.bounds) else {
            return Ok(false);
        };
        if let Some(changed) = self.repeat_texture(bounds, output, opacity, work)? {
            return Ok(changed);
        }
        if preserve_edges
            && matches!(method, RepairMethod::Texture)
            && let Some(changed) = self.continue_noisy_pattern(bounds, output, opacity, work)?
        {
            return Ok(changed);
        }
        let small = self.mask.width.max(self.mask.height) <= FULL_PATCH;
        let guidance = match method {
            // Use one shared structural repair for multiple dabs so a drag
            // doesn't leave seams between separately matched patches.
            RepairMethod::Proximity if self.mask.dab_count > 1 => {
                return self.fill(output, opacity, work);
            }
            RepairMethod::Proximity => {
                let patch = if small {
                    self.find_proximity_patch(bounds, work)?
                } else {
                    None
                };
                patch.map_or(Guidance::Tone, |patch| Guidance::Patch(patch, bounds))
            }
            RepairMethod::Texture => {
                let patch = if small {
                    self.find_patch(bounds, work)?
                } else {
                    None
                };
                if let Some(patch) = patch.filter(|patch| patch.is_texture_guide()) {
                    Guidance::Patch(patch, bounds)
                } else {
                    let structure = if preserve_edges {
                        self.textured_boundary(bounds, work)?
                    } else {
                        None
                    };
                    let samples = self.texture_samples(bounds, structure.as_ref(), work)?;
                    Guidance::Texture { samples, structure }
                }
            }
            RepairMethod::ContentAware => return self.fill(output, opacity, work),
            RepairMethod::GuidedArc | RepairMethod::GuidedCorner | RepairMethod::EdgeRepair => {
                unreachable!("guided repairs use the explicit geometry path")
            }
        };
        self.diffuse(output, opacity, guidance, work)
    }

    fn repeat_texture(
        &self,
        bounds: Region,
        output: &mut [u8],
        opacity: f64,
        work: &mut Work<'_>,
    ) -> Result<Option<bool>, String> {
        if self.mask.width.max(self.mask.height) > 128 {
            return Ok(None);
        }
        let margin = 2 * MAX_PERIOD as i32;
        let ring = Region {
            min: std::array::from_fn(|i| (bounds.min[i] - margin).max(0)),
            max: std::array::from_fn(|i| (bounds.max[i] + margin).min(self.size[i])),
        };
        for axis in 0..2 {
            let rows = (ring.max[1 - axis] - ring.min[1 - axis]) as usize;
            for period in 1..=MAX_PERIOD {
                let slot = |point: Point| {
                    (point[1 - axis] - ring.min[1 - axis]) as usize * period
                        + point[axis] as usize % period
                };
                let mut phases = vec![None; rows * period];
                let mut counts = vec![0_u16; phases.len()];
                let mut matches = true;
                for point in ring.points() {
                    work.charge(1)?;
                    if self.coverage(point) > 0.0 {
                        continue;
                    }
                    let i = slot(point);
                    let color = self.color(point);
                    if phases[i].is_some_and(|prior| prior != color) {
                        matches = false;
                        break;
                    }
                    phases[i] = Some(color);
                    counts[i] += 1;
                }
                if !matches {
                    continue;
                }
                // Ignore constant rows and columns. Only continue a pattern
                // if each needed phase has at least two clean observations.
                if period == 1 {
                    break;
                }
                work.charge(self.mask.width * self.mask.height * 2)?;
                let covered = || bounds.points().filter(|&p| self.coverage(p) > 0.0);
                if !covered().all(|point| counts[slot(point)] >= 2) {
                    continue;
                }
                let mut changed = false;
                for point in covered() {
                    let color = phases[slot(point)].expect("validated texture phase");
                    changed |= self.blend(output, point, color, opacity);
                }
                return Ok(Some(changed));
            }
        }
        Ok(None)
    }

    fn diffuse(
        &self,
        output: &mut [u8],
        opacity: f64,
        guidance: Guidance,
        work: &mut Work<'_>,
    ) -> Result<bool, String> {
        let pitch = self.mask.width + 2;
        let len = pitch * (self.mask.height + 2);
        work.charge(len * 10)?;
        let mut cells = vec![Equation::default(); len];
        let mut active = Vec::new();
        let mut mean = [0.0; 4];
        let mut constraints = 0;
        for point in self.bounds.points().filter(|&p| self.coverage(p) > 0.0) {
            let x = (point[0] - self.bounds.min[0]) as usize;
            let y = (point[1] - self.bounds.min[1]) as usize;
            let index = (y + 1) * pitch + x + 1;
            active.push(index);
            let cell = &mut cells[index];
            for (side, neighbor) in [
                [point[0] - 1, point[1]],
                [point[0] + 1, point[1]],
                [point[0], point[1] - 1],
                [point[0], point[1] + 1],
            ]
            .into_iter()
            .enumerate()
            {
                if self.coverage(neighbor) > 0.0 {
                    cell.active_neighbors |= 1 << side;
                } else if self.inside(neighbor) {
                    let color = self.color(neighbor);
                    let guide = guidance.boundary_color(self, neighbor);
                    for i in 0..4 {
                        let difference = color[i] - guide[i];
                        cell.boundary[i] += difference as f32;
                        mean[i] += difference;
                    }
                    constraints += 1;
                } else {
                    // The image edge has no observed color. Mirror the
                    // unknown pixel in the solve instead of introducing black.
                    cell.neighbor_count -= 1;
                }
            }
        }
        if constraints == 0 {
            return Err("spot repair has insufficient clean nearby context".into());
        }
        let initial = mean.map(|value| (value / f64::from(constraints)) as f32);
        for &index in &active {
            cells[index].value = initial;
        }

        // Harmonic correction makes a nearby exemplar meet the target tones.
        // When few sweeps fit the work budget, the mean correction gives a
        // stable initial estimate over a large or elongated stroke.
        let sweeps = (work.remaining() / active.len()).min(MAX_SWEEPS);
        relax(&mut cells, &active, pitch, sweeps, |count| {
            work.charge(count)
        })?;
        let mut changed = false;
        for index in active {
            let point = [
                self.bounds.min[0] + (index % pitch - 1) as i32,
                self.bounds.min[1] + (index / pitch - 1) as i32,
            ];
            let color = guidance.interior_color(self, point);
            let healed = std::array::from_fn(|i| color[i] + f64::from(cells[index].value[i]));
            changed |= self.blend(output, point, healed, opacity);
        }
        Ok(changed)
    }

    fn texture_samples(
        &self,
        bounds: Region,
        structure: Option<&Structure>,
        work: &mut Work<'_>,
    ) -> Result<[Vec<TextureSample>; 2], String> {
        let margin = 20;
        let ring = Region {
            min: [
                (bounds.min[0] - margin).max(0),
                (bounds.min[1] - margin).max(0),
            ],
            max: [
                (bounds.max[0] + margin).min(self.size[0] - TEXTURE_SIZE + 1),
                (bounds.max[1] + margin).min(self.size[1] - TEXTURE_SIZE + 1),
            ],
        };
        let mut origins: [Vec<Point>; 2] = [Vec::new(), Vec::new()];
        for point in ring.points().step_by(3) {
            work.charge(1)?;
            let sample = texture_region(point);
            if self.occupied(sample) {
                continue;
            }
            let side = if let Some(model) = structure {
                let [x, y] = sample.max.map(|v| v - 1);
                let side = model.side(point);
                if [[x, y], [point[0], y], [x, point[1]]]
                    .into_iter()
                    .any(|p| model.side(p) != side)
                {
                    continue;
                }
                side
            } else {
                0
            };
            origins[side].push(point);
        }
        let size = TEXTURE_SIZE * TEXTURE_SIZE;
        let limit = if structure.is_some() {
            MAX_TEXTURE_SAMPLES / 2
        } else {
            MAX_TEXTURE_SAMPLES
        };
        let mut texture: [Vec<TextureSample>; 2] = [Vec::new(), Vec::new()];
        for (samples, origins) in texture.iter_mut().zip(origins) {
            let count = origins.len().min(limit);
            work.charge(count * size as usize * 3)?;
            samples.extend((0..count).filter_map(|n| {
                let origin = origins[n * origins.len() / count];
                let sample = texture_region(origin);
                let mut mean = [0.0; 4];
                let mut edge_count = 0;
                let mut peak = 0.0_f64;
                for [x, y] in sample.points() {
                    let color = self.color([x, y]);
                    for (total, value) in mean.iter_mut().zip(color) {
                        *total += value / f64::from(size);
                    }
                    for neighbor in [[x + 1, y], [x, y + 1]] {
                        if neighbor[0] >= sample.max[0] || neighbor[1] >= sample.max[1] {
                            continue;
                        }
                        let gradient = color
                            .iter()
                            .zip(self.color(neighbor))
                            .map(|(a, b)| (a - b).abs())
                            .fold(0.0_f64, f64::max);
                        peak = peak.max(gradient);
                        edge_count += u32::from(gradient > 12.0);
                    }
                }
                // Avoid breaking a single high-contrast edge into repeated
                // texture fragments, while retaining recurring detail.
                ((peak < 42.0 || edge_count >= 18)
                    && structure.is_none_or(|model| model.accepts_tone(origin, mean)))
                .then_some(TextureSample { origin, mean })
            }));
        }
        Ok(texture)
    }
}

impl Guidance {
    fn boundary_color(&self, repair: &Repair<'_>, point: Point) -> Color {
        match self {
            Self::Arc(guide) => guide.color(point),
            Self::Patch(patch, bounds) => {
                let limit =
                    std::array::from_fn(|i| point[i].clamp(bounds.min[i], bounds.max[i] - 1));
                patch
                    .sample(repair, point)
                    .or_else(|| patch.sample(repair, limit))
                    .unwrap_or([0.0; 4])
            }
            Self::Texture {
                structure: Some(model),
                ..
            } => model.color(point),
            _ => [0.0; 4],
        }
    }

    fn interior_color(&self, repair: &Repair<'_>, point: Point) -> Color {
        match self {
            Self::Texture { samples, structure } => {
                let side = structure.as_ref().map_or(0, |model| model.side(point));
                let base = self.boundary_color(repair, point);
                let samples = &samples[side];
                if samples.is_empty() {
                    return base;
                }
                let detail = texture_detail(repair, point, samples);
                std::array::from_fn(|i| base[i] + detail[i])
            }
            _ => self.boundary_color(repair, point),
        }
    }
}

fn texture_detail(repair: &Repair<'_>, [x, y]: Point, samples: &[TextureSample]) -> Color {
    let axis = |coordinate: i32| {
        let block = coordinate.div_euclid(TEXTURE_STRIDE);
        let position = coordinate.rem_euclid(TEXTURE_STRIDE);
        let weight = (f64::from(position) + 0.5) / f64::from(TEXTURE_STRIDE);
        [
            (block - 1, position + TEXTURE_STRIDE, 1.0 - weight),
            (block, position, weight),
        ]
    };
    let mut detail = [0.0; 4];
    let mut weight_squared = 0.0;
    for (by, dy, wy) in axis(y + repair.texture_origin[1]) {
        for (bx, dx, wx) in axis(x + repair.texture_origin[0]) {
            // Stable source choice for a block and a smooth overlap with the
            // other three blocks. Base tone and alpha come from the solve.
            let hash = (bx as u32).wrapping_mul(0x9e3779b9) ^ (by as u32).wrapping_mul(0x85ebca6b);
            let hash = (hash ^ (hash >> 16)).wrapping_mul(0x7feb352d);
            let sample = &samples[(hash ^ (hash >> 15)) as usize % samples.len()];
            let color = repair.color([sample.origin[0] + dx, sample.origin[1] + dy]);
            let weight = wx * wy;
            for i in 0..3 {
                detail[i] += (color[i] - sample.mean[i]) * weight;
            }
            weight_squared += weight * weight;
        }
    }
    let gain = weight_squared.sqrt().recip().min(1.55);
    detail.map(|value| gain * value)
}

fn texture_region(point: Point) -> Region {
    Region {
        min: point,
        max: point.map(|v| v + TEXTURE_SIZE),
    }
}
