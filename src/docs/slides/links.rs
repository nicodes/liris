use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Deck, Slide, SlideLayout,
    media::{Content, Object},
    validate_id,
};
use crate::Document;

pub const MAX_SLIDE_LINKS: usize = 32;
pub const MAX_SLIDE_URL_BYTES: usize = 2048;
const MAX_TOOLTIP_BYTES: usize = 256;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum Target {
    Text {
        field: String,
        start: usize,
        end: usize,
    },
    Shape {
        object: String,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Link {
    pub(super) id: String,
    pub(super) target: Target,
    #[serde(
        default,
        deserialize_with = "crate::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) url: Option<String>,
    #[serde(
        default,
        deserialize_with = "crate::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) slide_id: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(super) tooltip: String,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum SlideLinkEdit {
    Set {
        slide: String,
        link: Link,
    },
    Remove {
        slide: String,
        id: String,
    },
    AddRectangle {
        slide: String,
        id: String,
        name: String,
        bounds: [f32; 4],
        fill: String,
    },
}

pub(in crate::docs) fn validate_url(value: &str) -> Result<(), String> {
    let invalid =
        || "Slide links require an absolute HTTP or HTTPS URL without credentials".to_owned();
    if value.is_empty()
        || value.len() > MAX_SLIDE_URL_BYTES
        || !value.bytes().all(|byte| {
            byte.is_ascii_graphic() && !matches!(byte, b'\\' | b'"' | b'<' | b'>' | b'`')
        })
        || !(value.starts_with("https://") || value.starts_with("http://"))
    {
        return Err(invalid());
    }
    let headline = value.split_once('#').map_or(value, |(url, _)| url);
    let authority = headline.parse::<hyper::Uri>().map_err(|_| invalid())?;
    let endpoint = authority.authority().ok_or_else(invalid)?;
    let host = endpoint.host();
    if host.is_empty()
        || endpoint.as_str().contains(['@', '%'])
        || !host.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'[' | b']' | b':')
        })
    {
        return Err(invalid());
    }
    Ok(())
}

impl Slide {
    pub(super) fn link_text(&self, field: &str) -> Option<&str> {
        if let Some(local) = &self.custom {
            return match field {
                "title" => Some(&self.title),
                "body" => Some(&self.body),
                "secondary" => Some(&self.secondary),
                _ => local.text.get(field).map(String::as_str),
            };
        }
        match field {
            "title" if !matches!(self.layout, SlideLayout::Blank) => Some(&self.title),
            "body" if !matches!(self.layout, SlideLayout::Blank | SlideLayout::TitleOnly) => {
                Some(&self.body)
            }
            "secondary" if matches!(self.layout, SlideLayout::TwoColumn) => Some(&self.secondary),
            _ => None,
        }
    }

    pub(super) fn link_bytes(&self) -> usize {
        self.links
            .iter()
            .map(|link| {
                link.id.len()
                    + link
                        .url
                        .as_ref()
                        .or(link.slide_id.as_ref())
                        .map_or(0, String::len)
                    + link.tooltip.len()
                    + match &link.target {
                        Target::Text { field, .. } => field.len(),
                        Target::Shape { object } => object.len(),
                    }
            })
            .sum()
    }

