//! Draws a model like a comic: flat bands of light and ink lines.
//!
//! The lines come from the picture and not from the model, so every model has
//! them. A line runs where the surface ends, where it steps back in depth, and
//! where it turns sharply.
use serde::{Deserialize, Serialize};

use super::{
    Config, parse_background,
    raster::{SAMPLES_PER_PIXEL, Sample, Triangle, resolve, scan},
};
use crate::sculpt::{Point, camera::Projection, dot};

/// Inner lines are thinner than the outline.
const CREASE_WIDTH: f64 = 0.6;
/// A step in depth that makes a line, as a part of the framed radius. In
/// perspective, it grows with the distance, as the frame does.
const DEPTH_STEP: f64 = 0.012;

/// The look of the `ink` view. A field that is left out keeps its default.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct SculptInk {
    /// Pixels. Without it, the shorter side of the picture divided by 400.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_width: Option<f64>,
    pub line_color: String,
    /// Multiplies the color of the darkest band.
    pub shade_color: String,
    /// Steps from light to dark. One band is flat color.
    pub bands: u8,
    /// The angle in degrees from which an edge gets a line. 180 draws none.
    pub crease: f64,
    /// Where the light comes from, as the yaw and pitch of a camera there.
    pub light_yaw: f64,
    pub light_pitch: f64,
}

impl Default for SculptInk {
    fn default() -> Self {
        Self {
            line_width: None,
            line_color: "#16120f".into(),
            shade_color: "#7d7780".into(),
            bands: 3,
            crease: 50.0,
            light_yaw: 40.0,
            light_pitch: 50.0,
        }
    }
}

/// Checked settings in the units of the renderer.
#[derive(Clone, Copy)]
pub(super) struct Ink {
    /// Half of the line width, in samples.
    radius: f64,
    color: [u8; 4],
    shade: Point,
    bands: u8,
    crease_cosine: f64,
    light: Point,
}

impl SculptInk {
    pub(super) fn checked(&self, width: u32, height: u32) -> Result<Ink, String> {
        let line = self
            .line_width
            .unwrap_or_else(|| f64::from(width.min(height)) / 400.0);
        for (name, value, low, high) in [
            ("line width", line, 0.0, 64.0),
            ("bands", f64::from(self.bands), 1.0, 8.0),
            ("crease angle", self.crease, 0.0, 180.0),
            ("light yaw", self.light_yaw, -36_000.0, 36_000.0),
            ("light pitch", self.light_pitch, -90.0, 90.0),
        ] {
            if !(low..=high).contains(&value) {
                return Err(format!("The ink {name} must be from {low} to {high}"));
            }
        }
        let color = |name: &str, value: &str| {
            parse_background(value)
                .ok()
                .filter(|color| color[3] == 255)
                .ok_or_else(|| format!("The ink {name} must be #RRGGBB, not {value:?}"))
        };
        let [r, g, b, _] = color("shade color", &self.shade_color)?;
        let (sin_yaw, cos_yaw) = self.light_yaw.to_radians().sin_cos();
        let (sin_pitch, cos_pitch) = self.light_pitch.to_radians().sin_cos();
        Ok(Ink {
            // One pixel is two samples wide, so half the width in samples is the width.
            radius: line,
            color: color("line color", &self.line_color)?,
            shade: [r, g, b].map(|channel| f64::from(channel) / 255.0),
            bands: self.bands,
            // No two normals are more than 180 degrees apart.
            crease_cosine: if self.crease >= 180.0 {
                -2.0
            } else {
                self.crease.to_radians().cos()
            },
            light: [sin_yaw * cos_pitch, sin_pitch, cos_yaw * cos_pitch],
        })
    }
}

impl Ink {
    /// The factor of the band that a surface with this normal falls in.
    pub(super) fn shade(&self, normal: Point) -> Point {
        if self.bands == 1 {
            return [1.0; 3];
        }
        let lit = dot(normal, self.light) * 0.5 + 0.5;
        let bands = f64::from(self.bands);
        let band = (lit * bands).floor().clamp(0.0, bands - 1.0) / (bands - 1.0);
        self.shade.map(|dark| (1.0 - dark).mul_add(band, dark))
    }
}

