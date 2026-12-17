use std::{fmt::Write as _, io::Write as _, sync::Arc};

use flate2::{Compression, write::ZlibEncoder};
use moxcms::{ColorProfile, Layout, RenderingIntent, Transform8BitExecutor, TransformOptions};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::{
    Document, PDF_MAX_BYTES,
    pdf_file::File,
    png_render::{PNG_MAX_PIXELS, PngPlan},
};

use super::{CSS_PX_PER_MM, Publication, PublicationOverset, scene::PublicationScene};

pub const PRESS_PROFILE_MAX_BYTES: usize = 4 * 1024 * 1024;
const PT_PER_MM: f64 = 72.0 / 25.4;
const MAX_WORK: u64 = 120_000_000;
const MARK_GUTTER: f64 = 24.0;
const DATE: &str = "2000-01-01T00:00:00Z";

#[derive(Clone, Debug)]
pub struct PublicationPressOptions {
    pub title: String,
    pub condition: String,
    pub bleed_mm: [f64; 4],
    pub scale: u32,
    pub crop_marks: bool,
    pub bleed_marks: bool,
    pub allow_overset: bool,
}

impl Default for PublicationPressOptions {
    fn default() -> Self {
        Self {
            title: "Publication".into(),
            condition: String::new(),
            bleed_mm: [0.0; 4],
            scale: 3,
            crop_marks: false,
            bleed_marks: false,
            allow_overset: false,
        }
    }
}

