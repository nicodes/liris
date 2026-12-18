use std::{fmt::Write as _, io::Write as _};

use flate2::{Compression, write::ZlibEncoder};
use resvg::tiny_skia::{
    Color, FillRule, FilterQuality, Mask, Paint, Pixmap, PixmapPaint, Transform,
};
use serde::{Deserialize, Serialize};

use crate::{
    Document, MAX_FILE_BYTES, PDF_MAX_BYTES, pdf_file::File, png_render::encode_png, present,
    raster::Photo,
};

use super::slides::render::Typeface;

const DPI: u16 = 144;
const MARGIN: f64 = 36.0;
const GUTTER: f64 = 10.0;
const CAPTION_HEIGHT: f64 = 13.0;
const CAPTION_SIZE: f32 = 8.0;
const SOURCE_PIXEL_LIMIT: u64 = 128_000_000;

/// Print paper for a Photo contact sheet.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PhotoContactSheetPaper {
    Letter,
    #[default]
    A4,
}

/// Chooses the committed library photos and paper layout for one contact sheet.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PhotoContactSheetOptions {
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub photos: Option<Vec<String>>,
    pub paper: PhotoContactSheetPaper,
    pub landscape: bool,
    pub columns: u8,
    pub rows: u8,
    pub captions: bool,
    pub page_numbers: bool,
}

impl Default for PhotoContactSheetOptions {
    fn default() -> Self {
        Self {
            album: None,
            filter: None,
            photos: None,
            paper: PhotoContactSheetPaper::A4,
            landscape: false,
            columns: 3,
            rows: 4,
            captions: true,
            page_numbers: false,
        }
    }
}

#[derive(Serialize)]
struct ContactPicture {
    id: String,
    bounds: [f64; 4],
    #[serde(skip_serializing_if = "Option::is_none")]
    caption: Option<String>,
    #[serde(skip)]
    caption_box: [f64; 3],
}

#[derive(Serialize)]
struct ContactPage {
    number: usize,
    pictures: Vec<ContactPicture>,
}

/// Paged print geometry in points, with a fixed raster resolution shared by PNG and PDF.
#[derive(Serialize)]
pub struct PhotoContactSheetPlan {
    pub width: f64,
    pub height: f64,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub dpi: u16,
    pub photos: usize,
    pages: Vec<ContactPage>,
}

struct Prepared<'a> {
    plan: PhotoContactSheetPlan,
    photos: Vec<&'a Photo>,
    per_page: usize,
    page_numbers: bool,
}

impl Document {
    fn prepare_contact_sheet(
        &self,
        options: &PhotoContactSheetOptions,
    ) -> Result<Prepared<'_>, String> {
        if !(1..=8).contains(&options.columns) || !(1..=10).contains(&options.rows) {
            return Err("A contact sheet requires 1–8 columns and 1–10 rows".into());
        }
        let photos = self.photos_for_contact_sheet(
            options.album.as_deref(),
            options.filter.as_deref(),
            options.photos.as_deref(),
        )?;
        if photos.is_empty() {
            return Err("A contact sheet requires at least one selected photo".into());
        }
        let pixels: u64 = photos
            .iter()
            .enumerate()
            .filter(|(index, photo)| *index == 0 || photos[*index - 1].asset != photo.asset)
            .map(|(_, photo)| u64::from(photo.width) * u64::from(photo.height))
            .sum();
        if pixels > SOURCE_PIXEL_LIMIT {
            return Err("Selected photos exceed the 128 million source pixel limit. Export a smaller selection.".into());
        }

