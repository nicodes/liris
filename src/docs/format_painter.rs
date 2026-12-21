use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Docs, Document, MAX_DOCS_RUNS, Marks, Paragraph, Run, check_limit, inline::mark_range,
};

const MAX_TARGETS: usize = 32;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    id: String,
    start: usize,
    end: Option<usize>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Target {
    id: String,
    start: usize,
    end: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PaintTextFormat {
    source: Source,
    #[serde(default)]
    targets: Vec<Target>,
}

struct Plan {
    report: Value,
    updates: Vec<(usize, Vec<Run>)>,
}

fn require_range(paragraph: &Paragraph, start: usize, end: usize) -> Result<(), String> {
    if start >= end || end > paragraph.text.chars().count() {
        return Err(format!(
            "Paragraph {:?} requires a nonempty range of Unicode scalar offsets within its text",
            paragraph.id
        ));
    }
    Ok(())
}

fn marks_at(runs: &[Run], at: usize) -> Marks {
    runs.get(runs.partition_point(|run| run.end <= at))
        .filter(|run| run.start <= at)
        .map_or_else(Marks::default, |run| run.marks())
}

fn excerpt(paragraph: &Paragraph, start: usize, end: usize) -> String {
    paragraph
        .text
        .chars()
        .skip(start)
        .take((end - start).min(64))
        .collect()
}

fn is_mixed(runs: &[Run], start: usize, end: usize, marks: Marks) -> bool {
    let mut cursor = start;
    for run in mark_range(runs, start, end) {
        if run.marks() != marks || cursor < run.start && !marks.is_empty() {
            return true;
        }
        cursor = run.end;
    }
    cursor < end && !marks.is_empty()
}

fn replace_marks(runs: &[Run], target: &Target, marks: Marks) -> Vec<Run> {
    let mut result = Vec::with_capacity(runs.len() + 2);
    for run in mark_range(runs, 0, target.start) {
        Run::append(&mut result, run.start, run.end, run.marks());
    }
    Run::append(&mut result, target.start, target.end, marks);
    for run in mark_range(runs, target.end, usize::MAX) {
        Run::append(&mut result, run.start, run.end, run.marks());
    }
    result
}

fn plan(docs: &Docs, edit: &PaintTextFormat) -> Result<Plan, String> {
    if edit.targets.len() > MAX_TARGETS {
        return Err(format!(
            "Review at most {MAX_TARGETS} paint ranges in one edit"
        ));
    }
    let source = &docs.paragraphs[docs.index(&edit.source.id)?];
    docs.review.require_editable(&source.id)?;
    let start = edit.source.start;
    let end = edit.source.end.unwrap_or(start.saturating_add(1));
    require_range(source, start, end)?;
    let marks = marks_at(&source.runs, start);
    let source = json!({
        "id":source.id,"start":start,"end":end,"excerpt":excerpt(source,start,end),
        "marks":marks,"mixed":is_mixed(&source.runs,start,end,marks),
    });

    let mut groups = BTreeMap::<_, Vec<&Target>>::new();
    for target in &edit.targets {
        let index = docs.index(&target.id)?;
        docs.review.require_editable(&target.id)?;
        require_range(&docs.paragraphs[index], target.start, target.end)?;
        groups.entry(index).or_default().push(target);
    }
    let mut updates = Vec::new();
    let mut reports = Vec::new();
    let mut run_count: usize = docs.paragraphs.iter().map(|p| p.runs.len()).sum();
    for (index, mut targets) in groups {
        targets.sort_by_key(|range| range.start);
        if targets.windows(2).any(|pair| pair[0].end > pair[1].start) {
            return Err("Target ranges in the same paragraph must not overlap".into());
        }
        let paragraph = &docs.paragraphs[index];
        let mut runs = paragraph.runs.clone();
        for target in targets {
            let previous: Vec<_> = mark_range(&runs, target.start, target.end).collect();
            runs = replace_marks(&runs, target, marks);
            let result: Vec<_> = mark_range(&runs, target.start, target.end).collect();
            reports.push(json!({
                "range":target,"excerpt":excerpt(paragraph,target.start,target.end),
                "before":previous,"after":result,"changed":result != previous,
            }));
        }
        check_limit(&runs)?;
        run_count = run_count - paragraph.runs.len() + runs.len();
        if runs != paragraph.runs {
            updates.push((index, runs));
        }
    }
    if run_count > MAX_DOCS_RUNS {
        return Err(super::runs_limit());
    }
    Ok(Plan {
        report: json!({"source":source,"targets":reports,"changed":!updates.is_empty()}),
        updates,
    })
}

impl Document {
    pub(crate) fn preview_text_format(&self, edit: &PaintTextFormat) -> Result<Value, String> {
        plan(self.docs()?, edit).map(|plan| plan.report)
    }

    pub(crate) fn paint_text_format(&mut self, edit: &PaintTextFormat) -> Result<(), String> {
        let docs = self.docs_mut()?;
        let plan = plan(docs, edit)?;
        if plan.updates.is_empty() {
            return Err("Choose at least one range whose direct formatting would change".into());
        }
        for (index, runs) in plan.updates {
            docs.paragraphs[index].runs = runs;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read};

    use super::*;

    #[test]
    fn paints_direct_marks_on_multiple_unicode_ranges_and_keeps_review_anchors() {
        let mut doc = Document::from_txt("Fir wax\na🏔e\u{301}z\nSecond".as_bytes()).unwrap();
        doc.edit(&[
            json!({"op":"format_text","id":"p-1","start":0,"end":3,"bold":true,"italic":false}),
            json!({"op":"format_text","id":"p-1","start":4,"end":7,"italic":true}),
            json!({"op":"format_text","id":"p-2","start":0,"end":5,"underline":true}),
            json!({"op":"add_comment","id":"anchor","paragraph":"p-2","start":1,"end":4,"author":"Mira","text":"Keep this anchor"}),
        ]).unwrap();
        let before = doc.inspect();
        let move_marks = json!({
            "op":"paint_text_format","source":{"id":"p-1","start":0,"end":7},
            "targets":[{"id":"p-3","start":1,"end":4},{"id":"p-2","start":1,"end":4}]
        });
        let preview = doc.preview_edit(move_marks.clone()).unwrap();
        assert_eq!(preview["source"]["mixed"], true);
        assert_eq!(
            preview["source"]["marks"],
            json!({"bold":true,"italic":false})
        );
        assert_eq!(preview["targets"][0]["excerpt"], "🏔e\u{301}");
        assert_eq!(doc.inspect(), before);
        doc.edit(std::slice::from_ref(&move_marks)).unwrap();
        let after = doc.inspect();
        assert_eq!(after["docs"]["review"], before["docs"]["review"]);
        assert_eq!(
            after["docs"]["paragraphs"][0],
            before["docs"]["paragraphs"][0]
        );
        assert_eq!(
            after["docs"]["paragraphs"][1]["runs"],
            json!([
                {"start":0,"end":1,"underline":true},
                {"start":1,"end":4,"bold":true,"italic":false},
                {"start":4,"end":5,"underline":true},
            ])
        );
        assert_eq!(
            after["docs"]["paragraphs"][2]["runs"],
            json!([
                {"start":1,"end":4,"bold":true,"italic":false}
            ])
        );
        assert_eq!(
            doc.preview_edit(move_marks.clone()).unwrap()["changed"],
            false
        );
        assert!(doc.edit(&[move_marks]).is_err());
        let mut zip = zip::ZipArchive::new(Cursor::new(doc.export_docx().unwrap())).unwrap();
        let mut xml = String::new();
        zip.by_name("word/document.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        assert!(
            xml.contains("🏔e\u{301}")
                && xml.contains("<w:i w:val=\"0\"/>")
                && xml.contains("w:commentRangeStart")
        );
    }

    #[test]
    fn plain_brush_clears_only_selected_direct_runs_and_refuses_invalid_batches() {
        let mut doc = Document::from_txt(b"Plain\nTwo words").unwrap();
        doc.edit(&[
            json!({"op":"set_paragraph","id":"p-2","style":"heading-2"}),
            json!({"op":"format_text","id":"p-2","start":0,"end":9,"strike":true}),
        ])
        .unwrap();
        let before = doc.inspect();
        for targets in [
            json!([{"id":"p-2","start":1,"end":4},{"id":"p-2","start":2,"end":5}]),
            json!([{"id":"p-2","start":1,"end":4},{"id":"p-2","start":8,"end":10}]),
        ] {
            assert!(
                doc.edit(&[json!({
                    "op":"paint_text_format","source":{"id":"p-1","start":1},"targets":targets,
                })])
                .is_err()
            );
            assert_eq!(doc.inspect(), before);
        }
        doc.edit(&[json!({
            "op":"paint_text_format","source":{"id":"p-1","start":1},
            "targets":[{"id":"p-2","start":1,"end":4},{"id":"p-2","start":4,"end":5}]
        })])
        .unwrap();
        let paragraph = &doc.inspect()["docs"]["paragraphs"][1];
        assert_eq!(paragraph["style"], "heading-2");
        assert_eq!(
            paragraph["runs"],
            json!([
                {"start":0,"end":1,"strike":true},{"start":5,"end":9,"strike":true}
            ])
        );
    }
}
