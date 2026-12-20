use std::fmt::Write as _;

use super::art;
use crate::docs::slides::{Deck, Slide, footer};

pub(super) const URI: &str = "{C818F578-2F4D-443F-8955-9ED287EF2BDE}";
pub(super) const NAMESPACE: &str = "https://liris.studio/ns/slide-footer/1";

pub(super) fn metadata(xml: &mut String, policy: &footer::SlideFooter) -> Result<(), String> {
    if policy.is_default() {
        return Ok(());
    }
    let _ = write!(
        xml,
        r#"<p:extLst><p:ext uri="{URI}"><sf:footer xmlns:sf="{NAMESPACE}" numbers="{}" skipTitle="{}" xml:space="preserve">"#,
        policy.numbers, policy.skip_title,
    );
    art::escape(xml, &policy.text)?;
    xml.push_str("</sf:footer></p:ext></p:extLst>");
    Ok(())
}

pub(super) fn add_slide(
    xml: &mut String,
    deck: &Deck,
    slide: &Slide,
    ordinal: usize,
    background: &str,
) -> Result<(), String> {
    if !deck.footer.visible_on(deck.is_title_slide(slide))
        || (deck.footer.text.is_empty() && !deck.footer.numbers)
    {
        return Ok(());
    }
    let rgb = u32::from_str_radix(background.trim_start_matches('#'), 16)
        .map_err(|_| "invalid PowerPoint footer background")?;
    let ink = footer::ink([16, 8, 0].map(|shift| ((rgb >> shift) & 255) as f32 / 255.0));
    let mut shapes = String::new();
    if !deck.footer.text.is_empty() {
        shape(&mut shapes, false, &deck.footer.text, ink, Some(ordinal))?;
    }
    if deck.footer.numbers {
        shape(&mut shapes, true, &ordinal.to_string(), ink, Some(ordinal))?;
    }
    insert(xml, &shapes)
}

pub(super) fn add_layout(xml: &mut String, deck: &Deck) -> Result<(), String> {
    if deck.footer.text.is_empty() && !deck.footer.numbers {
        return Ok(());
    }
    let mut shapes = String::new();
    if !deck.footer.text.is_empty() {
        shape(&mut shapes, false, "", "000000", None)?;
    }
    if deck.footer.numbers {
        shape(&mut shapes, true, "", "000000", None)?;
    }
    insert(xml, &shapes)
}

fn insert(xml: &mut String, shapes: &str) -> Result<(), String> {
    let end = xml
        .rfind("</p:spTree>")
        .ok_or("missing PowerPoint shape tree")?;
    xml.insert_str(end, shapes);
    Ok(())
}

fn shape(
    xml: &mut String,
    number: bool,
    text: &str,
    ink: &str,
    ordinal: Option<usize>,
) -> Result<(), String> {
    let (kind, index, name, align, [left, width]) = if number {
        ("sldNum", 601, "Slide Number", "r", footer::NUMBER_FRAME)
    } else {
        ("ftr", 600, "Footer", "ctr", footer::TEXT_FRAME)
    };
    let id = index + 2;
    let [x, y, w, h] =
        [left, footer::TOP, width, footer::HEIGHT].map(|value| (value * 12_700.0).round() as u32);
    let size = (footer::SIZE * 100.0) as u32;
    let _ = write!(
        xml,
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr/><p:nvPr><p:ph type="{kind}" idx="{index}"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></a:xfrm></p:spPr><p:txBody><a:bodyPr wrap="none" lIns="0" tIns="0" rIns="0" bIns="0"><a:normAutofit/></a:bodyPr><a:lstStyle/><a:p><a:pPr algn="{align}"/>"#
    );
    if number && let Some(ordinal) = ordinal {
        let _ = write!(
            xml,
            r#"<a:fld id="{{AC427ABE-BE26-46C8-9B75-{ordinal:012X}}}" type="slidenum">"#
        );
    } else {
        xml.push_str("<a:r>");
    }
    let _ = write!(
        xml,
        r#"<a:rPr sz="{size}"><a:solidFill><a:srgbClr val="{ink}"/></a:solidFill><a:latin typeface="Arial"/></a:rPr><a:t xml:space="preserve">"#
    );
    art::escape(xml, text)?;
    xml.push_str(if number && ordinal.is_some() {
        "</a:t></a:fld>"
    } else {
        "</a:t></a:r>"
    });
    xml.push_str("</a:p></p:txBody></p:sp>");
    Ok(())
}