/// What the lines need to know of one sample.
#[derive(Clone, Copy)]
struct Mark {
    depth: f32,
    normal: [i8; 3],
    /// Zero where the background shows.
    object: u8,
}

#[derive(Clone, Copy, PartialEq)]
enum Line {
    None,
    Crease,
    Outline,
}

/// The samples of a picture as one grid, two for each pixel in both directions.
struct Grid {
    width: usize,
    height: usize,
    marks: Vec<Mark>,
    colors: Vec<[u8; 4]>,
}

impl Grid {
    fn new(config: &Config) -> Self {
        let [width, height] = [config.width, config.height].map(|side| side as usize * 2);
        let empty = Mark {
            depth: 0.0,
            normal: [0; 3],
            object: 0,
        };
        Self {
            width,
            height,
            marks: vec![empty; width * height],
            colors: vec![[0; 4]; width * height],
        }
    }

    fn index(&self, pixel: usize, row: usize, sample: usize) -> usize {
        (row * 2 + sample / 2) * self.width + pixel * 2 + sample % 2
    }

    fn store(&mut self, first_row: usize, samples: &[Sample]) {
        let pixels = self.width / 2;
        for (number, pixel) in samples.chunks_exact(SAMPLES_PER_PIXEL).enumerate() {
            for (corner, sample) in pixel.iter().enumerate() {
                let index = self.index(number % pixels, first_row + number / pixels, corner);
                self.colors[index] = sample.color;
                self.marks[index] = Mark {
                    depth: sample.depth as f32,
                    normal: sample.normal,
                    object: sample.object,
                };
            }
        }
    }

    /// The line between two neighbors. `step` leads from the first to the second.
    fn line(&self, first: usize, step: usize, edges: [bool; 2], config: &Config, ink: Ink) -> Line {
        let second = first + step;
        let [a, b] = [self.marks[first], self.marks[second]];
        if a.object != b.object {
            return Line::Outline;
        }
        if a.object == 0 {
            return Line::None;
        }
        // A flat surface keeps its slope on the picture, also in perspective.
        // Only a step that neither side leads up to is a gap.
        let slope = |near: Mark, beyond: Option<usize>| {
            let beyond = beyond.map(|index| self.marks[index]);
            match beyond.filter(|mark| mark.object == near.object) {
                Some(mark) => f64::from(near.depth) - f64::from(mark.depth),
                None => 0.0,
            }
        };
        let step_between = f64::from(b.depth) - f64::from(a.depth);
        let before = (!edges[0]).then(|| first - step);
        let after = (!edges[1]).then(|| second + step);
        let gap = (step_between - slope(a, before))
            .abs()
            .min((step_between + slope(b, after)).abs());
        let gap = match config.projection {
            Projection::Ortho => gap,
            // The depth is the reciprocal of the distance.
            Projection::Perspective => {
                gap / f64::from(a.depth.min(b.depth)) * crate::sculpt::camera::fitted_distance()
            }
        };
        if gap * config.zoom > DEPTH_STEP {
            return Line::Outline;
        }
        let [a, b] = [a, b].map(|mark| mark.normal.map(|axis| f64::from(axis) / 127.0));
        if dot(a, b) < ink.crease_cosine {
            Line::Crease
        } else {
            Line::None
        }
    }

    /// Marks each sample that a line covers.
    fn lines(&self, config: &Config, ink: Ink) -> Vec<bool> {
        let mut covered = vec![false; self.marks.len()];
        let radius = ink.radius;
        if radius == 0.0 {
            return covered;
        }
        let brushes = [radius * CREASE_WIDTH, radius].map(brush);
        for y in 0..self.height {
            for x in 0..self.width {
                let index = y * self.width + x;
                let mut found = [Line::None; 2];
                if x + 1 < self.width {
                    let edges = [x == 0, x + 2 == self.width];
                    found[0] = self.line(index, 1, edges, config, ink);
                }
                if y + 1 < self.height {
                    let edges = [y == 0, y + 2 == self.height];
                    found[1] = self.line(index, self.width, edges, config, ink);
                }
                for (line, [dx, dy]) in found.into_iter().zip([[1, 0], [0, 1]]) {
                    let brush = match line {
                        Line::None => continue,
                        Line::Crease => &brushes[0],
                        Line::Outline => &brushes[1],
                    };
                    self.stamp(brush, [x, y], &mut covered);
                    self.stamp(brush, [x + dx, y + dy], &mut covered);
                }
            }
        }
        covered
    }

