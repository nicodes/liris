//! Renders parts of the artwork, to look at a detail without the whole picture.

use serde::Serialize;

use crate::{
    Document, JPEG_MAX_BYTES, ViewBounds,
    animation_export::pen::{PAPER, Pen},
    jpeg_render::encode_jpeg,
    png_render::{PNG_MAX_PIXELS, PngPlan, encode_png},
};

/// The most parts in one picture.
pub const RENDER_MAX_AREAS: usize = 32;
/// The part of its longer side that surrounds an object without an explicit margin.
const MARGIN: f64 = 0.1;
const GAP: u32 = 8;
const LABEL: u32 = 22;

/// A part of the artwork, in document pixels.
#[derive(Clone, Debug)]
pub enum RenderArea<'a> {
    Rect(ViewBounds),
    /// The bounds of an object, or of several with commas between them, and a margin.
    Around(&'a str),
}

#[derive(Clone, Copy, Debug, Default)]
pub struct AreaRenderOptions<'a> {
    pub board: Option<&'a str>,
    pub scale: f64,
    /// PNG is transparent without it. JPEG and a sheet are white.
    pub background: Option<&'a str>,
    /// Pixels around each object. Without it, a tenth of its longer side.
    pub margin: Option<f64>,
    /// JPEG quality. PNG if `None`.
    pub quality: Option<u8>,
}

/// One drawn part.
#[derive(Clone, Debug, Serialize)]
pub struct RenderedArea {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub around: Option<String>,
    #[serde(flatten)]
    pub bounds: ViewBounds,
}

