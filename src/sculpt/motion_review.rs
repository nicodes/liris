use serde::{Deserialize, Serialize};

use super::SculptRenderOptions;
use crate::{Snapshot, TimelineClock, png_render::encode_png};

pub const MAX_MOTION_REVIEW_SAMPLES: u32 = 16;
pub const MAX_MOTION_REVIEW_CELL_SIDE: u32 = 512;
pub const MAX_MOTION_REVIEW_PIXELS: u64 = 4_194_304;
const MAX_COLUMNS: u32 = 8;
const MAX_SHEET_SIDE: u32 = 4096;
const GUTTER: u32 = 4;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum View {
    Shaded,
    Wire,
    #[default]
    Material,
}

impl View {
    fn as_str(self) -> &'static str {
        match self {
            Self::Shaded => "shaded",
            Self::Wire => "wire",
            Self::Material => "material",
        }
    }
}

/// A saved camera and an inclusive Sculpt motion review interval.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SculptMotionReviewOptions {
    camera: String,
    from: u32,
    to: u32,
    samples: u32,
    columns: u32,
    width: u32,
    height: u32,
    #[serde(default)]
    view: View,
}

/// The source revision and the positions and alpha observations of all rendered cells.
#[derive(Clone, Debug, Serialize)]
pub struct SculptMotionReviewReport {
    schema_version: u32,
    revision: u64,
    options: SculptMotionReviewOptions,
    clock: TimelineClock,
    sheet_size: [u32; 2],
    gutter_pixels: u32,
    columns: u32,
    rows: u32,
    cells: Vec<Cell>,
}

#[derive(Clone, Copy, Debug, Serialize)]
struct Timestamp {
    numerator: u64,
    denominator: u32,
}

#[derive(Clone, Debug, Serialize)]
struct Cell {
    frame: u32,
    timestamp: Timestamp,
    pixel_box: [u32; 4],
    projection: &'static str,
    visible_alpha_bounds: Option<[u32; 4]>,
    alpha_pixels: u32,
    edge_touches: Vec<&'static str>,
    blank: bool,
}

/// A lossless PNG contact sheet and its exact sampled-frame report.
pub struct SculptMotionReview {
    pub png: Vec<u8>,
    pub report: SculptMotionReviewReport,
}

impl SculptMotionReviewOptions {
    fn sample_frames(&self) -> Result<Vec<u32>, String> {
        if self.from > self.to || !(1..=MAX_MOTION_REVIEW_SAMPLES).contains(&self.samples) {
            return Err(
                "Motion review needs an ordered inclusive range and 1–16 requested samples.".into(),
            );
        }
        if self.from != self.to && self.samples < 2 {
            return Err("Request at least two samples to include both endpoints.".into());
        }
        let span = u64::from(self.to - self.from);
        let count = u64::from(self.samples).min(span + 1);
        if count == 1 {
            return Ok(vec![self.from]);
        }
        let steps = count - 1;
        Ok((0..count)
            .map(|i| self.from + ((span * i + steps / 2) / steps) as u32)
            .collect())
    }

    fn layout(&self, frames: u32) -> Result<([u32; 2], u32, u32), String> {
        if !(1..=MAX_COLUMNS).contains(&self.columns)
            || !(1..=MAX_MOTION_REVIEW_CELL_SIDE).contains(&self.width)
            || !(1..=MAX_MOTION_REVIEW_CELL_SIDE).contains(&self.height)
        {
            return Err(
                "Motion review needs 1–8 columns and cell dimensions from 1 to 512 px.".into(),
            );
        }
        let columns = self.columns.min(frames);
        let rows = frames.div_ceil(columns);
        let width = columns * self.width + (columns - 1) * GUTTER;
        let height = rows * self.height + (rows - 1) * GUTTER;
        if width > MAX_SHEET_SIDE
            || height > MAX_SHEET_SIDE
            || u64::from(width) * u64::from(height) > MAX_MOTION_REVIEW_PIXELS
        {
            return Err("Motion review sheet exceeds the total dimension or pixel limit. Reduce the cell size or sample count.".into());
        }
        Ok(([width, height], columns, rows))
    }
}

#[derive(Default)]
struct Alpha {
    pixels: u32,
    bounds: Option<[u32; 4]>,
}

