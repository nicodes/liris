use resvg::tiny_skia::{Color, ColorU8, Path, PathBuilder, Rect};

use super::{Chart, ChartKind, Legend};
use crate::docs::slides::render::{Ink, Typeface};

const SERIES: [ColorU8; 8] = [
    ColorU8::from_rgba(42, 101, 177, 255),
    ColorU8::from_rgba(204, 94, 51, 255),
    ColorU8::from_rgba(30, 122, 115, 255),
    ColorU8::from_rgba(151, 79, 149, 255),
    ColorU8::from_rgba(110, 133, 62, 255),
    ColorU8::from_rgba(141, 107, 83, 255),
    ColorU8::from_rgba(105, 118, 174, 255),
    ColorU8::from_rgba(171, 71, 100, 255),
];

pub(in crate::docs::slides) struct ChartArt {
    pub(in crate::docs::slides) shapes: Vec<(Path, Color)>,
    pub(in crate::docs::slides) text: Vec<Ink>,
}

#[derive(Clone, Copy)]
struct Frame {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
}

struct Scale {
    factor: f64,
    low: f64,
    high: f64,
    step: f64,
}

impl Scale {
    fn for_chart(chart: &Chart) -> Self {
        let (low, high) = chart
            .series
            .iter()
            .flat_map(|series| series.values.iter().flatten())
            .fold((0_f64, 0_f64), |(low, high), value| {
                (low.min(*value), high.max(*value))
            });
        if low == high {
            return Self {
                factor: 1.0,
                low: 0.0,
                high: 1.0,
                step: 0.2,
            };
        }
        let peak = low.abs().max(high);
        let magnitude = 10_f64.powf(peak.log10().floor());
        let factor = if magnitude.is_normal() {
            magnitude
        } else {
            peak
        };
        let (low, high) = (low / factor, high / factor);
        let raw = (high - low) / 5.0;
        let power = 10_f64.powf(raw.log10().floor());
        let norm = raw / power;
        let multiple = [1.0, 2.0, 5.0, 10.0]
            .into_iter()
            .find(|value| *value >= norm)
            .unwrap_or(10.0);
        let step = multiple * power;
        Self {
            factor,
            low: (low / step).floor() * step,
            high: (high / step).ceil() * step,
            step,
        }
    }

    fn at(&self, value: f64) -> f32 {
        ((value / self.factor - self.low) / (self.high - self.low)).clamp(0.0, 1.0) as f32
    }

    fn ticks(&self) -> impl Iterator<Item = f64> {
        let count = ((self.high - self.low) / self.step).round().clamp(0.0, 8.0) as usize;
        (0..=count).map(|index| (self.low + index as f64 * self.step) * self.factor)
    }
}

impl Frame {
    fn x(self, fraction: f32) -> f32 {
        self.left + fraction * self.width
    }
    fn y(self, fraction: f32) -> f32 {
        self.top + (1.0 - fraction) * self.height
    }
}

struct Draw {
    art: ChartArt,
    face: Typeface,
    tint: Color,
    clip: [f32; 4],
}

impl Draw {
    fn rect(&mut self, [x, y, w, h]: [f32; 4], color: Color) {
        if let Some(rect) = Rect::from_xywh(x, y, w, h) {
            self.art.shapes.push((PathBuilder::from_rect(rect), color));
        }
    }

    fn polygon(&mut self, points: &[[f32; 2]], color: Color) {
        if points.len() < 3 {
            return;
        }
        let mut path = PathBuilder::new();
        path.move_to(points[0][0], points[0][1]);
        for &[x, y] in &points[1..] {
            path.line_to(x, y);
        }
        path.close();
        if let Some(path) = path.finish() {
            self.art.shapes.push((path, color));
        }
    }

    fn line(&mut self, [x, y]: [f32; 2], [u, v]: [f32; 2], size: f32, color: Color) {
        let length = (v - y).hypot(u - x);
        if length == 0.0 {
            return;
        }
        let a = (v - y) / length * size * 0.5;
        let b = (x - u) / length * size * 0.5;
        self.polygon(
            &[
                [x + a, y + b],
                [u + a, v + b],
                [u - a, v - b],
                [x - a, y - b],
            ],
            color,
        );
    }

    fn label(
        &mut self,
        value: &str,
        [x, y, w, h]: [f32; 4],
        size: f32,
        centered: bool,
    ) -> Result<(), String> {
        let [cx, cy, cw, ch] = self.clip;
        let origin_x = x.max(cx);
        let origin_y = y.max(cy);
        let width = (x + w).min(cx + cw) - origin_x;
        let height = (y + h).min(cy + ch) - origin_y;
        if width <= 0.0 || height <= 0.0 {
            return Ok(());
        }
        let (x, y, w, h) = (origin_x, origin_y, width, height);
        let Some(text) = self
            .face
            .fit(value, f64::from(size), 1.12, f64::from(w), f64::from(h))?
        else {
            return Ok(());
        };
        if text.lines.len() > 1 {
            return Ok(());
        }
        let margin = if centered {
            (w - text.lines.first().map_or(0.0, |line| line.width as f32)) * 0.5
        } else {
            0.0
        };
        self.art.text.push(Ink {
            text,
            x: x + margin,
            y,
            color: self.tint,
        });
        Ok(())
    }
}

