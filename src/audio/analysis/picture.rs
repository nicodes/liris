//! One picture of a sound: pitch over time, level, hits and tracks.
use resvg::tiny_skia::{
    Color, FillRule, Paint, Path, PathBuilder, Pixmap, Rect, Stroke, Transform,
};

use super::{Analysis, spectrum, spectrum::Spectrum};
use crate::{docs::slides::render::Labels, png_render::encode_png};

const WIDTH: u32 = 1_600;
const LEFT: u32 = 96;
const RIGHT: u32 = 16;
const PLOT: u32 = WIDTH - LEFT - RIGHT;
const HEAD: u32 = 58;
const PITCHES: u32 = 440;
const LEVEL: u32 = 130;
const GAP: u32 = 26;
const LANE: u32 = 22;
const LOW_HZ: f64 = 27.5;
const HIGH_HZ: f64 = 16_000.0;
const DEPTH_DB: f64 = 70.0;
const FLOOR_DB: f64 = -60.0;
/// Dark to light stops of the sound colors.
const HEAT: [[f64; 3]; 7] = [
    [13.0, 14.0, 24.0],
    [49.0, 22.0, 92.0],
    [114.0, 31.0, 129.0],
    [183.0, 55.0, 121.0],
    [241.0, 96.0, 93.0],
    [254.0, 175.0, 119.0],
    [252.0, 250.0, 200.0],
];
const INK: [u8; 3] = [226, 226, 232];
const DIM: [u8; 3] = [146, 148, 162];
const AMBER: [u8; 3] = [255, 190, 60];
const CYAN: [u8; 3] = [90, 220, 235];
const RED: [u8; 3] = [255, 70, 70];

fn heat(value: f64) -> [u8; 3] {
    let at = value.clamp(0.0, 1.0) * (HEAT.len() - 1) as f64;
    let index = (at as usize).min(HEAT.len() - 2);
    let mix = at - index as f64;
    std::array::from_fn(|channel| {
        (HEAT[index][channel] * (1.0 - mix) + HEAT[index + 1][channel] * mix).round() as u8
    })
}

struct Sheet {
    pixmap: Pixmap,
    labels: Labels,
}

impl Sheet {
    fn paint(color: [u8; 3], alpha: f32) -> Paint<'static> {
        let mut paint = Paint::default();
        paint.set_color_rgba8(color[0], color[1], color[2], (alpha * 255.0) as u8);
        paint
    }

    fn pixel(&mut self, x: u32, y: u32, color: [u8; 3]) {
        let at = (y * WIDTH + x) as usize * 4;
        self.pixmap.data_mut()[at..at + 3].copy_from_slice(&color);
    }

    fn rect(&mut self, [x, y, width, height]: [f32; 4], color: [u8; 3], alpha: f32) {
        if let Some(rect) = Rect::from_xywh(x, y, width, height) {
            let paint = Self::paint(color, alpha);
            self.pixmap
                .fill_rect(rect, &paint, Transform::identity(), None);
        }
    }

    fn line(&mut self, points: &[(f32, f32)], width: f32, color: [u8; 3]) {
        let mut path = PathBuilder::new();
        for (index, &(x, y)) in points.iter().enumerate() {
            if index == 0 {
                path.move_to(x, y);
            } else {
                path.line_to(x, y);
            }
        }
        if let Some(path) = path.finish() {
            let mut paint = Self::paint(color, 1.0);
            paint.anti_alias = true;
            let stroke = Stroke {
                width,
                ..Stroke::default()
            };
            self.pixmap
                .stroke_path(&path, &paint, &stroke, Transform::identity(), None);
        }
    }

    /// Writes text at a baseline. `align` moves it left by a share of its width.
    fn text(
        &mut self,
        text: &str,
        [x, y]: [f32; 2],
        size: f32,
        align: f32,
        color: [u8; 3],
    ) -> Result<(), String> {
        let (width, outline): (f32, Option<Path>) =
            self.labels.line(text, size, WIDTH as f32 - 20.0)?;
        if let Some(outline) = outline {
            let mut paint = Self::paint(color, 1.0);
            paint.anti_alias = true;
            self.pixmap.fill_path(
                &outline,
                &paint,
                FillRule::Winding,
                Transform::from_translate(x - width * align, y),
                None,
            );
        }
        Ok(())
    }
}

