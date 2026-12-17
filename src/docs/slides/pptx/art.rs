use std::fmt::Write as _;

use super::{Palette, SlideLayout, open_xml};
use crate::docs::slides::{
    Slide,
    artwork::{Artwork, BOTTOM, COLUMN_GAP, SIDES, TEXT_GAP, TOP, WIDE},
    links::Link,
};

pub(super) const COLOR_MAP: &str = r#"<p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>"#;
pub(super) const COLOR_OVERRIDE: &str = "<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>";
const MAX_PART_XML_BYTES: usize = 2 * 1024 * 1024;
const RUN_OPEN: &str = "<a:p><a:r><a:t xml:space=\"preserve\">";
const RUN_CLOSE: &str = "</a:t></a:r></a:p>";
const EMPTY_LINE: &str = "<a:p/>";

#[derive(Clone, Copy)]
pub(super) struct BoxGeometry {
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) width: f64,
    pub(super) height: f64,
}

#[derive(Clone, Copy)]
pub(super) struct BoxStyle<'a> {
    pub(super) color: &'a str,
    pub(super) font: &'a str,
    pub(super) size: f64,
    pub(super) leading: u32,
    pub(super) bold: bool,
}

pub(super) struct Placeholder<'a> {
    pub(super) kind: &'a str,
    pub(super) index: u32,
    pub(super) name: &'a str,
    pub(super) value: &'a str,
    pub(super) geometry: BoxGeometry,
    pub(super) style: BoxStyle<'a>,
}

