use std::fmt::Write;

use super::{Chart, ChartData, Kind, Legend, number};

const COLORS: [&str; 8] = [
    "#2563eb", "#0f766e", "#a8550d", "#9333ea", "#be185d", "#4d7c0f", "#b91c1c", "#475569",
];

#[derive(Clone, Copy)]
struct Plot {
    left: f64,
    right: f64,
    top: f64,
    bottom: f64,
}

impl Plot {
    fn width(self) -> f64 {
        self.right - self.left
    }
    fn height(self) -> f64 {
        self.bottom - self.top
    }
    fn x(self, fraction: f64) -> f64 {
        self.left + self.width() * fraction
    }
    fn y(self, fraction: f64) -> f64 {
        self.bottom - self.height() * fraction
    }
}

struct Axis {
    scale: f64,
    low: f64,
    high: f64,
    step: f64,
}

impl Axis {
    fn new(data: &ChartData) -> Self {
        let (low, high) = data
            .series
            .iter()
            .flat_map(|series| series.values.iter().copied().flatten())
            .fold((0.0_f64, 0.0_f64), |(low, high), value| {
                (low.min(value), high.max(value))
            });
        let scale = low.abs().max(high);
        if scale == 0.0 {
            return Self {
                scale: 1.0,
                low: 0.0,
                high: 1.0,
                step: 0.2,
            };
        }
        // A decimal power preserves round tick intervals in source units.
        // Subnormal exponents may underflow while computing the power.
        let power = 10f64.powf(scale.log10().floor());
        let scale = if power.is_finite() && power >= f64::MIN_POSITIVE {
            power
        } else {
            scale
        };
        let low = low / scale;
        let high = high / scale;
        let raw = (high - low) / 5.0;
        let unit = 10f64.powf(raw.log10().floor());
        let multiple = [1.0, 2.0, 5.0, 10.0]
            .into_iter()
            .find(|multiple| raw <= multiple * unit)
            .unwrap_or(10.0);
        let step = multiple * unit;
        // Bound rounded endpoints by the largest representable source value.
        let limit = f64::MAX / scale;
        Self {
            scale,
            low: ((low / step).floor() * step).max(-limit),
            high: ((high / step).ceil() * step).min(limit),
            step,
        }
    }

    fn coordinate(&self, normalized: f64) -> f64 {
        ((normalized - self.low) / (self.high - self.low)).clamp(0.0, 1.0)
    }

    fn plot_value(&self, value: f64) -> f64 {
        self.coordinate(value / self.scale)
    }

    fn ticks(&self) -> impl Iterator<Item = (f64, String)> + '_ {
        let start = (self.low / self.step - 1e-10).ceil() as i32;
        let end = (self.high / self.step + 1e-10).floor() as i32;
        let mut previous = String::new();
        (start..=end).filter_map(move |index| {
            let normalized = f64::from(index) * self.step;
            let value = normalized * self.scale;
            if !value.is_finite() {
                return None;
            }
            let label = tick_label(value);
            if label == previous {
                return None;
            }
            previous.clone_from(&label);
            Some((self.coordinate(normalized), label))
        })
    }
}

fn tick_label(value: f64) -> String {
    if value == 0.0 {
        return "0".into();
    }
    if !(1e-3..1e6).contains(&value.abs()) {
        return format!("{value:.2e}");
    }
    let digits = (3.0 - value.abs().log10().floor()).clamp(0.0, 6.0) as usize;
    let fixed = format!("{value:.digits$}");
    if fixed.contains('.') {
        fixed.trim_end_matches('0').trim_end_matches('.').into()
    } else {
        fixed
    }
}

struct Graph<'a> {
    output: String,
    data: &'a ChartData,
    axis: Axis,
    plot: Plot,
}

