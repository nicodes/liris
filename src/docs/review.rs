use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::{Docs, Document, Paragraph, ParagraphStyle, Run, validate_id, validate_text};
use crate::present;

const MAX_CHANGES: usize = 512;
const MAX_THREADS: usize = 1024;
const MAX_REPLIES: usize = 4096;
const MAX_AUTHOR_BYTES: usize = 128;
const MAX_MESSAGE_BYTES: usize = 4096;
const MAX_REVIEW_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Review {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) changes: Vec<Proposal>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) comments: Vec<Thread>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Proposal {
    pub(super) id: String,
    pub(super) author: String,
    pub(super) paragraph: String,
    pub(super) text: String,
    pub(super) style: ParagraphStyle,
    #[serde(
        default,
        deserialize_with = "super::deserialize_runs",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub(super) runs: Vec<Run>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Thread {
    pub(super) id: String,
    pub(super) author: String,
    pub(super) text: String,
    pub(super) anchor: Anchor,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) resolved: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) replies: Vec<Reply>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Anchor {
    pub(super) paragraph: String,
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) quote: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) detached: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Reply {
    pub(super) id: String,
    pub(super) author: String,
    pub(super) text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProposeParagraph {
    id: String,
    paragraph: String,
    author: String,
    #[serde(default, deserialize_with = "present")]
    text: Option<String>,
    #[serde(default, deserialize_with = "present")]
    style: Option<ParagraphStyle>,
    #[serde(default, deserialize_with = "present")]
    runs: Option<Vec<Run>>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Decision {
    Accept,
    Reject,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DecideReview {
    decision: Decision,
    #[serde(default, deserialize_with = "present")]
    id: Option<String>,
    #[serde(default)]
    all: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddComment {
    id: String,
    paragraph: String,
    start: usize,
    end: usize,
    author: String,
    text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReplyComment {
    id: String,
    comment: String,
    author: String,
    text: String,
}

fn validate_author(author: &str) -> Result<(), String> {
    if author.trim().is_empty()
        || author.len() > MAX_AUTHOR_BYTES
        || author.chars().any(char::is_control)
    {
        return Err(format!(
            "review author requires 1 to {MAX_AUTHOR_BYTES} UTF-8 bytes without control characters"
        ));
    }
    Ok(())
}

fn validate_message(message: &str) -> Result<(), String> {
    if message.trim().is_empty()
        || message.len() > MAX_MESSAGE_BYTES
        || message
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t'))
    {
        return Err(format!(
            "review message requires 1 to {MAX_MESSAGE_BYTES} UTF-8 bytes, with tabs and line feeds allowed"
        ));
    }
    Ok(())
}

fn validate_record<'a>(
    ids: &mut HashSet<&'a str>,
    id: &'a str,
    author: &str,
) -> Result<(), String> {
    validate_id(id).map_err(|_| format!("invalid review ID {id:?}"))?;
    if !ids.insert(id) {
        return Err(format!("duplicate review ID {id:?}"));
    }
    validate_author(author)
}

fn excerpt(text: &str, start: usize, end: usize) -> Result<String, String> {
    if start > end || end > text.chars().count() {
        return Err("comment range is outside the paragraph's Unicode scalar offsets".into());
    }
    Ok(text.chars().skip(start).take(end - start).collect())
}

impl Proposal {
    pub(super) fn candidate(&self, base: &Paragraph) -> Paragraph {
        Paragraph {
            id: base.id.clone(),
            text: self.text.clone(),
            style: self.style,
            runs: self.runs.clone(),
            page_break_after: base.page_break_after,
        }
    }
}

impl Review {
    pub(super) fn is_empty(&self) -> bool {
        self.changes.is_empty() && self.comments.is_empty()
    }

    pub(super) fn validate(&self, paragraphs: &[Paragraph]) -> Result<(), String> {
        if self.changes.len() > MAX_CHANGES
            || self.comments.len() > MAX_THREADS
            || self
                .comments
                .iter()
                .map(|thread| thread.replies.len())
                .sum::<usize>()
                > MAX_REPLIES
        {
            return Err(format!(
                "review supports up to {MAX_CHANGES} proposals, {MAX_THREADS} threads and {MAX_REPLIES} replies"
            ));
        }
        let mut ids = HashSet::new();
        let mut proposed = HashSet::new();
        let mut bytes = 0;
        let mut runs = 0;
        for change in &self.changes {
            validate_record(&mut ids, &change.id, &change.author)?;
            let base = paragraphs
                .iter()
                .find(|item| item.id == change.paragraph)
                .ok_or_else(|| format!("proposal {:?} names a missing paragraph", change.id))?;
            if !proposed.insert(&change.paragraph) {
                return Err(format!(
                    "paragraph {:?} has more than one pending proposal",
                    change.paragraph
                ));
            }
            validate_text(&change.text)?;
            change.candidate(base).validate_runs()?;
            if change.text == base.text && change.style == base.style && change.runs == base.runs {
                return Err(format!(
                    "proposal {:?} changes no paragraph content",
                    change.id
                ));
            }
            bytes += change.text.len() + change.author.len();
            runs += change.runs.len();
        }
        for thread in &self.comments {
            validate_record(&mut ids, &thread.id, &thread.author)?;
            validate_message(&thread.text)?;
            validate_text(&thread.anchor.quote)?;
            validate_id(&thread.anchor.paragraph)?;
            if thread.anchor.start > thread.anchor.end
                || thread.anchor.end > super::MAX_PARAGRAPH_BYTES
                || thread.anchor.end - thread.anchor.start != thread.anchor.quote.chars().count()
            {
                return Err(format!("comment {:?} has invalid anchor length", thread.id));
            }
            if !thread.anchor.detached {
                let base = paragraphs
                    .iter()
                    .find(|item| item.id == thread.anchor.paragraph)
                    .ok_or_else(|| format!("comment {:?} names a missing paragraph", thread.id))?;
                if excerpt(&base.text, thread.anchor.start, thread.anchor.end)?
                    != thread.anchor.quote
                {
                    return Err(format!(
                        "comment {:?} anchor no longer matches its text",
                        thread.id
                    ));
                }
            }
            bytes += thread.text.len() + thread.author.len() + thread.anchor.quote.len();
            for reply in &thread.replies {
                validate_record(&mut ids, &reply.id, &reply.author)?;
                validate_message(&reply.text)?;
                bytes += reply.text.len() + reply.author.len();
            }
        }
        if bytes > MAX_REVIEW_BYTES || runs > super::MAX_DOCS_RUNS {
            return Err("review content exceeds the total text or inline run limit".into());
        }
        Ok(())
    }

    fn claim(&self, id: &str, author: &str) -> Result<(), String> {
        validate_id(id).map_err(|_| format!("invalid review ID {id:?}"))?;
        validate_author(author)?;
        if self.changes.iter().any(|item| item.id == id)
            || self
                .comments
                .iter()
                .any(|item| item.id == id || item.replies.iter().any(|reply| reply.id == id))
        {
            return Err(format!("duplicate review ID {id:?}"));
        }
        Ok(())
    }

    pub(super) fn require_editable(&self, paragraph: &str) -> Result<(), String> {
        if self.changes.iter().any(|item| item.paragraph == paragraph) {
            return Err(format!(
                "accept or reject the pending proposal for paragraph {paragraph:?} first"
            ));
        }
        Ok(())
    }

    pub(super) fn detach_comments(&mut self, paragraph: &str) {
        for thread in &mut self.comments {
            if thread.anchor.paragraph == paragraph {
                thread.anchor.detached = true;
            }
        }
    }

    pub(super) fn rebase_comments(&mut self, paragraph: &str, old: &str, new: &str) {
        if old == new {
            return;
        }
        let (prefix, old_end, new_end) = changed_span(old, new);
        self.rebase_comment_span(paragraph, prefix, old_end, new_end);
    }

    pub(super) fn rebase_comment_span(
        &mut self,
        paragraph: &str,
        prefix: usize,
        old_end: usize,
        new_end: usize,
    ) {
        for thread in &mut self.comments {
            let anchor = &mut thread.anchor;
            if anchor.paragraph != paragraph || anchor.detached {
                continue;
            }
            if anchor.start >= old_end {
                anchor.start = new_end + (anchor.start - old_end);
                anchor.end = new_end + (anchor.end - old_end);
            } else if anchor.end > prefix {
                anchor.detached = true;
            }
        }
    }
}

// Treat the differing middle as a single edit. This conservatively detaches
// anchors that overlap multiple changes rather than claiming an ambiguous match.
pub(super) fn changed_span(old: &str, new: &str) -> (usize, usize, usize) {
    let old_len = old.chars().count();
    let new_len = new.chars().count();
    let prefix = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = old
        .chars()
        .rev()
        .zip(new.chars().rev())
        .take(old_len.min(new_len) - prefix)
        .take_while(|(a, b)| a == b)
        .count();
    (prefix, old_len - suffix, new_len - suffix)
}

impl Docs {
    fn thread_mut(&mut self, id: &str) -> Result<&mut Thread, String> {
        self.review
            .comments
            .iter_mut()
            .find(|thread| thread.id == id)
            .ok_or_else(|| format!("unknown comment thread {id:?}"))
    }
}

impl Document {
    /// Returns the saved paragraph review proposals and comment threads.
    pub fn paragraph_review(&self) -> serde_json::Value {
        let (changes, comments) = self.docs.as_ref().map_or((&[][..], &[][..]), |docs| {
            (
                docs.review.changes.as_slice(),
                docs.review.comments.as_slice(),
            )
        });
        serde_json::json!({"changes":changes,"comments":comments})
    }

    pub(crate) fn propose_paragraph(&mut self, edit: ProposeParagraph) -> Result<(), String> {
        let docs = self.docs_mut()?;
        let index = docs.index(&edit.paragraph)?;
        docs.review.claim(&edit.id, &edit.author)?;
        docs.review.require_editable(&edit.paragraph)?;
        let mut paragraph = docs.paragraphs[index].clone();
        paragraph.apply_patch(edit.text, edit.style, edit.runs)?;
        docs.review.changes.push(Proposal {
            id: edit.id,
            author: edit.author,
            paragraph: edit.paragraph,
            text: paragraph.text,
            style: paragraph.style,
            runs: paragraph.runs,
        });
        Ok(())
    }

    pub(crate) fn decide_review(&mut self, edit: DecideReview) -> Result<(), String> {
        let docs = self.docs_mut()?;
        let mut affected = Vec::new();
        match (edit.id, edit.all) {
            (Some(id), false) => {
                let index = docs
                    .review
                    .changes
                    .iter()
                    .position(|item| item.id == id)
                    .ok_or_else(|| format!("unknown pending proposal {id:?}"))?;
                affected.push(docs.review.changes.remove(index));
            }
            (None, true) if !docs.review.changes.is_empty() => {
                affected = std::mem::take(&mut docs.review.changes)
            }
            (None, true) => return Err("there are no pending proposals".into()),
            _ => return Err("choose exactly one proposal ID or all:true".into()),
        }
        if matches!(edit.decision, Decision::Accept) {
            for proposal in affected {
                let index = docs.index(&proposal.paragraph)?;
                if docs.report.is_some() {
                    let old_text = docs.paragraphs[index].text.clone();
                    docs.rebase_notes(&proposal.paragraph, &old_text, &proposal.text)?;
                }
                let base = &mut docs.paragraphs[index];
                docs.review
                    .rebase_comments(&base.id, &base.text, &proposal.text);
                *base = proposal.candidate(base);
            }
        }
        Ok(())
    }

    pub(crate) fn add_comment(&mut self, edit: AddComment) -> Result<(), String> {
        let docs = self.docs_mut()?;
        docs.review.claim(&edit.id, &edit.author)?;
        validate_message(&edit.text)?;
        let base = &docs.paragraphs[docs.index(&edit.paragraph)?];
        let quote = excerpt(&base.text, edit.start, edit.end)?;
        docs.review.comments.push(Thread {
            id: edit.id,
            author: edit.author,
            text: edit.text,
            anchor: Anchor {
                paragraph: edit.paragraph,
                start: edit.start,
                end: edit.end,
                quote,
                detached: false,
            },
            resolved: false,
            replies: Vec::new(),
        });
        Ok(())
    }

    pub(crate) fn reply_comment(&mut self, edit: ReplyComment) -> Result<(), String> {
        let docs = self.docs_mut()?;
        docs.review.claim(&edit.id, &edit.author)?;
        validate_message(&edit.text)?;
        let thread = docs.thread_mut(&edit.comment)?;
        if thread.resolved {
            return Err("reopen the comment thread before replying".into());
        }
        thread.replies.push(Reply {
            id: edit.id,
            author: edit.author,
            text: edit.text,
        });
        Ok(())
    }

    pub(crate) fn resolve_comment(&mut self, id: &str, resolved: bool) -> Result<(), String> {
        self.docs_mut()?.thread_mut(id)?.resolved = resolved;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn native_review_is_atomic_and_comments_rebase_or_detach() {
        let mut doc =
            Document::from_txt("Sun 🌞 warms the ridge.\nRain clears.".as_bytes()).unwrap();
        doc.edit(&[
            json!({"op":"add_comment","id":"thread-1","paragraph":"p-1","start":4,"end":5,"author":"Mira","text":"Sun symbol"}),
            json!({"op":"add_comment","id":"thread-2","paragraph":"p-1","start":16,"end":21,"author":"Mira","text":"Confirm ridge"}),
            json!({"op":"reply_comment","id":"reply-1","comment":"thread-2","author":"Lee","text":"Confirmed."}),
            json!({"op":"propose_paragraph","id":"change-1","paragraph":"p-1","text":"Morning sun 🌞 warms the hills.","author":"Mira","runs":[{"start":0,"end":7,"bold":true}]}),
            json!({"op":"propose_paragraph","id":"change-2","paragraph":"p-2","author":"Lee","style":"quote"}),
        ]).unwrap();
        let saved = serde_json::to_vec(&doc).unwrap();
        let mut doc: Document = serde_json::from_slice(&saved).unwrap();
        assert_eq!(
            doc.export_txt().unwrap(),
            "Sun 🌞 warms the ridge.\r\nRain clears."
        );
        assert!(
            doc.edit(&[json!({"op":"remove_paragraph","id":"p-1"})])
                .is_err()
        );
        assert!(
            doc.edit(&[json!({"op":"set_paragraph","id":"p-1","text":"Other"})])
                .is_err()
        );
        doc.edit(&[json!({"op":"move_paragraph","id":"p-2","index":0})])
            .unwrap();
        assert_eq!(doc.paragraph_review()["changes"][0]["paragraph"], "p-1");
        doc.edit(&[
            json!({"op":"decide_review","id":"change-2","decision":"reject"}),
            json!({"op":"decide_review","all":true,"decision":"accept"}),
            json!({"op":"resolve_comment","id":"thread-2","resolved":true}),
        ])
        .unwrap();
        assert_eq!(
            doc.export_txt().unwrap(),
            "Rain clears.\r\nMorning sun 🌞 warms the hills."
        );
        assert_eq!(doc.paragraph_review()["changes"], json!([]));
        let threads = &doc.paragraph_review()["comments"];
        assert_eq!(threads[0]["anchor"]["quote"], "🌞");
        assert_eq!(threads[0]["anchor"]["detached"], true);
        assert_eq!(threads[1]["replies"][0]["id"], "reply-1");
        assert_eq!(threads[1]["resolved"], true);
        assert!(doc.edit(&[json!({"op":"reply_comment","id":"reply-2","comment":"thread-2","author":"Lee","text":"Wait."})]).is_err());
        doc.edit(&[
            json!({"op":"resolve_comment","id":"thread-2","resolved":false}),
            json!({"op":"add_comment","id":"thread-3","paragraph":"p-1","start":24,"end":29,"author":"Mira","text":"New anchor"}),
            json!({"op":"set_paragraph","id":"p-1","text":"Early morning sun 🌞 warms the hills."}),
        ]).unwrap();
        assert_eq!(
            doc.paragraph_review()["comments"][2]["anchor"]["quote"],
            "hills"
        );
        assert_eq!(doc.paragraph_review()["comments"][2]["anchor"]["start"], 30);
        doc.edit(&[json!({"op":"remove_paragraph","id":"p-1"})])
            .unwrap();
        assert_eq!(
            doc.paragraph_review()["comments"][2]["anchor"]["detached"],
            true
        );
    }

    #[test]
    fn rejects_duplicate_review_ids_bad_offsets_and_malformed_metadata() {
        let mut doc = Document::from_txt("Lake 🦆.".as_bytes()).unwrap();
        let original = doc.inspect();
        let comment = json!({"op":"add_comment","id":"c-1","paragraph":"p-1","start":5,"end":6,"author":"Lee","text":"Duck"});
        for bad in [
            comment.clone(),
            json!({"op":"add_comment","id":"c-2","paragraph":"p-1","start":5,"end":8,"author":"Lee","text":"Invalid range"}),
            json!({"op":"propose_paragraph","id":"r-1","paragraph":"p-1","author":"Lee","text":"Lake 🦆."}),
            json!({"op":"reply_comment","id":"reply-1","comment":"c-1","author":"\t","text":"No author"}),
            json!({"op":"decide_review","id":"missing","all":true,"decision":"accept"}),
        ] {
            assert!(doc.edit(&[comment.clone(), bad]).is_err());
            assert_eq!(doc.inspect(), original);
        }
        doc.edit(&[comment]).unwrap();
        let mut bad_saved = serde_json::to_value(&doc).unwrap();
        bad_saved["docs"]["review"]["comments"][0]["anchor"]["quote"] = json!("x");
        assert!(serde_json::from_value::<Document>(bad_saved).is_err());
    }
}
