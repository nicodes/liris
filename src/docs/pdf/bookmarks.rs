use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Pdf, Source, page_id,
    pages::{self, Page},
    parse::{self, Dict, Value as Object, get},
    valid_id,
};

/// Maximum number of entries in the editable flat PDF outline.
pub const PDF_MAX_BOOKMARKS: usize = 256;
/// Maximum UTF-8 bytes in a saved PDF bookmark title.
pub const PDF_MAX_BOOKMARK_TITLE_BYTES: usize = 240;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Bookmark {
    id: String,
    title: String,
    pub(super) page: usize,
    #[serde(default)]
    view: BookmarkView,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum BookmarkView {
    #[default]
    Fit,
    Xyz {
        left: Option<f64>,
        top: Option<f64>,
        zoom: Option<f64>,
    },
}

impl BookmarkView {
    fn validate(&self) -> Result<(), String> {
        if let Self::Xyz { left, top, zoom } = self
            && ([left, top]
                .into_iter()
                .flatten()
                .any(|n| n.abs() > 100_000.0 || !n.is_finite())
                || zoom.is_some_and(|n| !(0.0..=100_000.0).contains(&n)))
        {
            return Err("PDF bookmark /XYZ coordinates or zoom exceed the supported bounds".into());
        }
        Ok(())
    }

    fn encode(&self) -> String {
        match self {
            Self::Fit => "/Fit".into(),
            Self::Xyz { left, top, zoom } => {
                let [left, top, zoom] = [left, top, zoom]
                    .map(|value| value.map_or_else(|| "null".into(), |n| n.to_string()));
                format!("/XYZ {left} {top} {zoom}")
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum BookmarkEdit {
    Add {
        id: String,
        title: String,
        page: String,
    },
    Rename {
        id: String,
        title: String,
    },
    Retarget {
        id: String,
        page: String,
    },
    Move {
        id: String,
        to: usize,
    },
    Remove {
        id: String,
    },
}

fn title_ok(title: &str) -> bool {
    !title.trim().is_empty()
        && title.len() <= PDF_MAX_BOOKMARK_TITLE_BYTES
        && title.chars().all(|ch| !ch.is_control())
}

pub(super) fn validate(items: &[Bookmark], pages: &BTreeSet<usize>) -> Result<(), String> {
    if items.len() > PDF_MAX_BOOKMARKS {
        return Err(format!("PDF outline exceeds {PDF_MAX_BOOKMARKS} bookmarks"));
    }
    let mut ids = BTreeSet::new();
    for item in items {
        if !valid_id(&item.id) || !ids.insert(&item.id) || !pages.contains(&item.page) {
            return Err("invalid or duplicate PDF bookmark ID or missing target page".into());
        }
        if !title_ok(&item.title) {
            return Err(format!(
                "PDF bookmark titles need 1–{PDF_MAX_BOOKMARK_TITLE_BYTES} UTF-8 bytes without control characters"
            ));
        }
        item.view.validate()?;
    }
    Ok(())
}

impl Pdf {
    pub(super) fn outline<'a>(
        &'a self,
        source: &'a Source,
    ) -> Result<impl Iterator<Item = &'a Bookmark>, String> {
        let original = source.bookmarks.as_ref().map_err(|reason| {
            format!("The original PDF outline cannot be edited or exported safely: {reason}")
        })?;
        Ok(self
            .bookmarks
            .as_deref()
            .unwrap_or(original)
            .iter()
            .filter(|item| self.pages.iter().any(|page| page.id == item.page)))
    }

    pub(super) fn bookmark_report(&self, source: &Source) -> Value {
        let positions: BTreeMap<_, _> = self
            .pages
            .iter()
            .enumerate()
            .map(|(index, page)| (page.id, index + 1))
            .collect();
        match self.outline(source) {
            Ok(items) => {
                let bookmarks: Vec<_> = items.enumerate().map(|(index, item)| json!({
                    "id":item.id,"title":item.title,"page":page_id(item.page),
                    "position":index+1,"page_position":positions[&item.page],"view":item.view
                })).collect();
                json!({"supported":true,"bookmarks":bookmarks})
            }
            Err(reason) => json!({"supported":false,"bookmarks":[],"reason":reason}),
        }
    }

    pub(super) fn apply_bookmark(
        &mut self,
        source: &Source,
        edit: BookmarkEdit,
    ) -> Result<(), String> {
        let mut items: Vec<_> = self.outline(source)?.cloned().collect();
        let index = |id: &str| {
            items
                .iter()
                .position(|item| item.id == id)
                .ok_or_else(|| format!("unknown PDF bookmark {id:?}"))
        };
        match edit {
            BookmarkEdit::Add { id, title, page } => {
                let page = self.pages[self.position(&page)?].id;
                items.push(Bookmark {
                    id,
                    title,
                    page,
                    view: BookmarkView::Fit,
                });
            }
            BookmarkEdit::Rename { id, title } => {
                let position = index(&id)?;
                items[position].title = title;
            }
            BookmarkEdit::Retarget { id, page } => {
                let position = index(&id)?;
                let page = self.pages[self.position(&page)?].id;
                if items[position].page != page {
                    items[position].page = page;
                    items[position].view = BookmarkView::Fit;
                }
            }
            BookmarkEdit::Move { id, to } => {
                if !(1..=items.len()).contains(&to) {
                    return Err("PDF bookmark position is out of range".into());
                }
                let position = index(&id)?;
                let item = items.remove(position);
                items.insert(to - 1, item);
            }
            BookmarkEdit::Remove { id } => {
                let position = index(&id)?;
                items.remove(position);
            }
        }
        validate(&items, &self.pages.iter().map(|page| page.id).collect())?;
        self.bookmarks = Some(items);
        Ok(())
    }
}

/// Accept a complete flat sibling chain. Every object is explicitly linked and
/// every destination is a reference to a local page with checked /Fit or /XYZ view.
pub(super) fn read(file: &parse::File, pages: &[Page]) -> Result<Vec<Bookmark>, String> {
    let catalog = file.dict(file.root)?;
    let Some(reference) = get(catalog, b"Outlines") else {
        return Ok(Vec::new());
    };
    let root = reference
        .reference()
        .ok_or("PDF outline root must be indirect")?;
    let outline = file.dict(root)?;
    if outline
        .keys()
        .any(|key| !matches!(key.as_slice(), b"Type" | b"First" | b"Last" | b"Count"))
        || get(outline, b"Type").is_some_and(|kind| kind.name() != Some(b"Outlines"))
    {
        return Err("unsupported PDF outline root".into());
    }
    let declared = get(outline, b"Count")
        .map(|item| item.integer().ok_or("invalid PDF outline count"))
        .transpose()?;
    let first = reference_at(outline, b"First")?;
    let last = reference_at(outline, b"Last")?;
    if first.is_none() && last.is_none() && declared.unwrap_or(0) == 0 {
        return Ok(Vec::new());
    }
    if first.is_none() || last.is_none() {
        return Err("PDF outline root has incomplete sibling links".into());
    }

    let pages: BTreeSet<_> = pages.iter().map(|page| page.object).collect();
    let mut visited = BTreeSet::new();
    let mut previous = None;
    let mut current = first;
    let mut items = Vec::new();
    while let Some(id) = current {
        if items.len() == PDF_MAX_BOOKMARKS || !visited.insert(id) {
            return Err("PDF outline exceeds its bookmark limit or has a cycle".into());
        }
        let item = file.dict(id)?;
        if item.keys().any(|key| {
            !matches!(
                key.as_slice(),
                b"Title" | b"Parent" | b"Prev" | b"Next" | b"Dest" | b"A" | b"Count"
            )
        }) || get(item, b"Count").is_some_and(|count| count.integer() != Some(0))
        {
            return Err("nested or styled PDF bookmarks are unsupported".into());
        }
        if reference_at(item, b"Parent")? != Some(root) || reference_at(item, b"Prev")? != previous
        {
            return Err("PDF outline has inconsistent parent or previous links".into());
        }
        let title_bytes = get(item, b"Title")
            .and_then(Object::string)
            .ok_or("PDF bookmark requires a direct title string")?;
        if !(title_bytes.starts_with(&[0xfe, 0xff]) || title_bytes.is_ascii()) {
            return Err("PDF bookmark titles require ASCII or Unicode UTF-16BE".into());
        }
        let title = pages::decode_string(title_bytes)?;
        let (page, view) = destination(item)?;
        items.push(Bookmark {
            id: format!("bookmark-{id}"),
            title,
            page,
            view,
        });
        previous = current;
        current = reference_at(item, b"Next")?;
    }
    if previous != last || declared.is_some_and(|count| count != items.len()) {
        return Err("PDF outline has inconsistent last link or count".into());
    }
    validate(&items, &pages)?;
    Ok(items)
}

fn reference_at(dict: &Dict, key: &[u8]) -> Result<Option<usize>, String> {
    get(dict, key)
        .map(|value| {
            value.reference().ok_or_else(|| {
                format!(
                    "PDF outline /{} must be an indirect reference",
                    String::from_utf8_lossy(key)
                )
            })
        })
        .transpose()
}

fn destination(item: &Dict) -> Result<(usize, BookmarkView), String> {
    let dest = match (get(item, b"Dest"), get(item, b"A")) {
        (Some(dest), None) => dest,
        (None, Some(action)) => {
            let action = action
                .dict()
                .ok_or("PDF bookmark action must be a direct local GoTo dictionary")?;
            if action.len() != 2 || get(action, b"S").and_then(Object::name) != Some(b"GoTo") {
                return Err("PDF bookmark action is outside the local GoTo scope".into());
            }
            get(action, b"D").ok_or("PDF local GoTo bookmark lacks a destination")?
        }
        _ => return Err("PDF bookmark requires exactly one local destination".into()),
    };
    let number_or_null = |value: &Object| {
        if matches!(value, Object::Null) {
            Ok(None)
        } else {
            value
                .number()
                .map(Some)
                .ok_or("PDF /XYZ operands must be numbers or null")
        }
    };
    let (page, view) = match dest.array() {
        Some([page, fit]) if fit.name() == Some(b"Fit") => (page, BookmarkView::Fit),
        Some([page, xyz, left, top, zoom]) if xyz.name() == Some(b"XYZ") => (
            page,
            BookmarkView::Xyz {
                left: number_or_null(left)?,
                top: number_or_null(top)?,
                zoom: number_or_null(zoom)?,
            },
        ),
        _ => {
            return Err(
                "PDF bookmark requires a supported local /Fit or /XYZ page destination".into(),
            );
        }
    };
    let page = page
        .reference()
        .ok_or("PDF bookmark target must be a local page reference")?;
    Ok((page, view))
}

pub(super) fn write(
    items: &[&Bookmark],
    page_objects: &BTreeMap<usize, usize>,
    output: &mut crate::pdf_file::File,
) -> io::Result<Option<usize>> {
    if items.is_empty() {
        return Ok(None);
    }
    let root = output.reserve();
    let ids: Vec<_> = items.iter().map(|_| output.reserve()).collect();
    let first = ids[0];
    let last = ids[ids.len() - 1];
    output.object(
        root,
        format!(
            "<< /Type /Outlines /First {first} 0 R /Last {last} 0 R /Count {} >>",
            ids.len()
        ),
    )?;
    for (index, item) in items.iter().enumerate() {
        let title = pages::encode_string(&item.title);
        let page = page_objects[&item.page];
        let view = item.view.encode();
        let prev = index
            .checked_sub(1)
            .map_or(String::new(), |i| format!(" /Prev {} 0 R", ids[i]));
        let next = ids
            .get(index + 1)
            .map_or(String::new(), |id| format!(" /Next {id} 0 R"));
        output.object(
            ids[index],
            format!(
                "<< /Title {title} /Parent {root} 0 R /Dest [{page} 0 R {view}]{prev}{next} >>"
            ),
        )?;
    }
    Ok(Some(root))
}