pub(super) fn render(chart: &Chart, data: &ChartData) -> String {
    let horizontal = chart.kind == Kind::Bar;
    let legend = chart.legend == Legend::Bottom;
    let legend_lines = data.series.len().div_ceil(4);
    let title = if chart.title.trim().is_empty() {
        match chart.kind {
            Kind::Column => "Column chart",
            Kind::Bar => "Bar chart",
            Kind::Line => "Line chart",
            Kind::Area => "Area chart",
        }
    } else {
        &chart.title
    };
    let plot = Plot {
        left: if horizontal { 153.0 } else { 97.0 },
        right: 760.0,
        top: 88.0,
        bottom: if legend {
            422.0 - 24.0 * legend_lines as f64
        } else {
            430.0
        },
    };
    let mut graph = Graph {
        output: String::with_capacity(3072),
        data,
        axis: Axis::new(data),
        plot,
    };
    let out = &mut graph.output;
    out.push_str("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"800\" height=\"480\" viewBox=\"0 0 800 480\" role=\"img\" aria-labelledby=\"chart-title chart-desc\">\n<title id=\"chart-title\">");
    escape(out, title);
    let _ = writeln!(
        out,
        "</title><desc id=\"chart-desc\">{} series and {} categories.</desc>",
        data.series.len(),
        data.categories.len()
    );
    out.push_str("<rect width=\"800\" height=\"480\" rx=\"16\" fill=\"#fff\"/><g font-family=\"system-ui, sans-serif\" fill=\"#14233b\">\n");
    text(out, 36.0, 49.0, 26, "start", title, 698.0);
    graph.axes(horizontal);
    match chart.kind {
        Kind::Column | Kind::Bar => graph.bars(horizontal),
        Kind::Line | Kind::Area => graph.lines(chart.kind == Kind::Area),
    }
    if data
        .series
        .iter()
        .all(|series| series.values.iter().all(Option::is_none))
    {
        text(
            &mut graph.output,
            plot.x(0.5),
            plot.y(0.5),
            16,
            "middle",
            "No numeric values",
            300.0,
        );
    }
    if legend {
        graph.legend(legend_lines);
    }
    graph.output.push_str("</g>\n</svg>\n");
    graph.output
}