fn pitch_y(hz: f64) -> f64 {
    f64::from(HEAD) + f64::from(PITCHES) * (1.0 - (hz / LOW_HZ).log2() / (HIGH_HZ / LOW_HZ).log2())
}

impl Analysis {
    /// Draws the measured range as a PNG with a time axis from left to right.
    pub fn picture(&self, title: &str) -> Result<Vec<u8>, String> {
        let sources: Vec<_> = self
            .channels
            .iter()
            .filter(|channel| channel.listener.meter.max_momentary().is_some())
            .collect();
        let level_top = HEAD + PITCHES + GAP;
        let lanes_top = level_top + LEVEL + GAP;
        let height = lanes_top + LANE * sources.len() as u32 + 8;
        let mut sheet = Sheet {
            pixmap: Pixmap::new(WIDTH, height).ok_or("Cannot allocate the analysis picture")?,
            labels: Labels::new()?,
        };
        sheet.pixmap.fill(Color::from_rgba8(22, 23, 33, 255));
        self.draw_pitches(&mut sheet);
        self.draw_grid(&mut sheet, height)?;
        self.draw_level(&mut sheet, level_top as f32)?;
        self.draw_lanes(&mut sheet, &sources, lanes_top as f32)?;
        self.draw_moments(&mut sheet, height)?;
        let summary = self.listener.meter.report(0.0, 0.0);
        let show = |value: Option<f64>| {
            value.map_or_else(|| "none".to_owned(), |value| format!("{value:.1}"))
        };
        sheet.text(
            &format!(
                "{title}   {} LUFS   true peak {} dB   {} hits",
                show(summary.integrated_lufs),
                show(summary.true_peak_dbtp),
                self.onsets.len()
            ),
            [LEFT as f32, 24.0],
            17.0,
            0.0,
            INK,
        )?;
        encode_png(WIDTH, height, sheet.pixmap.take())
    }

    fn x(&self, frame: f64) -> f32 {
        (f64::from(LEFT) + f64::from(PLOT) * frame / self.frames.len() as f64) as f32
    }

