//! Explicit text recovery for IDML files outside the editable layout subset.

use super::{
    BTreeMap, BTreeSet, Frame, Layout, Link, MAX_STORY_CHARS, Node, PT_PER_MM, Palette, Rect,
    Story, Xml, children, flag, frame_link, geometry, id, label, local, read_art, translation,
};
use crate::publication::idml::{IdmlAssetPlacement, IdmlLinkedAsset};

const MAX_LINK_REPORT: usize = 128;
const MAX_RECOVERY_TEXT_BYTES: usize = 96 * 1024;
const MAX_DEPTH: usize = 48;
const UNPLACED_FRAME: &str =
    "Some unsupported text-frame geometry is omitted. Its text remains editable in the story list.";
const ANCHORED_ART: &str = "Linked and embedded graphics are listed for review. Verified rectangular page frames can be resolved with an explicit PNG or JPEG. Asset locations are never opened.";

fn graphic(node: Xml<'_, '_>) -> bool {
    matches!(
        node.tag_name().name(),
        "Image" | "PDF" | "EPS" | "SVG" | "PICT" | "Link" | "ImportedPage"
    )
}

pub(super) fn record_assets(
    root: Xml<'_, '_>,
    slots: Option<&[(String, Rect)]>,
    model: &mut Layout,
) {
    for item in root.descendants().filter(|node| graphic(*node)) {
        model.warnings.insert(ANCHORED_ART.into());
        if !item.has_tag_name("Link") {
            continue;
        }
        if model.linked_assets.len() == MAX_LINK_REPORT {
            model
                .warnings
                .insert("The asset list is limited to the first 128 link records.".into());
            break;
        }
        let text = |value: &str| -> String {
            value
                .chars()
                .filter(|ch| !ch.is_control())
                .take(120)
                .collect()
        };
        let location = item.attribute("LinkResourceURI").unwrap_or("");
        let location = location.split(['?', '#']).next().unwrap_or("");
        let path = location
            .split_once("://")
            .map_or(location, |(_, authority)| {
                authority.split_once('/').map_or("", |(_, path)| path)
            });
        let decoded = percent_encoding::percent_decode_str(path).decode_utf8_lossy();
        let basename = decoded.rsplit(['/', '\\', ':']).next().unwrap_or("");
        let format = item
            .attribute("LinkResourceFormat")
            .unwrap_or("Unspecified");
        let idml_placement =
            slots.and_then(|slots| recover_graphic_placement(root, item, slots, model));
        model.linked_assets.push(IdmlLinkedAsset {
            name: text(if basename.is_empty() {
                "Unnamed asset"
            } else {
                basename
            }),
            format: text(format.trim_start_matches("$ID/")),
            embedded: item.attribute("StoredState") == Some("Embedded"),
            native_placement: None,
            idml_placement,
            cached_rendition: None,
        });
    }
}

fn recover_graphic_placement(
    root: Xml<'_, '_>,
    link: Xml<'_, '_>,
    slots: &[(String, Rect)],
    model: &Layout,
) -> Option<IdmlAssetPlacement> {
    let content = link
        .parent()
        .filter(|node| matches!(node.tag_name().name(), "Image" | "PDF"))?;
    let frame = content
        .parent()
        .filter(|node| node.has_tag_name("Rectangle") && node.parent() == Some(root))?;
    if frame
        .descendants()
        .filter(|child| child.has_tag_name("Link"))
        .count()
        != 1
        || !flag(frame, "Visible", true).ok()?
        || flag(frame, "Nonprinting", false).ok()?
        || frame
            .children()
            .filter(|child| {
                matches!(
                    child.tag_name().name(),
                    "Image" | "PDF" | "EPS" | "SVG" | "PICT" | "ImportedPage"
                )
            })
            .count()
            != 1
    {
        return None;
    }
    let identity = id(frame).ok()?;
    if identity.len() > 512 || identity.chars().any(char::is_control) {
        return None;
    }
    let (page, rect) = local(geometry(frame, false).ok()?, slots).ok()?;
    let ordinal = model
        .pages
        .iter()
        .position(|candidate| candidate.id == page)?
        + 1;
    Some(IdmlAssetPlacement {
        page: ordinal,
        frame: identity,
        clip_x_mm: rect.x / PT_PER_MM,
        clip_y_mm: rect.y / PT_PER_MM,
        clip_width_mm: rect.w / PT_PER_MM,
        clip_height_mm: rect.h / PT_PER_MM,
    })
}

fn record_frame(
    node: Xml<'_, '_>,
    ids: &mut BTreeSet<String>,
    links: &mut BTreeMap<String, Link>,
) -> Result<String, String> {
    let key = id(node)?;
    if !ids.insert(key.clone()) {
        return Err("duplicate IDML frame identifier".into());
    }
    links.insert(key.clone(), frame_link(node));
    Ok(key)
}

