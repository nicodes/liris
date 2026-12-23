use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    reverb::{Reverb, Settings},
    sidechain::Detector,
};

pub(super) const MAX_INSERTS: usize = 8;
const MAX_DELAY: u32 = 10_000;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Insert {
    pub(super) effect: Effect,
    #[serde(default)]
    pub(super) bypass: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind", deny_unknown_fields)]
pub(super) enum Effect {
    Gain {
        db: f64,
    },
    Invert,
    TimeShift {
        samples: u32,
    },
    Rectifier {
        mode: Rectify,
        mix: f64,
        output_db: f64,
    },
    Compressor {
        threshold_db: f64,
        ratio: f64,
        attack_ms: f64,
        release_ms: f64,
        output_db: f64,
    },
    Reverb(Settings),
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Rectify {
    Half,
    Full,
}

pub(super) fn validate(inserts: &[Insert]) -> Result<(), String> {
    if inserts.len() > MAX_INSERTS {
        return Err(format!(
            "a mixer rack supports at most {MAX_INSERTS} inserts"
        ));
    }
    for insert in inserts {
        match insert.effect {
            Effect::Gain { db } if !(-96.0..=24.0).contains(&db) => {
                return Err("gain insert accepts -96 to 24 dB".into());
            }
            Effect::TimeShift { samples } if samples > MAX_DELAY => {
                return Err(format!("time shift accepts 0 to {MAX_DELAY} samples"));
            }
            Effect::Rectifier { mix, output_db, .. }
                if !(0.0..=1.0).contains(&mix) || !(-24.0..=12.0).contains(&output_db) =>
            {
                return Err("rectifier accepts mix 0 to 1 and output -24 to 12 dB".into());
            }
            Effect::Compressor {
                threshold_db,
                ratio,
                attack_ms,
                release_ms,
                output_db,
            } if !(-72.0..=0.0).contains(&threshold_db)
                || !(1.0..=100.0).contains(&ratio)
                || !(0.05..=200.0).contains(&attack_ms)
                || !(5.0..=2000.0).contains(&release_ms)
                || !(-24.0..=24.0).contains(&output_db) =>
            {
                return Err("compressor accepts threshold -72 to 0 dB, ratio 1 to 100, attack 0.05 to 200 ms, release 5 to 2000 ms and output -24 to 24 dB".into());
            }
            Effect::Reverb(settings) => settings.validate()?,
            _ => (),
        }
    }
    Ok(())
}

pub(super) fn tail(inserts: &[Insert], rate: u32) -> usize {
    inserts
        .iter()
        .filter(|insert| !insert.bypass)
        .filter_map(|insert| match insert.effect {
            Effect::TimeShift { samples } => Some(samples as usize),
            Effect::Reverb(settings) => Some(settings.tail_frames(rate)),
            _ => None,
        })
        .sum()
}

/// Its output depends on everything before, but it stays linear.
pub(super) fn recursive(inserts: &[Insert]) -> bool {
    inserts
        .iter()
        .any(|insert| !insert.bypass && matches!(insert.effect, Effect::Reverb(_)))
}

/// Cost of one frame, where a gain is one.
pub(super) fn work(inserts: &[Insert]) -> u64 {
    inserts
        .iter()
        .map(|insert| match insert.effect {
            Effect::Reverb(_) if !insert.bypass => 64,
            _ => 1,
        })
        .sum()
}

pub(super) fn nonlinear(inserts: &[Insert]) -> bool {
    inserts.iter().any(|insert| {
        !insert.bypass
            && match insert.effect {
                Effect::Rectifier { mix, .. } => mix != 0.0,
                Effect::Compressor { ratio, .. } => ratio > 1.0,
                _ => false,
            }
    })
}

pub(super) struct Rack(Vec<Processor>);

type Stereo = [f64; 2];

enum Processor {
    Multiply(f64),
    Delay {
        ring: Vec<Stereo>,
        head: usize,
    },
    Rectifier {
        mode: Rectify,
        mix: f64,
        gain: f64,
        decay: f64,
        previous_input: Stereo,
        previous_output: Stereo,
    },
    Compressor {
        detector: Detector,
        gain: f64,
    },
    Reverb(Box<Reverb>),
}

impl Rack {
    pub(super) fn new(inserts: &[Insert], rate: u32) -> Self {
        let gain = |db| 10_f64.powf(db / 20.0);
        Self(
            inserts
                .iter()
                .filter(|insert| !insert.bypass)
                .filter_map(|insert| match insert.effect {
                    Effect::Gain { db } => Some(Processor::Multiply(gain(db))),
                    Effect::Invert => Some(Processor::Multiply(-1.0)),
                    Effect::TimeShift { samples: 0 } => None,
                    Effect::TimeShift { samples } => Some(Processor::Delay {
                        ring: vec![[0.0; 2]; samples as usize],
                        head: 0,
                    }),
                    Effect::Rectifier {
                        mode,
                        mix,
                        output_db,
                    } => Some(Processor::Rectifier {
                        mode,
                        mix,
                        gain: gain(output_db),
                        decay: (-std::f64::consts::TAU * 10.0 / f64::from(rate)).exp(),
                        previous_input: [0.0; 2],
                        previous_output: [0.0; 2],
                    }),
                    Effect::Compressor {
                        threshold_db,
                        ratio,
                        attack_ms,
                        release_ms,
                        output_db,
                    } => Some(Processor::Compressor {
                        detector: Detector::with_parameters(
                            threshold_db,
                            ratio,
                            attack_ms,
                            release_ms,
                            rate,
                        ),
                        gain: gain(output_db),
                    }),
                    Effect::Reverb(settings) => {
                        Some(Processor::Reverb(Box::new(Reverb::new(&settings, rate))))
                    }
                })
                .collect(),
        )
    }

    pub(super) fn frame(&mut self, mut signal: Stereo) -> Stereo {
        for effect in &mut self.0 {
            signal = match effect {
                Processor::Multiply(gain) => signal.map(|sample| sample * *gain),
                Processor::Delay { ring, head } => {
                    let output = std::mem::replace(&mut ring[*head], signal);
                    *head = (*head + 1) % ring.len();
                    output
                }
                Processor::Rectifier {
                    mode,
                    mix,
                    gain,
                    decay,
                    previous_input,
                    previous_output,
                } => std::array::from_fn(|index| {
                    let sample = signal[index];
                    let rectified = match mode {
                        Rectify::Half => sample.max(0.0),
                        Rectify::Full => sample.abs(),
                    };
                    let wet = rectified - previous_input[index] + *decay * previous_output[index];
                    previous_input[index] = rectified;
                    previous_output[index] = wet;
                    (sample * (1.0 - *mix) + wet * *mix) * *gain
                }),
                Processor::Compressor { detector, gain } => {
                    // Both sides share one gain, so that the image stays in place.
                    let gain = *gain * detector.gain(signal[0].abs().max(signal[1].abs()));
                    signal.map(|sample| sample * gain)
                }
                Processor::Reverb(reverb) => reverb.frame(signal),
            };
        }
        signal
    }
}

/// Describes the executable-free built-in mixer inserts and their parameters.
pub fn mixer_effect_catalog() -> Value {
    json!({"maximum_inserts":MAX_INSERTS,"effects":[
        {"kind":"gain","label":"Gain","parameters":[{"id":"db","label":"Gain (dB)","default":0,"min":-96,"max":24,"step":"any"}]},
        {"kind":"invert","label":"Invert polarity","parameters":[]},
        {"kind":"time_shift","label":"Time shift","parameters":[{"id":"samples","label":"Delay (samples)","default":0,"min":0,"max":MAX_DELAY,"step":1}]},
        {"kind":"rectifier","label":"Rectifier","parameters":[
            {"id":"mode","label":"Mode","default":"full","choices":[{"value":"half","label":"Half wave"},{"value":"full","label":"Full wave"}]},
            {"id":"mix","label":"Wet mix","default":1,"min":0,"max":1,"step":"any"},
            {"id":"output_db","label":"Output (dB)","default":0,"min":-24,"max":12,"step":"any"}
        ]},
        {"kind":"compressor","label":"Compressor","parameters":[
            {"id":"threshold_db","label":"Threshold (dB)","default":-18,"min":-72,"max":0,"step":"any"},
            {"id":"ratio","label":"Ratio","default":3,"min":1,"max":100,"step":"any"},
            {"id":"attack_ms","label":"Attack (ms)","default":10,"min":0.05,"max":200,"step":"any"},
            {"id":"release_ms","label":"Release (ms)","default":150,"min":5,"max":2000,"step":"any"},
            {"id":"output_db","label":"Output (dB)","default":0,"min":-24,"max":24,"step":"any"}
        ]},
        {"kind":"reverb","label":"Reverb","parameters":[
            {"id":"t60","label":"Fall of 60 dB (s)","default":2,"min":0.1,"max":30,"step":"any"},
            {"id":"pre_delay_ms","label":"Pre-delay (ms)","default":20,"min":0,"max":500,"step":"any"},
            {"id":"damping_hz","label":"Damping (Hz)","default":6000,"min":500,"max":20000,"step":"any"},
            {"id":"size","label":"Size","default":1,"min":0.2,"max":3,"step":"any"},
            {"id":"low_cut_hz","label":"Low cut (Hz)","default":120,"min":10,"max":1000,"step":"any"},
            {"id":"wet_db","label":"Wet (dB)","default":0,"min":-96,"max":24,"step":"any"},
            {"id":"dry","label":"Dry share","default":0,"min":0,"max":1,"step":"any"}
        ]}
    ]})
}
