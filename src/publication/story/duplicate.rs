use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use super::{StoryBook, tables::MAX_TABLES};
use crate::publication::duplicate::FreshIds;

impl StoryBook {
    pub(in crate::publication) fn reserve_copy_ids(&self, ids: &mut BTreeSet<String>) {
        ids.extend(self.stories.iter().map(|story| story.id.clone()));
        ids.extend(self.frames.iter().map(|frame| frame.id.clone()));
        ids.extend(self.tables.iter().map(|table| table.id.clone()));
    }

    pub(in crate::publication) fn duplicate_publication_threads(
        &mut self,
        pages: &BTreeMap<String, String>,
        ids: &mut FreshIds,
    ) -> Result<Value, String> {
        let selected: BTreeMap<_, _> = self
            .frames
            .iter()
            .filter(|frame| pages.contains_key(&frame.page))
            .map(|frame| (frame.id.as_str(), frame))
            .collect();
        let stories: Vec<_> = self
            .stories
            .iter()
            .filter(|story| {
                story
                    .frames
                    .iter()
                    .any(|id| selected.contains_key(id.as_str()))
            })
            .collect();
        let mut mapped = BTreeMap::new();
        let mut frame_map = BTreeMap::new();
        let mut frames = Vec::new();
        for (id, frame) in &selected {
            let mut copy = (**frame).clone();
            copy.id = ids.next("frame");
            copy.page.clone_from(&pages[&frame.page]);
            frame_map.insert((*id).to_owned(), copy.id.clone());
            frames.push(copy);
        }
        let mut story_copies = Vec::new();
        for story in stories {
            if story.frames.iter().any(|id| !frame_map.contains_key(id)) {
                return Err(format!(
                    "Story {:?} is threaded outside the selected pages. Copy the complete thread together",
                    story.id
                ));
            }
            if self.index.uses_story(&story.id) {
                return Err(format!(
                    "Story {:?} carries index references or generated index text",
                    story.id
                ));
            }
            let mut copy = (*story).clone();
            copy.id = ids.next("story");
            copy.frames = story
                .frames
                .iter()
                .map(|id| frame_map[id].clone())
                .collect();
            mapped.insert(story.id.clone(), copy.id.clone());
            story_copies.push(copy);
        }
        let mut table_map = BTreeMap::new();
        let mut tables = Vec::new();
        for table in self
            .tables
            .iter()
            .filter(|table| mapped.contains_key(&table.story))
        {
            let mut copy = table.clone();
            copy.id = ids.next("table");
            copy.story.clone_from(&mapped[&table.story]);
            table_map.insert(table.id.clone(), copy.id.clone());
            tables.push(copy);
        }
        if self.tables.len() + tables.len() > MAX_TABLES {
            return Err("The copies would exceed the publication table limit".into());
        }
        self.frames.extend(frames);
        self.stories.extend(story_copies);
        self.tables.extend(tables);
        self.flow = Default::default();
        Ok(json!({"stories":mapped,"frames":frame_map,"tables":table_map}))
    }
}
