use super::wav::Wave;

type Sample = [f64; 2];

/// A selected half-open window, addressed in playback order.
pub(super) struct Source<'a> {
    pcm: &'a [u8],
    sample_rate: usize,
    stride: usize,
    sample_bytes: usize,
    decode: fn(&[u8]) -> f64,
    reverse: bool,
}

impl<'a> Source<'a> {
    pub(super) fn new(wave: &'a Wave, begin: u32, end: u32, reverse: bool) -> Self {
        Self {
            pcm: wave.samples(begin, end - begin),
            sample_rate: wave.format.sample_rate as usize,
            stride: wave.format.stride(),
            sample_bytes: wave.format.depth.sample_bytes(),
            decode: wave.format.depth.decoder(),
            reverse,
        }
    }

    fn len(&self) -> usize {
        self.pcm.len() / self.stride
    }

    fn sample(&self, frame: usize) -> Sample {
        let index = if self.reverse {
            self.len() - 1 - frame
        } else {
            frame
        };
        let offset = index * self.stride;
        let bytes = &self.pcm[offset..offset + self.stride];
        let mut sample = [0.0; 2];
        for (value, raw) in sample.iter_mut().zip(bytes.chunks_exact(self.sample_bytes)) {
            *value = (self.decode)(raw);
        }
        sample
    }

    fn read(&self, start: usize, count: usize, buffer: &mut Vec<Sample>) {
        buffer.clear();
        buffer.extend((start..start + count).map(|frame| self.sample(frame)));
    }
}

/// Waveform similarity overlap-add. Decode only the previous grain and the
/// next search window. One offset and one crossfade serve both channels.
pub(super) fn stretch(
    source: &Source<'_>,
    frames: u32,
    mut write: impl FnMut(Sample) -> Result<(), String>,
) -> Result<(), String> {
    let output = frames as usize;
    let input = source.len();
    if output == 0 {
        return Ok(());
    }
    if input == 1 || output == 1 || input == output {
        for frame in 0..output {
            write(source.sample(frame.min(input - 1)))?;
        }
        return Ok(());
    }

    let search = source.sample_rate * 8 / 1000;
    let grain = (search * 3)
        .min(input.saturating_sub(1).max(1))
        .min(output.saturating_sub(1).max(1));
    let max_hop = (grain * 2 / 3).max(1);
    let output_range = output - grain;
    let input_range = input - grain;
    let steps = output_range.div_ceil(max_hop);
    let at = |step, range| ((step as u64 * range as u64) / steps as u64) as usize;

    let mut previous = Vec::with_capacity(grain);
    let mut candidates = Vec::with_capacity(grain + 2 * search);
    source.read(0, grain, &mut previous);
    for &sample in &previous[..at(1, output_range)] {
        write(sample)?;
    }

    for step in 1..=steps {
        let here = at(step, output_range);
        let hop = here - at(step - 1, output_range);
        let count = if step == steps {
            grain
        } else {
            at(step + 1, output_range) - here
        };
        let overlap = (grain - hop).min(count);
        let reference = &previous[hop..hop + overlap];

        // Anchoring the last grain also keeps the end of the trim audible.
        let expected = at(step, input_range);
        let radius = if step < steps { search } else { 0 };
        let low = expected.saturating_sub(radius);
        let high = (expected + radius).min(input_range);
        source.read(low, high - low + grain, &mut candidates);
        let best = align(reference, &candidates, expected - low, high - low);
        let current = &candidates[best..best + grain];
        for (index, &sample) in current[..count].iter().enumerate() {
            let sample = match reference.get(index) {
                Some(before) if overlap > 1 => {
                    let mix = index as f64 / (overlap - 1) as f64;
                    [
                        before[0] * (1.0 - mix) + sample[0] * mix,
                        before[1] * (1.0 - mix) + sample[1] * mix,
                    ]
                }
                _ => sample,
            };
            write(sample)?;
        }
        previous.copy_from_slice(current);
    }
    Ok(())
}

fn align(reference: &[Sample], search: &[Sample], expected: usize, last: usize) -> usize {
    if last == 0 || reference.len() < 4 {
        return expected;
    }
    let score = |offset, stride| {
        let (dot, energy) = reference
            .iter()
            .zip(&search[offset..])
            .step_by(stride)
            .fold((0.0, 0.0), |(dot, energy), (a, b)| {
                (
                    dot + a[0] * b[0] + a[1] * b[1],
                    energy + b[0] * b[0] + b[1] * b[1],
                )
            });
        // Reference energy is constant within this pass, so it does not
        // affect offset selection. A silent candidate has zero similarity.
        if energy > 0.0 {
            dot / energy.sqrt()
        } else {
            0.0
        }
    };
    let search_best = |offsets: std::iter::StepBy<std::ops::RangeInclusive<usize>>,
                       seed: usize,
                       stride: usize| {
        let mut best = seed;
        let mut top = score(seed, stride);
        for offset in offsets {
            let candidate = score(offset, stride);
            if candidate > top
                || (candidate == top && offset.abs_diff(expected) < best.abs_diff(expected))
            {
                best = offset;
                top = candidate;
            }
        }
        best
    };
    // Coarse positions and sparse correlation keep work proportional to the
    // output length. The refinement uses every sample around the best offset.
    let coarse = search_best((0..=last).step_by(4), expected, 8);
    search_best(
        (coarse.saturating_sub(3)..=(coarse + 3).min(last)).step_by(1),
        coarse,
        1,
    )
}
