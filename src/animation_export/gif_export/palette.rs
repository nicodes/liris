use std::collections::HashMap;

const BIN_COUNT: usize = 1 << 15;

fn rgb(pixel: &[u8]) -> [u8; 3] {
    [pixel[0], pixel[1], pixel[2]]
}

pub(super) fn indexed(rgba: &[u8], transparent: bool) -> (Vec<u8>, Vec<u8>) {
    let mut palette = Vec::with_capacity(256 * 3);
    if transparent {
        palette.extend([0; 3]);
    }
    let mut colors = HashMap::with_capacity(256);
    let mut indices = Vec::with_capacity(rgba.len() / 4);
    for pixel in rgba.chunks_exact(4) {
        if transparent && pixel[3] < 128 {
            indices.push(0);
            continue;
        }
        let color = rgb(pixel);
        if let Some(&index) = colors.get(&color) {
            indices.push(index);
            continue;
        }
        if palette.len() == 256 * 3 {
            // Drop the partial image before building the bounded histogram.
            drop(indices);
            return quantize(rgba, transparent);
        }
        let index = (palette.len() / 3) as u8;
        palette.extend(color);
        colors.insert(color, index);
        indices.push(index);
    }
    (palette, indices)
}

fn bin(color: [u8; 3]) -> u16 {
    let [r, g, b] = color.map(|value| u16::from(value >> 3));
    (r << 10) | (g << 5) | b
}

#[derive(Clone, Default)]
struct Histogram {
    count: u32,
    sum: [u32; 3],
}

struct Color {
    bin: u16,
    histogram: Histogram,
}

impl Color {
    fn level(&self, axis: usize) -> usize {
        usize::from((self.bin >> ((2 - axis) * 5)) & 31)
    }
}

struct ColorBox<'a> {
    colors: &'a mut [Color],
    axis: usize,
    score: u64,
}

impl<'a> ColorBox<'a> {
    fn new(colors: &'a mut [Color]) -> Self {
        let mut min = [31; 3];
        let mut max = [0; 3];
        let mut weight = 0;
        for color in colors.iter() {
            weight += u64::from(color.histogram.count);
            for axis in 0..3 {
                let level = color.level(axis);
                min[axis] = min[axis].min(level);
                max[axis] = max[axis].max(level);
            }
        }
        let ranges = [max[0] - min[0], max[1] - min[1], max[2] - min[2]];
        let axis = (0..3).max_by_key(|&axis| ranges[axis]).unwrap();
        Self {
            colors,
            axis,
            score: weight * ranges[axis] as u64,
        }
    }

    fn split(self) -> (Self, Self) {
        let mut weights = [0_u32; 32];
        let mut counts = [0_usize; 32];
        for color in self.colors.iter() {
            let level = color.level(self.axis);
            weights[level] += color.histogram.count;
            counts[level] += 1;
        }
        let half = weights.iter().sum::<u32>().div_ceil(2);
        let mut accumulated = 0;
        let mut prefix = 0;
        for (weight, count) in weights.into_iter().zip(counts) {
            // Never empty either child, even if a single bin contains most pixels.
            if prefix != 0 && accumulated + weight >= half {
                break;
            }
            accumulated += weight;
            prefix += count;
        }
        let prefix = prefix.clamp(1, self.colors.len() - 1);
        self.colors
            .select_nth_unstable_by_key(prefix, |color| (color.level(self.axis), color.bin));
        let (left, right) = self.colors.split_at_mut(prefix);
        (Self::new(left), Self::new(right))
    }
}

fn quantize(rgba: &[u8], transparent: bool) -> (Vec<u8>, Vec<u8>) {
    let mut histogram = vec![Histogram::default(); BIN_COUNT];
    for pixel in rgba
        .chunks_exact(4)
        .filter(|pixel| !transparent || pixel[3] >= 128)
    {
        let entry = &mut histogram[usize::from(bin(rgb(pixel)))];
        entry.count += 1;
        for (sum, channel) in entry.sum.iter_mut().zip(pixel) {
            *sum += u32::from(*channel);
        }
    }
    let mut colors: Vec<_> = histogram
        .into_iter()
        .enumerate()
        .filter(|(_, entry)| entry.count != 0)
        .map(|(bin, histogram)| Color {
            bin: bin as u16,
            histogram,
        })
        .collect();
    let mut boxes = vec![ColorBox::new(&mut colors)];
    let capacity = 256 - usize::from(transparent);
    while boxes.len() < capacity {
        let next = boxes
            .iter()
            .enumerate()
            .filter(|(_, colors)| colors.score > 0)
            .max_by_key(|(_, colors)| colors.score);
        let Some((index, _)) = next else { break };
        let (left, right) = boxes.swap_remove(index).split();
        boxes.push(left);
        boxes.push(right);
    }
    let mut map = vec![0; BIN_COUNT];
    let mut palette = Vec::with_capacity(256 * 3);
    if transparent {
        palette.extend([0; 3]);
    }
    for group in boxes {
        let index = (palette.len() / 3) as u8;
        let mut weight = 0_u64;
        let mut sums = [0_u64; 3];
        for color in group.colors {
            map[usize::from(color.bin)] = index;
            weight += u64::from(color.histogram.count);
            for (sum, value) in sums.iter_mut().zip(color.histogram.sum) {
                *sum += u64::from(value);
            }
        }
        palette.extend(sums.map(|sum| ((sum + weight / 2) / weight) as u8));
    }
    let indices = rgba
        .chunks_exact(4)
        .map(|pixel| {
            if transparent && pixel[3] < 128 {
                0
            } else {
                map[usize::from(bin(rgb(pixel)))]
            }
        })
        .collect();
    (palette, indices)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_palette_uses_all_available_colors_and_thresholds_alpha() {
        for transparent in [false, true] {
            let count = 256 - usize::from(transparent);
            let mut rgba: Vec<_> = (0..count)
                .flat_map(|value| [value as u8, 42, 132, 128])
                .collect();
            if transparent {
                rgba.extend([255, 198, 222, 127]);
            }
            let (palette, indices) = indexed(&rgba, transparent);
            assert_eq!(palette.len(), 768);
            for (pixel, index) in rgba.chunks_exact(4).zip(indices) {
                if pixel[3] < 128 {
                    assert_eq!(index, 0);
                } else {
                    let slot = usize::from(index) * 3;
                    assert_eq!(&palette[slot..slot + 3], &pixel[..3]);
                }
            }
        }
    }

    #[test]
    fn quantization_of_complex_color_is_bounded_deterministic_and_keeps_transparency() {
        let mut rgba: Vec<_> = (0..32)
            .flat_map(|r| {
                (0..32).flat_map(move |g| (0..32).flat_map(move |b| [r * 8, g * 8, b * 8, 255]))
            })
            .collect();
        rgba.extend([200, 50, 30, 127]);
        let (palette, indices) = indexed(&rgba, true);
        assert_eq!((palette.len(), indices.len()), (768, 32769));
        assert_eq!((palette.clone(), indices.clone()), indexed(&rgba, true));
        assert_eq!(indices[32768], 0);
        assert!(!indices[..32768].contains(&0));
        let absolute_error: u32 = rgba
            .chunks_exact(4)
            .zip(&indices[..32768])
            .map(|(pixel, &index)| {
                let slot = usize::from(index) * 3;
                pixel
                    .iter()
                    .zip(&palette[slot..slot + 3])
                    .map(|(&a, &b)| u32::from(a.abs_diff(b)))
                    .sum::<u32>()
            })
            .sum();
        assert!(absolute_error < 12 * 3 * 32768);
    }
}
