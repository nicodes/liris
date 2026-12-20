use std::{
    collections::{BTreeMap, HashSet},
    fmt::Write,
};

use super::*;
use crate::docs::review::{Anchor, Proposal, Reply, Review, Thread};

const W14: &str = "http://schemas.microsoft.com/office/word/2010/wordml";
const W15: &str = "http://schemas.microsoft.com/office/word/2012/wordml";
const MAX_COMMENTS_XML: usize = 4 * 1024 * 1024;

pub(super) type Anchors = BTreeMap<u32, Anchor>;

#[derive(Default)]
pub(super) struct StoryReview {
    pub(super) anchors: Anchors,
    changes: HashSet<u32>,
}

#[derive(Default)]
struct RunBuffer {
    text: String,
    runs: Vec<Run>,
    len: usize,
}

impl RunBuffer {
    fn push(&mut self, text: &str, marks: Marks) -> Result<(), String> {
        append_text(&mut self.text, text)?;
        let start = self.len;
        self.len += text.chars().count();
        Run::append(&mut self.runs, start, self.len, marks);
        check_limit(&self.runs)
    }
}

#[derive(Default)]
struct Markers {
    start: Option<usize>,
    end: Option<usize>,
    reference: Option<usize>,
}

impl Markers {
    fn range(&self) -> Result<[usize; 2], String> {
        match (self.start, self.end, self.reference) {
            (Some(start), Some(end), Some(reference)) if start <= end && end == reference => {
                Ok([start, end])
            }
            (None, None, Some(point)) => Ok([point, point]),
            _ => Err("incomplete, crossed or inconsistent DOCX comment range".into()),
        }
    }
}

pub(super) fn has_review_markup(node: Node<'_, '_>, ns: &str) -> bool {
    node.descendants().any(|item| {
        item.tag_name().namespace() == Some(ns)
            && matches!(
                item.tag_name().name(),
                "ins"
                    | "del"
                    | "rPrChange"
                    | "pPrChange"
                    | "commentRangeStart"
                    | "commentRangeEnd"
                    | "commentReference"
            )
    })
}

fn number(node: Node<'_, '_>, ns: &str, name: &str) -> Result<u32, String> {
    node.attribute((ns, name))
        .filter(|value| value.bytes().all(|ch| ch.is_ascii_digit()))
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| format!("DOCX review {name} requires a nonnegative 32-bit integer"))
}

fn paragraph_id(node: Node<'_, '_>, ns: &str, name: &str) -> Result<Option<u32>, String> {
    node.attribute((ns, name))
        .map(|val| {
            if val.len() != 8 || !val.bytes().all(|ch| ch.is_ascii_hexdigit()) {
                return Err("invalid DOCX review paragraph identifier".into());
            }
            u32::from_str_radix(val, 16).map_err(|error| error.to_string())
        })
        .transpose()
}

fn record_marker(slot: &mut Option<usize>, offset: usize) -> Result<(), String> {
    if slot.replace(offset).is_some() {
        return Err("duplicate DOCX marker for a comment".into());
    }
    Ok(())
}

fn annotation_run<'a>(
    node: Node<'a, 'a>,
    ns: &str,
    kind: &str,
) -> Result<Option<Node<'a, 'a>>, String> {
    let Some(marker) = node.children().find(|child| child.has_tag_name((ns, kind))) else {
        return Ok(None);
    };
    for (index, child) in elements(node).enumerate() {
        let child = child?;
        if child == marker {
            require_leaf(child)?;
        } else if index == 0 && child.has_tag_name((ns, "rPr")) {
            check_properties(child, ns, &["rStyle"])?;
        } else {
            return Err(unsupported(child));
        }
    }
    Ok(Some(marker))
}

fn previous_properties<'a>(
    node: Node<'a, 'a>,
    ns: &str,
    property: &str,
    change: &str,
) -> Result<Option<(Node<'a, 'a>, Node<'a, 'a>)>, String> {
    let Some(changed) = node.children().find(|item| item.has_tag_name((ns, change))) else {
        return Ok(None);
    };
    let mut children = elements(changed);
    let previous = children
        .next()
        .transpose()?
        .filter(|item| item.has_tag_name((ns, property)))
        .ok_or("DOCX property change requires its previous properties")?;
    if children.next().transpose()?.is_some() {
        return Err("unsupported DOCX property change content".into());
    }
    Ok(Some((changed, previous)))
}

