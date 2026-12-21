use std::io::Write;

use crate::{Document, PDF_MAX_BYTES, bounded_output::LimitedOutput, png_render::PngPlan};

use super::{Page, scene::PublicationScene};

// Use the same bounded PDF object and xref writer as slide exports.
use crate::pdf_file as file;

pub(super) const POINTS_PER_MM: f64 = 72.0 / 25.4;
const MAX_PROOF_PIXELS: u64 = 120_000_000;
pub(super) const MAX_PROOF_SCALE: u32 = 3;

#[derive(Clone, Copy, Debug)]
pub struct PublicationProofOptions {
    pub spreads: bool,
    pub scale: u32,
    pub allow_overset: bool,
}

impl Default for PublicationProofOptions {
    fn default() -> Self {
        Self {
            spreads: false,
            scale: 2,
            allow_overset: false,
        }
    }
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct PublicationProof {
    pub pages: usize,
    pub sheets: usize,
    pub width_mm: f64,
    pub height_mm: f64,
    pub scale: u32,
    pub overset_stories: usize,
    pub overset_characters: usize,
    pub overset_table_rows: usize,
    pub overset_table_cells: usize,
}

impl Document {
    /// Exports a lossless RGB proof with exact trim sizes in physical PDF points.
    pub fn publication_proof(
        &self,
        options: PublicationProofOptions,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<(Vec<u8>, PublicationProof), String> {
        let layout = self
            .publication
            .as_ref()
            .ok_or("project has no publication")?;
        if !(1..=MAX_PROOF_SCALE).contains(&options.scale) {
            return Err(format!(
                "publication PDF scale must be from 1 to {MAX_PROOF_SCALE}"
            ));
        }
        let scene = PublicationScene::new(self, layout)?;
        let overset = scene.story_flow(layout)?.overset();
        if overset.any() && !options.allow_overset {
            return Err(format!(
                "publication has {} overset characters, {} unplaced table rows, and {} overset table cells in {} stories; fit the content or explicitly allow overset in the proof",
                overset.characters, overset.table_rows, overset.table_cells, overset.stories
            ));
        }
        let sheets: Vec<&[Page]> = if options.spreads {
            layout.spreads()
        } else {
            layout.pages.chunks(1).collect()
        };
        let summary = PublicationProof {
            pages: layout.pages.len(),
            sheets: sheets.len(),
            width_mm: layout.width_mm,
            height_mm: layout.height_mm,
            scale: options.scale,
            overset_stories: overset.stories,
            overset_characters: overset.characters,
            overset_table_rows: overset.table_rows,
            overset_table_cells: overset.table_cells,
        };
        let width = layout.width_mm * POINTS_PER_MM;
        let page_labels = if layout.sections.is_empty() {
            String::new()
        } else {
            let mut labels = String::new();
            for (pdf_index, pages) in sheets.iter().enumerate() {
                let label = pages
                    .iter()
                    .map(|page| {
                        let index = layout.page_index(&page.id).expect("saved page");
                        layout.logical_label(index)
                    })
                    .collect::<Vec<_>>()
                    .join(" / ");
                let encoded = label
                    .bytes()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>();
                labels.push_str(&format!(" {pdf_index} << /P <{encoded}> >>"));
            }
            format!(" /PageLabels << /Nums [{labels} ] >>")
        };
        let sheets = sheets.into_iter().map(|pages| ProofSheet {
            width: pages.len() as f64 * width,
            pages: pages
                .iter()
                .enumerate()
                .map(|(index, page)| (index as f64 * width, page.id.as_str()))
                .collect(),
        });
        let bytes = render_sheets(
            &scene,
            layout,
            options.scale,
            sheets,
            &page_labels,
            &mut cancelled,
        )?;
        Ok((bytes, summary))
    }
}

pub(super) struct ProofSheet<'a> {
    pub(super) width: f64,
    pub(super) pages: Vec<(f64, &'a str)>,
}

pub(super) fn render_sheets<'a>(
    scene: &PublicationScene<'_>,
    layout: &super::Publication,
    scale: u32,
    sheets: impl IntoIterator<Item = ProofSheet<'a>>,
    page_labels: &str,
    mut cancelled: impl FnMut() -> bool,
) -> Result<Vec<u8>, String> {
    let mut pdf = file::File::new(PDF_MAX_BYTES as u64, "publication PDF")
        .map_err(|error| error.to_string())?;
    let catalog = pdf.reserve();
    let tree = pdf.reserve();
    let mut page_ids = Vec::new();
    let mut work = 0;
    let width = layout.width_mm * POINTS_PER_MM;
    let height = layout.height_mm * POINTS_PER_MM;
    for sheet in sheets {
        if cancelled() {
            return Err("publication PDF export cancelled".into());
        }
        let page_id = pdf.reserve();
        let content = pdf.reserve();
        let mut stream = LimitedOutput::new(PDF_MAX_BYTES as u64, "publication PDF page");
        for (x, page) in sheet.pages {
            if cancelled() {
                return Err("publication PDF export cancelled".into());
            }
            let document = scene.projected(layout, page, false)?;
            write_page_image(&mut stream, &document, scale, x, width, height, &mut work)?;
        }
        let sheet_width = sheet.width;
        pdf.object(page_id,format_args!("<< /Type /Page /Parent {tree} 0 R /MediaBox [0 0 {sheet_width:.8} {height:.8}] /Resources << >> /Contents {content} 0 R >>")).map_err(|error| error.to_string())?;
        pdf.stream(content, &stream.bytes)
            .map_err(|error| error.to_string())?;
        page_ids.push(format!("{page_id} 0 R"));
    }
    pdf.object(
        tree,
        format_args!(
            "<< /Type /Pages /Count {} /Kids [{}] >>",
            page_ids.len(),
            page_ids.join(" ")
        ),
    )
    .map_err(|error| error.to_string())?;
    pdf.object(
        catalog,
        format_args!("<< /Type /Catalog /Pages {tree} 0 R{page_labels} >>"),
    )
    .map_err(|error| error.to_string())?;
    if cancelled() {
        return Err("publication PDF export cancelled".into());
    }
    pdf.finish(catalog).map_err(|error| error.to_string())
}

fn write_page_image(
    stream: &mut LimitedOutput,
    document: &Document,
    scale: u32,
    x: f64,
    width: f64,
    height: f64,
    work: &mut u64,
) -> Result<(), String> {
    let plan = PngPlan::new(document, None, scale, Some("#ffffff"))?;
    *work += plan.pixels + plan.source_pixels;
    if *work > MAX_PROOF_PIXELS {
        return Err("publication proof exceeds the total rendered pixel limit".into());
    }
    let mut pixels = plan.render_pixels(document, None)?;
    for index in 0..pixels.len() / 4 {
        pixels.copy_within(index * 4..index * 4 + 3, index * 3);
    }
    pixels.truncate(pixels.len() * 3 / 4);
    let mut encoded = Vec::new();
    let mut encoder = png::Encoder::new(&mut encoded, plan.width, plan.height);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
    writer
        .write_image_data(&pixels)
        .map_err(|error| error.to_string())?;
    writer.finish().map_err(|error| error.to_string())?;
    drop(pixels);

    // ASCII hex makes the inline boundary unambiguous while PNG's filters
    // and zlib stream retain lossless RGB compression and small proofs.
    writeln!(stream, "q {width:.8} 0 0 {height:.8} {x:.8} 0 cm\nBI\n/W {} /H {} /CS /RGB /BPC 8\n/F [/ASCIIHexDecode /FlateDecode]\n/DP [null << /Predictor 15 /Colors 3 /Columns {} /BitsPerComponent 8 >>]\nID", plan.width, plan.height, plan.width)
        .map_err(|error| error.to_string())?;
    let mut cursor = 8;
    while cursor < encoded.len() {
        let length = u32::from_be_bytes(
            encoded[cursor..cursor + 4]
                .try_into()
                .expect("owned PNG chunk length"),
        ) as usize;
        if &encoded[cursor + 4..cursor + 8] == b"IDAT" {
            for row in encoded[cursor + 8..cursor + 8 + length].chunks(32) {
                let mut hex = [0_u8; 65];
                const DIGITS: &[u8; 16] = b"0123456789abcdef";
                for (index, byte) in row.iter().enumerate() {
                    hex[index * 2] = DIGITS[usize::from(byte >> 4)];
                    hex[index * 2 + 1] = DIGITS[usize::from(byte & 15)];
                }
                hex[row.len() * 2] = b'\n';
                stream
                    .write_all(&hex[..row.len() * 2 + 1])
                    .map_err(|error| error.to_string())?;
            }
        }
        cursor += 12 + length;
    }
    stream
        .write_all(b">\nEI\nQ\n")
        .map_err(|error| error.to_string())?;
    Ok(())
}
