use std::collections::HashSet;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use crate::Document;

use super::bounded_list;

pub const PHOTO_FIELDS_MAX_TARGETS: usize = 32;
pub const PHOTO_FIELDS_MAX_KEYWORDS: usize = 24;
pub const PHOTO_FIELD_TEXT_LIMIT: usize = 160;
pub const PHOTO_FIELD_CAPTION_LIMIT: usize = 2048;
pub const PHOTO_FIELD_KEYWORD_LIMIT: usize = 60;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Editorial {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) caption: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) creator: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) copyright: Option<String>,
    #[serde(
        default,
        deserialize_with = "keywords",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub(super) keywords: Vec<String>,
}

fn keywords<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    bounded_list::<D, String, PHOTO_FIELDS_MAX_KEYWORDS>(d)
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Field {
    Title,
    Caption,
    Creator,
    Copyright,
    Keywords,
}

const FIELDS: [Field; 5] = [
    Field::Title,
    Field::Caption,
    Field::Creator,
    Field::Copyright,
    Field::Keywords,
];

impl Editorial {
    pub(super) fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        let text = |value: &str, limit, multiline| {
            !value.trim().is_empty()
                && value.chars().count() <= limit
                && value
                    .chars()
                    .all(|c| !c.is_control() || (multiline && c == '\n'))
        };
        for (name, value, limit, multiline) in [
            ("title", &self.title, PHOTO_FIELD_TEXT_LIMIT, false),
            ("caption", &self.caption, PHOTO_FIELD_CAPTION_LIMIT, true),
            ("creator", &self.creator, PHOTO_FIELD_TEXT_LIMIT, false),
            ("copyright", &self.copyright, PHOTO_FIELD_TEXT_LIMIT, false),
        ] {
            if value
                .as_deref()
                .is_some_and(|value| !text(value, limit, multiline))
            {
                return Err(format!(
                    "Editorial {name} must be nonblank text of up to {limit} characters; use null to clear it"
                ));
            }
        }
        if self.keywords.len() > PHOTO_FIELDS_MAX_KEYWORDS
            || self
                .keywords
                .iter()
                .any(|value| !text(value, PHOTO_FIELD_KEYWORD_LIMIT, false))
        {
            return Err(format!(
                "Use at most {PHOTO_FIELDS_MAX_KEYWORDS} nonblank keywords, up to {PHOTO_FIELD_KEYWORD_LIMIT} characters each"
            ));
        }
        if self.keywords.iter().collect::<HashSet<_>>().len() != self.keywords.len() {
            return Err("Editorial keywords must be unique".into());
        }
        Ok(())
    }

    fn value(&self, field: Field) -> Value {
        match field {
            Field::Title => json!(self.title),
            Field::Caption => json!(self.caption),
            Field::Creator => json!(self.creator),
            Field::Copyright => json!(self.copyright),
            Field::Keywords => json!(self.keywords),
        }
    }

    fn copy(&mut self, source: &Self, fields: &[Field]) {
        for field in fields {
            match field {
                Field::Title => self.title.clone_from(&source.title),
                Field::Caption => self.caption.clone_from(&source.caption),
                Field::Creator => self.creator.clone_from(&source.creator),
                Field::Copyright => self.copyright.clone_from(&source.copyright),
                Field::Keywords => self.keywords.clone_from(&source.keywords),
            }
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Patch {
    #[serde(default, deserialize_with = "nullable")]
    title: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable")]
    caption: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable")]
    creator: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable")]
    copyright: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable_keywords")]
    keywords: Option<Vec<String>>,
}

fn nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::deserialize(d).map(Some)
}

fn nullable_keywords<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    #[derive(Deserialize)]
    struct List(#[serde(deserialize_with = "keywords")] Vec<String>);
    Option::<List>::deserialize(d)
        .map(|values| Some(values.map(|List(list)| list).unwrap_or_default()))
}

impl Patch {
    fn apply(self, before: &Editorial) -> Result<Editorial, String> {
        if self.title.is_none()
            && self.caption.is_none()
            && self.creator.is_none()
            && self.copyright.is_none()
            && self.keywords.is_none()
        {
            return Err("Supply at least one editorial field".into());
        }
        let next = Editorial {
            title: self.title.unwrap_or_else(|| before.title.clone()),
            caption: self.caption.unwrap_or_else(|| before.caption.clone()),
            creator: self.creator.unwrap_or_else(|| before.creator.clone()),
            copyright: self.copyright.unwrap_or_else(|| before.copyright.clone()),
            keywords: self.keywords.unwrap_or_else(|| before.keywords.clone()),
        };
        next.validate()?;
        Ok(next)
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Action {
    Set {
        id: String,
        fields: Patch,
    },
    Copy {
        source: String,
        #[serde(deserialize_with = "targets")]
        targets: Vec<String>,
        #[serde(deserialize_with = "fields")]
        fields: Vec<Field>,
    },
}

/// One previewable Photo editorial field edit or selective transfer.
#[derive(Debug, Deserialize)]
#[serde(transparent)]
pub struct PhotoCatalogFieldEdit(Action);

fn targets<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    bounded_list::<D, String, PHOTO_FIELDS_MAX_TARGETS>(d)
}

fn fields<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Field>, D::Error> {
    bounded_list::<D, Field, 5>(d)
}

struct Plan {
    review: Value,
    edits: Vec<(usize, Editorial)>,
}

impl Document {
    fn plan_photo_catalog_fields(&self, edit: PhotoCatalogFieldEdit) -> Result<Plan, String> {
        let photos = &self.photo_library.photos;
        let mut rows = Vec::new();
        let mut edits = Vec::new();
        let mut review = json!({});
        let mut add = |index: usize, next: Editorial, fields: &[Field]| {
            let photo = &photos[index];
            let differences: Vec<_> = fields
                .iter()
                .filter_map(|&field| {
                    let before = photo.editorial.value(field);
                    let after = next.value(field);
                    (before != after).then(|| json!({"field":field,"before":before,"after":after}))
                })
                .collect();
            if !differences.is_empty() {
                edits.push((index, next));
            }
            rows.push(json!({"id":photo.id,"name":photo.name,"differences":differences}));
        };
        match edit.0 {
            Action::Set { id, fields } => {
                let index = self.photo_library.photo_index(&id)?;
                add(index, fields.apply(&photos[index].editorial)?, &FIELDS);
                review["action"] = json!("set");
            }
            Action::Copy {
                source,
                targets,
                fields,
            } => {
                if targets.is_empty() || fields.is_empty() {
                    return Err(
                        "Select at least one destination photo and one editorial field".into(),
                    );
                }
                if targets.iter().collect::<HashSet<_>>().len() != targets.len()
                    || targets.contains(&source)
                {
                    return Err("Destination photos must be unique and exclude the source".into());
                }
                if fields.iter().collect::<HashSet<_>>().len() != fields.len() {
                    return Err("Select each editorial field only once".into());
                }
                let from = &photos[self.photo_library.photo_index(&source)?];
                for id in targets {
                    let index = self.photo_library.photo_index(&id)?;
                    let mut next = photos[index].editorial.clone();
                    next.copy(&from.editorial, &fields);
                    next.validate()?;
                    add(index, next, &fields);
                }
                review["action"] = json!("copy");
                review["source"] = json!({"id":from.id,"name":from.name});
                review["fields"] = json!(fields);
            }
        }
        review["targets"] = json!(rows);
        review["changed_targets"] = json!(edits.len());
        Ok(Plan { review, edits })
    }

    /// Review exactly which catalog fields would change without writing the project.
    pub fn preview_photo_catalog_fields(
        &self,
        edit: PhotoCatalogFieldEdit,
    ) -> Result<Value, String> {
        self.plan_photo_catalog_fields(edit).map(|plan| plan.review)
    }

    pub(crate) fn edit_photo_catalog_fields(
        &mut self,
        edit: PhotoCatalogFieldEdit,
    ) -> Result<(), String> {
        let Plan { edits, .. } = self.plan_photo_catalog_fields(edit)?;
        if edits.is_empty() {
            return Err("The reviewed editorial fields are already up to date".into());
        }
        for (index, editorial) in edits {
            self.photo_library.photos[index].editorial = editorial;
        }
        Ok(())
    }
}