pub(super) fn omitted_parent_item(
    node: Xml<'_, '_>,
    model: &mut Layout,
    ids: &mut BTreeSet<String>,
    links: &mut BTreeMap<String, Link>,
) -> Result<bool, String> {
    let mut frames = false;
    for frame in node
        .descendants()
        .filter(|child| child.has_tag_name("TextFrame"))
    {
        record_frame(frame, ids, links)?;
        frames = true;
    }
    if frames {
        model.warnings.insert(
            "Parent text frames are kept as editable unplaced stories. Automatic parent text and repeated placements are omitted.".into(),
        );
    }
    Ok(frames || node.descendants().any(graphic))
}

pub(super) fn spread_items(
    spread: Xml<'_, '_>,
    slots: &[(String, Rect)],
    palette: &Palette,
    model: &mut Layout,
    ids: &mut BTreeSet<String>,
    links: &mut BTreeMap<String, Link>,
) -> Result<(), String> {
    let mut walk = SpreadItems {
        palette,
        model,
        ids,
        links,
    };
    for item in spread.children().filter(Node::is_element) {
        walk.item(item, Some(slots), 0)?;
    }
    Ok(())
}

struct SpreadItems<'a> {
    palette: &'a Palette,
    model: &'a mut Layout,
    ids: &'a mut BTreeSet<String>,
    links: &'a mut BTreeMap<String, Link>,
}

impl SpreadItems<'_> {
    fn item(
        &mut self,
        node: Xml<'_, '_>,
        slots: Option<&[(String, Rect)]>,
        depth: usize,
    ) -> Result<(), String> {
        if depth > MAX_DEPTH {
            return Err("IDML recovery groups are nested too deeply".into());
        }
        if node.has_tag_name("Group") {
            self.model.warnings.insert("Grouped page items become independently editable items. Group structure, visibility, and effects are omitted.".into());
            let adjusted = slots.zip(translation(node).ok()).map(|(slots, [x, y])| {
                slots
                    .iter()
                    .map(|(id, rect)| {
                        (
                            id.clone(),
                            Rect {
                                x: rect.x - x,
                                y: rect.y - y,
                                ..*rect
                            },
                        )
                    })
                    .collect::<Vec<_>>()
            });
            if adjusted.is_none() {
                self.model.warnings.insert("Transformed groups with unsupported geometry are omitted from the recovered pages.".into());
            }
            for child in node.children().filter(Node::is_element) {
                self.item(child, adjusted.as_deref(), depth + 1)?;
            }
            return Ok(());
        }
        if node.has_tag_name("TextFrame") {
            let key = record_frame(node, self.ids, self.links)?;
            if let Some(frame) = slots.and_then(|slots| recovered_frame(node, slots, key)) {
                self.model.frames.push(frame);
            } else {
                self.model.warnings.insert(UNPLACED_FRAME.into());
            }
            return Ok(());
        }
        let has_nested_text = node
            .descendants()
            .any(|child| child.has_tag_name("TextFrame"));
        if has_nested_text {
            for frame in node
                .descendants()
                .filter(|child| child.has_tag_name("TextFrame"))
            {
                record_frame(frame, self.ids, self.links)?;
            }
            self.model.warnings.insert(UNPLACED_FRAME.into());
        }
        if let Some(slots) = slots
            && !has_nested_text
            && !node.descendants().any(graphic)
            && let Some(art) = read_art(node, slots, self.palette, &mut self.model.warnings)?
        {
            if !self.ids.insert(art.id.clone()) {
                return Err("duplicate IDML artwork identifier".into());
            }
            self.model.art.push(art);
        }
        Ok(())
    }
}

fn recovered_frame(node: Xml<'_, '_>, slots: &[(String, Rect)], id: String) -> Option<Frame> {
    if node
        .descendants()
        .any(|child| child != node && child.has_tag_name("TextFrame"))
        || !flag(node, "Visible", true).ok()?
        || flag(node, "Nonprinting", false).ok()?
    {
        return None;
    }
    let (page, mut rect) = local(geometry(node, false).ok()?, slots).ok()?;
    let bounds = slots.iter().find(|(id, _)| *id == page)?.1;
    let epsilon = 0.000_001;
    if rect.x < -epsilon
        || rect.y < -epsilon
        || rect.w < PT_PER_MM
        || rect.h < PT_PER_MM
        || rect.x + rect.w > bounds.w + epsilon
        || rect.y + rect.h > bounds.h + epsilon
    {
        return None;
    }
    rect.x = rect.x.max(0.0);
    rect.y = rect.y.max(0.0);
    rect.w = rect.w.min(bounds.w - rect.x);
    rect.h = rect.h.min(bounds.h - rect.y);
    Some(Frame {
        id,
        name: label(node, "Name", "Text frame"),
        page,
        rect,
        padding: 0.0,
        first_baseline: None,
        column_count: 1,
        column_gutter: 0.0,
    })
}

