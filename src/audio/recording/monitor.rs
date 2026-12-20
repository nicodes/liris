use std::io::{self, Read, Write};

use serde::{Serialize, Serializer};

use crate::audio::fir::{FILTER_TAPS, Filter, low_pass_kernel};

use super::PcmCapture;

const BLOCK_FRAMES: usize = 128;

#[derive(Clone, Copy)]
pub struct MonitorOptions {
    pub gain_db: f64,
    pub meter_ms: u32,
    pub max_frames: u32,
}

/// Fixed, project-independent coefficients for the first-party wet monitor.
#[derive(Serialize)]
pub struct MonitorFilterPlan {
    version: u8,
    kind: &'static str,
    sample_rate: u32,
    cutoff_hz: u32,
    #[serde(serialize_with = "serialize_taps")]
    taps: [f64; FILTER_TAPS],
}

fn serialize_taps<S: Serializer>(
    taps: &[f64; FILTER_TAPS],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    taps.as_slice().serialize(serializer)
}

impl MonitorFilterPlan {
    pub fn low_pass(sample_rate: u32, cutoff_hz: u32) -> Result<Self, String> {
        if !matches!(sample_rate, 44_100 | 48_000) {
            return Err("Wet monitoring requires a 44100 or 48000 Hz stream".into());
        }
        if !(500..=12_000).contains(&cutoff_hz) {
            return Err("Monitor low-pass cutoff must be 500–12000 Hz".into());
        }
        Ok(Self {
            version: 1,
            kind: "low_pass_fir",
            sample_rate,
            cutoff_hz,
            taps: low_pass_kernel(cutoff_hz, sample_rate),
        })
    }
}

#[derive(Serialize)]
pub struct MonitorMeter {
    pub frames: u32,
    pub through: u32,
    pub input_peak: Vec<f64>,
    pub monitor_peak: Vec<f64>,
}

impl PcmCapture {
    /// Streams attenuated PCM and separately reports raw input and monitor peaks.
    pub fn monitor(
        self,
        options: MonitorOptions,
        input: impl Read,
        output: impl Write,
        report: impl FnMut(MonitorMeter) -> Result<(), String>,
    ) -> Result<(), String> {
        self.monitor_with_filter(options, None, input, output, report)
    }

    /// The optional filter affects the monitor output only.
    pub fn monitor_with_filter(
        self,
        options: MonitorOptions,
        plan: Option<MonitorFilterPlan>,
        mut input: impl Read,
        mut output: impl Write,
        mut report: impl FnMut(MonitorMeter) -> Result<(), String>,
    ) -> Result<(), String> {
        if plan
            .as_ref()
            .is_some_and(|plan| plan.sample_rate != self.rate)
        {
            return Err("Monitor filter sample rate must match the PCM stream".into());
        }
        let mut filter = plan.map(|plan| Filter::with_kernel(plan.taps));
        if !(-96.0..=0.0).contains(&options.gain_db) {
            return Err("Monitor gain must be between -96 and 0 dB".into());
        }
        if !(20..=1000).contains(&options.meter_ms)
            || !(1..=self.max_frames()).contains(&options.max_frames)
        {
            return Err(
                "Monitor meter interval must be 20–1000 ms and the frame cap must fit 30 seconds"
                    .into(),
            );
        }

        let meter_frames = (self.rate * options.meter_ms).div_ceil(1000);
        let gain = 10_f64.powf(options.gain_db / 20.0);
        let channels = usize::from(self.channels);
        let stride = self.stride();
        let decode = self.depth.decoder();
        let mut buffer = [0_u8; BLOCK_FRAMES * 8];
        let mut samples = Vec::with_capacity(BLOCK_FRAMES * stride);
        let mut peaks = Peaks::default();
        let mut frames = 0;
        let mut tail = 0;
        while frames < options.max_frames {
            let end = (options.max_frames - frames).min(BLOCK_FRAMES as u32) as usize * stride;
            let read = match input.read(&mut buffer[tail..end]) {
                Ok(0) => break,
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(format!("Could not read monitor PCM: {error}")),
            };
            let received = tail + read;
            let complete = received / stride * stride;
            let mut meter = None;
            samples.clear();
            for frame in buffer[..complete].chunks_exact(stride) {
                let mut raw = [0.0; 2];
                for (channel, sample) in frame.chunks_exact(self.depth.sample_bytes()).enumerate() {
                    let value = decode(sample);
                    if !(-1.0..=1.0).contains(&value) {
                        return Err("Monitor float PCM must be finite and between -1 and 1".into());
                    }
                    raw[channel] = value;
                    peaks.input[channel] = peaks.input[channel].max(value.abs());
                }
                let filtered = filter.as_mut().map_or(raw, |filter| filter.frame(raw));
                for (channel, value) in filtered.into_iter().take(channels).enumerate() {
                    let heard = value.clamp(-1.0, 1.0) * gain;
                    peaks.monitor[channel] = peaks.monitor[channel].max(heard.abs());
                    self.depth.encode(heard, &mut samples, "monitor PCM")?;
                }
                frames += 1;
                peaks.frames += 1;
                if peaks.frames == meter_frames {
                    meter = Some(peaks.take(channels, frames));
                }
            }
            if !samples.is_empty() {
                output
                    .write_all(&samples)
                    .and_then(|()| output.flush())
                    .map_err(|error| format!("Could not write monitor PCM: {error}"))?;
            }
            if let Some(meter) = meter {
                report(meter)?;
            }
            buffer.copy_within(complete..received, 0);
            tail = received - complete;
        }
        if tail != 0 {
            return Err("Monitor PCM ended inside an interleaved frame".into());
        }
        if frames == 0 {
            return Err("Monitor PCM input contained no frames".into());
        }
        if peaks.frames > 0 {
            report(peaks.take(channels, frames))?;
        }
        Ok(())
    }
}

