use std::f64::consts::PI;

pub(super) const FILTER_TAPS: usize = 33;

pub(super) struct Filter {
    kernel: [f64; FILTER_TAPS],
    ring: [[f64; 2]; FILTER_TAPS],
    head: usize,
}

impl Filter {
    pub(super) fn new(cutoff: u32, rate: u32) -> Self {
        Self::with_kernel(low_pass_kernel(cutoff, rate))
    }

    pub(super) fn with_kernel(kernel: [f64; FILTER_TAPS]) -> Self {
        Self {
            kernel,
            ring: [[0.0; 2]; FILTER_TAPS],
            head: 0,
        }
    }

    pub(super) fn frame(&mut self, input: [f64; 2]) -> [f64; 2] {
        self.ring[self.head] = input;
        let mut out = [0.0; 2];
        let samples = self.ring[..=self.head]
            .iter()
            .rev()
            .chain(self.ring[self.head + 1..].iter().rev());
        for (weight, sample) in self.kernel.iter().zip(samples) {
            out[0] += sample[0] * weight;
            out[1] += sample[1] * weight;
        }
        self.head = (self.head + 1) % FILTER_TAPS;
        out
    }
}

pub(super) fn low_pass_kernel(cutoff: u32, rate: u32) -> [f64; FILTER_TAPS] {
    // Symmetric, causal FIR with finite history. A range render can
    // reconstruct exactly the same preceding samples as a full render.
    let cutoff = 2.0 * f64::from(cutoff) / f64::from(rate);
    let half = FILTER_TAPS / 2;
    let mut kernel = std::array::from_fn(|index| {
        let at = index as f64 - half as f64;
        let phase = PI * at * cutoff;
        let sinc = if phase == 0.0 {
            1.0
        } else {
            phase.sin() / phase
        };
        let window = PI * at / half as f64;
        sinc * (0.42 + 0.5 * window.cos() + 0.08 * (2.0 * window).cos())
    });
    let sum = kernel.iter().sum::<f64>();
    for value in &mut kernel {
        *value /= sum;
    }
    kernel
}
