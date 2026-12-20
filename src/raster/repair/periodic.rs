use super::{Color, Region, Repair, Work};

const MAX_SIDE: usize = 64;
const MAX_PERIOD: usize = 16;
const MAX_NOISE_SPAN: f64 = 16.0;
const MIN_CONTRAST: f64 = 2.0 * MAX_NOISE_SPAN;
const MIN_OBSERVATIONS: usize = 3;

#[derive(Clone, Default)]
struct Phase {
    low: Color,
    high: Color,
    sum: Color,
    count: usize,
}

impl Phase {
    fn push(&mut self, color: Color) -> bool {
        if self.count == 0 {
            self.low = color;
            self.high = color;
        }
        for (channel, value) in color.into_iter().enumerate() {
            self.low[channel] = self.low[channel].min(value);
            self.high[channel] = self.high[channel].max(value);
            if self.high[channel] - self.low[channel] > MAX_NOISE_SPAN {
                return false;
            }
            self.sum[channel] += value;
        }
        self.count += 1;
        true
    }

    fn mean(&self) -> Color {
        self.sum.map(|sum| sum / self.count as f64)
    }
}

impl Repair<'_> {
    pub(super) fn continue_noisy_pattern(
        &self,
        bounds: Region,
        output: &mut [u8],
        opacity: f64,
        work: &mut Work<'_>,
    ) -> Result<Option<bool>, String> {
        if self.mask.width.max(self.mask.height) > MAX_SIDE {
            return Ok(None);
        }
        let margin = 2 * MAX_PERIOD as i32;
        let ring = Region {
            min: std::array::from_fn(|i| (bounds.min[i] - margin).max(0)),
            max: std::array::from_fn(|i| (bounds.max[i] + margin).min(self.size[i])),
        };
        let span: [usize; 2] = std::array::from_fn(|i| (ring.max[i] - ring.min[i]) as usize);
        let area = span[0] * span[1];
        let target = self.mask.width * self.mask.height;
        for axis in 0..2 {
            let lines = span[1 - axis];
            for period in 2..=MAX_PERIOD {
                let phase_count = lines * period;
                let cost = area + phase_count * 2 + target * 2;
                // Keep most of the remaining work available for the ordinary
                // texture fill if the local context does not support a period.
                if work.remaining() / 4 < cost {
                    return Ok(None);
                }
                let slot = |point: [i32; 2]| {
                    let line = (point[1 - axis] - ring.min[1 - axis]) as usize;
                    line * period + point[axis] as usize % period
                };
                let mut phases = vec![Phase::default(); phase_count];
                work.charge(phases.len())?;
                let mut fits = true;
                for point in ring.points() {
                    work.charge(1)?;
                    if self.coverage(point) == 0.0 && !phases[slot(point)].push(self.color(point)) {
                        fits = false;
                        break;
                    }
                }
                if !fits {
                    continue;
                }
                let covered = || bounds.points().filter(|&point| self.coverage(point) > 0.0);
                work.charge(target)?;
                if !covered().all(|point| phases[slot(point)].count >= MIN_OBSERVATIONS) {
                    continue;
                }
                // A low-contrast fit can explain noise without reconstructing
                // a recurring feature. Require contrast within a scanline.
                work.charge(phase_count)?;
                if !phases.chunks_exact(period).any(has_contrast) {
                    continue;
                }
                work.charge(target)?;
                let mut changed = false;
                for point in covered() {
                    changed |= self.blend(output, point, phases[slot(point)].mean(), opacity);
                }
                return Ok(Some(changed));
            }
        }
        Ok(None)
    }
}

fn has_contrast(line: &[Phase]) -> bool {
    let mut lower = [f64::INFINITY; 4];
    let mut upper = [f64::NEG_INFINITY; 4];
    for phase in line.iter().filter(|phase| phase.count >= MIN_OBSERVATIONS) {
        for (i, mean) in phase.mean().into_iter().enumerate() {
            lower[i] = lower[i].min(mean);
            upper[i] = upper[i].max(mean);
        }
    }
    lower
        .into_iter()
        .zip(upper)
        .any(|(lo, hi)| hi - lo >= MIN_CONTRAST)
}