    pub(super) fn validate_links(&self) -> Result<(), String> {
        if self.links.len() > MAX_SLIDE_LINKS {
            return Err(format!(
                "A slide may contain at most {MAX_SLIDE_LINKS} links"
            ));
        }
        let mut ids = HashSet::new();
        for (index, link) in self.links.iter().enumerate() {
            validate_id(&link.id)?;
            if !ids.insert(&link.id) {
                return Err("Duplicate slide link ID".into());
            }
            match (&link.url, &link.slide_id) {
                (Some(url), None) => validate_url(url)?,
                (None, Some(destination)) => validate_id(destination)?,
                _ => {
                    return Err(
                        "A slide link requires exactly one web URL or slide destination".into(),
                    );
                }
            }
            if link.tooltip.len() > MAX_TOOLTIP_BYTES || link.tooltip.chars().any(char::is_control)
            {
                return Err("A slide link tooltip must be at most 256 UTF-8 bytes without control characters".into());
            }
            match &link.target {
                Target::Text { field, start, end } => {
                    let text = self
                        .link_text(field)
                        .ok_or("Slide link targets unavailable text")?;
                    let range = text_range(text, *start, *end)
                        .ok_or("Slide link requires a nonempty text range inside one line")?;
                    if range.contains(['\n', '\r']) {
                        return Err("A slide link cannot cross a line break".into());
                    }
                    if self.links[..index].iter().any(|other| {
                        matches!(&other.target,Target::Text {field:other_field,start:left,end:right}
                            if other_field==field && start<right && left<end)
                    }) {
                        return Err("Slide text links cannot overlap".into());
                    }
                }
                Target::Shape { object } => {
                    if !self.objects.iter().any(|item| &item.id == object) {
                        return Err("Slide link targets an unavailable shape".into());
                    }
                    if self.links[..index]
                        .iter()
                        .any(|other| other.target == link.target)
                    {
                        return Err("A shape can have only one link".into());
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn keep_linked_text(&self, before: &Slide) -> Result<(), String> {
        for link in &before.links {
            if let Target::Text { field, start, end } = &link.target
                && before
                    .link_text(field)
                    .and_then(|value| text_range(value, *start, *end))
                    != self
                        .link_text(field)
                        .and_then(|value| text_range(value, *start, *end))
            {
                return Err("Remove the link before changing or moving its linked text".into());
            }
        }
        Ok(())
    }
}

pub(super) fn text_range(text: &str, start: usize, end: usize) -> Option<&str> {
    if start >= end {
        return None;
    }
    let byte = |position| {
        text.char_indices()
            .map(|(offset, _)| offset)
            .chain(std::iter::once(text.len()))
            .nth(position)
    };
    text.get(byte(start)?..byte(end)?)
}

impl Document {
    pub(crate) fn edit_slide_links(&mut self, edit: SlideLinkEdit) -> Result<(), String> {
        let deck = self.deck_mut()?;
        let id = match &edit {
            SlideLinkEdit::Set { slide, .. }
            | SlideLinkEdit::Remove { slide, .. }
            | SlideLinkEdit::AddRectangle { slide, .. } => slide,
        };
        let index = deck.index(id)?;
        let before = &deck.slides[index];
        let mut slide = before.clone();
        match edit {
            SlideLinkEdit::Set { link, .. } => {
                if let Some(old) = slide.links.iter_mut().find(|old| old.id == link.id) {
                    *old = link;
                } else {
                    slide.links.push(link);
                }
            }
            SlideLinkEdit::Remove { id, .. } => {
                let index = slide
                    .links
                    .iter()
                    .position(|link| link.id == id)
                    .ok_or("Unknown slide link")?;
                slide.links.remove(index);
            }
            SlideLinkEdit::AddRectangle {
                id,
                name,
                bounds,
                fill,
                ..
            } => {
                slide.objects.push(Object {
                    id,
                    name,
                    bounds,
                    content: Content::Rectangle { fill },
                });
            }
        }
        slide.validate()?;
        deck.check_text_size(before.size(), slide.size())?;
        deck.slides[index] = slide;
        deck.validate()
    }

    /// Counts other slides' jumps that would be removed with this destination.
    pub fn slide_incoming_link_count(&self, id: &str) -> Result<usize, String> {
        let deck = self
            .docs
            .as_ref()
            .and_then(|docs| docs.deck.as_ref())
            .ok_or("No slide deck")?;
        deck.index(id)?;
        Ok(deck
            .slides
            .iter()
            .filter(|slide| slide.id != id)
            .flat_map(|slide| &slide.links)
            .filter(|link| link.slide_id.as_deref() == Some(id))
            .count())
    }

    pub fn slide_web_links(&self, id: &str) -> Result<Value, String> {
        let deck: &Deck = self
            .docs
            .as_ref()
            .and_then(|docs| docs.deck.as_ref())
            .ok_or("No slide deck")?;
        let slide = &deck.slides[deck.index(id)?];
        let fields = match deck.masters.resolve(deck, slide)? {
            Some(resolved) => resolved.slots.into_keys().collect::<Vec<_>>(),
            None => ["title", "body", "secondary"].map(str::to_owned).to_vec(),
        };
        let text = fields
            .into_iter()
            .filter_map(|field| {
                slide
                    .link_text(&field)
                    .filter(|text| !text.is_empty())
                    .map(|text| json!({"field":field,"text":text}))
            })
            .collect::<Vec<_>>();
        let objects = slide
            .objects
            .iter()
            .map(|object| json!({"id":&object.id,"name":&object.name}))
            .collect::<Vec<_>>();
        let destinations = deck.slides.iter().enumerate().map(|(index, slide)| {
            json!({"id":slide.id,"title":slide.title,"hidden":slide.hidden,"number":index + 1})
        }).collect::<Vec<_>>();
        Ok(
            json!({"slide":id,"links":slide.links,"text":text,"shapes":objects,"destinations":destinations,"incoming_slide_links":self.slide_incoming_link_count(id)?}),
        )
    }
}
