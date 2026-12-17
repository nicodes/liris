use std::{collections::BTreeMap, fmt::Write as _};

use super::{RELATIONS, art};
use crate::docs::slides::links::{Link, Target, text_range};

const FIRST_ID: usize = 1000;

pub(super) fn relationships(
    xml: &mut String,
    links: &[Link],
    slides: &BTreeMap<&str, usize>,
) -> Result<(), String> {
    for (index, link) in links.iter().enumerate() {
        let id = FIRST_ID + index;
        if let Some(destination) = &link.slide_id {
            let number = slides
                .get(destination.as_str())
                .ok_or("Missing exported slide link target")?;
            let _ = write!(
                xml,
                r#"<Relationship Id="rId{id}" Type="{RELATIONS}/slide" Target="slide{number}.xml"/>"#
            );
        } else {
            let url = link.url.as_deref().ok_or("Missing slide link URL")?;
            let _ = write!(
                xml,
                r#"<Relationship Id="rId{id}" Type="{RELATIONS}/hyperlink" TargetMode="External" Target=""#
            );
            art::escape(xml, url)?;
            xml.push_str(r#""/>"#);
        }
    }
    Ok(())
}

fn click(xml: &mut String, index: usize, link: &Link) -> Result<(), String> {
    let id = FIRST_ID + index;
    let _ = write!(xml, r#"<a:hlinkClick r:id="rId{id}""#);
    if link.slide_id.is_some() {
        xml.push_str(r#" action="ppaction://hlinksldjump""#);
    }
    if !link.tooltip.is_empty() {
        xml.push_str(r#" tooltip=""#);
        art::escape(xml, &link.tooltip)?;
        xml.push('"');
    }
    xml.push_str("/>");
    Ok(())
}

pub(super) fn shape(links: &[Link], object_id: &str) -> Result<String, String> {
    let mut xml = String::new();
    if let Some((index, link)) = links
        .iter()
        .enumerate()
        .find(|(_, link)| matches!(&link.target, Target::Shape { object } if object == object_id))
    {
        xml.push('>');
        click(&mut xml, index, link)?;
        xml.push_str("</p:cNvPr>");
    } else {
        xml.push_str("/>");
    }
    Ok(xml)
}

pub(super) fn paragraphs(
    xml: &mut String,
    value: &str,
    field: &str,
    links: &[Link],
) -> Result<(), String> {
    let mut fields = links
        .iter()
        .enumerate()
        .filter_map(|(index, link)| match &link.target {
            Target::Text {
                field: key,
                start,
                end,
            } if key == field => Some((*start, *end, index, link)),
            _ => None,
        })
        .collect::<Vec<_>>();
    fields.sort_unstable_by_key(|(start, ..)| *start);
    let mut offset = 0;
    for untrimmed in value.split_inclusive('\n') {
        let line = untrimmed.strip_suffix('\n').unwrap_or(untrimmed);
        let mut paragraphs = line.split('\r').peekable();
        while let Some(text) = paragraphs.next() {
            if text.is_empty()
                && line.ends_with('\r')
                && untrimmed.ends_with("\r\n")
                && paragraphs.peek().is_none()
            {
                continue;
            }
            let end = offset + text.chars().count();
            xml.push_str("<a:p>");
            let mut cursor = offset;
            for &(start, stop, index, link) in fields
                .iter()
                .filter(|(start, _, _, _)| (offset..end).contains(start))
            {
                run(xml, text_range(text, cursor - offset, start - offset), None)?;
                run(
                    xml,
                    text_range(text, start - offset, stop - offset),
                    Some((index, link)),
                )?;
                cursor = stop;
            }
            run(xml, text_range(text, cursor - offset, end - offset), None)?;
            xml.push_str("</a:p>");
            offset = end + 1;
        }
        if untrimmed.ends_with("\r\n") {
            offset += 1;
        }
    }
    if value.is_empty() || value.ends_with('\n') {
        // Preserve the placeholder encoding used by existing master and layout parts.
        xml.push_str("<a:p></a:p>");
    }
    Ok(())
}

fn run(xml: &mut String, text: Option<&str>, link: Option<(usize, &Link)>) -> Result<(), String> {
    let Some(text) = text else { return Ok(()) };
    xml.push_str("<a:r>");
    if let Some((index, link)) = link {
        xml.push_str("<a:rPr>");
        click(xml, index, link)?;
        xml.push_str("</a:rPr>");
    }
    xml.push_str(r#"<a:t xml:space="preserve">"#);
    art::escape(xml, text)?;
    xml.push_str("</a:t></a:r>");
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn master_placeholders_keep_their_empty_paragraphs() {
        for (value, count) in [("", 1), ("\n", 2), ("\r\n", 2), ("\r", 2), ("\n\r\n", 3)] {
            let mut xml = String::new();
            super::paragraphs(&mut xml, value, "title", &[]).unwrap();
            assert_eq!(xml, "<a:p></a:p>".repeat(count), "{value:?}");
        }
    }
}