    fn stamp(&self, brush: &[usize], [x, y]: [usize; 2], covered: &mut [bool]) {
        for (offset, &reach) in brush.iter().enumerate() {
            let columns = x.saturating_sub(reach)..(x + reach + 1).min(self.width);
            for row in [y.checked_sub(offset), Some(y + offset)] {
                if let Some(row) = row.filter(|&row| row < self.height) {
                    let start = row * self.width;
                    covered[start + columns.start..start + columns.end].fill(true);
                }
            }
        }
    }
}

/// The reach to both sides for each row of a round brush, from its middle down.
/// The two samples beside an edge already make a line of two samples.
fn brush(radius: f64) -> Vec<usize> {
    let radius = (radius - 0.5).max(0.0);
    (0..=radius as usize)
        .map(|row| (radius * radius - (row * row) as f64).sqrt() as usize)
        .collect()
}

pub(super) fn draw(surfaces: &[Triangle], config: &Config, ink: Ink) -> Result<Vec<u8>, String> {
    let mut grid = Grid::new(config);
    scan(surfaces, config, |row, samples| grid.store(row, samples))?;
    let covered = grid.lines(config, ink);
    let mut pixels = Vec::with_capacity(grid.colors.len());
    for row in 0..config.height as usize {
        for pixel in 0..config.width as usize {
            let samples: [Sample; SAMPLES_PER_PIXEL] = std::array::from_fn(|corner| {
                let index = grid.index(pixel, row, corner);
                let color = if covered[index] {
                    ink.color
                } else {
                    grid.colors[index]
                };
                Sample {
                    color,
                    ..Sample::CLEAR
                }
            });
            resolve(&samples, config.background, &mut pixels);
        }
    }
    Ok(pixels)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{Document, SculptRenderOptions, raster::decode_texture_png};

    fn scene(objects: serde_json::Value) -> Document {
        let mut document = Document::new(20, 20).unwrap();
        document
            .edit(&[json!({"op":"sculpt_scene","edit":{"operations":objects}})])
            .unwrap();
        document
    }

    fn options(ink: SculptInk) -> SculptRenderOptions {
        SculptRenderOptions {
            width: 200,
            height: 200,
            view: "ink".into(),
            yaw: 0.0,
            pitch: 0.0,
            ink: Some(ink),
            ..SculptRenderOptions::default()
        }
    }

    fn pixels(document: &Document, options: &SculptRenderOptions) -> Vec<[u8; 4]> {
        let png = document.render_mesh_png(options).unwrap();
        let rgba = decode_texture_png(&png).unwrap();
        rgba.as_chunks().0.to_vec()
    }

    const RED: [u8; 4] = [255, 0, 0, 255];

    fn red_lines(bands: u8) -> SculptInk {
        SculptInk {
            line_width: Some(4.0),
            line_color: "#ff0000".into(),
            bands,
            ..SculptInk::default()
        }
    }

    #[test]
    fn sculpt_ink_draws_an_outline_of_the_chosen_width_around_flat_color() {
        let document = scene(json!([{"action":"create_primitive","id":"box","name":"Box",
            "primitive":{"kind":"box","width":1,"height":1,"depth":1}}]));
        let picture = pixels(&document, &options(red_lines(1)));
        let middle = &picture[100 * 200..101 * 200];
        assert_eq!(middle[0][3], 0);
        let reds = middle.iter().filter(|pixel| **pixel == RED).count();
        assert!((6..=10).contains(&reds), "{reds} red pixels");
        let inside: std::collections::BTreeSet<_> = middle[80..120].iter().collect();
        assert_eq!(inside.len(), 1);
        assert_eq!(middle[100][3], 255);

        // Without a line and with one band, the view is the plain color.
        let plain = options(SculptInk {
            line_width: Some(0.0),
            bands: 1,
            ..SculptInk::default()
        });
        let color = SculptRenderOptions {
            view: "color".into(),
            ink: None,
            ..plain.clone()
        };
        assert_eq!(pixels(&document, &plain), pixels(&document, &color));
    }

    #[test]
    fn sculpt_ink_lines_mark_corners_and_gaps_but_not_smooth_or_flat_surfaces() {
        let count = |document: &Document, settings: &SculptRenderOptions| {
            let picture = pixels(document, settings);
            // The middle of the picture, without the outline of the ball.
            (75..125)
                .flat_map(|row| &picture[row * 200 + 75..row * 200 + 125])
                .filter(|pixel| **pixel == RED)
                .count()
        };
        let turned = |yaw: f64, projection: &str| SculptRenderOptions {
            yaw,
            projection: projection.into(),
            ..options(red_lines(3))
        };
        for projection in ["ortho", "perspective"] {
            let cube = scene(json!([{"action":"create_primitive","id":"box","name":"Box",
                "primitive":{"kind":"box","width":1,"height":1,"depth":1}}]));
            assert!(count(&cube, &turned(45.0, projection)) > 50);
            let ball = scene(
                json!([{"action":"create_primitive","id":"ball","name":"Ball",
                "primitive":{"kind":"sphere","diameter":1}}]),
            );
            assert_eq!(count(&ball, &turned(45.0, projection)), 0);
            // A long floor that runs away from the camera has no steps.
            let floor = scene(
                json!([{"action":"create_primitive","id":"floor","name":"Floor",
                "primitive":{"kind":"box","width":4,"height":0.1,"depth":4}}]),
            );
            let low = SculptRenderOptions {
                pitch: 40.0,
                zoom: 2.0,
                ..turned(0.0, projection)
            };
            assert_eq!(count(&floor, &low), 0);
            // One thing in front of another has an outline.
            let two = scene(json!([
                {"action":"create_primitive","id":"wall","name":"Wall",
                    "primitive":{"kind":"box","width":2,"height":2,"depth":0.1}},
                {"action":"create_primitive","id":"sign","name":"Sign",
                    "primitive":{"kind":"box","width":0.6,"height":0.6,"depth":0.1},
                    "local":[[1,0,0,0],[0,1,0,0],[0,0,1,0.8]]}
            ]));
            assert!(count(&two, &turned(0.0, projection)) > 50);
        }
    }

    #[test]
    fn sculpt_ink_has_as_many_tones_as_bands_and_names_a_wrong_setting() {
        let ball = scene(
            json!([{"action":"create_primitive","id":"ball","name":"Ball",
            "primitive":{"kind":"sphere","diameter":1}}]),
        );
        for bands in [1, 2, 4] {
            let settings = options(SculptInk {
                line_width: Some(0.0),
                bands,
                light_yaw: 90.0,
                light_pitch: 0.0,
                ..SculptInk::default()
            });
            let picture = pixels(&ball, &settings);
            let tones: std::collections::BTreeMap<_, usize> = picture
                .iter()
                .filter(|pixel| pixel[3] == 255)
                .fold(std::collections::BTreeMap::new(), |mut tones, pixel| {
                    *tones.entry(pixel).or_default() += 1;
                    tones
                });
            // Blended pixels between two tones are rare.
            let large = tones.values().filter(|&&count| count > 300).count();
            assert_eq!(large, usize::from(bands));
        }
        for (settings, expected) in [
            (
                SculptInk {
                    bands: 0,
                    ..SculptInk::default()
                },
                "bands must be from 1 to 8",
            ),
            (
                SculptInk {
                    line_color: "black".into(),
                    ..SculptInk::default()
                },
                r##"line color must be #RRGGBB, not "black""##,
            ),
        ] {
            let error = ball.render_mesh_png(&options(settings)).unwrap_err();
            assert!(error.contains(expected), "{error}");
        }
        let error = ball
            .render_mesh_png(&SculptRenderOptions {
                view: "color".into(),
                ..options(SculptInk::default())
            })
            .unwrap_err();
        assert!(error.contains("ink view"), "{error}");
    }
}