    /// Long windows separate low pitches. Short windows keep high hits sharp.
    fn draw_pitches(&self, sheet: &mut Sheet) {
        let mut windows: Vec<(f64, Spectrum)> = [(400.0, 8192), (2_500.0, 2048), (1e9, 1024)]
            .into_iter()
            .map(|(limit, size)| (limit, Spectrum::new(size)))
            .collect();
        let column = self.frames.len() as f64 / f64::from(PLOT);
        let rows: Vec<(f64, f64, usize)> = (0..PITCHES)
            .map(|row| {
                let hz = |edge: f64| {
                    LOW_HZ
                        * (HIGH_HZ / LOW_HZ)
                            .powf(1.0 - (f64::from(row) + edge) / f64::from(PITCHES))
                };
                let window = windows
                    .iter()
                    .position(|(limit, _)| hz(0.5) < *limit)
                    .unwrap_or(0);
                (hz(1.5), hz(-0.5), window)
            })
            .collect();
        let mut image = vec![0.0_f32; (PLOT * PITCHES) as usize];
        for x in 0..PLOT {
            for (index, (_, spectrum)) in windows.iter_mut().enumerate() {
                let size = spectrum.size();
                let bin_hz = f64::from(self.rate) / size as f64;
                let looks = ((column / (size / 2) as f64).ceil() as usize).clamp(1, 8);
                for look in 0..looks {
                    let center = column * (f64::from(x) + (look as f64 + 0.5) / looks as f64);
                    let from = center as isize - size as isize / 2;
                    let lead = from.min(0).unsigned_abs();
                    let mut sums = Vec::with_capacity(size / 2 + 1);
                    sums.push(0.0);
                    let mut total = 0.0;
                    spectrum.measure(
                        std::iter::repeat_n([0.0; 2], lead).chain(
                            self.frames[(from.max(0) as usize).min(self.frames.len())..]
                                .iter()
                                .map(|frame| frame.map(f64::from)),
                        ),
                        |_, power| {
                            total += power;
                            sums.push(total);
                        },
                    );
                    // `sums[n]` holds the power below the bin edge n + 0.5.
                    let below = |hz: f64| {
                        let at = (hz / bin_hz - 0.5).clamp(0.0, (sums.len() - 1) as f64);
                        let low = (at as usize).min(sums.len() - 2);
                        sums[low] + (sums[low + 1] - sums[low]) * (at - low as f64)
                    };
                    for (y, &(low, high, window)) in rows.iter().enumerate() {
                        if window == index {
                            let slot = &mut image[y * PLOT as usize + x as usize];
                            *slot = slot.max((below(high) - below(low)) as f32);
                        }
                    }
                }
            }
        }
        let peak = image.iter().copied().fold(0.0, f32::max).max(1e-9);
        for (index, power) in image.into_iter().enumerate() {
            let db = 10.0 * f64::from((power / peak).max(1e-12)).log10();
            let index = index as u32;
            sheet.pixel(
                LEFT + index % PLOT,
                HEAD + index / PLOT,
                heat(1.0 + db / DEPTH_DB),
            );
        }
    }

    fn draw_grid(&self, sheet: &mut Sheet, height: u32) -> Result<(), String> {
        for octave in 1..=9 {
            let key = 12 * (octave + 1);
            let hz = 440.0 * 2.0_f64.powf(f64::from(key - 69) / 12.0);
            let y = pitch_y(hz) as f32;
            sheet.rect([LEFT as f32, y, PLOT as f32, 1.0], INK, 0.12);
            let label = format!("{} {hz:.0} Hz", spectrum::note_name(key));
            sheet.text(&label, [LEFT as f32 - 6.0, y + 4.0], 11.0, 1.0, DIM)?;
        }
        let bottom = height as f32 - 4.0;
        let mut last_label = f32::NEG_INFINITY;
        for section in self.sections(320) {
            let x = self.x(section.from as f64);
            sheet.rect([x, HEAD as f32 - 4.0, 1.0, bottom - HEAD as f32], INK, 0.2);
            if x - last_label > 44.0 {
                let label = section.bar.map_or_else(
                    || format!("{:.0} s", self.seconds(section.from)),
                    |bar| format!("bar {bar}"),
                );
                sheet.text(&label, [x + 2.0, HEAD as f32 - 8.0], 11.0, 0.0, DIM)?;
                last_label = x;
            }
        }
        Ok(())
    }

    fn draw_level(&self, sheet: &mut Sheet, top: f32) -> Result<(), String> {
        let y = |db: f64| top + LEVEL as f32 * (db.clamp(FLOOR_DB, 0.0) / FLOOR_DB) as f32;
        for x in 0..PLOT {
            let block = |edge: u32| {
                (u64::from(x + edge) * self.blocks.len() as u64 / u64::from(PLOT)) as usize
            };
            let from = block(0).min(self.blocks.len() - 1);
            let to = block(1).clamp(from + 1, self.blocks.len());
            let power = self.blocks[from..to].iter().copied().fold(0.0, f64::max);
            let level = y(10.0 * power.max(1e-9).log10());
            sheet.rect(
                [(LEFT + x) as f32, level, 1.0, top + LEVEL as f32 - level],
                [96, 104, 150],
                1.0,
            );
        }
        for db in [0.0, -12.0, -24.0, -36.0, -48.0, -60.0] {
            sheet.rect([LEFT as f32, y(db), PLOT as f32, 1.0], INK, 0.12);
            sheet.text(
                &format!("{db:.0} dB"),
                [LEFT as f32 - 6.0, y(db) + 4.0],
                11.0,
                1.0,
                DIM,
            )?;
        }
        let step = f64::from(self.rate / super::super::meter::STEPS_PER_SECOND);
        let steps: Vec<f64> = self.listener.meter.step_powers().collect();
        let line: Vec<(f32, f32)> = steps
            .windows(4)
            .enumerate()
            .map(|(index, window)| {
                let level = super::lufs(window.iter().sum::<f64>() / 4.0).unwrap_or(FLOOR_DB);
                (self.x((index + 2) as f64 * step), y(level))
            })
            .collect();
        sheet.line(&line, 1.6, AMBER);
        sheet.text(
            "level: 10 ms blocks, and loudness of 400 ms in LUFS (line)",
            [LEFT as f32, top - 6.0],
            11.0,
            0.0,
            DIM,
        )
    }