        let (w, h) = match options.paper {
            PhotoContactSheetPaper::Letter => (612.0, 792.0),
            PhotoContactSheetPaper::A4 => (595.28, 841.89),
        };
        let (width, height) = if options.landscape { (h, w) } else { (w, h) };
        let pixel_width = (width * f64::from(DPI) / 72.0).round() as u32;
        let pixel_height = (height * f64::from(DPI) / 72.0).round() as u32;
        let columns = usize::from(options.columns);
        let rows = usize::from(options.rows);
        let per_page = columns * rows;
        let cell_width = (width - 2.0 * MARGIN - ((columns - 1) as f64) * GUTTER) / columns as f64;
        let cell_height = (height - 2.0 * MARGIN - ((rows - 1) as f64) * GUTTER) / rows as f64;
        let image_height = cell_height
            - if options.captions {
                CAPTION_HEIGHT
            } else {
                0.0
            };
        let pages = photos
            .chunks(per_page)
            .enumerate()
            .map(|(index, page)| {
                let pictures = page
                    .iter()
                    .enumerate()
                    .map(|(slot, photo)| {
                        let x = MARGIN + (slot % columns) as f64 * (cell_width + GUTTER);
                        let y = MARGIN + (slot / columns) as f64 * (cell_height + GUTTER);
                        let scale = (cell_width / f64::from(photo.width))
                            .min(image_height / f64::from(photo.height));
                        let width = f64::from(photo.width) * scale;
                        let height = f64::from(photo.height) * scale;
                        ContactPicture {
                            id: photo.id.clone(),
                            bounds: [
                                x + (cell_width - width) * 0.5,
                                y + (image_height - height) * 0.5,
                                width,
                                height,
                            ],
                            caption: options.captions.then(|| {
                                photo
                                    .name
                                    .rsplit(['/', '\\'])
                                    .next()
                                    .unwrap_or(&photo.name)
                                    .to_owned()
                            }),
                            caption_box: [x, y + image_height + 9.0, cell_width],
                        }
                    })
                    .collect();
                ContactPage {
                    number: index + 1,
                    pictures,
                }
            })
            .collect();
        Ok(Prepared {
            plan: PhotoContactSheetPlan {
                width,
                height,
                pixel_width,
                pixel_height,
                dpi: DPI,
                photos: photos.len(),
                pages,
            },
            photos,
            per_page,
            page_numbers: options.page_numbers,
        })
    }

    /// Plans a contact sheet without reading or encoding any raster pixels.
    pub fn plan_photo_contact_sheet(
        &self,
        options: &PhotoContactSheetOptions,
    ) -> Result<PhotoContactSheetPlan, String> {
        Ok(self.prepare_contact_sheet(options)?.plan)
    }

    /// Renders one numbered page as an opaque PNG with the same pixels used in the PDF.
    pub fn render_photo_contact_sheet(
        &self,
        options: &PhotoContactSheetOptions,
        page: usize,
    ) -> Result<Vec<u8>, String> {
        let prepared = self.prepare_contact_sheet(options)?;
        let mut painter = Painter::new(self, options.captions || options.page_numbers)?;
        let pixmap = painter.page(&prepared, page, &|| false)?;
        encode_png(pixmap.width(), pixmap.height(), pixmap.take())
    }

    /// Exports every planned page as a separate printable page in one PDF.
    pub fn export_photo_contact_sheet(
        &self,
        options: &PhotoContactSheetOptions,
    ) -> Result<Vec<u8>, String> {
        self.export_photo_contact_sheet_cancellable(options, || false)
    }

    /// Exports a contact sheet, checking for cancellation between photos.
    pub fn export_photo_contact_sheet_cancellable(
        &self,
        options: &PhotoContactSheetOptions,
        cancelled: impl Fn() -> bool,
    ) -> Result<Vec<u8>, String> {
        let prepared = self.prepare_contact_sheet(options)?;
        let plan = &prepared.plan;
        let mut painter = Painter::new(self, options.captions || options.page_numbers)?;
        write_photo_pages_pdf(
            plan.width,
            plan.height,
            plan.pages.len(),
            "Photo contact sheet PDF",
            |page| painter.page(&prepared, page, &cancelled),
        )
    }
}

pub(super) fn write_photo_pages_pdf(
    width: f64,
    height: f64,
    page_count: usize,
    label: &'static str,
    mut render: impl FnMut(usize) -> Result<Pixmap, String>,
) -> Result<Vec<u8>, String> {
    let mut output = File::new(PDF_MAX_BYTES as u64, label).map_err(pdf_error)?;
    let catalog = output.reserve();
    let pages = output.reserve();
    let mut children = String::new();
    for page in 1..=page_count {
        let pixmap = render(page)?;
        let image = output.reserve();
        let content = output.reserve();
        let page = output.reserve();
        let (w, h) = (pixmap.width(), pixmap.height());
        let compressed = compress_page(&pixmap).map_err(pdf_error)?;
        output.named_stream(image, format_args!(
                " /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /DecodeParms << /Predictor 15 /Colors 3 /Columns {w} /BitsPerComponent 8 >>"
            ), &compressed).map_err(pdf_error)?;
        output
            .stream(
                content,
                format!("q {width:.2} 0 0 {height:.2} 0 0 cm /Sheet Do Q\n").as_bytes(),
            )
            .map_err(pdf_error)?;
        output.object(page, format_args!(
                "<< /Type /Page /Parent {pages} 0 R /MediaBox [0 0 {width:.2} {height:.2}] /Resources << /XObject << /Sheet {image} 0 R >> >> /Contents {content} 0 R >>"
            )).map_err(pdf_error)?;
        write!(children, " {page} 0 R").unwrap();
    }
    output
        .object(
            pages,
            format_args!(
                "<< /Type /Pages /Count {} /Kids [{children} ] >>",
                page_count
            ),
        )
        .map_err(pdf_error)?;
    output
        .object(
            catalog,
            format_args!("<< /Type /Catalog /Pages {pages} 0 R >>"),
        )
        .map_err(pdf_error)?;
    output.finish(catalog).map_err(pdf_error)
}

fn pdf_error(error: std::io::Error) -> String {
    error.to_string()
}

pub(super) struct Painter<'a> {
    document: &'a Document,
    last: Option<(&'a str, Pixmap)>,
    typeface: Option<Typeface>,
}