impl StoryReview {
    fn change<'a>(
        &mut self,
        node: Node<'a, 'a>,
        ns: &str,
        source: &mut Option<(u32, &'a str)>,
    ) -> Result<(), String> {
        let id = number(node, ns, "id")?;
        if !self.changes.insert(id) {
            return Err("duplicate DOCX change identifier".into());
        }
        let author = node
            .attribute((ns, "author"))
            .filter(|value| !value.trim().is_empty())
            .ok_or("DOCX change requires an author")?;
        if let Some((_, first)) = source {
            if *first != author {
                return Err(
                    "DOCX review supports a single author of changes in each paragraph".into(),
                );
            }
        } else {
            *source = Some((id, author));
        }
        Ok(())
    }

    pub(super) fn paragraph(
        &mut self,
        node: Node<'_, '_>,
        ns: &str,
        id: String,
        review: &mut Review,
    ) -> Result<Paragraph, String> {
        let mut base = RunBuffer::default();
        let mut candidate = RunBuffer::default();
        let mut old_style = ParagraphStyle::Normal;
        let mut new_style = ParagraphStyle::Normal;
        let mut source = None;
        let mut markers = BTreeMap::<u32, Markers>::new();
        let mut page_break = false;
        for (index, child) in elements(node).enumerate() {
            let child = child?;
            if page_break {
                return Err("unsupported DOCX content after a paragraph page break".into());
            }
            if index == 0 && child.has_tag_name((ns, "pPr")) {
                if let Some((tracked, previous)) =
                    previous_properties(child, ns, "pPr", "pPrChange")?
                {
                    self.change(tracked, ns, &mut source)?;
                    old_style = paragraph_style(previous, ns)?;
                    new_style = paragraph_style_filtered(child, ns, Some(tracked))?;
                } else {
                    old_style = paragraph_style(child, ns)?;
                    new_style = old_style;
                }
            } else if child.has_tag_name((ns, "r")) {
                if let Some(reference) = annotation_run(child, ns, "commentReference")? {
                    let marker = markers.entry(number(reference, ns, "id")?).or_default();
                    record_marker(&mut marker.reference, base.len)?;
                    continue;
                }
                let changed = child
                    .first_element_child()
                    .filter(|item| item.has_tag_name((ns, "rPr")))
                    .map(|item| previous_properties(item, ns, "rPr", "rPrChange"))
                    .transpose()?
                    .flatten();
                let mut text = String::new();
                let new_marks = import_run_content(
                    child,
                    ns,
                    &mut text,
                    &mut page_break,
                    false,
                    changed.map(|(node, _)| node),
                    false,
                )?;
                let old_marks = if let Some((tracked, previous)) = changed {
                    self.change(tracked, ns, &mut source)?;
                    run_marks_filtered(previous, ns, None)?
                } else {
                    new_marks
                };
                base.push(&text, old_marks)?;
                candidate.push(&text, new_marks)?;
            } else if child.has_tag_name((ns, "ins")) || child.has_tag_name((ns, "del")) {
                self.change(child, ns, &mut source)?;
                let deleted = child.has_tag_name((ns, "del"));
                let target = if deleted { &mut base } else { &mut candidate };
                for run in elements(child) {
                    let run = run?;
                    if !run.has_tag_name((ns, "r")) {
                        return Err(unsupported(run));
                    }
                    let mut text = String::new();
                    let marks = import_run_content(
                        run,
                        ns,
                        &mut text,
                        &mut page_break,
                        deleted,
                        None,
                        false,
                    )?;
                    if page_break {
                        return Err("tracked DOCX page breaks are unsupported".into());
                    }
                    target.push(&text, marks)?;
                }
            } else if child.has_tag_name((ns, "commentRangeStart"))
                || child.has_tag_name((ns, "commentRangeEnd"))
            {
                require_leaf(child)?;
                let marker = markers.entry(number(child, ns, "id")?).or_default();
                let slot = if child.has_tag_name((ns, "commentRangeStart")) {
                    &mut marker.start
                } else {
                    &mut marker.end
                };
                record_marker(slot, base.len)?;
            } else {
                return Err(unsupported(child));
            }
        }
        for (code, marker) in markers {
            let [start, end] = marker.range()?;
            let anchor = Anchor {
                paragraph: id.clone(),
                start,
                end,
                quote: base.text.chars().skip(start).take(end - start).collect(),
                detached: false,
            };
            if self.anchors.insert(code, anchor).is_some() {
                return Err("DOCX comments spanning multiple paragraphs are unsupported".into());
            }
        }
        validate_text(&base.text)?;
        if let Some((revision, author)) = source {
            validate_text(&candidate.text)?;
            if base.text != candidate.text || old_style != new_style || base.runs != candidate.runs
            {
                review.changes.push(Proposal {
                    id: format!("change-{revision}"),
                    author: author.into(),
                    paragraph: id.clone(),
                    text: candidate.text,
                    style: new_style,
                    runs: candidate.runs,
                });
            }
        }
        Ok(Paragraph {
            id,
            text: base.text,
            style: old_style,
            runs: base.runs,
            page_break_after: page_break,
        })
    }
}