impl Graph<'_> {
    fn axes(&mut self, horizontal: bool) {
        let plot = self.plot;
        for (fraction, label) in self.axis.ticks() {
            if horizontal {
                let x = plot.x(fraction);
                line(&mut self.output, (x, plot.top), (x, plot.bottom), "#e0e7ee");
                tick_text(&mut self.output, x, plot.bottom + 21.0, "middle", &label);
            } else {
                let y = plot.y(fraction);
                line(&mut self.output, (plot.left, y), (plot.right, y), "#e0e7ee");
                tick_text(&mut self.output, plot.left - 12.0, y + 4.0, "end", &label);
            }
        }
        let zero = self.axis.plot_value(0.0);
        if horizontal {
            let x = plot.x(zero);
            line(&mut self.output, (x, plot.top), (x, plot.bottom), "#79889a");
        } else {
            let y = plot.y(zero);
            line(&mut self.output, (plot.left, y), (plot.right, y), "#79889a");
        }
        let count = self.data.categories.len();
        let space = if horizontal {
            plot.height()
        } else {
            plot.width()
        };
        let minimum = if horizontal { 24.0 } else { 86.0 };
        let step = ((minimum * count as f64 / space).ceil() as usize).max(1);
        let label_width = if horizontal {
            plot.left - 42.0
        } else {
            (space / count as f64 * step as f64 - 7.0).min(122.0)
        };
        // Centering each category in an equal-width cell keeps labels and
        // bars aligned and gives a lone point the center of the plot.
        for (index, label) in self.data.categories.iter().enumerate().step_by(step) {
            let position = center(index, count);
            if horizontal {
                text(
                    &mut self.output,
                    plot.left - 12.0,
                    plot.top + position * plot.height() + 4.0,
                    13,
                    "end",
                    label,
                    label_width,
                );
            } else {
                text(
                    &mut self.output,
                    plot.x(position),
                    plot.bottom + 22.0,
                    13,
                    "middle",
                    label,
                    label_width,
                );
            }
        }
    }

    fn bars(&mut self, horizontal: bool) {
        let zero = self.axis.plot_value(0.0);
        let plot = self.plot;
        let count = self.data.categories.len();
        let width = 0.74 / count as f64 / self.data.series.len() as f64;
        for (index, series) in self.data.series.iter().enumerate() {
            for (category, value) in series.values.iter().enumerate() {
                let Some(value) = *value else { continue };
                let offset = center(category, count)
                    + (index as f64 - self.data.series.len() as f64 * 0.5) * width;
                let p = self.axis.plot_value(value);
                if p == zero {
                    continue;
                }
                let (x, y, w, h) = if horizontal {
                    (
                        plot.x(p.min(zero)),
                        plot.top + offset * plot.height(),
                        (p - zero).abs() * plot.width(),
                        width * plot.height() * 0.88,
                    )
                } else {
                    (
                        plot.x(offset),
                        plot.y(p.max(zero)),
                        width * plot.width() * 0.88,
                        (p - zero).abs() * plot.height(),
                    )
                };
                let color = COLORS[index];
                let _ = write!(
                    self.output,
                    "<rect x=\"{x:.3}\" y=\"{y:.3}\" width=\"{w:.3}\" height=\"{h:.3}\" fill=\"{color}\">"
                );
                self.tooltip(index, category, value);
                self.output.push_str("</rect>\n");
            }
        }
    }

    fn lines(&mut self, area: bool) {
        let count = self.data.categories.len();
        let zero = self.plot.y(self.axis.plot_value(0.0));
        for (index, series) in self.data.series.iter().enumerate() {
            let color = COLORS[index];
            let mut beginning = 0;
            while beginning < count {
                if series.values[beginning].is_none() {
                    beginning += 1;
                    continue;
                }
                let ending = series.values[beginning..]
                    .iter()
                    .position(Option::is_none)
                    .map_or(count, |offset| beginning + offset);
                let mut path = String::new();
                for i in beginning..ending {
                    let x = self.plot.x(center(i, count));
                    let y = self.plot.y(self
                        .axis
                        .plot_value(series.values[i].expect("contiguous points")));
                    let command = if i == beginning { 'M' } else { 'L' };
                    let _ = write!(path, "{command}{x:.3} {y:.3} ");
                }
                if area && ending - beginning > 1 {
                    let a = self.plot.x(center(beginning, count));
                    let b = self.plot.x(center(ending - 1, count));
                    let _ = writeln!(
                        self.output,
                        "<path d=\"{path}L{b:.3} {zero:.3} L{a:.3} {zero:.3} Z\" fill=\"{color}\" fill-opacity=\"0.18\"/>"
                    );
                }
                if ending - beginning > 1 {
                    let _ = writeln!(
                        self.output,
                        "<path d=\"{path}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"2.5\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>"
                    );
                }
                beginning = ending;
            }
            for (category, value) in series.values.iter().enumerate() {
                let Some(value) = *value else { continue };
                let x = self.plot.x(center(category, count));
                let y = self.plot.y(self.axis.plot_value(value));
                let _ = write!(
                    self.output,
                    "<circle cx=\"{x:.3}\" cy=\"{y:.3}\" r=\"3.1\" fill=\"{color}\">"
                );
                self.tooltip(index, category, value);
                self.output.push_str("</circle>\n");
            }
        }
    }

    fn tooltip(&mut self, series: usize, category: usize, value: f64) {
        self.output.push_str("<title>");
        escape(&mut self.output, &self.data.series[series].name);
        self.output.push_str(" · ");
        escape(&mut self.output, &self.data.categories[category]);
        self.output.push_str(": ");
        self.output.push_str(&number(value));
        self.output.push_str("</title>");
    }

    fn legend(&mut self, lines: usize) {
        let start = 458.0 - (lines - 1) as f64 * 23.0;
        for (index, series) in self.data.series.iter().enumerate() {
            let color = COLORS[index];
            let x = 39.0 + (index % 4) as f64 * 189.0;
            let y = start + (index / 4) as f64 * 23.0;
            let _ = writeln!(
                self.output,
                "<rect x=\"{x:.1}\" y=\"{:.1}\" width=\"11\" height=\"11\" rx=\"2\" fill=\"{color}\"/>",
                y - 9.0
            );
            text(
                &mut self.output,
                x + 17.0,
                y,
                12,
                "start",
                &series.name,
                160.0,
            );
        }
    }
}