pub(super) fn slide(slide: &Slide, palette: &Palette) -> Result<String, String> {
    let mut xml = open_xml("sld", if slide.hidden { r#" show="0""# } else { "" });
    common(&mut xml, "", slide.layout, palette, slide, false)?;
    xml.push_str(COLOR_OVERRIDE);
    xml.push_str("</p:sld>");
    Ok(xml)
}

pub(super) fn layout(layout: SlideLayout, palette: &Palette) -> Result<String, String> {
    let mut xml = open_xml(
        "sldLayout",
        &format!(" type=\"{}\" preserve=\"1\"", layout.pptx_type()),
    );
    common(
        &mut xml,
        layout.pptx_name(),
        layout,
        palette,
        &Slide::default(),
        true,
    )?;
    xml.push_str(COLOR_OVERRIDE);
    xml.push_str("</p:sldLayout>");
    Ok(xml)
}

fn common(
    xml: &mut String,
    name: &str,
    layout: SlideLayout,
    palette: &Palette,
    slide: &Slide,
    for_layout: bool,
) -> Result<(), String> {
    let artwork = Artwork::new(layout, palette);
    xml.push_str("<p:cSld name=\"");
    escape(xml, name)?;
    xml.push_str("\">");
    background(xml, artwork.background);
    start_tree(xml);
    if artwork.blank {
        xml.push_str("</p:spTree></p:cSld>");
        return Ok(());
    }

    let title_style = BoxStyle {
        color: artwork.ink,
        font: "Georgia",
        size: artwork.title_size,
        leading: 104_000,
        bold: true,
    };
    let body_style = BoxStyle {
        color: artwork.body_ink,
        font: "Arial",
        size: artwork.body_size,
        leading: 135_000,
        bold: false,
    };
    let columns = artwork.columns;
    let body_width = artwork.body_width();

    let title_height = text_height(&slide.title, WIDE, title_style).max(title_style.size * 1.14);
    let body_height = text_height(&slide.body, body_width, body_style).max(if columns {
        text_height(&slide.secondary, body_width, body_style)
    } else {
        0.0
    });
    let draw_title = for_layout || !slide.title.is_empty();
    let draw_body = artwork.has_body
        && (for_layout || !slide.body.is_empty() || (columns && !slide.secondary.is_empty()));
    let gap = if draw_title && draw_body {
        TEXT_GAP
    } else {
        0.0
    };
    let title_height = if draw_title {
        title_height.min(if draw_body {
            (BOTTOM - TOP) * 0.52
        } else {
            BOTTOM - TOP
        })
    } else {
        0.0
    };
    let body_height = if draw_body {
        body_height.max(body_style.size * 1.4)
    } else {
        0.0
    };
    let total = title_height + gap + body_height;
    let top = if artwork.centered {
        ((540.0 - total) * 0.5).max(TOP)
    } else {
        TOP
    };
    if draw_title {
        slide_placeholder(
            xml,
            &Placeholder {
                kind: if matches!(layout, SlideLayout::Title) {
                    "ctrTitle"
                } else {
                    "title"
                },
                index: 0,
                name: "Title",
                value: &slide.title,
                geometry: BoxGeometry {
                    x: SIDES,
                    y: top,
                    width: WIDE,
                    height: title_height,
                },
                style: title_style,
            },
            "title",
            &slide.links,
        )?;
    }
    let y = top + title_height + gap;
    let height = (BOTTOM - y).max(1.0);
    for (column, name, value) in [
        (0, "Body", slide.body.as_str()),
        (1, "Right Column", slide.secondary.as_str()),
    ] {
        if draw_body && (column == 0 || columns) && (for_layout || !value.is_empty()) {
            slide_placeholder(
                xml,
                &Placeholder {
                    kind: if matches!(layout, SlideLayout::Title) {
                        "subTitle"
                    } else {
                        "body"
                    },
                    index: column + 1,
                    name,
                    value,
                    geometry: BoxGeometry {
                        x: SIDES + f64::from(column) * (body_width + COLUMN_GAP),
                        y,
                        width: body_width,
                        height,
                    },
                    style: body_style,
                },
                if column == 0 { "body" } else { "secondary" },
                &slide.links,
            )?;
        }
    }
    xml.push_str("</p:spTree></p:cSld>");
    Ok(())
}

fn text_height(text: &str, width: f64, style: BoxStyle<'_>) -> f64 {
    // Estimate line space for authored text. The editable XML textbox then allows shrink-to-fit.
    let capacity = (width / (style.size * 0.54)).floor().max(1.0) as usize;
    let count = text
        .lines()
        .map(|line| line.chars().count().max(1).div_ceil(capacity))
        .sum::<usize>();
    count as f64 * style.size * f64::from(style.leading) / 100_000.0
}

pub(super) fn background(xml: &mut String, color: &str) {
    let _ = write!(
        xml,
        "<p:bg><p:bgPr><a:solidFill><a:srgbClr val=\"{color}\"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>"
    );
}

pub(super) fn start_tree(xml: &mut String) {
    xml.push_str(r#"<p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>"#);
}

pub(super) fn placeholder(xml: &mut String, field: &Placeholder<'_>) -> Result<(), String> {
    slide_placeholder(xml, field, "", &[])
}

fn slide_placeholder(
    xml: &mut String,
    field: &Placeholder<'_>,
    key: &str,
    links: &[Link],
) -> Result<(), String> {
    let Placeholder {
        kind,
        index,
        name,
        value,
        geometry,
        style,
    } = *field;
    let id = index + 2;
    let _ = write!(
        xml,
        "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{name}\"/><p:cNvSpPr/><p:nvPr><p:ph type=\"{kind}\" idx=\"{index}\"/></p:nvPr></p:nvSpPr><p:spPr>"
    );
    text_box_content(xml, value, geometry, style, "", (key, links))
}

pub(super) fn text_box(
    xml: &mut String,
    id: usize,
    value: &str,
    geometry: BoxGeometry,
    style: BoxStyle<'_>,
) -> Result<(), String> {
    let _ = write!(
        xml,
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="Text"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr>"#
    );
    text_box_content(
        xml,
        value,
        geometry,
        style,
        r#" vertOverflow="clip" horzOverflow="clip""#,
        ("", &[]),
    )
}

fn text_box_content(
    xml: &mut String,
    value: &str,
    geometry: BoxGeometry,
    style: BoxStyle<'_>,
    overflow: &str,
    (field, links): (&str, &[Link]),
) -> Result<(), String> {
    let [x, y, width, height] = [geometry.x, geometry.y, geometry.width, geometry.height]
        .map(|coord| (coord * 12_700.0).round() as u32);
    let _ = write!(
        xml,
        "<a:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{width}\" cy=\"{height}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/><a:ln><a:noFill/></a:ln></p:spPr>"
    );
    let _ = write!(
        xml,
        r#"<p:txBody><a:bodyPr wrap="square" lIns="0" tIns="0" rIns="0" bIns="0" anchor="t"{overflow}><a:normAutofit/></a:bodyPr><a:lstStyle>"#
    );
    let size = (style.size * 100.0).round() as u32;
    let bold = u8::from(style.bold);
    let normalized = value.replace("\r\n", "\n").replace('\r', "\n");
    preflight_text(xml.len(), &normalized)?;
    let _ = write!(
        xml,
        "<a:lvl1pPr marL=\"0\" indent=\"0\" algn=\"l\"><a:lnSpc><a:spcPct val=\"{}\"/></a:lnSpc><a:spcBef><a:spcPts val=\"0\"/></a:spcBef><a:spcAft><a:spcPts val=\"0\"/></a:spcAft><a:buNone/>",
        style.leading
    );
    text_style(xml, "defRPr", style, size, bold);
    xml.push_str("</a:lvl1pPr></a:lstStyle>");
    if !links.is_empty() {
        super::links::paragraphs(xml, value, field, links)?;
        xml.push_str("</p:txBody></p:sp>");
        return Ok(());
    }
    for line in normalized.split('\n') {
        if line.is_empty() {
            xml.push_str(EMPTY_LINE);
        } else {
            xml.push_str(RUN_OPEN);
            escape(xml, line)?;
            xml.push_str(RUN_CLOSE);
        }
    }
    xml.push_str("</p:txBody></p:sp>");
    Ok(())
}

fn preflight_text(existing: usize, text: &str) -> Result<(), String> {
    // Reserve space for the surrounding paragraph styles and closing markup.
    let mut space = MAX_PART_XML_BYTES.saturating_sub(existing + 1024);
    for line in text.split('\n') {
        let escaped_bytes = line
            .chars()
            .map(|character| match character {
                '&' => 5,
                '<' | '>' => 4,
                '"' | '\'' => 6,
                _ => character.len_utf8(),
            })
            .sum::<usize>();
        let markup = if line.is_empty() {
            EMPTY_LINE.len()
        } else {
            RUN_OPEN.len() + RUN_CLOSE.len()
        };
        space = space
            .checked_sub(escaped_bytes + markup)
            .ok_or("PPTX slide or notes XML exceeds its per-part limit")?;
    }
    Ok(())
}

fn text_style(xml: &mut String, tag: &str, style: BoxStyle<'_>, size: u32, bold: u8) {
    let _ = write!(
        xml,
        "<a:{tag} lang=\"en-US\" sz=\"{size}\" b=\"{bold}\"><a:solidFill><a:srgbClr val=\"{}\"/></a:solidFill><a:latin typeface=\"{}\"/></a:{tag}>",
        style.color, style.font
    );
}

pub(super) fn escape(xml: &mut String, text: &str) -> Result<(), String> {
    for character in text.chars() {
        match character {
            '&' => xml.push_str("&amp;"),
            '<' => xml.push_str("&lt;"),
            '>' => xml.push_str("&gt;"),
            '"' => xml.push_str("&quot;"),
            '\'' => xml.push_str("&apos;"),
            '\u{fffe}' | '\u{ffff}' => {
                return Err("slide text contains a character unavailable in XML".into());
            }
            _ => xml.push(character),
        }
    }
    Ok(())
}