struct CommentBody {
    author: String,
    text: String,
    last_paragraph: Option<u32>,
}

#[derive(Default)]
struct CommentMeta {
    resolved: bool,
    parent: Option<u32>,
}

fn read_comment_bodies(xml: &Xml<'_>) -> Result<BTreeMap<u32, CommentBody>, String> {
    let root = xml.root_element();
    let ns = root
        .tag_name()
        .namespace()
        .filter(|ns| matches!(*ns, WORD | STRICT_WORD))
        .ok_or("unsupported DOCX comments namespace")?;
    if !root.has_tag_name((ns, "comments")) {
        return Err("invalid DOCX comments root".into());
    }
    let mut bodies = BTreeMap::new();
    for comment in elements(root) {
        let comment = comment?;
        if !comment.has_tag_name((ns, "comment")) {
            return Err(unsupported(comment));
        }
        let id = number(comment, ns, "id")?;
        let author = comment
            .attribute((ns, "author"))
            .ok_or("DOCX comment requires an author")?;
        let mut text = String::new();
        let mut last_paragraph = None;
        for (index, paragraph) in elements(comment).enumerate() {
            let paragraph = paragraph?;
            if !paragraph.has_tag_name((ns, "p")) {
                return Err(unsupported(paragraph));
            }
            last_paragraph = paragraph_id(paragraph, W14, "paraId")?;
            if index > 0 {
                text.push('\n');
            }
            for (index, run) in elements(paragraph).enumerate() {
                let run = run?;
                if index == 0 && run.has_tag_name((ns, "pPr")) {
                    check_properties(run, ns, &["pStyle"])?;
                    continue;
                }
                if !run.has_tag_name((ns, "r")) {
                    return Err(unsupported(run));
                }
                if annotation_run(run, ns, "annotationRef")?.is_some() {
                    continue;
                }
                let mut page_break = false;
                import_run(run, ns, &mut text, &mut page_break)?;
                if page_break {
                    return Err("DOCX comment page breaks are unsupported".into());
                }
            }
        }
        let text = text.replace(SOFT_LINE_BREAK, "\n");
        if bodies
            .insert(
                id,
                CommentBody {
                    author: author.into(),
                    text,
                    last_paragraph,
                },
            )
            .is_some()
        {
            return Err("duplicate DOCX comment identifier".into());
        }
    }
    Ok(bodies)
}

