use std::fmt::Write as _;

use crate::{Document, Layer, Shape, groups::Matrix};

use super::{Edition, MAX_BYTES, Text, check_cancelled, escape, page_png};

const EMU_PER_CSS_PIXEL: f64 = 9_525.0;

pub(super) fn editable_artwork(document: &Document) -> bool {
    document.groups.is_empty()
        && document
            .layers
            .iter()
            .filter(|layer| visible(layer))
            .all(native_layer)
}

fn visible(layer: &Layer) -> bool {
    layer.visible && !layer.guide && layer.opacity != 0.0
}

fn solid_color(value: &str) -> bool {
    value == "none"
        || value
            .strip_prefix('#')
            .is_some_and(|rgb| rgb.len() == 6 && rgb.bytes().all(|value| value.is_ascii_hexdigit()))
}

fn native_layer(layer: &Layer) -> bool {
    let [a, b, c, d, _, _] = layer.transform.unwrap_or(Matrix::IDENTITY).0;
    a == 1.0
        && d == 1.0
        && b == 0.0
        && c == 0.0
        && layer.opacity == 1.0
        && layer.blend.is_normal()
        && layer.keyframes.is_empty()
        && layer.span.is_none()
        && layer.instance.is_none()
        && layer.fill_token.is_none()
        && layer.stroke_token.is_none()
        && layer.pattern.is_none()
        && layer.gradient.is_none()
        && layer.effects.is_empty()
        && layer.stroke_style.is_default()
        && solid_color(&layer.fill)
        && solid_color(&layer.stroke)
        && (matches!(layer.kind, Shape::Rectangle | Shape::Ellipse)
            || layer
                .typography
                .as_ref()
                .is_some_and(|text| text.editable_presentation_text()))
}

pub(super) fn write(
    edition: &Edition<'_>,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<Vec<u8>, String> {
    let size = edition.size().map(|dimension| emu(dimension) as u32);
    let mut slides = Vec::new();
    let mut pictures = Vec::new();
    let mut work = 0;
    let mut remaining = MAX_BYTES;
    for (ordinal, page) in edition.pages() {
        check_cancelled(cancelled)?;
        let artwork = edition.scene.artwork(edition.layout, &page.id)?;
        let mut xml = open_slide(&page.name);
        let mut shape = 2;
        let mut media = None;
        if edition.report.rasterized_artwork_pages.contains(&ordinal) {
            let image = page_png(&artwork, &mut work, false)?;
            remaining = remaining
                .checked_sub(image.len())
                .ok_or("publication PowerPoint exceeds 32 MiB of artwork")?;
            pictures.push(image);
            media = Some(pictures.len());
            picture(&mut xml, shape, size);
            shape += 1;
        } else {
            for layer in artwork.layers.iter().filter(|layer| visible(layer)) {
                let [_, _, _, _, dx, dy] = layer.transform.unwrap_or(Matrix::IDENTITY).0;
                let bounds = [layer.x + dx, layer.y + dy, layer.width, layer.height];
                let name = layer.name.as_deref().unwrap_or(&layer.id);
                if let Some(text) = &layer.typography {
                    text_box(
                        &mut xml,
                        shape,
                        name,
                        Text {
                            text: &text.text,
                            bounds,
                            color: &layer.fill,
                            size: text.size,
                            family: &text.family,
                        },
                    );
                } else {
                    let kind = if matches!(layer.kind, Shape::Ellipse) {
                        "ellipse"
                    } else {
                        "rect"
                    };
                    vector(
                        &mut xml,
                        shape,
                        name,
                        bounds,
                        kind,
                        (&layer.fill, &layer.stroke, layer.stroke_width),
                    );
                }
                shape += 1;
            }
        }
        for (bounds, fill, border, width) in edition.flow.edition_cells(&page.id) {
            vector(
                &mut xml,
                shape,
                "Table cell",
                bounds,
                "rect",
                (fill, border, width),
            );
            shape += 1;
        }
        for text in edition.flow.edition_text(&page.id) {
            text_box(&mut xml, shape, "Publication text", text);
            shape += 1;
        }
        if let Some(number) = edition.layout.folio(ordinal - 1) {
            let page_number = number.to_string();
            let margin = page.margins.unwrap_or(edition.layout.margins);
            let [width, height] = edition.size();
            let x = match edition.layout.side(ordinal - 1) {
                crate::publication::Side::Left => {
                    (margin.outside * crate::publication::CSS_PX_PER_MM).max(6.0)
                }
                crate::publication::Side::Right => {
                    width
                        - (margin.outside * crate::publication::CSS_PX_PER_MM).max(6.0)
                        - 10.0 * page_number.len() as f64
                }
            };
            let y =
                height - (margin.bottom * crate::publication::CSS_PX_PER_MM / 2.0).max(14.4) - 6.0;
            text_box(
                &mut xml,
                shape,
                "Page number",
                Text {
                    text: &page_number,
                    bounds: [x, y, 10.0 * page_number.len() as f64, 16.0],
                    color: "#24292e",
                    size: 12.0,
                    family: "DejaVu Sans",
                },
            );
        }
        xml.push_str(
            "</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>",
        );
        remaining = remaining
            .checked_sub(xml.len())
            .ok_or("publication PowerPoint exceeds its 32 MiB part budget")?;
        slides.push((xml, media));
    }
    check_cancelled(cancelled)?;
    let data: Vec<_> = pictures.iter().map(Vec::as_slice).collect();
    Document::encode_publication_slides(
        &slides,
        &data,
        size,
        &edition.options.title,
        &edition.options.author,
    )
}

