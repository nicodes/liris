//! Moments in a signal: clicks, silences and the starts of hits.
use super::spectrum::Spectrum;

/// Finds single-sample jumps in an otherwise smooth passage. A drum with a hard
/// attack stays bright after its first sample, so it is not a click.
pub(super) struct ClickFinder {
    past: Option<[[f64; 2]; 4]>,
    jumps: Vec<f32>,
    offset: usize,
    pub(super) found: Vec<usize>,
}

const CLICK_FLOOR: f32 = 0.004;
const CLICK_RATIO: f32 = 6.0;
const CLICK_WIDTH: usize = 10;
const CLICK_REACH: usize = 2_400;
const CLICK_BLOCK: usize = 1 << 16;

impl ClickFinder {
    /// `from_silence` tells that the first frame follows digital silence.
    pub(super) fn new(from_silence: bool) -> Self {
        Self {
            past: from_silence.then_some([[0.0; 2]; 4]),
            jumps: vec![0.0; CLICK_REACH],
            offset: 0,
            found: Vec::new(),
        }
    }

    pub(super) fn push(&mut self, frame: [f64; 2]) {
        let past = self.past.get_or_insert([frame; 4]);
        past.rotate_left(1);
        past[3] = frame;
        let jump = (0..2)
            .map(|channel| {
                let step = |index: usize| past[index + 1][channel] - past[index][channel];
                let mut steps = [step(0), step(1), step(2)];
                steps.sort_by(f64::total_cmp);
                (step(1) - steps[1]).abs()
            })
            .fold(0.0, f64::max);
        self.jumps.push(jump as f32);
        if self.jumps.len() >= CLICK_BLOCK {
            self.scan();
        }
    }

    pub(super) fn finish(&mut self) {
        let last = *self.past.get_or_insert([[0.0; 2]; 4]).last().unwrap();
        for _ in 0..CLICK_REACH + 1 {
            self.push(last);
        }
        self.scan();
        self.jumps = Vec::new();
    }

    fn scan(&mut self) {
        let end = self.jumps.len().saturating_sub(CLICK_REACH);
        for at in CLICK_REACH..end {
            let jump = self.jumps[at];
            if jump < CLICK_FLOOR
                || self.jumps[at - CLICK_WIDTH..at]
                    .iter()
                    .any(|&other| other >= jump)
                || self.jumps[at + 1..=at + CLICK_WIDTH]
                    .iter()
                    .any(|&other| other > jump)
            {
                continue;
            }
            let quiet = |range: &[f32]| range.iter().all(|&other| other * CLICK_RATIO < jump);
            if quiet(&self.jumps[at - CLICK_REACH..at - CLICK_WIDTH])
                && quiet(&self.jumps[at + CLICK_WIDTH + 1..=at + CLICK_REACH])
            {
                // The step under test ends one frame behind the newest frame.
                self.found
                    .push((self.offset + at - CLICK_REACH).saturating_sub(1));
            }
        }
        if end > CLICK_REACH {
            self.jumps.drain(..end - CLICK_REACH);
            self.offset += end - CLICK_REACH;
        }
    }
}

/// Mean power of both channels in blocks of ten milliseconds.
pub(super) fn power_blocks(frames: &[[f32; 2]], rate: u32) -> Vec<f64> {
    frames
        .chunks(rate as usize / 100)
        .map(|block| {
            block
                .iter()
                .map(|&[left, right]| f64::from(left).powi(2) + f64::from(right).powi(2))
                .sum::<f64>()
                / (2 * block.len()) as f64
        })
        .collect()
}

/// Spans below -60 dBFS that last for at least 0.3 s, in blocks of ten milliseconds.
pub(super) fn silences(blocks: &[f64]) -> Vec<(usize, usize)> {
    const FLOOR: f64 = 1e-6;
    let mut found = Vec::new();
    let mut start = None;
    for (index, power) in blocks.iter().copied().chain([1.0]).enumerate() {
        if power < FLOOR {
            start.get_or_insert(index);
        } else if let Some(from) = start.take()
            && index - from >= 30
        {
            found.push((from, index));
        }
    }
    found
}