fn read_comment_meta(xml: &Xml<'_>) -> Result<BTreeMap<u32, CommentMeta>, String> {
    if !xml.root_element().has_tag_name((W15, "commentsEx")) {
        return Err("invalid DOCX extended comments root".into());
    }
    let mut extended = BTreeMap::new();
    for entry in elements(xml.root_element()) {
        let entry = entry?;
        if !entry.has_tag_name((W15, "commentEx")) {
            return Err(unsupported(entry));
        }
        require_leaf(entry)?;
        let id =
            paragraph_id(entry, W15, "paraId")?.ok_or("DOCX extended comment requires paraId")?;
        let parent = paragraph_id(entry, W15, "paraIdParent")?;
        let resolved = match entry.attribute((W15, "done")) {
            None | Some("0" | "false") => false,
            Some("1" | "true") => true,
            _ => return Err("invalid DOCX comment resolution value".into()),
        };
        if extended
            .insert(id, CommentMeta { resolved, parent })
            .is_some()
        {
            return Err("duplicate DOCX extended comment identifier".into());
        }
    }
    Ok(extended)
}

pub(super) fn import_comments(
    package: &mut Package<'_>,
    docs: &mut Docs,
    mut anchors: Anchors,
) -> Result<(), String> {
    if !package.has_part(package::COMMENTS) {
        return if anchors.is_empty() {
            Ok(())
        } else {
            Err("DOCX story references missing comments".into())
        };
    }
    let xml = package.read(package::COMMENTS, MAX_COMMENTS_XML)?;
    let bodies = read_comment_bodies(&parse_xml(&xml, MAX_STORY_NODES)?)?;
    let meta = if package.has_part(package::COMMENTS_EXTENDED) {
        let xml = package.read(package::COMMENTS_EXTENDED, MAX_COMMENTS_XML)?;
        read_comment_meta(&parse_xml(&xml, MAX_STORY_NODES)?)?
    } else {
        BTreeMap::new()
    };
    let mut by_paragraph = BTreeMap::new();
    for (&id, body) in &bodies {
        if let Some(paragraph) = body.last_paragraph
            && by_paragraph.insert(paragraph, id).is_some()
        {
            return Err("duplicate DOCX comment paragraph identifier".into());
        }
    }
    if meta.keys().any(|key| !by_paragraph.contains_key(key)) {
        return Err("DOCX extended comment names a missing comment paragraph".into());
    }
    let mut parents = BTreeMap::new();
    for (&id, body) in &bodies {
        let parent = body
            .last_paragraph
            .and_then(|item| meta.get(&item))
            .and_then(|meta| meta.parent);
        if let Some(parent) = parent {
            let parent = *by_paragraph
                .get(&parent)
                .ok_or("DOCX reply names a missing parent")?;
            parents.insert(id, parent);
        }
    }
    let mut grouped = BTreeMap::<u32, Vec<Reply>>::new();
    for (&id, &parent_id) in &parents {
        if anchors.contains_key(&id) {
            return Err("DOCX reply unexpectedly has a story anchor".into());
        }
        let body = &bodies[&id];
        let mut parent = parent_id;
        let mut visited = HashSet::from([id]);
        while let Some(&next) = parents.get(&parent) {
            if !visited.insert(parent) {
                return Err("cyclic DOCX reply relationships".into());
            }
            parent = next;
        }
        grouped.entry(parent).or_default().push(Reply {
            id: format!("reply-{id}"),
            author: body.author.clone(),
            text: body.text.clone(),
        });
    }
    for (id, body) in bodies {
        if parents.contains_key(&id) {
            continue;
        }
        let anchor = anchors
            .remove(&id)
            .ok_or("DOCX comment lacks a story anchor")?;
        let resolved = body
            .last_paragraph
            .and_then(|item| meta.get(&item))
            .is_some_and(|meta| meta.resolved);
        docs.review.comments.push(Thread {
            id: format!("comment-{id}"),
            author: body.author,
            text: body.text,
            anchor,
            resolved,
            replies: grouped.remove(&id).unwrap_or_default(),
        });
    }
    if !anchors.is_empty() || !grouped.is_empty() {
        return Err("DOCX comment markup references an unknown comment".into());
    }
    Ok(())
}

fn escape_attribute(out: &mut String, input: &str) -> Result<(), String> {
    for (index, section) in input.split('"').enumerate() {
        if index > 0 {
            out.push_str("&quot;");
        }
        escape_xml_text(out, section)?;
    }
    Ok(())
}

