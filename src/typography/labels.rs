use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Document, valid_layer_id};

const MAX_LABELS: usize = 128;
const MAX_FILTERS: usize = 32;
const MAX_TAGS: usize = 12;
const MAX_TAG_CHARS: usize = 48;
const MAX_NAME_CHARS: usize = 80;
const FAVORITES: &str = "@favorites";

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FontLabels {
    families: Vec<FamilyLabels>,
    filters: Vec<Filter>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
struct Family {
    family: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    identity: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct FamilyLabels {
    key: Family,
    tags: Vec<String>,
    favorite: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Filter {
    id: String,
    name: String,
    tags: Vec<String>,
    tag_match: TagMatch,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    favorite: Option<bool>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum TagMatch {
    All,
    Any,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum FontLabelEdit {
    SetFamily {
        font: String,
        tags: Vec<String>,
        favorite: bool,
    },
    SaveFilter(Filter),
    RemoveFilter {
        id: String,
    },
}

fn label(value: &str, max: usize) -> bool {
    !value.is_empty()
        && value.trim() == value
        && value.len() <= max * 4
        && value.chars().count() <= max
        && !value
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}'))
}

fn check_tags(tags: &[String]) -> Result<(), String> {
    if tags.len() > MAX_TAGS
        || !tags.iter().all(|tag| label(tag, MAX_TAG_CHARS))
        || tags.iter().collect::<BTreeSet<_>>().len() != tags.len()
    {
        return Err("Provide up to 12 distinct tags of 1–48 printable characters with no leading or trailing whitespace".into());
    }
    Ok(())
}

impl Family {
    fn embedded(family: &str, digest: &str) -> Self {
        Self {
            family: family.into(),
            identity: if family == "Embedded Font" {
                digest.into()
            } else {
                String::new()
            },
        }
    }

    fn valid(&self) -> bool {
        !self.family.is_empty()
            && self.family.len() <= 256
            && self.family.trim() == self.family
            && !self.family.chars().any(char::is_control)
            && if self.family == "Embedded Font" {
                self.identity.len() == 64
                    && self
                        .identity
                        .bytes()
                        .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
            } else {
                self.identity.is_empty()
            }
    }
}

impl Filter {
    fn validate(&self) -> Result<(), String> {
        if !valid_layer_id(&self.id) || self.id.len() > 64 || !label(&self.name, MAX_NAME_CHARS) {
            return Err(
                "Use a valid filter ID of up to 64 bytes and a printable name of 1–80 characters"
                    .into(),
            );
        }
        check_tags(&self.tags)?;
        if self.tags.is_empty() && self.favorite.is_none() {
            return Err(
                "A smart font filter needs at least one tag or a favorite condition".into(),
            );
        }
        Ok(())
    }

    fn matches(&self, tags: &[String], favorite: bool) -> bool {
        if self.favorite.is_some_and(|required| required != favorite) {
            return false;
        }
        self.tags.is_empty()
            || match self.tag_match {
                TagMatch::All => self.tags.iter().all(|tag| tags.contains(tag)),
                TagMatch::Any => self.tags.iter().any(|tag| tags.contains(tag)),
            }
    }
}

impl FontLabels {
    pub(crate) fn is_empty(&self) -> bool {
        self.families.is_empty() && self.filters.is_empty()
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.families.len() > MAX_LABELS || self.filters.len() > MAX_FILTERS {
            return Err(
                "Project supports up to 128 labeled font families and 32 smart font filters".into(),
            );
        }
        let mut families = BTreeSet::new();
        for entry in &self.families {
            check_tags(&entry.tags)?;
            if !entry.key.valid()
                || !families.insert(&entry.key)
                || (entry.tags.is_empty() && !entry.favorite)
            {
                return Err("Invalid or duplicate font family labels".into());
            }
        }
        let mut ids = BTreeSet::new();
        for filter in &self.filters {
            filter.validate()?;
            if !ids.insert(&filter.id) {
                return Err("Duplicate smart font filter ID".into());
            }
        }
        Ok(())
    }
}

impl Document {
    pub(crate) fn edit_font_labels(&mut self, edit: FontLabelEdit) -> Result<(), String> {
        let labels = &mut self.font_labels;
        match edit {
            FontLabelEdit::SetFamily {
                font,
                mut tags,
                favorite,
            } => {
                check_tags(&tags)?;
                let face = self.font_assets.get(&font)?;
                let key = Family::embedded(&face.family, &font);
                let existing = labels.families.iter().position(|entry| entry.key == key);
                if let Some(index) = existing {
                    labels.families.remove(index);
                }
                if favorite || !tags.is_empty() {
                    tags.sort();
                    labels.families.push(FamilyLabels {
                        key,
                        tags,
                        favorite,
                    });
                    labels.families.sort_by(|a, b| a.key.cmp(&b.key));
                }
            }
            FontLabelEdit::SaveFilter(mut filter) => {
                filter.validate()?;
                filter.tags.sort();
                if let Some(existing) = labels
                    .filters
                    .iter_mut()
                    .find(|entry| entry.id == filter.id)
                {
                    *existing = filter;
                } else {
                    labels.filters.push(filter);
                }
            }
            FontLabelEdit::RemoveFilter { id } => {
                let index = labels
                    .filters
                    .iter()
                    .position(|entry| entry.id == id)
                    .ok_or("Unknown smart font filter")?;
                labels.filters.remove(index);
            }
        }
        labels.validate()
    }

    /// Lists real embedded project font families or evaluates a saved filter live.
    pub fn read_project_font_labels(&self, view: Option<&str>) -> Result<Value, String> {
        let filters = &self.font_labels.filters;
        let selected = match view {
            None | Some(FAVORITES) => None,
            Some(id) => Some(
                filters
                    .iter()
                    .find(|filter| filter.id == id)
                    .ok_or("Unknown smart font filter")?,
            ),
        };
        let mut groups: BTreeMap<Family, Vec<Value>> = BTreeMap::new();
        for (digest, font) in self.font_assets.iter() {
            groups
                .entry(Family::embedded(&font.family, digest))
                .or_default()
                .push(
                    json!({"font":digest,"style":font.style,"available_axes":font.axes.as_slice()}),
                );
        }
        let mut counts = vec![0; filters.len()];
        let mut favorites = 0;
        let mut rows = Vec::new();
        let total_families = groups.len();
        for (key, faces) in groups {
            let labels = self
                .font_labels
                .families
                .iter()
                .find(|entry| entry.key == key);
            let tags = labels.map_or(&[][..], |entry| entry.tags.as_slice());
            let favorite = labels.is_some_and(|entry| entry.favorite);
            favorites += usize::from(favorite);
            for (filter, count) in filters.iter().zip(&mut counts) {
                *count += usize::from(filter.matches(tags, favorite));
            }
            if (view == Some(FAVORITES) && !favorite)
                || selected.is_some_and(|filter| !filter.matches(tags, favorite))
            {
                continue;
            }
            rows.push(json!({"family":key.family,"identity":key.identity,"tags":tags,"favorite":favorite,"faces":faces}));
        }
        let filters = filters
            .iter()
            .zip(counts)
            .map(|(filter, count)| {
                let mut row = json!(filter);
                row["family_count"] = json!(count);
                row
            })
            .collect::<Vec<_>>();
        Ok(
            json!({"families":rows,"family_count":total_families,"favorite_count":favorites,"filters":filters,"view":view}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::typography::font_fixture::{synthetic_ttf, synthetic_variable_ttf};
    use base64::{Engine, engine::general_purpose::STANDARD};

    fn edit(document: &mut Document, edit: Value) -> Result<(), String> {
        document.edit(&[json!({"op":"edit_font_labels","edit":edit})])
    }

    fn named(wire: &str, variable: bool) -> Vec<u8> {
        let mut bytes = if variable {
            synthetic_variable_ttf()
        } else {
            synthetic_ttf()
        };
        let encode = |name: &str| {
            name.encode_utf16()
                .flat_map(u16::to_be_bytes)
                .collect::<Vec<_>>()
        };
        let source = encode("Liris Fixture");
        let name = encode(wire);
        assert_eq!(source.len(), name.len());
        let start = bytes
            .windows(source.len())
            .position(|range| range == source)
            .unwrap();
        bytes[start..start + name.len()].copy_from_slice(&name);
        bytes
    }

    #[test]
    fn exact_family_labels_filter_live_faces_and_do_not_retain_unused_fonts() {
        let mut doc = Document::new(120, 60).unwrap();
        let old = doc.inspect();
        assert!(old.get("font_labels").is_none());
        let font = named("A\u{301}\u{327} Font Case", false);
        let second = named("A\u{301}\u{327} Font Case", true);
        let unrelated = named("A\u{327}\u{301} Font Case", false);
        doc.edit(&[
            json!({"op":"add_font_collection","id":"one","name":"One"}),
            json!({"op":"add_font_collection","id":"two","name":"Two"}),
            json!({"op":"add_font","collection":"one","font_data":STANDARD.encode(&font)}),
            json!({"op":"add_font","collection":"two","font_data":STANDARD.encode(unrelated)}),
        ])
        .unwrap();
        let id = super::super::pool::fingerprint(&font);
        let key = |tags: Value, favorite| json!({"action":"set_family","font":id,"tags":tags,"favorite":favorite});
        edit(&mut doc, key(json!(["Édition", "Poster"]), true)).unwrap();
        let saved = json!({"action":"save_filter","id":"posters","name":"Poster shortlist","tags":["Poster"],"tag_match":"all","favorite":true});
        edit(&mut doc, saved).unwrap();
        let report = doc.read_project_font_labels(Some("posters")).unwrap();
        assert_eq!(report["family_count"], 2);
        assert_eq!(report["families"].as_array().unwrap().len(), 1);
        assert_eq!(report["families"][0]["family"], "A\u{301}\u{327} Font Case");
        doc.edit(&[
            json!({"op":"add_font","collection":"two","font_data":STANDARD.encode(second)}),
        ])
        .unwrap();
        let report = doc.read_project_font_labels(Some("@favorites")).unwrap();
        assert_eq!(report["families"][0]["faces"].as_array().unwrap().len(), 2);
        assert!(edit(&mut doc, key(json!(["Poster", "Poster"]), true)).is_err());
        doc.edit(&[
            json!({"op":"remove_font_collection","id":"one"}),
            json!({"op":"remove_font_collection","id":"two"}),
        ])
        .unwrap();
        assert!(doc.font_assets.is_empty());
        assert_eq!(
            doc.read_project_font_labels(Some("posters")).unwrap()["families"],
            json!([])
        );
        doc.edit(&[
            json!({"op":"add_font_collection","id":"again","name":"Again"}),
            json!({"op":"add_font","collection":"again","font_data":STANDARD.encode(font)}),
        ])
        .unwrap();
        assert_eq!(
            doc.read_project_font_labels(Some("posters")).unwrap()["families"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        edit(&mut doc, key(json!([]), false)).unwrap();
        assert_eq!(
            doc.read_project_font_labels(Some("posters")).unwrap()["families"],
            json!([])
        );
    }
}