impl PublicationPressOptions {
    /// Parses a uniform bleed or four sides in top, right, bottom, left order.
    pub fn parse_bleed(input: &str) -> Result<[f64; 4], String> {
        let values = input
            .split(',')
            .map(|part| part.trim().parse::<f64>())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| "bleed must be a number or four comma-separated millimeter values")?;
        match values.as_slice() {
            [value] => Ok([*value; 4]),
            [top, right, bottom, left] => Ok([*top, *right, *bottom, *left]),
            _ => Err("bleed must be uniform or in top, right, bottom, left order".into()),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct PublicationPressReport {
    pub pages: usize,
    pub trim_box_pt: [f64; 4],
    pub bleed_box_pt: [f64; 4],
    pub media_box_pt: [f64; 4],
    pub dpi: u32,
    pub output_condition: String,
    pub profile_sha256: String,
    pub output_color: &'static str,
    pub rendering_intent: &'static str,
    pub crop_marks: bool,
    pub bleed_marks: bool,
    pub overset: PublicationOverset,
    pub requires_overset_consent: bool,
    pub max_ink_percent: Option<f64>,
    pub unverified: [&'static str; 3],
}

struct Plan<'a> {
    layout: &'a Publication,
    scene: PublicationScene<'a>,
    convert: Arc<Transform8BitExecutor>,
    report: PublicationPressReport,
}

impl Document {
    /// Checks press geometry, overset and whether the supplied ICC profile can convert the artwork.
    pub fn publication_press_report(
        &self,
        options: &PublicationPressOptions,
        profile: &[u8],
    ) -> Result<PublicationPressReport, String> {
        Ok(Plan::new(self, options, profile)?.report)
    }

    /// Writes a CMYK PDF/X-4 press file using the caller's embedded printer profile.
    pub fn export_publication_press(
        &self,
        options: &PublicationPressOptions,
        profile: &[u8],
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<(Vec<u8>, PublicationPressReport), String> {
        let mut plan = Plan::new(self, options, profile)?;
        if plan.report.requires_overset_consent && !options.allow_overset {
            return Err("publication has overset content. Fit it or explicitly allow the press file to omit it.".into());
        }
        let (pdf, peak) = write_press(&plan, options, profile, &mut cancelled)?;
        plan.report.max_ink_percent = Some(f64::from(peak) / 2.55);
        Ok((pdf, plan.report))
    }
}

impl<'a> Plan<'a> {
    fn new(
        document: &'a Document,
        options: &PublicationPressOptions,
        profile: &[u8],
    ) -> Result<Self, String> {
        if !(1..=3).contains(&options.scale) {
            return Err("press scale must be 1, 2 or 3".into());
        }
        if options
            .bleed_mm
            .iter()
            .any(|value| !(0.0..=20.0).contains(value))
        {
            return Err("bleed must be from 0 to 20 mm on each side".into());
        }
        if options.bleed_marks && options.bleed_mm.iter().all(|side| *side == 0.0) {
            return Err("bleed marks require a nonzero bleed".into());
        }
        if options.title.trim().is_empty()
            || !valid_text(&options.title)
            || !valid_text(&options.condition)
        {
            return Err("enter a title and use plain text of at most 512 bytes for the title and output condition".into());
        }
        let layout = document
            .publication
            .as_ref()
            .ok_or("project has no publication")?;
        let scene = PublicationScene::new(document, layout)?;
        let overset = scene.story_flow(layout)?.overset();
        let convert = printer_transform(profile)?;
        let hash = format!("{:x}", Sha256::digest(profile));
        let output_condition = if options.condition.trim().is_empty() {
            format!("Liris CMYK {}", &hash[..16])
        } else {
            options.condition.clone()
        };
        let [top, right, bottom, left] = options.bleed_mm.map(|value| value * PT_PER_MM);
        let [width, height] = [layout.width_mm * PT_PER_MM, layout.height_mm * PT_PER_MM];
        let gutter = if options.crop_marks || options.bleed_marks {
            MARK_GUTTER
        } else {
            0.0
        };
        let artwork_width = left + width + right;
        let artwork_height = bottom + height + top;
        let area = (artwork_width * f64::from(options.scale) * 4.0 / 3.0).round()
            * (artwork_height * f64::from(options.scale) * 4.0 / 3.0).round();
        if area > PNG_MAX_PIXELS as f64 || area * layout.pages.len() as f64 > MAX_WORK as f64 {
            return Err(
                "press file exceeds the page or publication pixel budget. Use a lower resolution."
                    .into(),
            );
        }
        let report = PublicationPressReport {
            pages: layout.pages.len(),
            trim_box_pt: [
                left + gutter,
                bottom + gutter,
                left + gutter + width,
                bottom + gutter + height,
            ],
            bleed_box_pt: [
                gutter,
                gutter,
                gutter + artwork_width,
                gutter + artwork_height,
            ],
            media_box_pt: [
                0.0,
                0.0,
                artwork_width + 2.0 * gutter,
                artwork_height + 2.0 * gutter,
            ],
            dpi: 96 * options.scale,
            output_condition,
            profile_sha256: hash,
            output_color: "CMYK",
            rendering_intent: "relative-colorimetric",
            crop_marks: options.crop_marks,
            bleed_marks: options.bleed_marks,
            overset,
            requires_overset_consent: overset.any(),
            max_ink_percent: None,
            unverified: [
                "Full PDF/X-4 conformance",
                "Printer stock and ink compatibility",
                "Spot ink and overprint behavior",
            ],
        };
        Ok(Self {
            layout,
            scene,
            convert,
            report,
        })
    }
}

fn valid_text(value: &str) -> bool {
    value.len() <= 512
        && !value
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}'))
}

fn printer_transform(bytes: &[u8]) -> Result<Arc<Transform8BitExecutor>, String> {
    if !(132..=PRESS_PROFILE_MAX_BYTES).contains(&bytes.len())
        || bytes.get(36..40) != Some(b"acsp")
        || bytes.get(12..16) != Some(b"prtr")
        || bytes.get(16..20) != Some(b"CMYK")
        || !matches!(bytes[8], 2 | 4)
        || u32::from_be_bytes(bytes[..4].try_into().expect("profile length")) as usize
            != bytes.len()
    {
        return Err("choose a complete ICC v2 or v4 CMYK printer profile of at most 4 MiB".into());
    }
    let target = ColorProfile::new_from_slice(bytes)
        .map_err(|error| format!("could not decode CMYK printer profile: {error}"))?;
    let source = ColorProfile::new_srgb();
    source
        .create_transform_8bit(
            Layout::Rgba,
            &target,
            Layout::Rgba,
            TransformOptions {
                rendering_intent: RenderingIntent::RelativeColorimetric,
                ..Default::default()
            },
        )
        .map_err(|error| format!("CMYK printer profile cannot convert sRGB artwork: {error}"))
}

fn write_press(
    plan: &Plan<'_>,
    options: &PublicationPressOptions,
    profile: &[u8],
    cancelled: &mut impl FnMut() -> bool,
) -> Result<(Vec<u8>, u16), String> {
    let mut pdf = File::with_version(PDF_MAX_BYTES as u64, "publication press PDF", "1.6")
        .map_err(write_error)?;
    let root = pdf.reserve();
    let tree = pdf.reserve();
    let profile_id = pdf.reserve();
    let intent = pdf.reserve();
    let info = pdf.reserve();
    let metadata = pdf.reserve();
    pdf.named_stream(profile_id, " /N 4 /Alternate /DeviceCMYK", profile)
        .map_err(write_error)?;
    let condition = pdf_text(&plan.report.output_condition);
    pdf.object(intent, format_args!("<< /Type /OutputIntent /S /GTS_PDFX /OutputConditionIdentifier {condition} /Info {condition} /DestOutputProfile {profile_id} 0 R >>"))
        .map_err(write_error)?;
    let title = pdf_text(&options.title);
    pdf.object(info, format_args!("<< /Title {title} /Creator (Liris Studio) /Producer (Liris Studio) /CreationDate (D:20000101000000Z) /ModDate (D:20000101000000Z) /Trapped /False /GTS_PDFXVersion (PDF/X-4) >>"))
        .map_err(write_error)?;
    pdf.named_stream(
        metadata,
        " /Type /Metadata /Subtype /XML",
        xmp(&options.title).as_bytes(),
    )
    .map_err(write_error)?;
    let mut page_ids = Vec::new();
    let mut work = 0;
    let mut peak = 0;
    for page in &plan.layout.pages {
        check_cancelled(cancelled)?;
        let mut projected = plan.scene.projected(plan.layout, &page.id, false)?;
        extend_bleed(&mut projected, options.bleed_mm);
        let png = PngPlan::new(&projected, None, options.scale, Some("#ffffff"))?;
        work += png.pixels + png.source_pixels;
        if work > MAX_WORK {
            return Err("press file exceeds the total raster work budget".into());
        }
        let rgba = png.render_pixels(&projected, None)?;
        let mut cmyk = vec![0_u8; rgba.len()];
        plan.convert
            .transform(&rgba, &mut cmyk)
            .map_err(|error| format!("cannot convert page to CMYK: {error}"))?;
        drop(rgba);
        for pixel in cmyk.chunks_exact(4) {
            peak = peak.max(pixel.iter().map(|amount| u16::from(*amount)).sum());
        }
        let mut compressed = ZlibEncoder::new(Vec::new(), Compression::default());
        compressed.write_all(&cmyk).map_err(write_error)?;
        let compressed = compressed.finish().map_err(write_error)?;
        let id = pdf.reserve();
        let image = pdf.reserve();
        let content = pdf.reserve();
        pdf.named_stream(
            image,
            format_args!(" /Type /XObject /Subtype /Image /Width {} /Height {} /BitsPerComponent 8 /ColorSpace /DeviceCMYK /Filter /FlateDecode", png.width, png.height),
            &compressed,
        ).map_err(write_error)?;
        let [x, y, right, top] = plan.report.bleed_box_pt;
        let (width, height) = (right - x, top - y);
        let mut commands = format!("q {width:.8} 0 0 {height:.8} {x:.8} {y:.8} cm /Art Do Q\n");
        append_marks(&mut commands, options, &plan.report);
        pdf.stream(content, commands.as_bytes())
            .map_err(write_error)?;
        let media = pdf_box(plan.report.media_box_pt);
        let trim = pdf_box(plan.report.trim_box_pt);
        let bleed = pdf_box(plan.report.bleed_box_pt);
        pdf.object(id, format_args!("<< /Type /Page /Parent {tree} 0 R /MediaBox {media} /TrimBox {trim} /BleedBox {bleed} /Resources << /XObject << /Art {image} 0 R >> >> /Contents {content} 0 R >>"))
            .map_err(write_error)?;
        page_ids.push(format!("{id} 0 R"));
    }
    check_cancelled(cancelled)?;
    pdf.object(
        tree,
        format_args!(
            "<< /Type /Pages /Count {} /Kids [{}] >>",
            page_ids.len(),
            page_ids.join(" ")
        ),
    )
    .map_err(write_error)?;
    pdf.object(root, format_args!("<< /Type /Catalog /Pages {tree} 0 R /Metadata {metadata} 0 R /OutputIntents [{intent} 0 R] >>")).map_err(write_error)?;
    Ok((
        pdf.finish_with_info(root, Some(info))
            .map_err(write_error)?,
        peak,
    ))
}

fn extend_bleed(document: &mut Document, bleed: [f64; 4]) {
    let [top, right, bottom, left] = bleed.map(|value| value * CSS_PX_PER_MM);
    let board = &mut document
        .artboards
        .as_mut()
        .expect("projected page has an artboard")[0];
    board.x -= left;
    board.y -= top;
    board.width += left + right;
    board.height += top + bottom;
}

fn append_marks(
    out: &mut String,
    options: &PublicationPressOptions,
    report: &PublicationPressReport,
) {
    if !options.crop_marks && !options.bleed_marks {
        return;
    }
    out.push_str("q 0 0 0 1 K 0.25 w\n");
    if options.crop_marks {
        marks(out, report.trim_box_pt, report.bleed_box_pt, 0.0);
    }
    if options.bleed_marks {
        out.push_str("[2 2] 0 d\n");
        marks(out, report.bleed_box_pt, report.bleed_box_pt, 2.0);
    }
    out.push_str("Q\n");
}

fn marks(
    out: &mut String,
    [left, bottom, right, top]: [f64; 4],
    [bleed_l, bleed_b, bleed_r, bleed_t]: [f64; 4],
    inset: f64,
) {
    for y in [bottom, top] {
        let _ = writeln!(
            out,
            "{:.6} {y:.6} m {:.6} {y:.6} l S",
            bleed_l - 22.0 + inset,
            bleed_l - 6.0 - inset
        );
        let _ = writeln!(
            out,
            "{:.6} {y:.6} m {:.6} {y:.6} l S",
            bleed_r + 6.0 + inset,
            bleed_r + 22.0 - inset
        );
    }
    for x in [left, right] {
        let _ = writeln!(
            out,
            "{x:.6} {:.6} m {x:.6} {:.6} l S",
            bleed_b - 22.0 + inset,
            bleed_b - 6.0 - inset
        );
        let _ = writeln!(
            out,
            "{x:.6} {:.6} m {x:.6} {:.6} l S",
            bleed_t + 6.0 + inset,
            bleed_t + 22.0 - inset
        );
    }
}

fn pdf_box([left, bottom, right, top]: [f64; 4]) -> String {
    format!("[{left:.8} {bottom:.8} {right:.8} {top:.8}]")
}

fn pdf_text(value: &str) -> String {
    let mut out = String::from("<FEFF");
    for unit in value.encode_utf16() {
        let _ = write!(out, "{unit:04X}");
    }
    out.push('>');
    out
}

fn xmp(title: &str) -> String {
    let title = title
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let bom = '\u{feff}';
    format!(
        r#"<?xpacket begin="{bom}" id="W5M0MpCehiHzreSzNTczkc9d"?><x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:xmpMM="http://ns.adobe.com/xap/1.0/mm/" xmlns:pdf="http://ns.adobe.com/pdf/1.3/" xmlns:pdfxid="http://www.npes.org/pdfx/ns/id/"><dc:title><rdf:Alt><rdf:li xml:lang="x-default">{title}</rdf:li></rdf:Alt></dc:title><xmp:CreatorTool>Liris Studio</xmp:CreatorTool><xmp:CreateDate>{DATE}</xmp:CreateDate><xmp:ModifyDate>{DATE}</xmp:ModifyDate><xmp:MetadataDate>{DATE}</xmp:MetadataDate><xmpMM:VersionID>1</xmpMM:VersionID><pdf:Producer>Liris Studio</pdf:Producer><pdf:Trapped>False</pdf:Trapped><pdfxid:GTS_PDFXVersion>PDF/X-4</pdfxid:GTS_PDFXVersion></rdf:Description></rdf:RDF></x:xmpmeta><?xpacket end="w"?>"#
    )
}

fn check_cancelled(cancelled: &mut impl FnMut() -> bool) -> Result<(), String> {
    if cancelled() {
        Err("publication press export cancelled".into())
    } else {
        Ok(())
    }
}

fn write_error(error: std::io::Error) -> String {
    format!("cannot write publication press PDF: {error}")
}