impl Alpha {
    fn from_pixels(rgba: &[u8], width: u32) -> Self {
        let mut alpha = Self::default();
        for (index, pixel) in rgba.chunks_exact(4).enumerate() {
            if pixel[3] == 0 {
                continue;
            }
            let index = index as u32;
            let (x, y) = (index % width, index / width);
            let [left, top, right, bottom] = alpha.bounds.unwrap_or([x, y, x + 1, y + 1]);
            alpha.bounds = Some([left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1)]);
            alpha.pixels += 1;
        }
        alpha
    }

    fn touches(&self, width: u32, height: u32) -> Vec<&'static str> {
        self.bounds
            .map_or_else(Vec::new, |[left, top, right, bottom]| {
                [
                    (top == 0, "top"),
                    (right == width, "right"),
                    (bottom == height, "bottom"),
                    (left == 0, "left"),
                ]
                .into_iter()
                .filter_map(|(touch, side)| touch.then_some(side))
                .collect()
            })
    }

    fn pixel_box(&self) -> Option<[u32; 4]> {
        self.bounds
            .map(|[left, top, right, bottom]| [left, top, right - left, bottom - top])
    }
}

impl Snapshot {
    /// Samples the saved timeline and packs native evaluated render pixels without rescaling.
    pub fn sculpt_motion_review(
        &self,
        options: &SculptMotionReviewOptions,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<SculptMotionReview, String> {
        let timeline = self.document.require_timeline()?;
        timeline.require_frame(options.from)?;
        timeline.require_frame(options.to)?;
        self.document.camera_pose(&options.camera)?;
        self.document.require_sculpt_physics_frame(options.to)?;
        let frames = options.sample_frames()?;
        let (size, columns, rows) = options.layout(frames.len() as u32)?;
        let clock = self.document.timeline_clock().expect("timeline checked");
        let mut sheet = vec![0; size[0] as usize * size[1] as usize * 4];
        let mut cells = Vec::with_capacity(frames.len());
        let mut render = SculptRenderOptions {
            camera: Some(options.camera.clone()),
            width: options.width,
            height: options.height,
            view: options.view.as_str().into(),
            ..SculptRenderOptions::default()
        };
        for (index, frame) in frames.into_iter().enumerate() {
            if cancelled() {
                return Err("Sculpt motion review cancelled.".into());
            }
            render.frame = Some(frame);
            let (pixels, projection) = self
                .document
                .render_sculpt_rgba(&render)
                .map_err(|error| format!("Sculpt motion review frame {frame}: {error}"))?;
            let alpha = Alpha::from_pixels(&pixels, options.width);
            let index = index as u32;
            let (x, y) = (
                (index % columns) * (options.width + GUTTER),
                (index / columns) * (options.height + GUTTER),
            );
            let stride = options.width as usize * 4;
            for (row, bytes) in pixels.chunks_exact(stride).enumerate() {
                let start = ((y as usize + row) * size[0] as usize + x as usize) * 4;
                sheet[start..start + stride].copy_from_slice(bytes);
            }
            cells.push(Cell {
                frame,
                timestamp: Timestamp {
                    numerator: u64::from(frame) * u64::from(clock.denominator),
                    denominator: clock.numerator,
                },
                projection,
                pixel_box: [x, y, options.width, options.height],
                visible_alpha_bounds: alpha.pixel_box(),
                alpha_pixels: alpha.pixels,
                edge_touches: alpha.touches(options.width, options.height),
                blank: alpha.pixels == 0,
            });
        }
        if cancelled() {
            return Err("Sculpt motion review cancelled.".into());
        }
        Ok(SculptMotionReview {
            png: encode_png(size[0], size[1], sheet)?,
            report: SculptMotionReviewReport {
                schema_version: 1,
                revision: self.revision,
                options: options.clone(),
                clock,
                sheet_size: size,
                gutter_pixels: GUTTER,
                columns,
                rows,
                cells,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use serde_json::json;

    use super::*;
    use crate::Document;

    fn fixture() -> (Snapshot, SculptMotionReviewOptions) {
        let mut document =
            Document::from_obj(b"v -1 -1 0\nv 1 -1 0\nv 1 1 0\nv -1 1 0\nf 1 2 3 4\n").unwrap();
        let camera = |zoom, target| {
            json!({"projection":"ortho","yaw":0.0,"pitch":0.0,
            "zoom":zoom,"target":target,"distance":4.0})
        };
        document.edit(&[
            json!({"op":"set_timeline","fps":"24000/1001","frames":7}),
            json!({"op":"sculpt_camera","edit":{"action":"add","name":"Review","fields":camera(1.0,[0.0,0.0,0.0])}}),
            json!({"op":"sculpt_animation","edit":{"operations":[
                {"action":"set_camera_key","camera":"Review","key":{"frame":0,"pose":camera(1.0,[0.0,0.0,0.0]),"interpolation":"hold"}},
                {"action":"set_camera_key","camera":"Review","key":{"frame":4,"pose":camera(6.0,[0.0,0.0,0.0])}},
                {"action":"set_camera_key","camera":"Review","key":{"frame":6,"pose":camera(12.0,[1.0,0.0,0.0])}}
            ]}})
        ]).unwrap();
        let options = SculptMotionReviewOptions {
            camera: "Review".into(),
            from: 0,
            to: 6,
            samples: 4,
            columns: 2,
            width: 66,
            height: 51,
            view: View::Material,
        };
        (
            Snapshot {
                revision: 3,
                document,
            },
            options,
        )
    }

    fn decode(bytes: &[u8]) -> Vec<u8> {
        let mut decoder = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
        let mut rgba = vec![0; decoder.output_buffer_size().unwrap()];
        let info = decoder.next_frame(&mut rgba).unwrap();
        assert_eq!(info.color_type, png::ColorType::Rgba);
        rgba.truncate(info.buffer_size());
        rgba
    }

    #[test]
    fn contact_cells_match_native_frames_and_report_blank_edges_and_exact_times() {
        let (snapshot, options) = fixture();
        let review = snapshot.sculpt_motion_review(&options, || false).unwrap();
        let report = review.report;
        let stride = report.sheet_size[0] as usize * 4;
        let atlas = decode(&review.png);
        assert_eq!(report.revision, 3);
        assert_eq!(report.sheet_size, [136, 106]);
        assert_eq!(
            report
                .cells
                .iter()
                .map(|cell| cell.frame)
                .collect::<Vec<_>>(),
            [0, 2, 4, 6]
        );
        assert_eq!(report.cells[1].timestamp.numerator, 2002);
        assert_eq!(report.cells[1].timestamp.denominator, 24000);
        let mut checked = Vec::new();
        for cell in report.cells.iter() {
            let [x, y, w, h] = cell.pixel_box;
            let tile: Vec<_> = (y..y + h)
                .flat_map(|row| {
                    let start = row as usize * stride + x as usize * 4;
                    atlas[start..start + w as usize * 4].iter().copied()
                })
                .collect();
            let render = snapshot
                .document
                .render_mesh_png(&SculptRenderOptions {
                    camera: Some(options.camera.clone()),
                    frame: Some(cell.frame),
                    width: w,
                    height: h,
                    view: "material".into(),
                    ..Default::default()
                })
                .unwrap();
            assert_eq!(tile, decode(&render));
            checked.push(tile);
        }
        assert_eq!(checked[0], checked[1]);
        assert!(report.cells[0].edge_touches.is_empty());
        assert!(!report.cells[2].edge_touches.is_empty());
        assert!(report.cells[3].blank);
        assert!(report.cells[3].visible_alpha_bounds.is_none());
        assert!(
            atlas[(options.width * 4) as usize..((options.width + 4) * 4) as usize]
                .iter()
                .all(|v| *v == 0)
        );
    }

    #[test]
    fn frames_and_bounds_are_bounded_and_cancelled_reviews_return_no_image() {
        let (snapshot, mut options) = fixture();
        options.samples = 16;
        assert_eq!(options.sample_frames().unwrap(), [0, 1, 2, 3, 4, 5, 6]);
        options.from = 6;
        assert_eq!(options.sample_frames().unwrap(), [6]);
        options.from = 0;
        options.samples = 1;
        assert!(snapshot.sculpt_motion_review(&options, || false).is_err());
        options.samples = 16;
        options.to = 7;
        assert!(snapshot.sculpt_motion_review(&options, || false).is_err());
        options.to = 6;
        options.width = 513;
        assert!(snapshot.sculpt_motion_review(&options, || false).is_err());
        options.width = 512;
        options.height = 512;
        options.columns = 1;
        assert!(options.layout(16).is_err());
        options.width = 66;
        options.height = 51;
        let mut visits = 0;
        let error = snapshot
            .sculpt_motion_review(&options, || {
                visits += 1;
                visits > 1
            })
            .err()
            .unwrap();
        assert!(error.contains("cancelled"));
        options.camera = "Unknown".into();
        assert!(snapshot.sculpt_motion_review(&options, || false).is_err());
    }

    #[test]
    fn native_wireframe_alpha_retains_partial_coverage_inside_the_sheet() {
        let (snapshot, mut options) = fixture();
        options.view = View::Wire;
        options.to = 0;
        let result = snapshot.sculpt_motion_review(&options, || false).unwrap();
        let source = snapshot
            .document
            .render_mesh_png(&SculptRenderOptions {
                camera: Some(options.camera.clone()),
                frame: Some(0),
                width: options.width,
                height: options.height,
                view: "wire".into(),
                ..SculptRenderOptions::default()
            })
            .unwrap();
        let rgba = decode(&result.png);
        assert_eq!(rgba, decode(&source));
        assert!(
            rgba.chunks_exact(4)
                .any(|pixel| (1..255).contains(&pixel[3]))
        );
    }
}