fn line(out: &mut String, a: (f64, f64), b: (f64, f64), color: &str) {
    let _ = writeln!(
        out,
        "<path d=\"M{:.3} {:.3}L{:.3} {:.3}\" fill=\"none\" stroke=\"{color}\"/>",
        a.0, a.1, b.0, b.1
    );
}

fn center(index: usize, count: usize) -> f64 {
    (index as f64 + 0.5) / count as f64
}

fn tick_text(out: &mut String, x: f64, y: f64, anchor: &str, value: &str) {
    let _ = writeln!(
        out,
        "<text x=\"{x:.3}\" y=\"{y:.3}\" font-size=\"12\" font-variant-numeric=\"tabular-nums\" text-anchor=\"{anchor}\">{value}</text>"
    );
}

fn text(out: &mut String, x: f64, y: f64, size: u32, anchor: &str, value: &str, width: f64) {
    let _ = write!(
        out,
        "<text x=\"{x:.3}\" y=\"{y:.3}\" font-size=\"{size}\" text-anchor=\"{anchor}\">"
    );
    // Reserve width for the ellipsis and estimate wide Unicode glyphs
    // conservatively. Full text remains accessible in the title.
    let mut remaining = width;
    let visual: String = value
        .chars()
        .take_while(|&c| {
            let advance = match c {
                'm' | 'w' | 'M' | 'W' | '@' | '%' => 0.99,
                c if c.is_ascii() => 0.74,
                _ => 1.10,
            };
            remaining -= f64::from(size) * advance;
            remaining >= f64::from(size)
        })
        .collect();
    escape(out, &visual);
    if visual.len() < value.len() {
        out.push('…');
        out.push_str("<title>");
        escape(out, value);
        out.push_str("</title>");
    }
    out.push_str("</text>\n");
}

fn escape(out: &mut String, value: &str) {
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Series;
    use super::*;

    fn axis(values: &[f64]) -> Axis {
        Axis::new(&ChartData {
            categories: Vec::new(),
            series: vec![Series {
                name: "data".into(),
                values: values.iter().copied().map(Some).collect(),
            }],
        })
    }

    #[test]
    fn ticks_use_round_source_units_and_deduplicate_extremes() {
        let ticks = |axis: &Axis| axis.ticks().map(|(_, label)| label).collect::<Vec<_>>();
        assert_eq!(ticks(&axis(&[7.0])), ["0", "2", "4", "6", "8"]);
        assert_eq!(ticks(&axis(&[83.0])), ["0", "20", "40", "60", "80", "100"]);
        let tiny = f64::from_bits(1);
        for values in [
            [-f64::MAX, f64::MAX],
            [-tiny, tiny],
            [0.0, tiny],
            [0.0, 0.0],
        ] {
            let axis = axis(&values);
            let mut previous = String::new();
            for (coordinate, label) in axis.ticks() {
                assert!((0.0..=1.0).contains(&coordinate));
                assert_ne!(label, previous);
                previous = label;
            }
            assert!(
                values
                    .into_iter()
                    .all(|value| (0.0..=1.0).contains(&axis.plot_value(value)))
            );
        }
    }
}
