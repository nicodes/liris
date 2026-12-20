use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::{
    PdfAnnotation, PdfBox, PdfKind, pages,
    parse::{Dict, File, get},
    valid_text,
};

const MAX_AUTHOR_BYTES: usize = 512;
const MAX_ANNOTATION_QUADS: usize = 128;
pub(super) const MAX_SOURCE_QUADS: usize = 4096;
const MAX_REPLY_DEPTH: usize = 32;

#[derive(Clone, Debug, Default)]
pub(super) struct Markup {
    pub(super) author: Option<String>,
    pub(super) quads: Vec<[f64; 8]>,
    pub(super) reply_to: Option<String>,
}

impl Markup {
    pub(super) fn is_empty(&self) -> bool {
        self.author.is_none() && self.quads.is_empty() && self.reply_to.is_none()
    }

    pub(super) fn view(
        &self,
        value: &mut Value,
        matrix: [f64; 6],
        [dx, dy]: [f64; 2],
        orphaned: bool,
    ) {
        if let Some(author) = &self.author {
            value["author"] = json!(author);
        }
        if let Some(parent) = &self.reply_to {
            value["reply_to"] = json!(parent);
            if orphaned {
                value["reply_parent_missing"] = json!(true);
            }
        }
        if !self.quads.is_empty() {
            value["quad_points"] = json!(
                self.quads
                    .iter()
                    .map(|quad| {
                        std::array::from_fn::<_, 8, _>(|index| {
                            quad[index] + if index % 2 == 0 { dx } else { dy }
                        })
                    })
                    .collect::<Vec<_>>()
            );
            let [a, b, c, d, e, f] = matrix;
            value["display_quads"] = json!(
                self.quads
                    .iter()
                    .map(|quad| {
                        polygon(*quad).map(|[x, y]| [a * x + c * y + e, b * x + d * y + f])
                    })
                    .collect::<Vec<_>>()
            );
        }
    }
}

pub(super) struct ParsedMarkup {
    pub(super) markup: Markup,
    parent_object: Option<usize>,
}

pub(super) fn parse(
    file: &File,
    dict: &Dict,
    crop: PdfBox,
    bounds: PdfBox,
    kind: PdfKind,
) -> Result<ParsedMarkup, String> {
    let author = get(dict, b"T")
        .map(|value| {
            let bytes = file
                .resolve(value)?
                .string()
                .ok_or("invalid PDF annotation author")?;
            let author = pages::decode_string(bytes)?;
            if !valid_text(&author, MAX_AUTHOR_BYTES) || author.chars().any(char::is_control) {
                return Err("invalid or oversized PDF annotation author".into());
            }
            Ok::<_, String>(author)
        })
        .transpose()?;
    let quads = if let Some(value) = get(dict, b"QuadPoints") {
        let items = file
            .resolve(value)?
            .array()
            .filter(|items| {
                kind == PdfKind::Highlight
                    && !items.is_empty()
                    && items.len().is_multiple_of(8)
                    && items.len() <= MAX_ANNOTATION_QUADS * 8
            })
            .ok_or("invalid or oversized PDF annotation QuadPoints")?;
        let [left, top, right, bottom] = bounds.0;
        items.chunks_exact(8).map(|raw| {
            let mut quad = [0.0; 8];
            for (index, value) in raw.iter().enumerate() {
                let number = file.resolve(value)?.number().ok_or("invalid PDF annotation QuadPoint")?;
                quad[index] = if index % 2 == 0 { number-crop.0[0] } else { crop.0[3]-number };
            }
            if quad.chunks_exact(2).any(|point| {
                !((left-1e-6..=right+1e-6).contains(&point[0])
                    && (top-1e-6..=bottom+1e-6).contains(&point[1]))
            }) || !convex(polygon(quad))
            {
                return Err("PDF annotation QuadPoints must describe a convex area inside its rectangle".into());
            }
            Ok(quad)
        }).collect::<Result<_,String>>()?
    } else {
        Vec::new()
    };
    let relationship = get(dict, b"RT")
        .map(|value| file.resolve(value))
        .transpose()?
        .map(|value| value.name().ok_or("invalid PDF annotation relationship"))
        .transpose()?;
    let parent_object = if let Some(value) = get(dict, b"IRT") {
        if kind != PdfKind::Note || relationship.is_some_and(|kind| kind != b"R") {
            return Err("PDF import supports ordinary Text annotation replies only".into());
        }
        Some(
            value
                .reference()
                .ok_or("PDF annotation reply must reference its parent")?,
        )
    } else {
        if relationship.is_some() {
            return Err("PDF annotation relationship has no parent".into());
        }
        None
    };
    Ok(ParsedMarkup {
        markup: Markup {
            author,
            quads,
            reply_to: None,
        },
        parent_object,
    })
}