type CommentsXml = (String, String);

fn write_comment(
    body: &mut String,
    extended: &mut String,
    id: u32,
    author: &str,
    text: &str,
    parent: Option<u32>,
    resolved: bool,
) -> Result<(), String> {
    let paragraph = 0x1000_0000 + id;
    let _ = write!(body, "<w:comment w:id=\"{id}\" w:author=\"");
    escape_attribute(body, author)?;
    body.push_str("\">");
    let mut lines = text.split('\n').peekable();
    while let Some(line) = lines.next() {
        if lines.peek().is_none() {
            let _ = write!(body, "<w:p w14:paraId=\"{paragraph:08X}\">");
        } else {
            body.push_str("<w:p>");
        }
        write_run(body, line, Marks::default())?;
        body.push_str("</w:p>");
    }
    body.push_str("</w:comment>");
    let _ = write!(
        extended,
        "<w15:commentEx w15:paraId=\"{paragraph:08X}\" w15:done=\"{}\"",
        u8::from(resolved)
    );
    if let Some(parent) = parent {
        let parent = 0x1000_0000 + parent;
        let _ = write!(extended, " w15:paraIdParent=\"{parent:08X}\"");
    }
    extended.push_str("/>");
    Ok(())
}

#[derive(Default)]
struct Boundaries {
    open: Vec<u32>,
    close: Vec<u32>,
    points: Vec<u32>,
}

type CommentBounds<'a> = BTreeMap<&'a str, BTreeMap<usize, Boundaries>>;

fn comments_xml(threads: &[Thread]) -> Result<(CommentBounds<'_>, Option<CommentsXml>), String> {
    let mut bounds = CommentBounds::new();
    let mut body = format!("{XML_HEADER}<w:comments xmlns:w=\"{WORD}\" xmlns:w14=\"{W14}\">");
    let mut extended = format!("{XML_HEADER}<w15:commentsEx xmlns:w15=\"{W15}\">");
    let mut next = 0;
    for thread in threads.iter().filter(|thread| !thread.anchor.detached) {
        let id = next;
        next += 1;
        let offsets = bounds.entry(&thread.anchor.paragraph).or_default();
        let Anchor { start, end, .. } = thread.anchor;
        if start == end {
            offsets.entry(start).or_default().points.push(id);
        } else {
            offsets.entry(start).or_default().open.push(id);
            offsets.entry(end).or_default().close.push(id);
        }
        write_comment(
            &mut body,
            &mut extended,
            id,
            &thread.author,
            &thread.text,
            None,
            thread.resolved,
        )?;
        for reply in &thread.replies {
            write_comment(
                &mut body,
                &mut extended,
                next,
                &reply.author,
                &reply.text,
                Some(id),
                false,
            )?;
            next += 1;
        }
    }
    if next == 0 {
        return Ok((bounds, None));
    }
    body.push_str("</w:comments>");
    extended.push_str("</w15:commentsEx>");
    if body.len() > MAX_COMMENTS_XML || extended.len() > MAX_COMMENTS_XML {
        return Err("DOCX comment markup exceeds the XML export limit".into());
    }
    Ok((bounds, Some((body, extended))))
}

fn write_reference(out: &mut String, id: u32) {
    let _ = write!(
        out,
        "<w:commentRangeEnd w:id=\"{id}\"/><w:r><w:commentReference w:id=\"{id}\"/></w:r>"
    );
}

fn write_boundaries(out: &mut String, boundary: &Boundaries) -> usize {
    for &id in &boundary.close {
        write_reference(out, id);
    }
    for id in boundary.open.iter().chain(&boundary.points) {
        let _ = write!(out, "<w:commentRangeStart w:id=\"{id}\"/>");
    }
    for &id in &boundary.points {
        write_reference(out, id);
    }
    3 * boundary.close.len() + boundary.open.len() + 4 * boundary.points.len()
}

struct MarkedText<'a> {
    text: &'a str,
    runs: &'a [Run],
    offsets: Vec<usize>,
}

