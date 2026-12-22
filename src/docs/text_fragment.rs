use std::{ops::Range, path::Path};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use unicode_segmentation::UnicodeSegmentation;

use super::{Docs, Document, Paragraph, Run, inline::mark_range, validate_id, validate_text};

pub const TEXT_FRAGMENT_MAX_BYTES: usize = 64 * 1024;
const MAX_FRAGMENT_TEXT_BYTES: usize = 16 * 1024;
const MAX_FRAGMENT_RUNS: usize = 512;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TextRange {
    id: String,
    start: usize,
    end: usize,
}

impl TextRange {
    fn bytes(&self, text: &str) -> Result<Range<usize>, String> {
        if self.start > self.end {
            return Err("Text ranges require start ≤ end".into());
        }
        let mut edges = text.char_indices().map(|(at, _)| at).chain([text.len()]);
        let start = edges
            .nth(self.start)
            .ok_or("Text range starts outside the paragraph")?;
        let end = if self.start == self.end {
            start
        } else {
            edges
                .nth(self.end - self.start - 1)
                .ok_or("Text range ends outside the paragraph")?
        };
        if !grapheme_boundaries(text, start, end) {
            return Err("Text range would split a Unicode grapheme".into());
        }
        Ok(start..end)
    }
}

fn grapheme_boundaries(text: &str, start: usize, end: usize) -> bool {
    let mut boundaries = text
        .grapheme_indices(true)
        .map(|(at, _)| at)
        .chain([text.len()]);
    boundaries.any(|at| at == start) && (start == end || boundaries.any(|at| at == end))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TextFragment {
    version: u32,
    text: String,
    #[serde(deserialize_with = "super::inline::deserialize_runs")]
    runs: Vec<Run>,
}

impl TextFragment {
    /// Validates a bounded version-one portable fragment.
    pub fn read(data: &[u8]) -> Result<Self, String> {
        if data.len() > TEXT_FRAGMENT_MAX_BYTES {
            return Err("Text fragment file exceeds 64 KiB".into());
        }
        let fragment: Self = serde_json::from_slice(data).map_err(|error| error.to_string())?;
        fragment.validate()?;
        Ok(fragment)
    }

    /// Writes one fragment atomically without replacing an existing file.
    pub fn write_new(&self, path: &Path) -> Result<(), String> {
        let bytes = serde_json::to_vec(self).map_err(|error| error.to_string())?;
        crate::project::store(path, &bytes, false).map_err(|error| error.to_string())
    }

    fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err("Unsupported text fragment version".into());
        }
        if self.text.is_empty() || self.text.len() > MAX_FRAGMENT_TEXT_BYTES {
            return Err("A fragment needs 1 to 16,384 UTF-8 bytes from one paragraph".into());
        }
        validate_text(&self.text)?;
        let length = self.text.chars().count();
        if self.runs.len() > MAX_FRAGMENT_RUNS
            || self.runs.last().is_some_and(|run| run.end > length)
        {
            return Err("Text fragment exceeds 512 runs or a run extends outside its text".into());
        }
        if serde_json::to_vec(self)
            .map_err(|error| error.to_string())?
            .len()
            > TEXT_FRAGMENT_MAX_BYTES
        {
            return Err("Encoded text fragment exceeds 64 KiB".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum PasteMode {
    Rich,
    Plain,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PasteTextFragment {
    target: TextRange,
    fragment: String,
    mode: PasteMode,
}

struct PastePlan {
    paragraph: usize,
    updated: Paragraph,
    notes: Vec<(String, usize)>,
    comments: Vec<(usize, usize, usize)>,
    review: Value,
}

fn source_fragment(docs: &Docs, range: &TextRange) -> Result<TextFragment, String> {
    validate_id(&range.id)?;
    let paragraph = &docs.paragraphs[docs.index(&range.id)?];
    docs.review.require_editable(&range.id)?;
    let bytes = range.bytes(&paragraph.text)?;
    if docs.review.comments.iter().any(|thread| {
        let anchor = &thread.anchor;
        anchor.paragraph == range.id
            && !anchor.detached
            && anchor.start < range.end
            && range.start < anchor.end
    }) || docs
        .report
        .iter()
        .flat_map(|report| report.notes.values())
        .any(|note| note.paragraph == range.id && (range.start..range.end).contains(&note.offset))
    {
        return Err(
            "The copy selection overlaps a comment or report note anchor. Choose unanchored text."
                .into(),
        );
    }
    let mut runs = Vec::new();
    for run in mark_range(&paragraph.runs, range.start, range.end) {
        Run::append(
            &mut runs,
            run.start - range.start,
            run.end - range.start,
            run.marks(),
        );
    }
    let fragment = TextFragment {
        version: 1,
        text: paragraph.text[bytes].into(),
        runs,
    };
    fragment.validate()?;
    Ok(fragment)
}

fn paste_plan(docs: &Docs, edit: &PasteTextFragment) -> Result<PastePlan, String> {
    let target = &edit.target;
    validate_id(&target.id)?;
    let fragment = TextFragment::read(edit.fragment.as_bytes())?;
    let paragraph = docs.index(&target.id)?;
    docs.review.require_editable(&target.id)?;
    let original = &docs.paragraphs[paragraph];
    let bytes = target.bytes(&original.text)?;
    let inserted = fragment.text.chars().count();
    let removed = target.end - target.start;
    let shift = |at: usize| at - removed + inserted;
    let mut updated = original.clone();
    updated.text.replace_range(bytes.clone(), &fragment.text);
    validate_text(&updated.text)?;
    // The inserted text can join a grapheme on either side even when the old range was valid.
    if !grapheme_boundaries(
        &updated.text,
        bytes.start,
        bytes.start + fragment.text.len(),
    ) {
        return Err("Pasting this fragment would join a neighboring Unicode grapheme. Select the whole grapheme to replace it.".into());
    }
    let document_bytes = docs.paragraphs.iter().map(|p| p.text.len()).sum::<usize>()
        - original.text.len()
        + updated.text.len();
    if document_bytes > super::TXT_IMPORT_MAX_BYTES {
        return Err("Paste would exceed the document text limit".into());
    }
    updated.runs.clear();
    for run in mark_range(&original.runs, 0, target.start) {
        Run::append(&mut updated.runs, run.start, run.end, run.marks());
    }
    if matches!(edit.mode, PasteMode::Rich) {
        for run in &fragment.runs {
            Run::append(
                &mut updated.runs,
                target.start + run.start,
                target.start + run.end,
                run.marks(),
            );
        }
    }
    for run in mark_range(&original.runs, target.end, usize::MAX) {
        Run::append(
            &mut updated.runs,
            shift(run.start),
            shift(run.end),
            run.marks(),
        );
    }
    updated.validate_runs()?;
    if docs.paragraphs.iter().map(|p| p.runs.len()).sum::<usize>() - original.runs.len()
        + updated.runs.len()
        > super::MAX_DOCS_RUNS
    {
        return Err(super::runs_limit());
    }

    let mut notes = Vec::new();
    for (id, note) in docs
        .report
        .iter()
        .flat_map(|report| &report.notes)
        .filter(|(_, note)| note.paragraph == target.id)
    {
        if target.start < note.offset && note.offset < target.end {
            return Err(format!("The paste range crosses report note {id:?}"));
        }
        if note.offset >= target.end && inserted != removed {
            notes.push((id.clone(), shift(note.offset)));
        }
    }
    let mut comments = Vec::new();
    for (index, thread) in docs.review.comments.iter().enumerate() {
        let anchor = &thread.anchor;
        if anchor.detached || anchor.paragraph != target.id {
            continue;
        }
        if target.start < anchor.end && anchor.start < target.end {
            return Err(format!(
                "The paste range overlaps review comment {:?}",
                thread.id
            ));
        }
        if anchor.start >= target.end && inserted != removed {
            comments.push((index, shift(anchor.start), shift(anchor.end)));
        }
    }
    let review = json!({
        "paragraph":target.id,"start":target.start,"end":target.end,
        "inserted_end":target.start+inserted,"mode":edit.mode,
        "removed":&original.text[bytes],
        "inserted":fragment.text,
        "inserted_runs":mark_range(&updated.runs,target.start,target.start+inserted).collect::<Vec<_>>(),
        "shifted_notes":notes.len(),"shifted_comments":comments.len(),
        "changed":original.text!=updated.text || original.runs!=updated.runs,
    });
    Ok(PastePlan {
        paragraph,
        updated,
        notes,
        comments,
        review,
    })
}

impl Document {
    pub(crate) fn copy_text_fragment(&self, range: &TextRange) -> Result<Value, String> {
        serde_json::to_value(source_fragment(self.docs()?, range)?)
            .map_err(|error| error.to_string())
    }

    pub(crate) fn preview_paste_text_fragment(
        &self,
        edit: &PasteTextFragment,
    ) -> Result<Value, String> {
        Ok(paste_plan(self.docs()?, edit)?.review)
    }

    pub(crate) fn paste_text_fragment(&mut self, edit: &PasteTextFragment) -> Result<(), String> {
        let docs = self.docs_mut()?;
        let plan = paste_plan(docs, edit)?;
        if plan.review["changed"] != true {
            return Err("The selected text and marks already match the fragment".into());
        }
        docs.paragraphs[plan.paragraph] = plan.updated;
        if let Some(report) = &mut docs.report {
            for (id, offset) in plan.notes {
                report.notes.get_mut(&id).expect("reviewed note").offset = offset;
            }
        }
        for (index, start, end) in plan.comments {
            let anchor = &mut docs.review.comments[index].anchor;
            anchor.start = start;
            anchor.end = end;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pastes_relative_marks_and_shifts_only_untouched_anchors() {
        let mut source = Document::from_txt("h 🌊e\u{301}x".as_bytes()).unwrap();
        source
            .edit(&[
                json!({"op":"format_text","id":"p-1","start":2,"end":3,"bold":true}),
                json!({"op":"format_text","id":"p-1","start":3,"end":5,"italic":false}),
            ])
            .unwrap();
        let copy = json!({"op":"copy_text_fragment","id":"p-1","start":2,"end":5});
        assert!(
            source
                .preview_edit(json!({"op":"copy_text_fragment","id":"p-1","start":2,"end":4}))
                .unwrap_err()
                .contains("grapheme")
        );
        let fragment = source.preview_edit(copy.clone()).unwrap();
        assert_eq!(
            fragment,
            json!({"version":1,"text":"🌊e\u{301}","runs":[
                {"start":0,"end":1,"bold":true},{"start":1,"end":3,"italic":false}
            ]})
        );
        assert!(source.edit(&[copy]).is_err());

        let mut target = Document::from_txt(b"ab KEEP").unwrap();
        target
            .edit(&[
                json!({"op":"set_paragraph","id":"p-1","style":"heading-2"}),
                json!({"op":"format_text","id":"p-1","start":0,"end":7,"underline":true}),
                json!({"op":"add_comment","id":"anchor","paragraph":"p-1","start":3,"end":7,
                   "author":"Mira","text":"Keep these letters"}),
            ])
            .unwrap();
        let before = target.inspect();
        let mut paste = json!({"op":"paste_text_fragment","target":{"id":"p-1","start":1,"end":2},"fragment":fragment.to_string(),"mode":"rich"});
        assert_eq!(
            target.preview_edit(paste.clone()).unwrap()["shifted_comments"],
            1
        );
        assert_eq!(target.inspect(), before);
        target.edit(&[paste.clone()]).unwrap();
        let after = target.inspect();
        assert_eq!(
            after["docs"]["paragraphs"][0],
            json!({
                "id":"p-1","style":"heading-2","text":"a🌊e\u{301} KEEP",
                "runs":[{"start":0,"end":1,"underline":true},{"start":1,"end":2,"bold":true},
                        {"start":2,"end":4,"italic":false},{"start":4,"end":9,"underline":true}]
            })
        );
        assert_eq!(after["docs"]["review"]["comments"][0]["anchor"]["start"], 5);
        assert_eq!(
            after["docs"]["review"]["comments"][0]["anchor"]["quote"],
            "KEEP"
        );
        let crossing = json!({"id":"p-1","start":6,"end":6});
        paste["target"] = crossing;
        assert!(
            target
                .preview_edit(paste.clone())
                .unwrap_err()
                .contains("review comment")
        );
        assert_eq!(target.inspect(), after);
        paste["target"] = json!({"id":"p-1","start":9,"end":9});
        paste["mode"] = json!("plain");
        assert_eq!(
            target.preview_edit(paste.clone()).unwrap()["inserted_runs"],
            json!([])
        );
        target.edit(&[paste]).unwrap();
        assert_eq!(
            target.inspect()["docs"]["paragraphs"][0]["runs"],
            after["docs"]["paragraphs"][0]["runs"]
        );
    }

    #[test]
    fn paste_seams_cannot_join_combining_marks_zwj_sequences_or_flags() {
        let cases = [
            ("e", 1, "\u{301}", 0, 1),
            ("\u{301}z", 0, "e", 0, 1),
            ("👩", 1, "\u{200d}🔬", 0, 1),
            ("🔬!", 0, "👩\u{200d}", 0, 1),
            ("🇨", 1, "🇦", 0, 1),
            ("🇦", 0, "🇨", 0, 1),
        ];
        for (text, at, fragment, anchor_start, anchor_end) in cases {
            let mut doc = Document::from_txt(text.as_bytes()).unwrap();
            doc.edit(&[
                json!({"op":"format_text","id":"p-1","start":anchor_start,"end":anchor_end,"bold":true}),
                json!({"op":"add_comment","id":"keep","paragraph":"p-1","start":anchor_start,
                    "end":anchor_end,"author":"Ari","text":"Keep the annotated grapheme."}),
            ]).unwrap();
            let original = doc.inspect();
            for mode in ["rich", "plain"] {
                let change = json!({"op":"paste_text_fragment",
                    "target":{"id":"p-1","start":at,"end":at},
                    "fragment":json!({"version":1,"text":fragment,"runs":[{"start":0,"end":fragment.chars().count(),"italic":true}]}).to_string(),
                    "mode":mode,
                });
                let error = doc.preview_edit(change.clone()).unwrap_err();
                assert!(
                    error.contains("neighboring Unicode grapheme"),
                    "{text:?}: {error}"
                );
                assert!(doc.edit(&[change]).unwrap_err().contains(error.as_str()));
                assert_eq!(doc.inspect(), original);
            }
        }

        let mut doc = Document::from_txt("e🇨🇦".as_bytes()).unwrap();
        let change = json!({"op":"paste_text_fragment","target":{"id":"p-1","start":1,"end":1},
            "fragment":json!({"version":1,"text":"👩‍🔬","runs":[]}).to_string(),"mode":"rich"});
        doc.edit(&[change]).unwrap();
        assert_eq!(doc.inspect()["docs"]["paragraphs"][0]["text"], "e👩‍🔬🇨🇦");
    }

    #[test]
    fn paste_validates_original_fragment_bytes() {
        let mut doc = Document::from_txt(b"Keep this").unwrap();
        let raw = r#"{"version":1,"text":"first","text":"other","runs":[]}"#;
        let before = doc.inspect();
        let edit = json!({"op":"paste_text_fragment","target":{"id":"p-1","start":0,"end":0},
            "fragment":raw,"mode":"rich"});
        assert!(
            doc.preview_edit(edit.clone())
                .unwrap_err()
                .contains("duplicate field")
        );
        assert!(doc.edit(&[edit]).unwrap_err().contains("duplicate field"));
        assert_eq!(doc.inspect(), before);
    }

    #[test]
    fn fragment_reader_rejects_unknown_fields_controls_and_bad_runs() {
        for data in [
            r#"{"version":1,"text":"Hi","runs":[],"path":"unused"}"#,
            r#"{"version":1,"text":"Hi\nBye","runs":[]}"#,
            r#"{"version":2,"text":"Hi","runs":[]}"#,
            r#"{"version":1,"text":"different","text":"Hi","runs":[]}"#,
            r#"{"version":1,"text":"Hi","runs":[{"start":0,"end":1,"bold":false,"bold":true}]}"#,
            "\u{feff}{\"version\":1,\"text\":\"Hi\",\"runs\":[]}",
            r#"{"version":1,"text":"🌊","runs":[{"start":0,"end":2,"bold":true}]}"#,
            r#"{"version":1,"text":"Hi","runs":[{"start":0,"end":1,"bold":null}]}"#,
        ] {
            assert!(TextFragment::read(data.as_bytes()).is_err(), "{data}");
        }
    }
}
