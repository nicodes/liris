use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use super::{
    Flag, Label, Photo, PhotoLibrary, RatingOp, bounded_list, check_id, check_name, check_rating,
};
use crate::Document;

pub const PHOTO_MAX_SMART_ALBUMS: usize = 32;
pub const PHOTO_SMART_MAX_DEPTH: usize = 6;
pub const PHOTO_SMART_MAX_NODES: usize = 32;
pub const PHOTO_SMART_MAX_TEXT: usize = 160;

/// A named dynamic album. The predicate is saved and the membership is evaluated on read.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SmartAlbum {
    id: String,
    name: String,
    rule: Predicate,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Predicate {
    All {
        #[serde(deserialize_with = "rules")]
        rules: Vec<Predicate>,
    },
    Any {
        #[serde(deserialize_with = "rules")]
        rules: Vec<Predicate>,
    },
    Not {
        rule: Box<Predicate>,
    },
    Rating {
        op: RatingOp,
        value: u8,
    },
    Flag {
        value: Flag,
    },
    Label {
        value: Label,
    },
    Text {
        field: TextField,
        value: String,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum TextField {
    Name,
    Title,
    Caption,
    Creator,
    Copyright,
    Keyword,
}

fn rules<'de, D: Deserializer<'de>>(de: D) -> Result<Vec<Predicate>, D::Error> {
    bounded_list::<D, Predicate, PHOTO_SMART_MAX_NODES>(de)
}

pub(super) fn deserialize<'de, D: Deserializer<'de>>(de: D) -> Result<Vec<SmartAlbum>, D::Error> {
    bounded_list::<D, SmartAlbum, PHOTO_MAX_SMART_ALBUMS>(de)
}

/// Create, replace or remove one saved smart album by stable ID.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(transparent)]
pub struct PhotoSmartAlbumEdit(Edit);

#[derive(Clone, Copy)]
enum Operation {
    Create,
    Update(usize),
    Remove(usize),
}

impl Operation {
    fn name(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Update(_) => "update",
            Self::Remove(_) => "remove",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Edit {
    Create {
        id: String,
        name: String,
        rule: Predicate,
    },
    Update {
        id: String,
        name: String,
        rule: Predicate,
    },
    Remove {
        id: String,
    },
}

impl Predicate {
    fn validate(&self) -> Result<(), String> {
        self.check(1, &mut 0)
    }

    fn check(&self, depth: usize, nodes: &mut usize) -> Result<(), String> {
        *nodes += 1;
        if depth > PHOTO_SMART_MAX_DEPTH || *nodes > PHOTO_SMART_MAX_NODES {
            return Err(format!(
                "Smart albums support up to {PHOTO_SMART_MAX_DEPTH} levels and {PHOTO_SMART_MAX_NODES} predicate nodes."
            ));
        }
        match self {
            Self::All { rules } | Self::Any { rules } => {
                if rules.is_empty() {
                    return Err("A smart album group needs at least one rule.".into());
                }
                for rule in rules {
                    rule.check(depth + 1, nodes)?;
                }
            }
            Self::Not { rule } => rule.check(depth + 1, nodes)?,
            Self::Rating { value, .. } => check_rating(*value)?,
            Self::Text { value, .. } => {
                if value.trim().is_empty()
                    || value.chars().count() > PHOTO_SMART_MAX_TEXT
                    || value.chars().any(char::is_control)
                {
                    return Err(format!(
                        "Smart album text needs 1–{PHOTO_SMART_MAX_TEXT} nonblank characters without controls."
                    ));
                }
            }
            Self::Flag { .. } | Self::Label { .. } => {}
        }
        Ok(())
    }

    fn matches(&self, photo: &Photo) -> bool {
        match self {
            Self::All { rules } => rules.iter().all(|rule| rule.matches(photo)),
            Self::Any { rules } => rules.iter().any(|rule| rule.matches(photo)),
            Self::Not { rule } => !rule.matches(photo),
            Self::Rating { op, value } => match op {
                RatingOp::AtLeast => photo.rating >= *value,
                RatingOp::Exactly => photo.rating == *value,
                RatingOp::AtMost => photo.rating <= *value,
            },
            Self::Flag { value } => photo.flag == *value,
            Self::Label { value } => photo.label == *value,
            Self::Text { field, value } => {
                let needle = value.to_lowercase();
                let contains = |text: &str| text.to_lowercase().contains(&needle);
                match field {
                    TextField::Name => contains(&photo.name),
                    TextField::Title => photo.editorial.title.as_deref().is_some_and(contains),
                    TextField::Caption => photo.editorial.caption.as_deref().is_some_and(contains),
                    TextField::Creator => photo.editorial.creator.as_deref().is_some_and(contains),
                    TextField::Copyright => {
                        photo.editorial.copyright.as_deref().is_some_and(contains)
                    }
                    TextField::Keyword => {
                        photo.editorial.keywords.iter().any(|text| contains(text))
                    }
                }
            }
        }
    }
}

impl PhotoLibrary {
    pub(super) fn smart_album_index(&self, id: &str) -> Result<usize, String> {
        self.smart_albums
            .iter()
            .position(|album| album.id == id)
            .ok_or_else(|| format!("Unknown smart photo album {id:?}."))
    }

    pub(super) fn has_album(&self, id: &str) -> bool {
        self.albums.iter().any(|album| album.id == id) || self.smart_album_index(id).is_ok()
    }

    pub(super) fn selected_album_members(
        &self,
        id: &str,
    ) -> Result<std::collections::HashSet<&str>, String> {
        if let Ok(index) = self.album_index(id) {
            return Ok(self.albums[index]
                .photos
                .iter()
                .map(String::as_str)
                .collect());
        }
        let index = self
            .smart_album_index(id)
            .map_err(|_| format!("unknown photo album {id:?}"))?;
        Ok(self
            .smart_album_matches(&self.smart_albums[index].rule)
            .collect())
    }

    fn smart_album_matches<'a>(&'a self, rule: &'a Predicate) -> impl Iterator<Item = &'a str> {
        self.photos
            .iter()
            .filter(move |photo| rule.matches(photo))
            .map(|photo| photo.id.as_str())
    }

    pub(super) fn validate_smart_albums(
        &self,
        ids: &std::collections::HashSet<&str>,
    ) -> Result<(), String> {
        if self.smart_albums.len() > PHOTO_MAX_SMART_ALBUMS {
            return Err("Too many saved smart photo albums.".into());
        }
        let mut smart_ids = std::collections::HashSet::new();
        for album in &self.smart_albums {
            check_id(&album.id)?;
            check_name(&album.name, false)?;
            if ids.contains(album.id.as_str()) || !smart_ids.insert(album.id.as_str()) {
                return Err(format!("Duplicate photo album ID {:?}.", album.id));
            }
            album.rule.validate()?;
        }
        Ok(())
    }

    fn smart_album_edit(&self, edit: &Edit) -> Result<(Operation, SmartAlbum), String> {
        let (id, name, rule, operation) = match edit {
            Edit::Create { id, name, rule } => {
                if self.smart_albums.len() == PHOTO_MAX_SMART_ALBUMS {
                    return Err(format!(
                        "The catalog supports at most {PHOTO_MAX_SMART_ALBUMS} smart albums."
                    ));
                }
                if self.has_album(id) {
                    return Err(format!("Photo album {id:?} already exists."));
                }
                (id, name, rule, Operation::Create)
            }
            Edit::Update { id, name, rule } => (
                id,
                name,
                rule,
                Operation::Update(self.smart_album_index(id)?),
            ),
            Edit::Remove { id } => {
                let index = self.smart_album_index(id)?;
                if let Some(filter) = self
                    .filters
                    .iter()
                    .find(|filter| filter.query.album.as_deref() == Some(id))
                {
                    return Err(format!(
                        "Smart album {id:?} is used by saved filter {:?}. Remove the filter first.",
                        filter.id
                    ));
                }
                return Ok((Operation::Remove(index), self.smart_albums[index].clone()));
            }
        };
        check_id(id)?;
        check_name(name, false)?;
        rule.validate()?;
        Ok((
            operation,
            SmartAlbum {
                id: id.clone(),
                name: name.clone(),
                rule: rule.clone(),
            },
        ))
    }
}

impl Document {
    /// Reads saved smart-album definitions, or matches for one selected album.
    pub fn read_photo_smart_albums(&self, id: Option<&str>) -> Result<Value, String> {
        let library = &self.photo_library;
        let album = id
            .map(|id| {
                let album = &library.smart_albums[library.smart_album_index(id)?];
                Ok::<_, String>(json!({"id":album.id,"name":album.name,"rule":album.rule,
                "photo_ids":library.smart_album_matches(&album.rule).collect::<Vec<_>>() }))
            })
            .transpose()?;
        Ok(json!({"smart_albums":library.smart_albums,"album":album}))
    }

    /// Previews the current matches of a proposed smart-album edit without changing membership.
    pub fn preview_photo_smart_album(&self, edit: &PhotoSmartAlbumEdit) -> Result<Value, String> {
        let library = &self.photo_library;
        let (operation, album) = library.smart_album_edit(&edit.0)?;
        let photo_ids: Vec<_> = library.smart_album_matches(&album.rule).collect();
        Ok(
            json!({"action":operation.name(),"album":album,"photo_ids":photo_ids,"count":photo_ids.len()}),
        )
    }

    pub(crate) fn edit_photo_smart_album(
        &mut self,
        edit: &PhotoSmartAlbumEdit,
    ) -> Result<(), String> {
        let library = &mut self.photo_library;
        let (operation, album) = library.smart_album_edit(&edit.0)?;
        match operation {
            Operation::Remove(i) => {
                library.smart_albums.remove(i);
            }
            Operation::Update(i) => library.smart_albums[i] = album,
            Operation::Create => library.smart_albums.push(album),
        }
        Ok(())
    }
}