impl<'a> MarkedText<'a> {
    fn new(paragraph: &'a Paragraph) -> Self {
        let text = paragraph.text.as_str();
        let offsets = text
            .char_indices()
            .map(|(offset, _)| offset)
            .chain([text.len()])
            .collect();
        Self {
            text,
            runs: &paragraph.runs,
            offsets,
        }
    }

    fn len(&self) -> usize {
        self.offsets.len() - 1
    }

    fn marks_at(&self, scalar: usize) -> Marks {
        self.runs
            .get(self.runs.partition_point(|run| run.end <= scalar))
            .filter(|run| run.start <= scalar)
            .map_or(Marks::default(), |run| run.marks())
    }

    fn character(&self, index: usize) -> &str {
        &self.text[self.offsets[index]..self.offsets[index + 1]]
    }

    fn range(
        &self,
        out: &mut String,
        start: usize,
        end: usize,
        deleted: bool,
    ) -> Result<usize, String> {
        if start == end {
            return Ok(0);
        }
        let mut nodes = 0;
        let mut cursor = start;
        for run in self
            .runs
            .iter()
            .skip(self.runs.partition_point(|run| run.end <= start))
            .take_while(|run| run.start < end)
        {
            let low = run.start.max(start);
            let high = run.end.min(end);
            nodes += write_run_content(
                out,
                &self.text[self.offsets[cursor]..self.offsets[low]],
                Marks::default(),
                deleted,
            )?;
            nodes += write_run_content(
                out,
                &self.text[self.offsets[low]..self.offsets[high]],
                run.marks(),
                deleted,
            )?;
            cursor = high;
        }
        nodes += write_run_content(
            out,
            &self.text[self.offsets[cursor]..self.offsets[end]],
            Marks::default(),
            deleted,
        )?;
        Ok(nodes)
    }
}

fn differences(base: &MarkedText<'_>, candidate: &MarkedText<'_>) -> (usize, usize, usize) {
    let common = base.len().min(candidate.len());
    let same = |old, new| {
        base.character(old) == candidate.character(new)
            && base.marks_at(old) == candidate.marks_at(new)
    };
    let prefix = (0..common).take_while(|&index| same(index, index)).count();
    let suffix = (1..=common - prefix)
        .take_while(|&back| same(base.len() - back, candidate.len() - back))
        .count();
    (prefix, base.len() - suffix, candidate.len() - suffix)
}

fn begin_change(out: &mut String, tag: &str, next: &mut u32, author: &str) -> Result<(), String> {
    let _ = write!(out, "<w:{tag} w:id=\"{next}\" w:author=\"");
    *next += 1;
    escape_attribute(out, author)?;
    out.push_str("\">");
    Ok(())
}

fn write_mark_change(
    out: &mut String,
    text: &str,
    old: Marks,
    new: Marks,
    next: &mut u32,
    author: &str,
) -> Result<usize, String> {
    out.push_str("<w:r><w:rPr>");
    let mut nodes = 4 + write_run_properties(out, new);
    begin_change(out, "rPrChange", next, author)?;
    out.push_str("<w:rPr>");
    nodes += write_run_properties(out, old);
    out.push_str("</w:rPr></w:rPrChange></w:rPr>");
    nodes += write_run_text(out, text, false)?;
    out.push_str("</w:r>");
    Ok(nodes)
}

