//! Radix-two transform shared by correlation and spectrum measurements.
use std::f64::consts::TAU;

pub(super) type Complex = [f64; 2];

pub(super) fn multiply(a: Complex, b: Complex) -> Complex {
    [a[0] * b[0] - a[1] * b[1], a[0] * b[1] + a[1] * b[0]]
}

/// Precomputed rotations for repeated transforms of one power-of-two size.
pub(super) struct Fft {
    twiddles: Vec<Complex>,
}

impl Fft {
    pub(super) fn new(size: usize) -> Self {
        debug_assert!(size.is_power_of_two());
        Self {
            twiddles: (0..size / 2)
                .map(|index| {
                    let (sin, cos) = (-TAU * index as f64 / size as f64).sin_cos();
                    [cos, sin]
                })
                .collect(),
        }
    }

    /// Transforms in place. The inverse is unscaled.
    pub(super) fn run(&self, values: &mut [Complex], inverse: bool) {
        let n = values.len();
        debug_assert_eq!(n / 2, self.twiddles.len());
        let bits = n.trailing_zeros();
        if bits == 0 {
            return;
        }
        for i in 0..n {
            let j = i.reverse_bits() >> (usize::BITS - bits);
            if j > i {
                values.swap(i, j);
            }
        }
        let sign = if inverse { -1. } else { 1. };
        for stage in 1..=bits {
            let width = 1 << stage;
            let stride = n / width;
            for segment in values.chunks_exact_mut(width) {
                let (low, high) = segment.split_at_mut(width / 2);
                let turns = self.twiddles.iter().step_by(stride);
                for ((a, b), turn) in low.iter_mut().zip(high).zip(turns) {
                    let rotated = multiply(*b, [turn[0], sign * turn[1]]);
                    *b = [a[0] - rotated[0], a[1] - rotated[1]];
                    *a = [a[0] + rotated[0], a[1] + rotated[1]];
                }
            }
        }
    }
}
