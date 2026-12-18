use resvg::tiny_skia::{Color, FillRule, Mask, PathBuilder, Pixmap, Rect, Transform};

use crate::{Document, PhotoPrintFit, PhotoPrintLayout, PhotoPrintRect, png_render::encode_png};

use super::photo_contact_sheet::{Painter, write_photo_pages_pdf};

const PRINT_SOURCE_PIXEL_LIMIT: u64 = 128_000_000;
const PRINT_JOB_PIXEL_LIMIT: u64 = 240_000_000;

impl Document {
    /// Renders a numbered print page using the committed photo assets.
    pub fn render_photo_print_page(&self, page: u16) -> Result<Vec<u8>, String> {
        self.render_photo_print_page_cancellable(page, || false)
    }

    pub fn render_photo_print_page_cancellable(
        &self,
        page: u16,
        cancelled: impl Fn() -> bool,
    ) -> Result<Vec<u8>, String> {
        let layout = self.photo_print_layout();
        let mut job = PrintJob::new(self, &layout)?;
        let pixmap = job.paint(page, &cancelled)?;
        encode_png(pixmap.width(), pixmap.height(), pixmap.take())
    }

    /// Exports a consistent photo print layout from one document snapshot.
    pub fn export_photo_print_cancellable(
        &self,
        cancelled: impl Fn() -> bool,
    ) -> Result<Vec<u8>, String> {
        let layout = self.photo_print_layout();
        let mut job = PrintJob::new(self, &layout)?;
        let [width, height] = layout.settings.size_inches().map(|n| n * 72.0);
        let [pixels_wide, pixels_high] = job.pixels.map(u64::from);
        if pixels_wide * pixels_high * u64::from(layout.pages) > PRINT_JOB_PIXEL_LIMIT {
            return Err(
                "Print job exceeds 240 million rendered pixels. Use a lower resolution.".into(),
            );
        }
        write_photo_pages_pdf(
            width,
            height,
            usize::from(layout.pages),
            "Photo print PDF",
            |page| job.paint(page as u16, &cancelled),
        )
    }
}

struct PrintJob<'a> {
    document: &'a Document,
    layout: &'a PhotoPrintLayout,
    painter: Painter<'a>,
    pixels: [u32; 2],
    transform: Transform,
    decoded: u64,
    last_asset: Option<&'a str>,
}

impl<'a> PrintJob<'a> {
    fn new(document: &'a Document, layout: &'a PhotoPrintLayout) -> Result<Self, String> {
        layout.settings.validate()?;
        let [width, height] = layout.settings.size_inches();
        let pixels = [width, height].map(|n| (n * f64::from(layout.settings.ppi)).round() as u32);
        Ok(Self {
            document,
            layout,
            painter: Painter::new(document, false)?,
            pixels,
            transform: Transform::from_scale(
                pixels[0] as f32 / width as f32,
                pixels[1] as f32 / height as f32,
            ),
            decoded: 0,
            last_asset: None,
        })
    }

    fn paint(&mut self, page: u16, cancelled: &impl Fn() -> bool) -> Result<Pixmap, String> {
        if !(1..=self.layout.pages).contains(&page) {
            return Err(format!(
                "Choose a print page between 1 and {}",
                self.layout.pages
            ));
        }
        if cancelled() {
            return Err("Photo print export was cancelled".into());
        }
        let [width, height] = self.pixels;
        let mut surface = Pixmap::new(width, height).ok_or("Cannot allocate print page")?;
        let [r, g, b] = self.layout.settings.background;
        surface.fill(Color::from_rgba8(r, g, b, 255));
        for cell in self.layout.cells.iter().filter(|cell| cell.page == page) {
            if cancelled() {
                return Err("Photo print export was cancelled".into());
            }
            let Some(id) = &cell.photo else { continue };
            let photo = self.document.print_photo(id)?;
            let source_width = f64::from(photo.width);
            let source_height = f64::from(photo.height);
            if self.last_asset != Some(photo.asset.as_str()) {
                self.decoded += u64::from(photo.width) * u64::from(photo.height);
                if self.decoded > PRINT_SOURCE_PIXEL_LIMIT {
                    return Err("Print job exceeds 128 million decoded source pixels".into());
                }
                self.last_asset = Some(photo.asset.as_str());
            }
            let PhotoPrintRect {
                x,
                y,
                width: cell_width,
                height: cell_height,
            } = cell.rect;
            let scale_x = cell_width / source_width;
            let scale_y = cell_height / source_height;
            let fill = self.layout.settings.fit == PhotoPrintFit::Fill;
            let scale = if fill {
                scale_x.max(scale_y)
            } else {
                scale_x.min(scale_y)
            };
            let drawn_width = source_width * scale;
            let drawn_height = source_height * scale;
            let bounds = [
                x + (cell_width - drawn_width) * 0.5,
                y + (cell_height - drawn_height) * 0.5,
                drawn_width,
                drawn_height,
            ];
            let mask = if fill && (scale_x - scale_y).abs() > f64::EPSILON {
                let rect =
                    Rect::from_xywh(x as f32, y as f32, cell_width as f32, cell_height as f32)
                        .ok_or("Invalid clipping rectangle for print cell")?;
                let mut mask =
                    Mask::new(width, height).ok_or("Cannot allocate print clipping mask")?;
                mask.fill_path(
                    &PathBuilder::from_rect(rect),
                    FillRule::Winding,
                    true,
                    self.transform,
                );
                Some(mask)
            } else {
                None
            };
            self.painter
                .draw_photo(&mut surface, photo, bounds, self.transform, mask.as_ref())?;
        }
        Ok(surface)
    }
}
