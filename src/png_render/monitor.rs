//! Display-only channels and exposure from a rendered Video frame.
use serde::{Deserialize, Serialize};

use super::encode_png;
use crate::Document;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum MonitorChannel {
    #[default]
    Rgb,
    RgbStraight,
    Alpha,
    Red,
    Green,
    Blue,
}

impl MonitorChannel {
    fn component(self) -> Option<usize> {
        match self {
            Self::Red => Some(0),
            Self::Green => Some(1),
            Self::Blue => Some(2),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct VideoMonitorOptions {
    pub view: MonitorChannel,
    pub exposure: f64,
    pub colorized: bool,
}

impl VideoMonitorOptions {
    fn validate(self) -> Result<(), String> {
        if !(-6.0..=6.0).contains(&self.exposure) {
            return Err("Monitor exposure needs a finite value from -6 to 6 stops".into());
        }
        if self.colorized && self.view.component().is_none() {
            return Err("Colorized display requires an isolated red, green or blue channel".into());
        }
        if matches!(self.view, MonitorChannel::Alpha) && self.exposure != 0.0 {
            return Err("Monitor exposure applies to RGB color, not alpha coverage".into());
        }
        Ok(())
    }
}

#[derive(Serialize)]
pub struct VideoMonitorReport {
    frame: u32,
    board: String,
    board_size: [f64; 2],
    sample_size: [u32; 2],
    render_scale: f64,
    options: VideoMonitorOptions,
    transfer: &'static str,
    coverage: &'static str,
    point: Option<MonitorPoint>,
}

#[derive(Serialize)]
struct MonitorPoint {
    xy: [u32; 2],
    source_rgba: [u8; 4],
    display_rgba: [u8; 4],
}

fn exposure_lut(stops: f64) -> [u8; 256] {
    let gain = stops.exp2();
    std::array::from_fn(|i| {
        if stops == 0.0 {
            return i as u8;
        }
        let s = i as f64 / 255.0;
        let linear = if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        };
        let value = (linear * gain).clamp(0.0, 1.0);
        let code = if value <= 0.0031308 {
            value * 12.92
        } else {
            1.055 * value.powf(1.0 / 2.4) - 0.055
        };
        (code * 255.0).round() as u8
    })
}

fn display(source: [u8; 4], options: VideoMonitorOptions, lut: &[u8; 256]) -> [u8; 4] {
    let alpha = source[3];
    if matches!(options.view, MonitorChannel::Alpha) {
        return [alpha, alpha, alpha, 255];
    }
    let rgb = if alpha == 0 {
        [0; 3]
    } else {
        [source[0], source[1], source[2]].map(|code| lut[usize::from(code)])
    };
    if let Some(index) = options.view.component() {
        let value = rgb[index];
        let mut pixel = if options.colorized {
            [0, 0, 0, 255]
        } else {
            [value, value, value, 255]
        };
        pixel[index] = value;
        pixel
    } else {
        [
            rgb[0],
            rgb[1],
            rgb[2],
            if matches!(options.view, MonitorChannel::Rgb) {
                alpha
            } else {
                255
            },
        ]
    }
}

impl Document {
    /// Read and optionally render a display diagnostic. No monitor data is saved.
    pub fn video_monitor(
        &self,
        frame: u32,
        board: Option<&str>,
        options: VideoMonitorOptions,
        point: Option<[u32; 2]>,
        png: bool,
    ) -> Result<(VideoMonitorReport, Option<Vec<u8>>), String> {
        options.validate()?;
        let mut sample = self.diagnostic_video_sample(frame, board)?;
        let lut = exposure_lut(options.exposure);
        let [width, height] = sample.size;
        let point = point
            .map(|xy @ [x, y]| {
                if x >= width || y >= height {
                    return Err(format!(
                        "Monitor point is outside the {width} × {height} sampled frame"
                    ));
                }
                let i = (y as usize * width as usize + x as usize) * 4;
                let source: [u8; 4] = sample.pixels[i..i + 4]
                    .try_into()
                    .expect("bounded sample pixel");
                Ok(MonitorPoint {
                    xy,
                    source_rgba: source,
                    display_rgba: display(source, options, &lut),
                })
            })
            .transpose()?;
        let png = if png {
            for pixel in sample.pixels.chunks_exact_mut(4) {
                let source: [u8; 4] = (&*pixel).try_into().expect("RGBA pixel");
                pixel.copy_from_slice(&display(source, options, &lut));
            }
            Some(encode_png(width, height, sample.pixels)?)
        } else {
            None
        };
        Ok((
            VideoMonitorReport {
                frame,
                board: sample.board.id,
                board_size: [sample.board.width, sample.board.height],
                sample_size: sample.size,
                render_scale: sample.scale,
                options,
                transfer: "8-bit sRGB through linear light scaled by 2^exposure; endpoints clamp; alpha is coverage",
                coverage: "RGB preserves rendered alpha. RGB straight and isolated RGB are opaque displays. Alpha zero has no recoverable RGB and displays black.",
                point,
            },
            png,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_preserves_coverage_or_explicitly_shows_it() {
        let pixels = [64, 128, 192, 128];
        let lift = exposure_lut(1.0);
        let original = display(
            pixels,
            VideoMonitorOptions {
                exposure: 1.0,
                ..Default::default()
            },
            &lift,
        );
        assert_eq!(original, [90, 176, 255, 128]);
        let alpha = display(
            pixels,
            VideoMonitorOptions {
                view: MonitorChannel::Alpha,
                ..Default::default()
            },
            &lift,
        );
        assert_eq!(alpha, [128, 128, 128, 255]);
        let straight = display(
            [55, 77, 99, 0],
            VideoMonitorOptions {
                view: MonitorChannel::RgbStraight,
                ..Default::default()
            },
            &lift,
        );
        assert_eq!(straight, [0, 0, 0, 255]);
        let green = display(
            pixels,
            VideoMonitorOptions {
                view: MonitorChannel::Green,
                exposure: 1.0,
                colorized: true,
            },
            &lift,
        );
        assert_eq!(green, [0, 176, 0, 255]);
        assert!(
            VideoMonitorOptions {
                view: MonitorChannel::Alpha,
                exposure: 1.0,
                ..Default::default()
            }
            .validate()
            .is_err()
        );
    }
}