impl<'a> Painter<'a> {
    pub(super) fn new(document: &'a Document, text: bool) -> Result<Self, String> {
        Ok(Self {
            document,
            last: None,
            typeface: text.then(|| Typeface::new(false)).transpose()?,
        })
    }

    fn page(
        &mut self,
        prepared: &Prepared<'a>,
        number: usize,
        cancelled: &impl Fn() -> bool,
    ) -> Result<Pixmap, String> {
        let index = number
            .checked_sub(1)
            .filter(|index| *index < prepared.plan.pages.len())
            .ok_or_else(|| {
                format!(
                    "Contact sheet page must be between 1 and {}",
                    prepared.plan.pages.len()
                )
            })?;
        let page = &prepared.plan.pages[index];
        let plan = &prepared.plan;
        let mut surface = Pixmap::new(plan.pixel_width, plan.pixel_height)
            .ok_or("Cannot allocate contact sheet page")?;
        surface.fill(Color::WHITE);
        let transform = Transform::from_scale(
            plan.pixel_width as f32 / plan.width as f32,
            plan.pixel_height as f32 / plan.height as f32,
        );
        let mut geometry = 500_000;
        let photos = &prepared.photos[index * prepared.per_page..];
        for (&photo, picture) in photos.iter().zip(&page.pictures) {
            if cancelled() {
                return Err("Contact sheet export was cancelled".into());
            }
            self.draw_photo(&mut surface, photo, picture.bounds, transform, None)?;
            if let Some(text) = &picture.caption {
                self.paint_text(
                    &mut surface,
                    text,
                    picture.caption_box,
                    transform,
                    &mut geometry,
                )?;
            }
        }
        if prepared.page_numbers {
            self.paint_text(
                &mut surface,
                &format!("{} / {}", page.number, plan.pages.len()),
                [MARGIN, plan.height - 15.0, plan.width - 2.0 * MARGIN],
                transform,
                &mut geometry,
            )?;
        }
        Ok(surface)
    }

    pub(super) fn draw_photo(
        &mut self,
        surface: &mut Pixmap,
        photo: &'a Photo,
        bounds: [f64; 4],
        transform: Transform,
        mask: Option<&Mask>,
    ) -> Result<(), String> {
        let paint = PixmapPaint {
            quality: FilterQuality::Bicubic,
            ..PixmapPaint::default()
        };
        if self
            .last
            .as_ref()
            .is_none_or(|(digest, _)| *digest != photo.asset)
        {
            self.last = None;
            let data = self
                .document
                .asset_png(&photo.asset)
                .ok_or("Missing committed photo pixels")?;
            let pixmap = Pixmap::decode_png(data)
                .map_err(|error| format!("Cannot decode photo {}: {error}", photo.id))?;
            self.last = Some((&photo.asset, pixmap));
        }
        let (_, pixmap) = self.last.as_ref().expect("loaded committed photo");
        let [x, y, width, height] = bounds.map(|point| point as f32);
        let position = Transform::from_row(
            width / pixmap.width() as f32,
            0.0,
            0.0,
            height / pixmap.height() as f32,
            x,
            y,
        );
        surface.draw_pixmap(
            0,
            0,
            pixmap.as_ref(),
            &paint,
            position.post_concat(transform),
            mask,
        );
        Ok(())
    }

    fn paint_text(
        &mut self,
        surface: &mut Pixmap,
        text: &str,
        [x, baseline, width]: [f64; 3],
        transform: Transform,
        geometry: &mut usize,
    ) -> Result<(), String> {
        let face = self
            .typeface
            .as_mut()
            .expect("captions use bundled typeface");
        let (span, path) =
            face.ellipsized_run(text, CAPTION_SIZE, (width - 2.0) as f32, geometry)?;
        if let Some(path) = path {
            let position = Transform::from_translate(
                (x + (width - f64::from(span)) * 0.5) as f32,
                baseline as f32,
            );
            let mut paint = Paint {
                anti_alias: true,
                ..Paint::default()
            };
            paint.set_color_rgba8(37, 41, 49, 255);
            surface.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                position.post_concat(transform),
                None,
            );
        }
        Ok(())
    }
}

fn compress_page(page: &Pixmap) -> std::io::Result<Vec<u8>> {
    let mut encoder = ZlibEncoder::new(
        crate::bounded_output::LimitedOutput::new(MAX_FILE_BYTES, "contact sheet page"),
        Compression::fast(),
    );
    let width = page.width() as usize;
    let mut previous = vec![0; width * 3];
    let mut row = vec![2; width * 3 + 1];
    for source in page.data().chunks_exact(width * 4) {
        for ((filtered, previous), pixel) in row[1..]
            .chunks_exact_mut(3)
            .zip(previous.chunks_exact_mut(3))
            .zip(source.chunks_exact(4))
        {
            for channel in 0..3 {
                filtered[channel] = pixel[channel].wrapping_sub(previous[channel]);
                previous[channel] = pixel[channel];
            }
        }
        encoder.write_all(&row)?;
    }
    Ok(encoder.finish()?.bytes)
}