#[derive(Default)]
struct Peaks {
    frames: u32,
    input: [f64; 2],
    monitor: [f64; 2],
}

impl Peaks {
    fn take(&mut self, channels: usize, through: u32) -> MonitorMeter {
        let peaks = std::mem::take(self);
        MonitorMeter {
            frames: peaks.frames,
            through,
            input_peak: peaks.input[..channels].to_vec(),
            monitor_peak: peaks.monitor[..channels].to_vec(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    struct Fragmented {
        bytes: io::Cursor<Vec<u8>>,
        heard: Rc<RefCell<Vec<u8>>>,
    }

    impl Read for Fragmented {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if self.bytes.position() >= 8 {
                // Frames already available in fragmented reads must be audible
                // before the producer is asked to deliver another small chunk.
                assert!(!self.heard.borrow().is_empty());
            }
            let count = out.len().min(3);
            self.bytes.read(&mut out[..count])
        }
    }

    struct Heard(Rc<RefCell<Vec<u8>>>);

    impl Write for Heard {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn monitor_streams_fragmented_frames_and_reports_contiguous_peak_windows() {
        let input = PcmCapture::new(8000, 2, "s16le").unwrap();
        let bytes = (0..390)
            .flat_map(|index| {
                if index < 160 {
                    [16000_i16, -8000]
                } else {
                    [8000, -24000]
                }
                .into_iter()
                .flat_map(i16::to_le_bytes)
            })
            .collect::<Vec<_>>();
        let heard = Rc::new(RefCell::new(Vec::new()));
        let reader = Fragmented {
            bytes: io::Cursor::new(bytes),
            heard: Rc::clone(&heard),
        };
        let mut meters = Vec::new();
        input
            .monitor(
                MonitorOptions {
                    gain_db: -20.0,
                    meter_ms: 20,
                    max_frames: 350,
                },
                reader,
                Heard(Rc::clone(&heard)),
                |meter| {
                    meters.push(meter);
                    Ok(())
                },
            )
            .unwrap();
        let rendered = heard.borrow();
        assert_eq!(rendered.len(), 350 * 4);
        assert_eq!(
            &rendered[..4],
            [1600_i16.to_le_bytes(), (-800_i16).to_le_bytes()].concat()
        );
        assert_eq!(
            &rendered[160 * 4..161 * 4],
            [800_i16.to_le_bytes(), (-2400_i16).to_le_bytes()].concat()
        );
        assert_eq!(
            meters
                .iter()
                .map(|meter| (meter.frames, meter.through))
                .collect::<Vec<_>>(),
            [(160, 160), (160, 320), (30, 350)]
        );
        assert_eq!(meters[0].input_peak, [16000.0 / 32768.0, 8000.0 / 32768.0]);
        assert_eq!(meters[0].monitor_peak, [1600.0 / 32768.0, 800.0 / 32768.0]);
        assert_eq!(meters[1].input_peak, [8000.0 / 32768.0, 24000.0 / 32768.0]);
    }

    #[test]
    fn wet_monitor_preserves_frame_count_and_channel_identity_across_blocks() {
        for (rate, channels) in [(44_100, 1), (48_000, 2)] {
            let input = PcmCapture::new(rate, channels, "f32le").unwrap();
            let options = MonitorOptions {
                gain_db: -20.0,
                meter_ms: 20,
                max_frames: 1300,
            };
            let mut samples = vec![0.0_f32; 1300 * usize::from(channels)];
            samples[127 * usize::from(channels)] = 0.75;
            let bytes: Vec<u8> = samples
                .iter()
                .flat_map(|sample| sample.to_le_bytes())
                .collect();
            let mut heard = Vec::new();
            let mut meters = Vec::new();
            let plan = MonitorFilterPlan::low_pass(rate, 2300).unwrap();
            let impulse = plan.taps;
            input
                .monitor_with_filter(
                    options,
                    Some(plan),
                    bytes.as_slice(),
                    &mut heard,
                    |window| {
                        meters.push(window);
                        Ok(())
                    },
                )
                .unwrap();
            assert_eq!(heard.len(), bytes.len());
            for (index, sample) in heard.chunks_exact(4).enumerate() {
                let expected = if index % usize::from(channels) == 0 {
                    let frame = index / usize::from(channels);
                    frame
                        .checked_sub(127)
                        .and_then(|at| impulse.get(at))
                        .map_or(0.0, |tap| (tap * 0.75 * 0.1) as f32)
                } else {
                    0.0
                };
                assert_eq!(f32::from_le_bytes(sample.try_into().unwrap()), expected);
            }
            assert_eq!(meters[0].frames, rate / 50);
            assert_eq!(meters[0].input_peak[0], 0.75);
            assert!(meters[0].monitor_peak[0] > 0.0 && meters[0].monitor_peak[0] < 0.075);
            assert_eq!(meters.last().unwrap().through, 1300);
            if channels == 2 {
                assert_eq!(meters[0].monitor_peak[1], 0.0);
            }
        }
    }

    #[test]
    fn wet_monitor_refuses_unsupported_plan_before_streaming() {
        assert!(MonitorFilterPlan::low_pass(96_000, 2300).is_err());
        assert!(MonitorFilterPlan::low_pass(48_000, 499).is_err());
        assert!(MonitorFilterPlan::low_pass(48_000, 12_001).is_err());
        let input = PcmCapture::new(48_000, 1, "f32le").unwrap();
        let options = MonitorOptions {
            gain_db: -24.0,
            meter_ms: 50,
            max_frames: 1,
        };
        let mut heard = Vec::new();
        let plan = MonitorFilterPlan::low_pass(44_100, 2300).unwrap();
        let result = input.monitor_with_filter(
            options,
            Some(plan),
            [0_u8; 4].as_slice(),
            &mut heard,
            |_| Ok(()),
        );
        assert!(result.unwrap_err().contains("sample rate"));
        assert!(heard.is_empty());
    }

    #[test]
    fn monitor_refuses_partial_frames_and_nonfinite_samples() {
        let input = PcmCapture::new(48000, 2, "f32le").unwrap();
        let options = MonitorOptions {
            gain_db: -6.0,
            meter_ms: 50,
            max_frames: 4,
        };
        let mut output = Vec::new();
        let error = input
            .monitor(options, [0_u8; 3].as_slice(), &mut output, |_| Ok(()))
            .unwrap_err();
        assert!(error.contains("interleaved frame"));
        let nonfinite = [f32::NAN.to_le_bytes(), 0.0f32.to_le_bytes()].concat();
        let error = input
            .monitor(options, nonfinite.as_slice(), &mut output, |_| Ok(()))
            .unwrap_err();
        assert!(error.contains("finite"));
        assert!(output.is_empty());
    }
}