pub(super) fn resolve(
    pending: Vec<(String, ParsedMarkup)>,
    objects: &BTreeMap<usize, String>,
) -> Result<BTreeMap<String, Markup>, String> {
    let mut result = BTreeMap::new();
    for (id, mut parsed) in pending {
        if let Some(parent) = parsed.parent_object {
            parsed.markup.reply_to = Some(
                objects
                    .get(&parent)
                    .ok_or(
                        "PDF annotation reply must target a supported annotation on the same page",
                    )?
                    .clone(),
            );
        }
        if !parsed.markup.is_empty() {
            result.insert(id, parsed.markup);
        }
    }
    for key in result.keys() {
        let mut cursor = key;
        for depth in 0..=MAX_REPLY_DEPTH {
            let Some(parent) = result
                .get(cursor)
                .and_then(|markup| markup.reply_to.as_ref())
            else {
                break;
            };
            if parent == key || depth == MAX_REPLY_DEPTH {
                return Err(
                    "PDF annotation replies contain a cycle or exceed the thread depth limit"
                        .into(),
                );
            }
            cursor = parent;
        }
    }
    Ok(result)
}

pub(super) fn same_bounds(left: PdfBox, right: PdfBox) -> bool {
    left.0
        .into_iter()
        .zip(right.0)
        .all(|(left, right)| (left - right).abs() <= 1e-8)
}

pub(super) fn anchored<'a>(current: &PdfAnnotation, page: &'a pages::Page) -> Option<&'a Markup> {
    if current.page != page.object || current.source_annotation == Some(false) {
        return None;
    }
    let markup = page.annotation_markup.get(&current.id)?;
    let original = page.annotations.iter().find(|item| item.id == current.id)?;
    (current.kind == original.kind
        && same_bounds(current.bounds, original.bounds)
        && (current.source_annotation == Some(true) || current.text == original.text))
        .then_some(markup)
}

pub(super) fn linked_parent<'a>(
    items: &'a [PdfAnnotation],
    page: &pages::Page,
    parent: &str,
) -> Option<&'a PdfAnnotation> {
    let original = page.annotations.iter().find(|item| item.id == parent)?;
    items.iter().find(|item| {
        item.id == parent
            && item.page == original.page
            && same_bounds(item.bounds, original.bounds)
            && item.kind == original.kind
            && item.source_annotation != Some(false)
            && (item.source_annotation == Some(true) || item.text == original.text)
    })
}

pub(super) fn polygon(quad: [f64; 8]) -> [[f64; 2]; 4] {
    let mut points = [
        [quad[0], quad[1]],
        [quad[2], quad[3]],
        [quad[4], quad[5]],
        [quad[6], quad[7]],
    ];
    let center = [
        points.iter().map(|point| point[0]).sum::<f64>() / 4.0,
        points.iter().map(|point| point[1]).sum::<f64>() / 4.0,
    ];
    let angle = |[x, y]: [f64; 2]| (y - center[1]).atan2(x - center[0]);
    points.sort_by(|&left, &right| angle(left).total_cmp(&angle(right)));
    points
}

fn convex(points: [[f64; 2]; 4]) -> bool {
    (0..4).all(|i| {
        let [a, b, c] = [points[i], points[(i + 1) % 4], points[(i + 2) % 4]];
        (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]) > 1e-8
    })
}

pub(super) fn has_replies(
    page: &pages::Page,
    annotation: &PdfAnnotation,
    items: &[PdfAnnotation],
) -> bool {
    linked_parent(items, page, &annotation.id).is_some()
        && items
            .iter()
            .filter(|item| item.page == annotation.page)
            .any(|item| {
                anchored(item, page).is_some_and(|markup| {
                    markup.reply_to.as_deref() == Some(annotation.id.as_str())
                })
            })
}