fn write_reviewed_paragraph(
    out: &mut String,
    paragraph: &Paragraph,
    change: Option<&Proposal>,
    boundaries: Option<&BTreeMap<usize, Boundaries>>,
    next: &mut u32,
) -> Result<usize, String> {
    let mut nodes = 1;
    out.push_str("<w:p>");
    let style = change.map_or(paragraph.style, |proposal| proposal.style);
    if style != paragraph.style {
        let _ = write!(out, "<w:pPr><w:pStyle w:val=\"{}\"/>", style.word_id());
        begin_change(
            out,
            "pPrChange",
            next,
            &change.expect("changed style has a proposal").author,
        )?;
        let _ = write!(
            out,
            "<w:pPr><w:pStyle w:val=\"{}\"/></w:pPr></w:pPrChange></w:pPr>",
            paragraph.style.word_id()
        );
        nodes += 5;
    } else if !matches!(style, ParagraphStyle::Normal) {
        let _ = write!(
            out,
            "<w:pPr><w:pStyle w:val=\"{}\"/></w:pPr>",
            style.word_id()
        );
        nodes += 2;
    }

    let base = MarkedText::new(paragraph);
    let candidate_paragraph = change.map(|item| item.candidate(paragraph));
    let candidate = candidate_paragraph.as_ref().map(MarkedText::new);
    let (start, old_end, new_end) = candidate
        .as_ref()
        .map_or((base.len(), base.len(), base.len()), |text| {
            differences(&base, text)
        });
    let format_edit = candidate
        .as_ref()
        .filter(|text| text.text == base.text && text.runs != base.runs);
    let mut cuts = vec![0, base.len(), start, old_end];
    cuts.extend(boundaries.into_iter().flat_map(|map| map.keys().copied()));
    if let Some(candidate) = format_edit {
        cuts.extend(
            base.runs
                .iter()
                .chain(candidate.runs)
                .flat_map(|run| [run.start, run.end]),
        );
    }
    cuts.sort_unstable();
    cuts.dedup();
    for (index, &offset) in cuts.iter().enumerate() {
        if let Some(boundary) = boundaries.and_then(|map| map.get(&offset)) {
            nodes += write_boundaries(out, boundary);
        }
        if offset == start && new_end > start && format_edit.is_none() {
            let proposal = change.expect("inserted text has a proposal");
            begin_change(out, "ins", next, &proposal.author)?;
            nodes += 1 + candidate
                .as_ref()
                .expect("proposal text")
                .range(out, start, new_end, false)?;
            out.push_str("</w:ins>");
        }
        if let Some(&end) = cuts.get(index + 1) {
            if let Some(candidate) = format_edit {
                let old = base.marks_at(offset);
                let new = candidate.marks_at(offset);
                if old != new {
                    let text = &base.text[base.offsets[offset]..base.offsets[end]];
                    let author = &change.expect("format change has a proposal").author;
                    nodes += write_mark_change(out, text, old, new, next, author)?;
                } else {
                    nodes += base.range(out, offset, end, false)?;
                }
                continue;
            }
            let deleted = offset >= start && end <= old_end;
            if deleted {
                begin_change(
                    out,
                    "del",
                    next,
                    &change.expect("deleted text has a proposal").author,
                )?;
                nodes += 1;
            }
            nodes += base.range(out, offset, end, deleted)?;
            if deleted {
                out.push_str("</w:del>");
            }
        }
    }
    if paragraph.page_break_after {
        out.push_str("<w:r><w:br w:type=\"page\"/></w:r>");
        nodes += 2;
    }
    out.push_str("</w:p>");
    Ok(nodes)
}

pub(super) fn export(docs: &Docs) -> Result<(String, Option<CommentsXml>), String> {
    let (bounds, comments) = comments_xml(&docs.review.comments)?;
    let proposals: BTreeMap<_, _> = docs
        .review
        .changes
        .iter()
        .map(|change| (change.paragraph.as_str(), change))
        .collect();
    let mut xml = format!("{XML_HEADER}<w:document xmlns:w=\"{WORD}\"><w:body>");
    let mut next = 1;
    let mut nodes = 5;
    for paragraph in &docs.paragraphs {
        nodes += write_reviewed_paragraph(
            &mut xml,
            paragraph,
            proposals.get(paragraph.id.as_str()).copied(),
            bounds.get(paragraph.id.as_str()),
            &mut next,
        )?;
        if xml.len() > MAX_STORY_XML || nodes > MAX_STORY_NODES as usize {
            return Err("DOCX review markup exceeds the XML export limit".into());
        }
    }
    xml.push_str("</w:body></w:document>");
    if xml.len() > MAX_STORY_XML {
        return Err("DOCX review markup exceeds the XML export limit".into());
    }
    Ok((xml, comments))
}
