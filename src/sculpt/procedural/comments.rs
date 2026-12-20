use std::{collections::HashSet, fmt};

use serde::{
    Deserialize, Deserializer, Serialize,
    de::{self, IgnoredAny, SeqAccess, Visitor},
};
use serde_json::{Value, json};

use crate::{Document, valid_layer_id};

use super::MaterialGraph;

pub(super) const MAX_COMMENTS: usize = 32;
pub(super) const MAX_TEXT_CHARS: usize = 600;
const MAX_ID_LEN: usize = 48;
const MAX_POSITION: i32 = 4096;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Comment {
    id: String,
    text: String,
    at: [i32; 2],
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Edit {
    Add {
        id: String,
        text: String,
        at: [i32; 2],
    },
    Set {
        id: String,
        #[serde(default, deserialize_with = "crate::present")]
        text: Option<String>,
        #[serde(default, deserialize_with = "crate::present")]
        at: Option<[i32; 2]>,
    },
    Delete {
        id: String,
    },
}

struct List;

impl<'de> Visitor<'de> for List {
    type Value = Vec<Comment>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "up to {MAX_COMMENTS} material graph comments")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<Self::Value, A::Error> {
        let mut comments = Vec::new();
        while comments.len() < MAX_COMMENTS {
            let Some(comment) = sequence.next_element()? else {
                return Ok(comments);
            };
            comments.push(comment);
        }
        if sequence.next_element::<IgnoredAny>()?.is_some() {
            return Err(de::Error::custom("Too many material graph comments"));
        }
        Ok(comments)
    }
}

pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Comment>, D::Error> {
    d.deserialize_seq(List)
}

fn validate_content(text: &str, at: [i32; 2]) -> Result<(), String> {
    if text.trim().is_empty()
        || text.len() > MAX_TEXT_CHARS * 4
        || text.chars().count() > MAX_TEXT_CHARS
        || text
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t'))
    {
        return Err(format!(
            "Enter 1–{MAX_TEXT_CHARS} characters of comment text. Tabs and newlines are supported."
        ));
    }
    if at
        .iter()
        .any(|position| !(-MAX_POSITION..=MAX_POSITION).contains(position))
    {
        return Err(format!(
            "Comment coordinates must fall between -{MAX_POSITION} and {MAX_POSITION}"
        ));
    }
    Ok(())
}

impl MaterialGraph {
    pub(super) fn validate_comments(&self) -> Result<(), String> {
        if self.comments.len() > MAX_COMMENTS {
            return Err(format!(
                "A material graph supports up to {MAX_COMMENTS} comments"
            ));
        }
        let mut ids = HashSet::new();
        for comment in &self.comments {
            if comment.id.len() > MAX_ID_LEN
                || !valid_layer_id(&comment.id)
                || !ids.insert(&comment.id)
            {
                return Err(format!(
                    "Invalid or duplicate material comment ID {:?}",
                    comment.id
                ));
            }
            validate_content(&comment.text, comment.at)?;
        }
        Ok(())
    }

    pub(super) fn edit_comments(&mut self, edit: Edit) -> Result<(), String> {
        match edit {
            Edit::Add { id, text, at } => {
                if self.comments.len() >= MAX_COMMENTS {
                    return Err(format!(
                        "A material graph supports up to {MAX_COMMENTS} comments"
                    ));
                }
                self.comments.push(Comment { id, text, at });
            }
            Edit::Set { id, text, at } => {
                let comment = self
                    .comments
                    .iter_mut()
                    .find(|comment| comment.id == id)
                    .ok_or_else(|| format!("Unknown material comment {id:?}"))?;
                if text.as_ref().is_none_or(|text| text == &comment.text)
                    && at.is_none_or(|at| at == comment.at)
                {
                    return Err("Nothing about this material comment changed".into());
                }
                if let Some(text) = text {
                    comment.text = text;
                }
                if let Some(at) = at {
                    comment.at = at;
                }
            }
            Edit::Delete { id } => {
                let index = self
                    .comments
                    .iter()
                    .position(|comment| comment.id == id)
                    .ok_or_else(|| format!("Unknown material comment {id:?}"))?;
                self.comments.remove(index);
            }
        }
        self.validate_comments()
    }
}

impl Document {
    /// Inspects spatial graph comments without evaluating the material.
    pub fn material_comments(&self) -> Result<Value, String> {
        let graph = self.material_graph()?;
        Ok(json!({"comments":graph.comments}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MaterialOutput;

    fn graph() -> Document {
        let mut doc = Document::new(25, 25).unwrap();
        doc.edit(&[json!({"op":"edit_material","edit":{"action":"new","name":"Gravel","preset":"sbs","seed":9}})]).unwrap();
        doc
    }

    fn edit(change: Value) -> Value {
        json!({"op":"edit_material","edit":{"action":"comments","edit":change}})
    }

    #[test]
    fn comments_round_trip_and_keep_render_and_acknowledged_sbs_identical() {
        let mut doc = graph();
        let png = doc
            .material_map_png(MaterialOutput::Roughness, 16, 16, 8)
            .unwrap();
        let plain = doc.material_sbs(false).unwrap();
        let text = "Light <dry> & wet\nKeep\tgrain";
        doc.edit(&[edit(
            json!({"action":"add","id":"grain","at":[-50,75],"text":text}),
        )])
        .unwrap();
        doc.edit(&[edit(json!({"action":"set","id":"grain","at":[-84,108]}))])
            .unwrap();
        let bytes = serde_json::to_vec(&doc).unwrap();
        let doc: Document = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            doc.material_comments().unwrap()["comments"],
            json!([{"id":"grain","at":[-84,108],"text":text}])
        );
        assert_eq!(
            doc.material_map_png(MaterialOutput::Roughness, 16, 16, 8)
                .unwrap(),
            png
        );
        assert_eq!(
            doc.material_sbs_report().unwrap()["requires_allow_loss"],
            true
        );
        assert!(doc.material_sbs(false).is_err());
        assert_eq!(doc.material_sbs(true).unwrap(), plain);
    }

    #[test]
    fn invalid_comment_edits_and_late_batch_failure_are_atomic() {
        let mut doc = graph();
        let good = edit(json!({"action":"add","id":"note","at":[0,0],"text":"Note"}));
        doc.edit(std::slice::from_ref(&good)).unwrap();
        let bytes = serde_json::to_vec(&doc).unwrap();
        for invalid in [
            good,
            edit(json!({"action":"set","id":"note","at":[5000,0]})),
            edit(json!({"action":"set","id":"note","text":"  "})),
            edit(json!({"action":"set","id":"note","text":null})),
            edit(json!({"action":"set","id":"note","text":"a\u{0000}b"})),
            edit(json!({"action":"set","id":"note","text":"n".repeat(601)})),
            edit(json!({"action":"delete","id":"absent"})),
        ] {
            assert!(
                doc.edit(&[
                    edit(json!({"action":"set","id":"note","at":[20,10]})),
                    invalid
                ])
                .is_err()
            );
            assert_eq!(serde_json::to_vec(&doc).unwrap(), bytes);
        }
        doc.edit(&[edit(json!({"action":"delete","id":"note"}))])
            .unwrap();
        assert_eq!(doc.material_comments().unwrap()["comments"], json!([]));
        assert!(
            !doc.material_sbs_report().unwrap()["requires_allow_loss"]
                .as_bool()
                .unwrap()
        );
    }
}