/// The start of a hit, with the total rise of its bands in dB.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Onset {
    pub(super) frame: usize,
    pub(super) rise_db: f64,
}

pub(super) fn onsets(frames: &[[f32; 2]], rate: u32) -> Vec<Onset> {
    const WINDOW: usize = 1024;
    const EDGES: [f64; 13] = [
        30.0, 100.0, 200.0, 400.0, 800.0, 1_200.0, 1_800.0, 2_700.0, 4_000.0, 6_000.0, 9_000.0,
        13_000.0, 20_000.0,
    ];
    const BANDS: usize = EDGES.len() - 1;
    const NEAR: usize = 8;
    let hop = rate as usize / 200;
    let mut spectrum = Spectrum::new(WINDOW);
    let bin_hz = f64::from(rate) / WINDOW as f64;
    let mut levels: Vec<[f64; BANDS]> = (0..=frames.len() / hop)
        .map(|index| {
            let from = index as isize * hop as isize - WINDOW as isize / 2;
            let lead = from.min(0).unsigned_abs();
            let mut bands = [0.0; BANDS];
            spectrum.measure(
                std::iter::repeat_n([0.0; 2], lead).chain(
                    frames[from.max(0) as usize..]
                        .iter()
                        .map(|frame| frame.map(f64::from)),
                ),
                |bin, power| {
                    let hz = bin as f64 * bin_hz;
                    let band = EDGES.partition_point(|&edge| edge <= hz);
                    if (1..=BANDS).contains(&band) {
                        bands[band - 1] += power;
                    }
                },
            );
            bands
        })
        .collect();
    let peak = levels.iter().flatten().copied().fold(0.0, f64::max);
    if peak < 1e-9 {
        return Vec::new();
    }
    let floor = 10.0 * peak.log10() - 55.0;
    for level in levels.iter_mut().flatten() {
        *level = (10.0 * level.max(1e-30).log10()).max(floor);
    }
    let rises: Vec<f64> = (0..levels.len())
        .map(|at| {
            (0..BANDS)
                .map(|band| {
                    let before = (1..=4)
                        .map(|back| {
                            at.checked_sub(back)
                                .map_or(floor, |index| levels[index][band])
                        })
                        .fold(floor, f64::max);
                    (levels[at][band] - before).max(0.0)
                })
                .sum()
        })
        .collect();
    let mut found: Vec<Onset> = Vec::new();
    for (at, &rise) in rises.iter().enumerate() {
        let around = &rises[at.saturating_sub(NEAR)..(at + NEAR + 1).min(rises.len())];
        if rise < 14.0 || around.iter().any(|&other| other > rise) {
            continue;
        }
        // The end of a tone adds a little sound to the quiet bands, but the
        // passage loses power.
        let total = |index: usize| {
            levels[index]
                .iter()
                .map(|level| 10.0_f64.powf(level / 10.0))
                .sum::<f64>()
        };
        let after = (at + NEAR).min(levels.len() - 1);
        if rise < 40.0 && total(after) < 0.5 * total(at.saturating_sub(NEAR)) {
            continue;
        }
        let mut long = rises[at.saturating_sub(70)..(at + 70).min(rises.len())].to_vec();
        let middle = long.len() / 2;
        let usual = *long.select_nth_unstable_by(middle, f64::total_cmp).1;
        if rise < 8.0 + 3.0 * usual {
            continue;
        }
        let frame = attack(frames, at * hop, WINDOW);
        if found
            .last()
            .is_none_or(|last| frame > last.frame + NEAR * hop)
        {
            found.push(Onset {
                frame,
                rise_db: rise,
            });
        }
    }
    found
}