pub(super) fn render(chart: &Chart, bounds: [f32; 4]) -> Result<ChartArt, String> {
    let [x, y, w, h] = bounds;
    let tinted = Color::from_rgba8(46, 53, 65, 255);
    let rule = Color::from_rgba8(222, 226, 231, 255);
    let mut draw = Draw {
        art: ChartArt {
            shapes: Vec::new(),
            text: Vec::new(),
        },
        face: Typeface::new(false)?,
        tint: tinted,
        clip: bounds,
    };
    draw.rect(bounds, Color::WHITE);
    if w < 24.0 || h < 24.0 {
        return Ok(draw.art);
    }
    let scale = (w / 450.0).min(h / 300.0);
    let label = (12.0 * scale).max(3.0);
    let pad = label * 1.1;
    let title = if chart.title.is_empty() {
        0.0
    } else {
        label * 2.1
    };
    let horizontal = chart.kind == ChartKind::Bar;
    let mut plot = Frame {
        left: x
            + pad
            + if horizontal {
                (label * 6.0).min(w * 0.24)
            } else {
                (label * 4.2).min(w * 0.18)
            },
        top: y + pad + title,
        width: 0.0,
        height: 0.0,
    };
    let mut right = x + w - pad;
    let mut bottom = y + h - pad - label * 1.3;
    let legend_size = label * 1.5;
    let legend_width = (w * 0.21).max(label * 5.0);
    let legend_y = match chart.legend {
        Legend::Top => {
            let start = plot.top;
            plot.top += legend_size;
            start
        }
        Legend::Bottom => {
            bottom -= legend_size;
            bottom + label * 1.5
        }
        Legend::Left | Legend::Right | Legend::None => plot.top,
    };
    if chart.legend == Legend::Left {
        plot.left += legend_width;
    }
    if chart.legend == Legend::Right {
        right -= legend_width;
    }
    plot.width = (right - plot.left).max(1.0);
    plot.height = (bottom - plot.top).max(1.0);
    draw.label(
        &chart.title,
        [x + pad, y + pad, w - 2.0 * pad, title],
        label * 1.55,
        true,
    )?;
    let axis = Scale::for_chart(chart);
    let zero = axis.at(0.0);
    for tick in axis.ticks() {
        let coordinate = axis.at(tick);
        if horizontal {
            let at = plot.x(coordinate);
            if chart.gridlines {
                draw.rect([at, plot.top, scale.max(0.3), plot.height], rule);
            }
            draw.label(
                &fmt_number(tick),
                [
                    at - label * 1.6,
                    bottom + label * 0.25,
                    label * 3.2,
                    label * 1.2,
                ],
                label * 0.86,
                true,
            )?;
        } else {
            let at = plot.y(coordinate);
            if chart.gridlines {
                draw.rect([plot.left, at, plot.width, scale.max(0.3)], rule);
            }
            draw.label(
                &fmt_number(tick),
                [
                    x + pad * 0.5,
                    at - label * 0.53,
                    plot.left - x - pad * 0.5,
                    label * 1.2,
                ],
                label * 0.86,
                false,
            )?;
        }
    }
    let n = chart.categories.len();
    let count = n as f32;
    let series_count = chart.series.len() as f32;
    let bar = 0.78 / series_count;
    let label_stride = (count
        / (if horizontal { plot.height } else { plot.width } / (label * 3.4)).max(1.0))
    .ceil() as usize;
    for (i, category) in chart.categories.iter().enumerate() {
        let at = (i as f32 + 0.5) / count;
        if i % label_stride != 0 {
            continue;
        }
        if horizontal {
            draw.label(
                category,
                [
                    plot.left - label * 5.8,
                    plot.top + plot.height * at - label * 0.55,
                    label * 5.5,
                    label * 1.2,
                ],
                label * 0.85,
                false,
            )?;
        } else {
            let extent = plot.width * (label_stride as f32) / count;
            draw.label(
                category,
                [
                    plot.x(at) - extent * 0.5,
                    bottom + label * 0.25,
                    extent,
                    label * 1.2,
                ],
                label * 0.85,
                true,
            )?;
        }
    }
    for (series_index, series) in chart.series.iter().enumerate() {
        let rgb = SERIES[series_index];
        let color = Color::from_rgba8(rgb.red(), rgb.green(), rgb.blue(), 255);
        match chart.kind {
            ChartKind::Column | ChartKind::Bar => {
                for (i, value) in series
                    .values
                    .iter()
                    .enumerate()
                    .filter_map(|(i, v)| v.map(|v| (i, v)))
                {
                    let initial = (i as f32 + 0.11 + series_index as f32 * bar) / count;
                    let span = bar * 0.89 / count;
                    let end = axis.at(value);
                    let a = zero.min(end);
                    let b = zero.max(end);
                    if horizontal {
                        let y = plot.top + initial * plot.height;
                        draw.rect(
                            [plot.x(a), y, (b - a) * plot.width, span * plot.height],
                            color,
                        );
                    } else {
                        draw.rect(
                            [
                                plot.x(initial),
                                plot.y(b),
                                span * plot.width,
                                (b - a) * plot.height,
                            ],
                            color,
                        );
                    }
                }
            }
            ChartKind::Line | ChartKind::Area => {
                for (i, pair) in series.values.windows(2).enumerate() {
                    let [Some(a), Some(b)] = pair else {
                        continue;
                    };
                    let x1 = plot.x((i as f32 + 0.5) / count);
                    let x2 = plot.x((i as f32 + 1.5) / count);
                    let y1 = plot.y(axis.at(*a));
                    let y2 = plot.y(axis.at(*b));
                    let base = plot.y(zero);
                    if chart.kind == ChartKind::Area {
                        let fill = [color.red(), color.green(), color.blue()]
                            .map(|value| value * 0.56 + 0.44);
                        let fill =
                            Color::from_rgba(fill[0], fill[1], fill[2], 1.0).unwrap_or(color);
                        if (y1 - base) * (y2 - base) < 0.0 {
                            let at = x1 + (x2 - x1) * (base - y1) / (y2 - y1);
                            draw.polygon(&[[x1, y1], [at, base], [x1, base]], fill);
                            draw.polygon(&[[at, base], [x2, y2], [x2, base]], fill);
                        } else {
                            draw.polygon(&[[x1, base], [x1, y1], [x2, y2], [x2, base]], fill);
                        }
                    }
                    draw.line([x1, y1], [x2, y2], (label * 0.17).max(0.3), color);
                }
                for (i, value) in series
                    .values
                    .iter()
                    .enumerate()
                    .filter_map(|(i, v)| v.map(|v| (i, v)))
                {
                    let d = (label * 0.32).max(0.5);
                    let x = plot.x((i as f32 + 0.5) / count);
                    let y = plot.y(axis.at(value));
                    if let Some(dot) = PathBuilder::from_circle(x, y, d * 0.5) {
                        draw.art.shapes.push((dot, color));
                    }
                }
            }
        }
        if chart.data_labels {
            for (i, value) in series
                .values
                .iter()
                .enumerate()
                .filter_map(|(i, v)| v.map(|v| (i, v)))
            {
                let norm = axis.at(value);
                let offset = if matches!(chart.kind, ChartKind::Column | ChartKind::Bar) {
                    0.11 + (series_index as f32 + 0.5) * bar
                } else {
                    0.5
                };
                let at = (i as f32 + offset) / count;
                let pos = if horizontal {
                    [
                        (plot.x(norm) + 0.2 * label).min(x + w - label * 2.9),
                        plot.top + at * plot.height - label * 0.52,
                        label * 2.9,
                        label * 1.2,
                    ]
                } else {
                    [
                        plot.x(at) - 1.5 * label,
                        (plot.y(norm) - 1.15 * label).max(plot.top),
                        3.0 * label,
                        label * 1.2,
                    ]
                };
                draw.label(&fmt_number(value), pos, label * 0.8, true)?;
            }
        }
        if chart.legend != Legend::None {
            let (lx, ly, extent) = if matches!(chart.legend, Legend::Top | Legend::Bottom) {
                let extent = (w - pad * 2.0) / series_count;
                (x + pad + series_index as f32 * extent, legend_y, extent)
            } else {
                let lx = if chart.legend == Legend::Left {
                    x + pad
                } else {
                    plot.x(1.0) + pad * 0.5
                };
                (
                    lx,
                    legend_y + series_index as f32 * legend_size,
                    legend_width,
                )
            };
            if ly + label <= y + h {
                draw.rect([lx, ly + label * 0.3, label * 0.74, label * 0.54], color);
                draw.label(
                    &series.name,
                    [lx + label, ly, extent - label, label * 1.2],
                    label * 0.85,
                    false,
                )?;
            }
        }
    }
    if horizontal {
        draw.rect(
            [plot.x(zero), plot.top, scale.max(0.35), plot.height],
            tinted,
        );
    } else {
        draw.rect(
            [plot.left, plot.y(zero), plot.width, scale.max(0.35)],
            tinted,
        );
    }
    Ok(draw.art)
}

fn fmt_number(value: f64) -> String {
    if value == 0.0 {
        return "0".into();
    }
    if !(0.01..1e6).contains(&value.abs()) {
        return format!("{value:.1e}");
    }
    format!("{value:.2}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .into()
}