    fn draw_lanes(
        &self,
        sheet: &mut Sheet,
        channels: &[&super::Channel],
        top: f32,
    ) -> Result<(), String> {
        if channels.is_empty() {
            return Ok(());
        }
        sheet.text(
            "tracks: loudness, with a red line where other tracks hide the track",
            [LEFT as f32, top - 6.0],
            11.0,
            0.0,
            DIM,
        )?;
        let sections = self.sections(super::report::ROWS);
        let masked = self.masking(&sections);
        let loudest = channels
            .iter()
            .filter_map(|channel| channel.listener.meter.max_momentary())
            .map(|(level, _)| level)
            .fold(-70.0, f64::max);
        for (index, channel) in channels.iter().enumerate() {
            let y = top + (index as u32 * LANE) as f32;
            for (step, power) in channel.listener.meter.step_powers().enumerate() {
                let level = super::lufs(power).unwrap_or(-90.0);
                let frame = |step: usize| {
                    step as f64 * f64::from(self.rate / super::super::meter::STEPS_PER_SECOND)
                };
                let (from, to) = (self.x(frame(step)), self.x(frame(step + 1)));
                sheet.rect(
                    [from, y, to - from + 0.5, LANE as f32 - 5.0],
                    heat(1.0 + (level - loudest) / 45.0),
                    1.0,
                );
            }
            for masked in masked.iter().filter(|masked| masked.track == channel.id) {
                let from = self.x(sections[masked.rows.start].from as f64);
                let to = self.x(sections[masked.rows.end - 1].to as f64);
                sheet.rect([from, y + LANE as f32 - 5.0, to - from, 3.0], RED, 1.0);
            }
            sheet.text(&channel.id, [LEFT as f32 - 6.0, y + 13.0], 11.0, 1.0, INK)?;
        }
        Ok(())
    }

    fn draw_moments(&self, sheet: &mut Sheet, height: u32) -> Result<(), String> {
        let base = (HEAD + PITCHES) as f32;
        for onset in &self.onsets {
            let x = self.x(onset.frame as f64);
            sheet.rect([x - 0.5, base + 1.0, 1.5, 7.0], CYAN, 1.0);
        }
        let mut clicks = self.listener.clicks.found.clone();
        for channel in self.channels.iter().filter(|channel| channel.source) {
            clicks.extend(&channel.listener.clicks.found);
        }
        clicks.sort_unstable();
        clicks.dedup_by(|a, b| a.abs_diff(*b) < self.rate as usize / 200);
        for (index, frame) in clicks.into_iter().enumerate() {
            let x = self.x(frame as f64);
            sheet.rect(
                [x - 0.5, HEAD as f32, 1.5, height as f32 - HEAD as f32],
                RED,
                0.8,
            );
            if index < 12 {
                sheet.text("click", [x + 3.0, HEAD as f32 + 12.0], 11.0, 0.0, RED)?;
            }
        }
        Ok(())
    }
}