pub(super) fn story_parts(
    node: Xml<'_, '_>,
    warnings: &mut BTreeSet<String>,
) -> Result<Vec<Story>, String> {
    let source_id = id(node)?;
    let name = label(node, "StoryTitle", "Story");
    let mut text = String::new();
    collect_text(node, &mut text, warnings, 0)?;
    let mut pieces = Vec::new();
    let mut remaining = text.as_str();
    while let Some((limit, _)) = remaining.char_indices().nth(MAX_STORY_CHARS) {
        let boundary = remaining[..limit]
            .rfind('\n')
            .filter(|index| *index > limit / 2)
            .map_or(limit, |index| index + 1);
        let (piece, rest) = remaining.split_at(boundary);
        pieces.push(piece);
        remaining = rest;
    }
    pieces.push(remaining);
    if pieces.len() > 1 {
        warnings.insert("Long source stories are split into editable parts at paragraph boundaries where possible. Their continuation parts are unplaced.".into());
    }
    pieces
        .into_iter()
        .enumerate()
        .map(|(index, text)| {
            let (id, name) = if index == 0 {
                (source_id.clone(), name.clone())
            } else {
                let suffix = format!(" (part {})", index + 1);
                let mut title = name.clone();
                while crate::presentation::validate_name(&format!("{title}{suffix}")).is_err() {
                    if title.pop().is_none() {
                        return Err("Invalid recovered IDML story title".into());
                    }
                }
                title.push_str(&suffix);
                (format!("{source_id}#recovered-{index}"), title)
            };
            Ok(Story {
                id,
                name,
                text: text.into(),
                style: String::new(),
                paragraph_styles: BTreeMap::new(),
                runs: Vec::new(),
                order: Vec::new(),
                tables: Vec::new(),
            })
        })
        .collect()
}

fn collect_text(
    node: Xml<'_, '_>,
    output: &mut String,
    warnings: &mut BTreeSet<String>,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("IDML recovery story content is nested too deeply".into());
    }
    if node.is_pi() {
        warnings.insert("Unresolved content markers are omitted from recovered text.".into());
    } else if node.is_element() {
        match node.tag_name().name() {
            "Content" => {
                for child in node.children() {
                    if child.is_text() {
                        output.extend(
                            child
                                .text()
                                .unwrap_or("")
                                .chars()
                                .map(|ch| if ch == '\r' { '\n' } else { ch })
                                .filter(|ch| !ch.is_control() || matches!(ch, '\n' | '\t')),
                        );
                    } else if child.is_pi() || child.is_element() {
                        warnings.insert(
                            "Unresolved content markers are omitted from recovered text.".into(),
                        );
                    }
                }
            }
            "Br" => output.push('\n'),
            "TextVariableInstance" => {
                warnings.insert("Resolved text variables are recovered as ordinary text.".into());
                if let Some(text) = node.attribute("ResultText") {
                    output.extend(text.chars().filter(|ch| !ch.is_control()));
                }
            }
            "Footnote" | "Endnote" | "Note" => {
                warnings.insert("Note text is recovered inline between line breaks.".into());
                output.push('\n');
                collect_children(node, output, warnings, depth)?;
                output.push('\n');
            }
            "Table" => {
                warnings.insert("Table cells are recovered as text in table order.".into());
                output.push('\n');
                let mut cells: Vec<_> = children(node, "Cell").collect();
                let position = |cell: Xml<'_, '_>| {
                    cell.attribute("Name")
                        .and_then(|name| name.split_once(':'))
                        .and_then(|(column, row)| {
                            Some((row.parse::<u32>().ok()?, column.parse::<u32>().ok()?))
                        })
                };
                cells.sort_by_key(|cell| position(*cell).unwrap_or((u32::MAX, u32::MAX)));
                let mut previous = None;
                for cell in cells {
                    let current = position(cell);
                    if previous.is_some() {
                        output.push(if previous == current.map(|(row, _)| row) {
                            '\t'
                        } else {
                            '\n'
                        });
                    }
                    collect_children(cell, output, warnings, depth)?;
                    previous = current.map(|(row, _)| row);
                }
                output.push('\n');
            }
            "Story"
            | "ParagraphStyleRange"
            | "CharacterStyleRange"
            | "HyperlinkTextSource"
            | "CrossReferenceSource"
            | "Change"
            | "XmlStory"
            | "XMLElement" => {
                collect_children(node, output, warnings, depth)?;
            }
            "Properties" | "StoryPreference" | "InCopyExportOption" => {}
            _ => {
                warnings
                    .insert("Unsupported story objects are omitted from recovered text.".into());
            }
        }
    }
    if output.len() > MAX_RECOVERY_TEXT_BYTES {
        return Err("IDML recovered story exceeds the bounded text budget".into());
    }
    Ok(())
}

fn collect_children(
    node: Xml<'_, '_>,
    output: &mut String,
    warnings: &mut BTreeSet<String>,
    depth: usize,
) -> Result<(), String> {
    for child in node.children() {
        collect_text(child, output, warnings, depth + 1)?;
    }
    Ok(())
}