/// The first sample of a hit near the center of the window that found it.
///
/// The sound before the hit predicts each next sample. A tone or a chord follows
/// its prediction, so the first samples that miss it belong to the new sound,
/// also if that sound is low or much quieter. A smooth attack can be found at its
/// end, because its beginning still follows the prediction.
fn attack(frames: &[[f32; 2]], center: usize, window: usize) -> usize {
    const SMOOTH: usize = 48;
    let lead = window / 2;
    // The signal is silent before its first frame.
    let origin = center as isize - 3 * window as isize;
    let sample = |index: usize, channel: usize| {
        usize::try_from(origin + index as isize)
            .ok()
            .and_then(|at| frames.get(at))
            .map_or(0.0, |frame| f64::from(frame[channel]))
    };
    let from = 2 * window - lead;
    // An end that is cut is not a hit.
    let to = (4 * window).min((frames.len() as isize - origin).max(0) as usize);
    let mut misses = vec![0.0; to.saturating_sub(from)];
    if misses.len() <= lead {
        return center.min(frames.len().saturating_sub(1));
    }
    for channel in 0..2 {
        let sound: Vec<f64> = (0..to).map(|at| sample(at, channel)).collect();
        let weights = prediction(&sound[..2 * window]);
        for (miss, at) in misses.iter_mut().zip(from..) {
            *miss += weights
                .iter()
                .zip(sound[..=at].iter().rev())
                .map(|(weight, value)| weight * value)
                .sum::<f64>()
                .abs();
        }
    }
    let mut sum = 0.0;
    let smooth: Vec<f64> = misses
        .iter()
        .enumerate()
        .map(|(index, value)| {
            sum += value - index.checked_sub(SMOOTH).map_or(0.0, |old| misses[old]);
            sum
        })
        .collect();
    let base = smooth[SMOOTH..lead].iter().copied().fold(0.0, f64::max);
    let peak = smooth.iter().copied().fold(0.0, f64::max);
    let threshold = (1.5 * base).max(base + 0.05 * (peak - base));
    let Some(crossing) = (lead..smooth.len()).find(|&at| smooth[at] > threshold) else {
        return center.min(frames.len() - 1);
    };
    // The sum crosses its threshold some samples after the first miss.
    let first = (crossing - SMOOTH..=crossing)
        .find(|&at| misses[at] > threshold / SMOOTH as f64)
        .unwrap_or(crossing);
    usize::try_from(origin + (from + first) as isize)
        .unwrap_or(0)
        .min(frames.len().saturating_sub(1))
}