struct Cell {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Document {
    /// Draws parts of an artboard at one scale. More than one part gives a sheet with numbers.
    pub fn render_areas(
        &self,
        areas: &[RenderArea<'_>],
        options: AreaRenderOptions<'_>,
    ) -> Result<(Vec<u8>, Vec<RenderedArea>), String> {
        if !(1..=RENDER_MAX_AREAS).contains(&areas.len()) {
            return Err(format!("Render from 1 to {RENDER_MAX_AREAS} areas"));
        }
        if options
            .margin
            .is_some_and(|margin| !margin.is_finite() || margin < 0.0)
        {
            return Err("The margin must be 0 or more pixels".into());
        }
        let mut boards = self.artboards().into_owned();
        let index = match options.board {
            None => 0,
            Some(id) => boards
                .iter()
                .position(|board| board.id == id)
                .ok_or_else(|| format!("unknown artboard {id:?}"))?,
        };
        let page = &boards[index];
        let board = page.id.clone();
        for area in areas {
            if let RenderArea::Rect(area) = area
                && (area.x >= page.x + page.width
                    || area.y >= page.y + page.height
                    || area.x + area.width <= page.x
                    || area.y + area.height <= page.y)
            {
                return Err(format!(
                    "The area {},{},{},{} is outside of the picture, which is {},{},{},{}",
                    area.x,
                    area.y,
                    area.width,
                    area.height,
                    page.x,
                    page.y,
                    page.width,
                    page.height
                ));
            }
        }
        if self.managed_publication_board(&board) {
            return Err("A publication page cannot render an area. Render the whole page.".into());
        }
        let areas: Vec<_> = areas
            .iter()
            .map(|area| self.rendered_area(&board, area, options.margin))
            .collect::<Result<_, _>>()?;
        let sheet = areas.len() > 1;
        let background = options
            .background
            .or((sheet || options.quality.is_some()).then_some("#ffffff"));
        let mut part = self.clone();
        // An area is a place in the artwork, so it does not move with the camera.
        part.leave_stage_camera();
        let mut cells = Vec::with_capacity(areas.len());
        let mut total = 0;
        for area in &areas {
            let ViewBounds {
                x,
                y,
                width,
                height,
            } = area.bounds;
            let view = &mut boards[index];
            (view.x, view.y, view.width, view.height) = (x, y, width, height);
            part.artboards = Some(boards.clone());
            let plan = PngPlan::new(&part, Some(&board), options.scale, background)?;
            total += plan.pixels;
            if total > PNG_MAX_PIXELS {
                return Err(too_large());
            }
            cells.push(Cell {
                width: plan.width,
                height: plan.height,
                pixels: plan.render_pixels(&part, None)?,
            });
        }
        let picture = if sheet {
            sheet_of(cells)?
        } else {
            cells.remove(0)
        };
        let data = match options.quality {
            Some(quality) => encode_jpeg(
                picture.width,
                picture.height,
                picture.pixels,
                quality,
                JPEG_MAX_BYTES,
            ),
            None => encode_png(picture.width, picture.height, picture.pixels),
        }?;
        Ok((data, areas))
    }

    fn rendered_area(
        &self,
        board: &str,
        area: &RenderArea<'_>,
        margin: Option<f64>,
    ) -> Result<RenderedArea, String> {
        let (around, bounds) = match area {
            RenderArea::Rect(bounds) => (None, *bounds),
            RenderArea::Around(ids) => {
                let mut bounds = self
                    .view_bounds(Some(board), &format!("selection:{ids}"))
                    .map_err(|error| format!("Cannot render around {ids:?}: {error}"))?;
                let margin = margin.unwrap_or(MARGIN * bounds.width.max(bounds.height));
                bounds.x -= margin;
                bounds.y -= margin;
                bounds.width = (bounds.width + 2.0 * margin).max(1.0);
                bounds.height = (bounds.height + 2.0 * margin).max(1.0);
                (Some((*ids).to_owned()), bounds)
            }
        };
        if ![bounds.x, bounds.y, bounds.width, bounds.height]
            .iter()
            .all(|value| value.is_finite())
            || bounds.width < 1.0
            || bounds.height < 1.0
        {
            return Err("An area needs X,Y,WIDTH,HEIGHT, with a width and a height from 1".into());
        }
        Ok(RenderedArea { around, bounds })
    }
}

fn too_large() -> String {
    format!(
        "The areas have more than {PNG_MAX_PIXELS} pixels. Use a smaller --scale or fewer areas"
    )
}

/// Puts the parts in rows, in their order, each with its number below it.
fn sheet_of(cells: Vec<Cell>) -> Result<Cell, String> {
    let widest = cells.iter().map(|cell| cell.width).max().unwrap_or(1);
    let pixels: f64 = cells
        .iter()
        .map(|cell| f64::from(cell.width) * f64::from(cell.height))
        .sum();
    let room = widest.max((pixels.sqrt() * 1.25) as u32) + 2 * GAP;
    let (mut left, mut top, mut row, mut right) = (GAP, GAP, 0, 0);
    let mut places = Vec::with_capacity(cells.len());
    for cell in &cells {
        if left > GAP && left + cell.width + GAP > room {
            (left, top, row) = (GAP, top + row, 0);
        }
        places.push((left, top));
        left += cell.width + GAP;
        right = right.max(left);
        row = row.max(cell.height + LABEL + GAP);
    }
    let (width, height) = (right, top + row);
    if u64::from(width) * u64::from(height) > PNG_MAX_PIXELS {
        return Err(too_large());
    }
    let mut sheet = PAPER.repeat(width as usize * height as usize);
    for (index, (cell, (left, top))) in cells.iter().zip(places).enumerate() {
        for (line, source) in (top..).zip(cell.pixels.chunks_exact(cell.width as usize * 4)) {
            let start = (line as usize * width as usize + left as usize) * 4;
            sheet[start..start + source.len()].copy_from_slice(source);
        }
        Pen::at(&mut sheet, width, left, top + cell.height + 5).write(&(index + 1).to_string());
    }
    Ok(Cell {
        width,
        height,
        pixels: sheet,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn pixels(png: &[u8]) -> (u32, u32, Vec<u8>) {
        let mut reader = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        (info.width, info.height, pixels)
    }

    fn scene() -> Document {
        let mut document = Document::new(400, 300).unwrap();
        document
            .edit(&[
                json!({"op":"create","id":"sky","kind":"rectangle","x":0,"y":0,"width":400,"height":300,"fill":"#2040a0"}),
                json!({"op":"create","id":"sun","kind":"ellipse","x":300,"y":40,"width":60,"height":40,"fill":"#ffcc00"}),
                json!({"op":"create","id":"boat","kind":"path","points":"100,200* 160,200* 130,240* z","fill":"#cc3300","stroke":"#000000","stroke_width":4}),
            ])
            .unwrap();
        document
    }

    #[test]
    fn an_area_is_the_same_as_that_part_of_the_whole_picture() {
        let document = scene();
        let options = AreaRenderOptions {
            scale: 2.0,
            ..AreaRenderOptions::default()
        };
        let area = ViewBounds {
            x: 90.0,
            y: 190.0,
            width: 80.0,
            height: 60.0,
        };
        let (png, _) = document
            .render_areas(&[RenderArea::Rect(area)], options)
            .unwrap();
        let (width, height, part) = pixels(&png);
        assert_eq!((width, height), (160, 120));
        let (whole_width, _, whole) = pixels(&document.render_png(None, 2, None).unwrap());
        for (line, row) in part.chunks_exact(width as usize * 4).enumerate() {
            let start = ((380 + line) * whole_width as usize + 180) * 4;
            assert_eq!(row, &whole[start..start + row.len()], "line {line}");
        }

        let beside = ViewBounds { x: 9_000.0, ..area };
        let error = document
            .render_areas(&[RenderArea::Rect(beside)], options)
            .unwrap_err();
        assert!(error.contains("outside of the picture"), "{error}");
    }

    #[test]
    fn an_object_gives_its_area_and_a_margin() {
        let document = scene();
        let around = |margin| {
            let options = AreaRenderOptions {
                scale: 1.0,
                margin,
                ..AreaRenderOptions::default()
            };
            document
                .render_areas(&[RenderArea::Around("sun")], options)
                .unwrap()
                .1[0]
                .bounds
        };
        let bounds = |x, y, width, height| ViewBounds {
            x,
            y,
            width,
            height,
        };
        assert_eq!(around(Some(5.0)), bounds(295.0, 35.0, 70.0, 50.0));
        assert_eq!(around(None), bounds(294.0, 34.0, 72.0, 52.0));
        let error = document
            .render_areas(
                &[RenderArea::Around("moon")],
                AreaRenderOptions {
                    scale: 1.0,
                    ..AreaRenderOptions::default()
                },
            )
            .unwrap_err();
        assert!(error.contains("moon"), "{error}");
    }

    #[test]
    fn several_areas_make_a_sheet() {
        let document = scene();
        let options = AreaRenderOptions {
            scale: 1.0,
            margin: Some(0.0),
            ..AreaRenderOptions::default()
        };
        let areas = [RenderArea::Around("sun"), RenderArea::Around("boat")];
        let (png, listed) = document.render_areas(&areas, options).unwrap();
        assert_eq!(listed[1].around.as_deref(), Some("boat"));
        let (width, _, sheet) = pixels(&png);
        let at = |x: u32, y: u32| {
            let start = ((y * width + x) * 4) as usize;
            <[u8; 4]>::try_from(&sheet[start..start + 4]).unwrap()
        };
        assert_eq!(at(0, 0), PAPER);
        assert_eq!(at(GAP + 30, GAP + 20), [255, 204, 0, 255]);
        assert_eq!(at(GAP, GAP), [32, 64, 160, 255]);
    }
}
