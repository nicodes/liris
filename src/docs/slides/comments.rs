use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Deck, Document, validate_id};

const MAX_THREADS: usize = 128;
const MAX_REPLIES: usize = 16;
const MAX_BYTES: usize = 256 * 1024;
const MAX_TEXT: usize = 2048;
const MAX_AUTHOR: usize = 96;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
    author: String,
    text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Thread {
    id: String,
    pub(super) slide: String,
    point: [f64; 2],
    author: String,
    text: String,
    #[serde(default)]
    resolved: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    replies: Vec<Message>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum CommentEdit {
    Add {
        id: String,
        slide: String,
        point: [f64; 2],
        author: String,
        text: String,
    },
    Reply {
        id: String,
        author: String,
        text: String,
    },
    SetResolved {
        id: String,
        resolved: bool,
    },
    MovePin {
        id: String,
        point: [f64; 2],
    },
    Remove {
        id: String,
    },
}

fn message(author: &str, text: &str) -> Result<usize, String> {
    if author.trim() != author
        || author.is_empty()
        || author.len() > MAX_AUTHOR
        || author
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}'))
    {
        return Err(format!(
            "comment author needs 1 to {MAX_AUTHOR} UTF-8 bytes on one line"
        ));
    }
    if text.trim().is_empty()
        || text.len() > MAX_TEXT
        || text
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t'))
    {
        return Err(format!(
            "comment text needs 1 to {MAX_TEXT} UTF-8 bytes without unsupported control characters"
        ));
    }
    Ok(author.len() + text.len())
}

fn point([x, y]: [f64; 2]) -> Result<(), String> {
    if !(0.0..=960.0).contains(&x) || !(0.0..=540.0).contains(&y) {
        return Err(
            "comment pin must be within 0–960 × 0–540 slide points, measured from the top left"
                .into(),
        );
    }
    Ok(())
}

impl Deck {
    pub(super) fn validate_comments(&self, slide_ids: &HashSet<&str>) -> Result<(), String> {
        if self.comments.len() > MAX_THREADS {
            return Err(format!(
                "slide decks allow at most {MAX_THREADS} comment threads"
            ));
        }
        let mut ids = HashSet::new();
        let mut bytes = 0;
        for thread in &self.comments {
            if thread.id.len() > 64 || validate_id(&thread.id).is_err() || !ids.insert(&thread.id) {
                return Err(
                    "comment thread requires a unique stable ID of at most 64 ASCII characters"
                        .into(),
                );
            }
            if !slide_ids.contains(thread.slide.as_str()) {
                return Err(format!(
                    "comment thread {:?} uses unknown slide {:?}",
                    thread.id, thread.slide
                ));
            }
            point(thread.point)?;
            bytes += thread.id.len() + message(&thread.author, &thread.text)?;
            if thread.replies.len() > MAX_REPLIES {
                return Err(format!(
                    "comment threads allow at most {MAX_REPLIES} replies"
                ));
            }
            for reply in &thread.replies {
                bytes += message(&reply.author, &reply.text)?;
            }
            if bytes > MAX_BYTES {
                return Err("deck comments exceed 256 KiB of saved text".into());
            }
        }
        Ok(())
    }

    fn comment_index(&self, id: &str) -> Result<usize, String> {
        self.comments
            .iter()
            .position(|thread| thread.id == id)
            .ok_or_else(|| format!("unknown slide comment {id:?}"))
    }
}

impl Document {
    /// Reads local review threads in current deck order and saved order within each slide.
    pub fn read_slide_comments(
        &self,
        slide: Option<&str>,
        navigation: Option<(&str, bool)>,
    ) -> Result<Value, String> {
        let deck = self
            .docs
            .as_ref()
            .and_then(|docs| docs.deck.as_ref())
            .ok_or("document has no slide deck")?;
        if let Some(slide) = slide {
            deck.index(slide)?;
        }
        let slides = deck.slides.iter().enumerate()
            .map(|(index, item)| json!({"id":item.id,"number":index+1,"title":item.title,"hidden":item.hidden}))
            .collect::<Vec<_>>();
        let ordered = deck
            .slides
            .iter()
            .filter(|item| slide.is_none_or(|id| item.id == id))
            .flat_map(|item| {
                deck.comments
                    .iter()
                    .filter(|thread| thread.slide == item.id)
            })
            .collect::<Vec<_>>();
        let mut result = json!({"slides":slides,"threads":ordered});
        if let Some((id, forward)) = navigation {
            let index = ordered
                .iter()
                .position(|thread| thread.id == id)
                .ok_or("unknown comment in this review scope")?;
            let target = if forward {
                ordered.get(index + 1)
            } else {
                index.checked_sub(1).and_then(|index| ordered.get(index))
            };
            result["target"] = json!(target);
        }
        Ok(result)
    }

    pub(crate) fn edit_slide_comments(&mut self, edit: CommentEdit) -> Result<(), String> {
        let deck = self.deck_mut()?;
        match edit {
            CommentEdit::Add {
                id,
                slide,
                point,
                author,
                text,
            } => {
                if deck.comments.iter().any(|entry| entry.id == id) {
                    return Err(format!("slide comment {id:?} already exists"));
                }
                deck.comments.push(Thread {
                    id,
                    slide,
                    point,
                    author,
                    text,
                    resolved: false,
                    replies: Vec::new(),
                });
            }
            CommentEdit::Reply { id, author, text } => {
                let index = deck.comment_index(&id)?;
                let thread = &mut deck.comments[index];
                if thread.resolved {
                    return Err("reopen the comment before replying".into());
                }
                thread.replies.push(Message { author, text });
            }
            CommentEdit::SetResolved { id, resolved } => {
                let index = deck.comment_index(&id)?;
                deck.comments[index].resolved = resolved;
            }
            CommentEdit::MovePin { id, point } => {
                let index = deck.comment_index(&id)?;
                deck.comments[index].point = point;
            }
            CommentEdit::Remove { id } => {
                let index = deck.comment_index(&id)?;
                deck.comments.remove(index);
            }
        }
        Ok(())
    }
}