fn emu(css_pixels: f64) -> i64 {
    (css_pixels * EMU_PER_CSS_PIXEL).round() as i64
}

fn open_slide(name: &str) -> String {
    let name = escape(name);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld name="{name}"><p:bg><p:bgPr><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill><a:effectLst/></p:bgPr></p:bg><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>"#
    )
}

fn picture(out: &mut String, id: usize, [width, height]: [u32; 2]) {
    let _ = write!(
        out,
        r#"<p:pic><p:nvPicPr><p:cNvPr id="{id}" name="Page artwork"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId2"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{width}" cy="{height}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#
    );
}

fn shape(out: &mut String, id: usize, name: &str, bounds: [f64; 4], geometry: &str, text: bool) {
    let [x, y, w, h] = bounds.map(emu);
    let (w, h) = (w.max(1), h.max(1));
    let name = escape(name);
    let box_attribute = if text { r#" txBox="1""# } else { "" };
    let _ = write!(
        out,
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr{box_attribute}/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></a:xfrm><a:prstGeom prst="{geometry}"><a:avLst/></a:prstGeom>"#
    );
}

fn fill(out: &mut String, color: &str) {
    if let Some(rgb) = color.strip_prefix('#') {
        let _ = write!(
            out,
            r#"<a:solidFill><a:srgbClr val="{}"/></a:solidFill>"#,
            rgb.to_ascii_uppercase()
        );
    } else {
        out.push_str("<a:noFill/>");
    }
}

fn vector(
    out: &mut String,
    id: usize,
    name: &str,
    bounds: [f64; 4],
    geometry: &str,
    style: (&str, &str, f64),
) {
    shape(out, id, name, bounds, geometry, false);
    fill(out, style.0);
    let _ = write!(out, r#"<a:ln w="{}">"#, emu(style.2));
    fill(out, style.1);
    out.push_str("</a:ln></p:spPr></p:sp>");
}

fn text_box(out: &mut String, id: usize, name: &str, text: Text<'_>) {
    let mut bounds = text.bounds;
    bounds[2] += text.size * 0.4;
    bounds[3] = bounds[3].max(text.size * 1.25);
    shape(out, id, name, bounds, "rect", true);
    out.push_str(r#"<a:noFill/><a:ln><a:noFill/></a:ln></p:spPr><p:txBody><a:bodyPr lIns="0" tIns="0" rIns="0" bIns="0" wrap="none"><a:noAutofit/></a:bodyPr><a:lstStyle/>"#);
    let font = escape(text.family);
    let size = (text.size * 75.0).round().clamp(100.0, 400_000.0) as u32;
    for paragraph in text.text.split('\n') {
        let _ = write!(out, r#"<a:p><a:r><a:rPr sz="{size}">"#);
        fill(out, text.color);
        let _ = write!(
            out,
            r#"<a:latin typeface="{font}"/></a:rPr><a:t xml:space="preserve">{}</a:t></a:r></a:p>"#,
            escape(paragraph)
        );
    }
    out.push_str("</p:txBody></p:sp>");
}
