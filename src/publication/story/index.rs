use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Document, Flow, Publication, PublicationScene, StoryBook, StoryEdit, StoryRect,
    default_column_gutter, key, label,
};

const MAX_REFERENCES: usize = 512;
const MAX_TOPIC: usize = 96;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Reference {
    id: String,
    topic: String,
    story: String,
    offset: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Generated {
    story: String,
    title: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Index {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    references: Vec<Reference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    generated: Option<Generated>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum IndexEdit {
    SetReference {
        id: String,
        story: String,
        offset: usize,
        topic: String,
    },
    RemoveReference {
        id: String,
    },
    Generate {
        story: String,
        frame: String,
        page: String,
        rect: StoryRect,
        title: String,
    },
    Refresh,
}

impl Index {
    pub(super) fn uses_story(&self, id: &str) -> bool {
        self.references.iter().any(|item| item.story == id)
            || self.generated.as_ref().is_some_and(|item| item.story == id)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.references.is_empty() && self.generated.is_none()
    }

    pub(super) fn validate(&self, book: &StoryBook) -> Result<(), String> {
        if self.references.len() > MAX_REFERENCES {
            return Err(format!(
                "Publication indexes support at most {MAX_REFERENCES} references"
            ));
        }
        if let Some(generated) = &self.generated {
            book.story_index(&generated.story)?;
            label(&generated.title)?;
        }
        let mut ids = BTreeSet::new();
        for reference in &self.references {
            key(&reference.id)?;
            if !ids.insert(&reference.id) {
                return Err(format!("Duplicate index reference {:?}", reference.id));
            }
            if reference.topic.trim() != reference.topic
                || reference.topic.is_empty()
                || reference.topic.chars().count() > MAX_TOPIC
                || reference
                    .topic
                    .chars()
                    .any(|ch| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}'))
            {
                return Err(format!(
                    "Index topics must contain 1–{MAX_TOPIC} printable characters on one line"
                ));
            }
            if self
                .generated
                .as_ref()
                .is_some_and(|generated| generated.story == reference.story)
            {
                return Err("Index references cannot point into the generated index story".into());
            }
            let story = &book.stories[book.story_index(&reference.story)?];
            if story
                .text
                .chars()
                .nth(reference.offset)
                .is_none_or(char::is_whitespace)
            {
                return Err(format!(
                    "Index reference {:?} must point at a non-whitespace story character",
                    reference.id
                ));
            }
        }
        Ok(())
    }

    pub(super) fn remap(&mut self, story: &str, old: &str, new: &str) -> Result<(), String> {
        if old == new
            || !self
                .references
                .iter()
                .any(|reference| reference.story == story)
        {
            return Ok(());
        }
        let old: Vec<_> = old.chars().collect();
        let new: Vec<_> = new.chars().collect();
        let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let suffix = old[prefix..]
            .iter()
            .rev()
            .zip(new[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        for reference in self
            .references
            .iter_mut()
            .filter(|reference| reference.story == story)
        {
            if reference.offset >= old.len() - suffix {
                reference.offset = new.len() - (old.len() - reference.offset);
            } else if reference.offset >= prefix {
                return Err(format!(
                    "Text replacement would cover index reference {:?}. Move or remove that reference first.",
                    reference.id
                ));
            }
        }
        Ok(())
    }

    pub(super) fn remove_story(&mut self, story: &str) -> Result<(), String> {
        if self
            .references
            .iter()
            .any(|reference| reference.story == story)
        {
            return Err("Remove or move the index references before deleting this story".into());
        }
        if self
            .generated
            .as_ref()
            .is_some_and(|generated| generated.story == story)
        {
            self.generated = None;
        }
        Ok(())
    }

    pub(super) fn inspect(&self, layout: &Publication, flow: &Flow) -> Value {
        let references: Vec<_> = self
            .references
            .iter()
            .map(|reference| {
                let mut value = json!(reference);
                let page = resolve(reference, layout, flow);
                value["page"] = json!(page.map(|(id, _)| id));
                value["page_number"] = json!(page.map(|(_, number)| number));
                if !layout.sections.is_empty() {
                    value["page_label"] = json!(
                        page.and_then(|(id, _)| layout.page_index(id).ok())
                            .map(|index| layout
                                .folio_label(index)
                                .unwrap_or_else(|| layout.logical_label(index)))
                    );
                }
                value
            })
            .collect();
        let needs_refresh = self.generated.as_ref().is_some_and(|generated| {
            let Some(story) = layout
                .stories
                .stories
                .iter()
                .find(|story| story.id == generated.story)
            else {
                return true;
            };
            !self
                .text(layout, flow, &generated.title)
                .is_ok_and(|text| text == story.text)
        });
        json!({"references":references,"generated":self.generated,"needs_refresh":needs_refresh,"max_references":MAX_REFERENCES})
    }

    fn text(&self, layout: &Publication, flow: &Flow, title: &str) -> Result<String, String> {
        let mut groups: BTreeMap<String, (&str, BTreeMap<u32, String>)> = BTreeMap::new();
        for reference in &self.references {
            let (id, page) = resolve(reference, layout, flow).ok_or_else(|| format!(
                "Index reference {:?} is unplaced or overset. Fit the story into a page before generating its index.", reference.id
            ))?;
            let (topic, pages) = groups
                .entry(reference.topic.to_lowercase())
                .or_insert((&reference.topic, BTreeMap::new()));
            *topic = (*topic).min(reference.topic.as_str());
            if layout.sections.is_empty() {
                pages.insert(page, page.to_string());
            } else {
                let index = layout.page_index(id).expect("resolved page");
                pages.insert(
                    index as u32,
                    layout
                        .folio_label(index)
                        .unwrap_or_else(|| layout.logical_label(index)),
                );
            }
        }
        let mut text = String::from(title);
        let mut section = None;
        for (topic, pages) in groups.into_values() {
            let heading = topic
                .chars()
                .next()
                .filter(|ch| ch.is_alphabetic())
                .map_or_else(|| "#".into(), |ch| ch.to_uppercase().collect::<String>());
            if section.as_ref() != Some(&heading) {
                let _ = write!(text, "\n{heading}");
                section = Some(heading);
            }
            let mut pages = pages.into_values();
            let first = pages.next().expect("index terms have a resolved page");
            let _ = write!(text, "\n{topic}  {first}");
            for page in pages {
                let _ = write!(text, ", {page}");
            }
        }
        Ok(text)
    }
}

fn resolve<'a>(
    reference: &Reference,
    layout: &'a Publication,
    flow: &Flow,
) -> Option<(&'a str, u32)> {
    let book = &layout.stories;
    let story = &book.stories[book.story_index(&reference.story).ok()?];
    let offset = story.text.char_indices().nth(reference.offset)?.0;
    for frame in &story.frames {
        let span = &flow.frames.get(frame)?.total;
        if (span.start..span.end).contains(&offset) {
            let frame = book.frame(frame).ok()?;
            let index = layout.page_index(&frame.page).ok()?;
            return Some((
                &frame.page,
                layout
                    .folio(index)
                    .unwrap_or_else(|| layout.logical_number(index)),
            ));
        }
    }
    None
}

impl Document {
    /// Lists anchored references and their current resolved page labels.
    pub fn publication_index(&self) -> Result<Value, String> {
        let layout = self
            .publication
            .as_ref()
            .ok_or("Start a publication before reading its index")?;
        let flow = PublicationScene::new(self, layout)?.story_flow(layout)?;
        Ok(layout.stories.index.inspect(layout, &flow))
    }

    pub(crate) fn edit_publication_index(&mut self, edit: IndexEdit) -> Result<(), String> {
        let layout = self
            .publication
            .as_ref()
            .ok_or("Start a publication before editing its index")?;
        let mut index = layout.stories.index.clone();
        match edit {
            IndexEdit::SetReference {
                id,
                topic,
                story,
                offset,
            } => {
                let reference = Reference {
                    id,
                    topic,
                    story,
                    offset,
                };
                if let Some(slot) = index
                    .references
                    .iter_mut()
                    .find(|slot| slot.id == reference.id)
                {
                    *slot = reference;
                } else {
                    index.references.push(reference);
                }
            }
            IndexEdit::RemoveReference { id } => {
                let position = index
                    .references
                    .iter()
                    .position(|reference| reference.id == id)
                    .ok_or_else(|| format!("Unknown index reference {id:?}"))?;
                index.references.remove(position);
            }
            IndexEdit::Generate {
                story,
                frame,
                page,
                rect,
                title,
            } => {
                if index.generated.is_some() {
                    return Err("This publication already has a generated index. Refresh its text or remove its story first.".into());
                }
                if index.references.is_empty() {
                    return Err("Add at least one index reference before generating".into());
                }
                label(&title)?;
                if title
                    .chars()
                    .any(|ch| matches!(ch, '\u{2028}' | '\u{2029}'))
                {
                    return Err("Index title must occupy one line".into());
                }
                let flow = PublicationScene::new(self, layout)?.story_flow(layout)?;
                let text = index.text(layout, &flow, &title)?;
                self.edit_publication_story_batch([
                    StoryEdit::AddStory {
                        id: story.clone(),
                        name: title.clone(),
                        text,
                        style: "body".into(),
                        paragraph_styles: BTreeMap::new(),
                        runs: Vec::new(),
                    },
                    StoryEdit::AddFrame {
                        id: frame,
                        name: title.clone(),
                        page,
                        rect,
                        story: Some(story.clone()),
                        first_baseline: None,
                        line_spacing: super::LineSpacing::default(),
                        column_count: 1,
                        column_gutter_mm: default_column_gutter(),
                    },
                ])?;
                index.generated = Some(Generated { story, title });
            }
            IndexEdit::Refresh => {
                let generated = index.generated.as_ref().ok_or("Generate an index first")?;
                let flow = PublicationScene::new(self, layout)?.story_flow(layout)?;
                let text = index.text(layout, &flow, &generated.title)?;
                self.edit_publication_story(StoryEdit::SetStory {
                    id: generated.story.clone(),
                    name: None,
                    text: Some(text),
                    style: None,
                })?;
            }
        }
        let layout = self.publication.as_mut().expect("publication exists");
        index.validate(&layout.stories)?;
        layout.stories.index = index;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(edit: Value) -> Value {
        json!({"op":"publication_index","edit":edit})
    }

    fn story(edit: Value) -> Value {
        json!({"op":"story","edit":edit})
    }

    fn fixture() -> Document {
        let mut document = Document::new(400, 400).unwrap();
        document.edit(&[
            json!({"op":"publication","edit":{"action":"start","width_mm":120,"height_mm":140}}),
            json!({"op":"publication","edit":{"action":"add_page","id":"later","name":"Later","parent":"parent-a"}}),
            json!({"op":"publication","edit":{"action":"add_page","id":"appendix","name":"Appendix","parent":"parent-a"}}),
            story(json!({"action":"add_story","id":"article","name":"Article","text":"Heading\nResidue\nCafé details"})),
            story(json!({"action":"add_frame","id":"first","name":"First","story":"article","page":"page-1","rect":{"x_mm":10,"y_mm":10,"width_mm":80,"height_mm":40}})),
            story(json!({"action":"add_frame","id":"second","name":"Next","story":"article","page":"later","rect":{"x_mm":10,"y_mm":10,"width_mm":80,"height_mm":40}})),
            index(json!({"action":"set_reference","id":"cafe","story":"article","offset":16,"topic":"Café"})),
            index(json!({"action":"set_reference","id":"cafe2","story":"article","offset":17,"topic":"café"})),
            index(json!({"action":"set_reference","id":"heading","story":"article","offset":0,"topic":"Anchor"})),
        ]).unwrap();
        document
    }

    fn text(document: &Document) -> String {
        document.publication_stories().unwrap()["stories"]
            .as_array()
            .unwrap()
            .iter()
            .find(|story| story["id"] == "index")
            .unwrap()["text"]
            .as_str()
            .unwrap()
            .into()
    }

    #[test]
    fn publication_index_tracks_reflow_page_order_and_source_offsets() {
        let mut document = fixture();
        assert_eq!(
            document.publication_index().unwrap()["references"][0]["page_number"],
            1
        );
        document.edit(&[index(json!({
            "action":"generate","story":"index","frame":"index-frame","page":"appendix","title":"Subject index",
            "rect":{"x_mm":10,"y_mm":10,"width_mm":90,"height_mm":100},
        }))]).unwrap();
        assert_eq!(text(&document), "Subject index\nA\nAnchor  1\nC\nCafé  1");

        document.edit(&[story(json!({
            "action":"set_frame","id":"first","rect":{"x_mm":10,"y_mm":10,"width_mm":80,"height_mm":9},
        }))]).unwrap();
        let result = document.publication_index().unwrap();
        assert_eq!(result["references"][0]["page_number"], 2);
        assert_eq!(result["references"][2]["page_number"], 1);
        assert_eq!(result["needs_refresh"], true);
        document
            .edit(&[index(json!({"action":"refresh"}))])
            .unwrap();
        assert_eq!(text(&document), "Subject index\nA\nAnchor  1\nC\nCafé  2");

        document
            .edit(&[json!({"op":"publication","edit":{"action":"move_page","id":"later","at":1}})])
            .unwrap();
        document
            .edit(&[index(json!({"action":"refresh"}))])
            .unwrap();
        assert_eq!(text(&document), "Subject index\nA\nAnchor  2\nC\nCafé  1");
        let saved = serde_json::to_value(&document).unwrap();
        let mut document: Document = serde_json::from_value(saved).unwrap();
        assert_eq!(
            document.publication_index().unwrap()["generated"]["story"],
            "index"
        );
        assert_eq!(
            document.publication_index().unwrap()["needs_refresh"],
            false
        );

        document.edit(&[story(json!({"action":"set_story","id":"article","text":"Note\nHeading\nResidue\nCafé details"}))]).unwrap();
        assert_eq!(
            document.publication_index().unwrap()["references"][0]["offset"],
            21
        );
        let stable = document.publication_info().unwrap();
        assert!(document.edit(&[story(json!({"action":"set_story","id":"article","text":"Note\nHeading\nResidue\nTea details"}))]).unwrap_err().contains("cover index reference"));
        assert_eq!(document.publication_info().unwrap(), stable);

        document
            .edit(&[story(json!({"action":"unlink_frame","id":"second"}))])
            .unwrap();
        assert_eq!(
            document.publication_index().unwrap()["references"][0]["page"],
            Value::Null
        );
        assert!(
            document
                .edit(&[index(json!({"action":"refresh"}))])
                .unwrap_err()
                .contains("overset")
        );
        assert_eq!(text(&document), "Subject index\nA\nAnchor  2\nC\nCafé  1");
    }
}
