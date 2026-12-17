use std::collections::BTreeMap;

use roxmltree::Node;

use super::{is_a, package::Relations, rel_id};
use crate::docs::slides::{
    Slide,
    links::{Link, MAX_SLIDE_LINKS, Target},
};

pub(super) fn is_click(node: Node<'_, '_>, owner: &str) -> bool {
    is_a(node, "hlinkClick")
        && node.parent_element().is_some_and(|parent| match owner {
            "shape" => super::is_p(parent, "cNvPr"),
            "text" => {
                is_a(parent, "rPr") && parent.parent_element().is_some_and(|run| is_a(run, "r"))
            }
            _ => false,
        })
}

fn add(
    slide: &mut Slide,
    relations: &Relations,
    click: Node<'_, '_>,
    target: Target,
    slides: &BTreeMap<&str, String>,
) -> Result<(), String> {
    if slide.links.len() >= MAX_SLIDE_LINKS
        || click.attributes().any(|attr| {
            !matches!(
                attr.name(),
                "id" | "action" | "tooltip" | "history" | "highlightClick" | "endSnd"
            )
        })
        || click.children().any(|child| child.is_element())
    {
        return Err("Unsupported or excessive PowerPoint click actions".into());
    }
    let id = rel_id(click)?;
    let (url, slide_id) = match click.attribute("action") {
        None => (Some(relations.web(id)?.into()), None),
        Some("ppaction://hlinksldjump") => {
            let path = relations.get(id, "slide")?;
            let destination = slides
                .get(path)
                .ok_or("PowerPoint jump points outside its presentation")?;
            (None, Some(destination.clone()))
        }
        _ => return Err("Unsupported PowerPoint link action".into()),
    };
    slide.links.push(Link {
        id: format!("link-{}", slide.links.len() + 1),
        target,
        url,
        slide_id,
        tooltip: click.attribute("tooltip").unwrap_or_default().into(),
    });
    Ok(())
}

pub(super) fn shape(
    slide: &mut Slide,
    relations: &Relations,
    node: Node<'_, '_>,
    object: &str,
    slides: &BTreeMap<&str, String>,
) -> Result<(), String> {
    let mut clicks = node.children().filter(|child| is_click(*child, "shape"));
    if let Some(click) = clicks.next() {
        if clicks.next().is_some() {
            return Err("Duplicate PowerPoint shape links".into());
        }
        add(
            slide,
            relations,
            click,
            Target::Shape {
                object: object.into(),
            },
            slides,
        )?;
    }
    Ok(())
}

pub(super) fn text(
    slide: &mut Slide,
    relations: &Relations,
    shape: Node<'_, '_>,
    field: &str,
    slides: &BTreeMap<&str, String>,
) -> Result<(), String> {
    let Some(body) = super::one_child(shape, "txBody")? else {
        return Ok(());
    };
    let mut offset = 0;
    for (index, paragraph) in body.children().filter(|n| is_a(*n, "p")).enumerate() {
        offset += usize::from(index > 0);
        for run in paragraph.children() {
            if is_a(run, "br") {
                offset += 1;
            }
            if !is_a(run, "r") {
                continue;
            }
            let width: usize = run
                .children()
                .filter(|n| is_a(*n, "t"))
                .flat_map(|text| text.children().filter_map(|n| n.text()))
                .map(|text| text.chars().count())
                .sum();
            let mut clicks = run
                .children()
                .filter(|n| is_a(*n, "rPr"))
                .flat_map(|n| n.children().filter(|child| is_click(*child, "text")));
            if let Some(click) = clicks.next() {
                if width == 0 || clicks.next().is_some() {
                    return Err("Empty or duplicate PowerPoint text links".into());
                }
                add(
                    slide,
                    relations,
                    click,
                    Target::Text {
                        field: field.into(),
                        start: offset,
                        end: offset + width,
                    },
                    slides,
                )?;
            }
            offset += width;
        }
    }
    Ok(())
}