/// Weights of a sample and those before it, whose sum is near zero while the sound
/// goes on as in `past`. This is linear prediction with the Levinson recursion.
fn prediction(past: &[f64]) -> [f64; 33] {
    let step = std::f64::consts::TAU / (past.len() + 1) as f64;
    let faded: Vec<f64> = past
        .iter()
        .enumerate()
        .map(|(at, value)| value * (0.5 - 0.5 * (step * (at + 1) as f64).cos()))
        .collect();
    let likeness: [f64; 33] =
        std::array::from_fn(|lag| faded.iter().zip(&faded[lag..]).map(|(a, b)| a * b).sum());
    let mut weights = [0.0; 33];
    weights[0] = 1.0;
    let mut error = likeness[0] * (1.0 + 1e-9) + 1e-12;
    for order in 1..weights.len() {
        let sum: f64 = (0..order)
            .map(|index| weights[index] * likeness[order - index])
            .sum();
        let reflection = -sum / error;
        let before = weights;
        for index in 1..=order {
            weights[index] += reflection * before[order - index];
        }
        error *= 1.0 - reflection * reflection;
    }
    weights
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    fn render(frames: usize, wave: impl Fn(usize) -> f64) -> Vec<[f32; 2]> {
        (0..frames).map(|at| [wave(at) as f32; 2]).collect()
    }

    fn clicks(frames: &[[f32; 2]]) -> Vec<usize> {
        let mut finder = ClickFinder::new(true);
        for frame in frames {
            finder.push(frame.map(f64::from));
        }
        finder.finish();
        finder.found
    }

    fn noise(at: usize) -> f64 {
        let mut value = (at as u64).wrapping_mul(0x9e3779b97f4a7c15);
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
        (value >> 40) as f64 / f64::from(1 << 23) - 1.0
    }

    #[test]
    fn a_cut_tone_clicks_but_ramps_drums_and_noise_do_not() {
        let tone = |at: usize| 0.3 * (TAU * 441.0 * at as f64 / 48_000.0).sin();
        // The tone is near its crest at the cut.
        let cut = render(100_000, |at| if at < 80_027 { tone(at) } else { 0.0 });
        assert_eq!(clicks(&cut), [80_027]);
        let faded = render(100_000, |at| {
            tone(at) * ((80_027_f64 - at as f64) / 480.0).clamp(0.0, 1.0)
        });
        assert_eq!(clicks(&faded), [0usize; 0]);
        let drum = render(100_000, |at| {
            let t = at as f64 / 48_000.0;
            0.9 * (TAU * 60.0 * t + 3.0 * (1.0 - (-40.0 * t).exp())).sin()
                * (-9.0 * t).exp()
                * (t / 0.001).min(1.0)
        });
        assert_eq!(clicks(&drum), [0usize; 0]);
        let hat = render(100_000, |at| {
            noise(at) * (-(at as f64) / 2_000.0).exp() * 0.4
        });
        assert_eq!(clicks(&hat), [0usize; 0]);
    }

    #[test]
    fn onsets_of_low_and_high_hits_are_within_two_milliseconds() {
        let starts = [4_800, 28_800, 52_800, 64_800, 76_800];
        let mix = render(120_000, |at| {
            starts
                .iter()
                .enumerate()
                .filter(|(_, start)| at >= **start)
                .map(|(index, start)| {
                    let t = (at - start) as f64 / 48_000.0;
                    if index % 2 == 0 {
                        0.7 * (TAU * 62.0 * t).sin() * (-5.0 * t).exp() * (t / 0.002).min(1.0)
                    } else {
                        0.2 * noise(at) * (-30.0 * t).exp()
                    }
                })
                .sum::<f64>()
                + 0.02 * (TAU * 220.0 * at as f64 / 48_000.0).sin()
        });
        let found = onsets(&mix, 48_000);
        let hits: Vec<_> = found.iter().filter(|onset| onset.frame > 1_000).collect();
        assert_eq!(hits.len(), starts.len(), "{found:?}");
        for (onset, start) in hits.iter().zip(starts) {
            assert!(onset.frame.abs_diff(start) < 96, "{onset:?} {start}");
        }
    }

    #[test]
    fn a_hit_at_the_first_sample_or_below_a_chord_starts_within_its_attack() {
        let tone = |hz: f64, t: f64| (TAU * hz * t).sin();
        let chord = |t: f64| 0.2 * (tone(110.0, t) + tone(164.8, t) + tone(440.0, t));
        const ATTACK: usize = 96;
        let starts = [0, 24_000, 48_000, 72_000];
        let mix = render(100_000, |at| {
            let kicks: f64 = starts
                .iter()
                .filter(|&&start| at >= start)
                .map(|&start| {
                    let t = (at - start) as f64 / 48_000.0;
                    let attack = ((at - start) as f64 / ATTACK as f64).min(1.0);
                    0.5 * tone(50.0, t) * (-9.0 * t).exp() * attack
                })
                .sum();
            let t = at as f64 / 48_000.0;
            kicks + chord(t) * (t / 0.1).min(1.0)
        });
        for start in starts {
            // The strongest rise can be before or after the start.
            for center in [start.saturating_sub(240), start, start + 240, start + 480] {
                let found = attack(&mix, center, 1024);
                assert!(
                    found.abs_diff(start) <= ATTACK + 1,
                    "{found} {start} {center}"
                );
            }
        }
    }

    #[test]
    fn silences_need_three_tenths_of_a_second() {
        let mut blocks = vec![0.1; 100];
        blocks[10..39].fill(0.0);
        blocks[50..80].fill(1e-9);
        assert_eq!(silences(&blocks), [(50, 80)]);
    }
}
