#[derive(Clone, Copy)]
pub(super) struct Equation {
    pub(super) value: [f32; 4],
    pub(super) boundary: [f32; 4],
    pub(super) active_neighbors: u8,
    pub(super) neighbor_count: u8,
}

impl Default for Equation {
    fn default() -> Self {
        Self {
            value: [0.0; 4],
            boundary: [0.0; 4],
            active_neighbors: 0,
            neighbor_count: 4,
        }
    }
}

pub(super) const MAX_SWEEPS: usize = 192;

/// Adds a harmonic correction to a replacement field while fixing its
/// differences with the target at the observed boundary.
pub(super) fn relax(
    cells: &mut [Equation],
    active: &[usize],
    pitch: usize,
    sweeps: usize,
    mut charge: impl FnMut(usize) -> Result<(), String>,
) -> Result<(), String> {
    for _ in 0..sweeps {
        charge(active.len())?;
        let mut movement = 0.0_f32;
        for &index in active {
            let cell = cells[index];
            let mut sum = cell.boundary;
            for (side, neighbor) in [index - 1, index + 1, index - pitch, index + pitch]
                .into_iter()
                .enumerate()
            {
                if cell.active_neighbors & (1 << side) != 0 {
                    for (total, value) in sum.iter_mut().zip(cells[neighbor].value) {
                        *total += value;
                    }
                }
            }
            let weight = 1.0 / f32::from(cell.neighbor_count);
            for ((new, old), sum) in cells[index].value.iter_mut().zip(cell.value).zip(sum) {
                let delta = 1.8 * (sum * weight - old);
                *new = old + delta;
                movement = movement.max(delta.abs());
            }
        }
        if movement < 0.002 {
            break;
        }
    }
    Ok(())
}
