//! Algorithmic reverb: an all-pass diffuser before a feedback delay network.
//! Nothing in it moves, so the sum of two reverbs is the reverb of the sum.
use std::f64::consts::TAU;

use serde::{Deserialize, Serialize};

const LINES: usize = 16;
/// Delays in ms at size 1. Their sample counts become odd and different.
const DELAYS_MS: [f64; LINES] = [
    29.7, 33.1, 36.9, 41.3, 44.1, 47.9, 51.7, 55.3, 59.9, 63.7, 67.3, 71.9, 75.7, 79.3, 83.9, 88.7,
];
const DIFFUSERS_MS: [[f64; 4]; 2] = [[4.77, 3.59, 12.73, 9.31], [5.03, 3.83, 12.11, 9.77]];
const DIFFUSION: f64 = 0.65;
const MAX_SIZE: f64 = 3.0;
const MAX_PRE_DELAY_MS: f64 = 500.0;

fn default_pre_delay() -> f64 {
    20.0
}
fn default_damping() -> f64 {
    6_000.0
}
fn default_size() -> f64 {
    1.0
}
fn default_low_cut() -> f64 {
    120.0
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Settings {
    /// Seconds in which the middle frequencies fall by 60 dB.
    t60: f64,
    #[serde(default = "default_pre_delay")]
    pre_delay_ms: f64,
    /// At this frequency the fall takes half of `t60`.
    #[serde(default = "default_damping")]
    damping_hz: f64,
    #[serde(default = "default_size")]
    size: f64,
    #[serde(default = "default_low_cut")]
    low_cut_hz: f64,
    #[serde(default)]
    wet_db: f64,
    /// Share of the input that stays. Use 0 on a bus that receives sends.
    #[serde(default)]
    dry: f64,
}

impl Settings {
    pub(super) fn validate(&self) -> Result<(), String> {
        if (0.1..=30.0).contains(&self.t60)
            && (0.0..=MAX_PRE_DELAY_MS).contains(&self.pre_delay_ms)
            && (500.0..=20_000.0).contains(&self.damping_hz)
            && (0.2..=MAX_SIZE).contains(&self.size)
            && (10.0..=1_000.0).contains(&self.low_cut_hz)
            && (-96.0..=24.0).contains(&self.wet_db)
            && (0.0..=1.0).contains(&self.dry)
        {
            return Ok(());
        }
        Err("reverb accepts t60 0.1 to 30 s, pre_delay_ms 0 to 500, damping_hz 500 to 20000, size 0.2 to 3, low_cut_hz 10 to 1000, wet_db -96 to 24 and dry 0 to 1".into())
    }

    /// Frames until the tail of the last sound has fallen by 60 dB.
    pub(super) fn tail_frames(&self, rate: u32) -> usize {
        ((self.t60 + self.pre_delay_ms / 1000.0) * f64::from(rate)).ceil() as usize
    }
}

struct Ring {
    samples: Vec<f64>,
    head: usize,
}

impl Ring {
    fn new(frames: usize) -> Self {
        Self {
            samples: vec![0.0; frames.max(1)],
            head: 0,
        }
    }

    fn oldest(&self) -> f64 {
        self.samples[self.head]
    }

    fn push(&mut self, sample: f64) {
        self.samples[self.head] = sample;
        self.head += 1;
        if self.head == self.samples.len() {
            self.head = 0;
        }
    }
}

struct Line {
    ring: Ring,
    gain: f64,
    /// Feedback of the one-pole low-pass that shortens the high frequencies.
    pole: f64,
    dull: f64,
}

pub(super) struct Reverb {
    pre: Option<[Ring; 2]>,
    low_cut: f64,
    lows: [f64; 2],
    diffusers: [[Ring; 4]; 2],
    lines: [Line; LINES],
    wet: f64,
    dry: f64,
}

/// Two rows of a Hadamard matrix. They keep the left and right tails different.
fn sign(row: usize, line: usize) -> f64 {
    if (row & line).count_ones().is_multiple_of(2) {
        1.0
    } else {
        -1.0
    }
}

impl Reverb {
    pub(super) fn new(settings: &Settings, rate: u32) -> Self {
        let rate = f64::from(rate);
        let frames = |ms: f64| (ms / 1000.0 * rate).round() as usize;
        let turn = TAU * settings.damping_hz.min(0.45 * rate) / rate;
        let mut energy = 0.0;
        let lines = DELAYS_MS.map(|ms| {
            let length = frames(ms * settings.size) | 1;
            let gain = 10.0_f64.powf(-3.0 * length as f64 / (settings.t60 * rate));
            energy += 1.0 - gain * gain;
            // The pole gives the filter the magnitude `gain` at the damping
            // frequency, so that one turn there loses twice the decibels.
            let square = gain * gain;
            let b = (1.0 - square * turn.cos()) / (1.0 - square);
            Line {
                ring: Ring::new(length),
                gain,
                pole: b - (b * b - 1.0).max(0.0).sqrt(),
                dull: 0.0,
            }
        });
        Self {
            pre: (settings.pre_delay_ms > 0.0).then(|| {
                let length = frames(settings.pre_delay_ms);
                [Ring::new(length), Ring::new(length)]
            }),
            low_cut: 1.0 - (-TAU * settings.low_cut_hz / rate).exp(),
            lows: [0.0; 2],
            diffusers: DIFFUSERS_MS.map(|side| side.map(|ms| Ring::new(frames(ms)))),
            lines,
            // A steady sound comes back with the power that it goes in with.
            wet: 10.0_f64.powf(settings.wet_db / 20.0) * (energy / LINES as f64).sqrt(),
            dry: settings.dry,
        }
    }

    pub(super) fn frame(&mut self, input: [f64; 2]) -> [f64; 2] {
        let mut fed = input;
        if let Some(pre) = &mut self.pre {
            for (sample, ring) in fed.iter_mut().zip(pre) {
                let delayed = ring.oldest();
                ring.push(*sample);
                *sample = delayed;
            }
        }
        for (side, sample) in fed.iter_mut().enumerate() {
            self.lows[side] += self.low_cut * (*sample - self.lows[side]);
            *sample -= self.lows[side];
            for ring in &mut self.diffusers[side] {
                let delayed = ring.oldest();
                let inner = *sample + DIFFUSION * delayed;
                ring.push(inner);
                *sample = delayed - DIFFUSION * inner;
            }
        }
        let mut turned = [0.0; LINES];
        let mut sum = 0.0;
        let mut output = [0.0; 2];
        for (index, (line, value)) in self.lines.iter_mut().zip(&mut turned).enumerate() {
            let oldest = line.ring.oldest();
            output[0] += sign(5, index) * oldest;
            output[1] += sign(6, index) * oldest;
            line.dull = oldest + line.pole * (line.dull - oldest);
            *value = line.dull * line.gain;
            sum += *value;
        }
        // The Householder matrix mixes all lines and loses no energy.
        let shared = sum * 2.0 / LINES as f64;
        for (index, (line, value)) in self.lines.iter_mut().zip(turned).enumerate() {
            line.ring
                .push(value - shared + fed[index % 2] * sign(9, index / 2));
        }
        std::array::from_fn(|side| {
            // Each side enters eight lines, and both outputs read all sixteen.
            self.dry * input[side] + output[side] * self.wet / 4.0
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(value: serde_json::Value) -> Settings {
        let settings: Settings = serde_json::from_value(value).unwrap();
        settings.validate().unwrap();
        settings
    }

    fn play(
        settings: &Settings,
        input: impl Fn(usize) -> [f64; 2],
        frames: usize,
    ) -> Vec<[f64; 2]> {
        let mut reverb = Reverb::new(settings, 48_000);
        (0..frames)
            .map(|index| reverb.frame(input(index)))
            .collect()
    }

    fn click(index: usize) -> [f64; 2] {
        if index == 0 { [1.0; 2] } else { [0.0; 2] }
    }

    fn noise(index: usize) -> [f64; 2] {
        let mut value = (index as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        [
            f64::from(value as u32 as i32) / 2_147_483_648.0,
            f64::from((value >> 32) as u32 as i32) / 2_147_483_648.0,
        ]
    }

    /// Seconds of a 60 dB fall near one frequency, from windows of 100 ms.
    fn t60(response: &[[f64; 2]], hz: f64, from: f64, to: f64) -> f64 {
        let level = |seconds: f64| {
            let start = (seconds * 48_000.0) as usize;
            let mut power = 0.0;
            for step in -20..=20 {
                let turn = TAU * (hz + f64::from(step) * 10.0) / 48_000.0;
                let (mut x, mut y) = (0.0, 0.0);
                for (index, frame) in response[start..start + 4_800].iter().enumerate() {
                    let window = (std::f64::consts::PI * index as f64 / 4_800.0).sin();
                    let (sin, cos) = (turn * index as f64).sin_cos();
                    x += frame[0] * cos * window;
                    y += frame[0] * sin * window;
                }
                power += x * x + y * y;
            }
            10.0 * power.log10()
        };
        60.0 * (to - from) / (level(from) - level(to))
    }

    fn power(frames: &[[f64; 2]]) -> f64 {
        frames.iter().flatten().map(|x| x * x).sum::<f64>() / frames.len() as f64
    }

    #[test]
    fn the_fall_has_its_time_and_the_highs_fall_in_half() {
        for (seconds, size) in [(1.5, 1.0), (4.0, 1.6), (0.8, 0.5)] {
            let settings =
                settings(serde_json::json!({"t60":seconds,"damping_hz":5000,"size":size}));
            let response = play(&settings, click, (seconds * 48_000.0) as usize + 9_600);
            let (from, to) = (0.15 * seconds + 0.05, 0.7 * seconds);
            let middle = t60(&response, 500.0, from, to);
            assert!(
                (middle / seconds - 1.0).abs() < 0.12,
                "{middle} for {seconds}"
            );
            let high = t60(&response, 5_000.0, from, 0.5 * seconds);
            assert!((high / seconds - 0.5).abs() < 0.08, "{high} for {seconds}");
        }
    }

    #[test]
    fn a_steady_noise_keeps_its_power_and_both_sides_differ() {
        let settings = settings(serde_json::json!({"t60":2,"damping_hz":20000,"low_cut_hz":10}));
        let output = play(&settings, noise, 48_000 * 5);
        let settled = &output[48_000 * 3..];
        let input: Vec<_> = (0..48_000).map(noise).collect();
        let change = 10.0 * (power(settled) / power(&input)).log10();
        assert!(change.abs() < 1.5, "{change}");
        let cross = settled.iter().map(|x| x[0] * x[1]).sum::<f64>() / settled.len() as f64;
        assert!((cross / (power(settled) / 2.0)).abs() < 0.15, "{cross}");
    }

    #[test]
    fn it_waits_for_the_pre_delay_and_then_becomes_dense() {
        let settings = settings(serde_json::json!({"t60":2,"pre_delay_ms":40}));
        let response = play(&settings, click, 24_000);
        let first = response.iter().position(|x| x[0].abs() > 1e-9).unwrap();
        assert!((1_920 + 1_400..1_920 + 2_000).contains(&first), "{first}");
        // In a dense tail about a third of the samples pass one deviation.
        let tail = &response[9_600..14_400];
        let deviation = (power(tail) / 2.0).sqrt();
        let outside = tail.iter().filter(|x| x[0].abs() > deviation).count();
        assert!(
            (0.25..0.38).contains(&(outside as f64 / tail.len() as f64)),
            "{outside}"
        );
    }

    #[test]
    fn the_sum_of_two_reverbs_is_the_reverb_of_the_sum() {
        let settings = settings(serde_json::json!({"t60":1,"dry":1}));
        let sine = |index: usize| [(index as f64 * 0.05).sin(), 0.0];
        let one = play(&settings, noise, 9_600);
        let two = play(&settings, sine, 9_600);
        let both = play(
            &settings,
            |index| std::array::from_fn(|side| noise(index)[side] + sine(index)[side]),
            9_600,
        );
        for ((one, two), both) in one.iter().zip(&two).zip(&both) {
            assert!((one[0] + two[0] - both[0]).abs() < 1e-12);
        }
    }
}
