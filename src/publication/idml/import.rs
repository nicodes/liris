use std::collections::{BTreeMap, BTreeSet};

use roxmltree::Node;

use crate::publication::story::{
    DEFAULT_COLUMN_GUTTER_MM, MAX_FIXED_LEADING, MAX_FRAME_COLUMNS, MAX_STORY_CHARS, MAX_STYLES,
    runs,
};

use super::{
    Artwork, BASE_STYLE, BaselineMode, FirstBaseline, Frame, LIRIS_BODY, Layout, Margins, NONE, NS,
    PT_PER_MM, Page, Rect, Side, Story, Style, Template,
    package::{Package, parse, valid_path},
};

mod recovery;

type Xml<'a, 'input> = Node<'a, 'input>;

fn children<'a, 'input>(
    node: Xml<'a, 'input>,
    name: &str,
) -> impl Iterator<Item = Xml<'a, 'input>> {
    node.children()
        .filter(move |child| child.is_element() && child.tag_name().name() == name)
}

fn child<'a, 'i>(node: Xml<'a, 'i>, name: &str) -> Option<Xml<'a, 'i>> {
    children(node, name).next()
}

fn attr<'a>(node: Xml<'a, '_>, name: &str) -> Result<&'a str, String> {
    node.attribute(name)
        .ok_or_else(|| format!("IDML {} requires {name}", node.tag_name().name()))
}

fn id(node: Xml<'_, '_>) -> Result<String, String> {
    let id = attr(node, "Self")?;
    if id.is_empty() || id.len() > 192 || id.chars().any(char::is_control) {
        return Err("invalid IDML object identifier".into());
    }
    Ok(id.to_owned())
}

fn label(node: Xml<'_, '_>, field: &str, fallback: &str) -> String {
    node.attribute(field)
        .filter(|raw| {
            !raw.trim().is_empty()
                && *raw != "$ID/"
                && crate::presentation::validate_name(raw).is_ok()
        })
        .unwrap_or(fallback)
        .to_owned()
}

fn num(raw: &str) -> Result<f64, String> {
    raw.parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && value.abs() <= 1_000_000.0)
        .ok_or_else(|| format!("invalid IDML number {raw:?}"))
}

pub(super) fn number(node: Xml<'_, '_>, name: &str, default: f64) -> Result<f64, String> {
    node.attribute(name).map(num).unwrap_or(Ok(default))
}

pub(super) fn flag(node: Xml<'_, '_>, name: &str, default: bool) -> Result<bool, String> {
    match node.attribute(name) {
        None => Ok(default),
        Some("true") => Ok(true),
        Some("false") => Ok(false),
        _ => Err(format!("invalid IDML boolean {name}")),
    }
}

fn list<const N: usize>(raw: &str) -> Result<[f64; N], String> {
    raw.split_ascii_whitespace()
        .map(num)
        .collect::<Result<Vec<_>, _>>()?
        .try_into()
        .map_err(|_| format!("expected {N} IDML coordinate values"))
}

pub(super) fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.0001
}

fn translation(node: Xml<'_, '_>) -> Result<[f64; 2], String> {
    let [a, b, c, d, x, y] = list(node.attribute("ItemTransform").unwrap_or("1 0 0 1 0 0"))?;
    if !close(a, 1.0) || !close(b, 0.0) || !close(c, 0.0) || !close(d, 1.0) {
        return Err("only translated IDML frame and page geometry is supported".into());
    }
    Ok([x, y])
}

fn panel_bounds(node: Xml<'_, '_>) -> Result<Rect, String> {
    let [top, left, bottom, right] = list(attr(node, "GeometricBounds")?)?;
    let [x, y] = translation(node)?;
    let rect = Rect {
        x: x + left,
        y: y + top,
        w: right - left,
        h: bottom - top,
    };
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return Err("IDML page has invalid bounds".into());
    }
    Ok(rect)
}

fn same_size(rect: Rect, width: f64, height: f64) -> Result<(), String> {
    if !close(rect.w, width) || !close(rect.h, height) {
        return Err("mixed IDML page sizes are unsupported".into());
    }
    Ok(())
}

fn margins(node: Xml<'_, '_>, fallback: Margins) -> Result<Margins, String> {
    let Some(item) = child(node, "MarginPreference") else {
        return Ok(fallback);
    };
    Ok(Margins {
        top: number(item, "Top", fallback.top * PT_PER_MM)? / PT_PER_MM,
        bottom: number(item, "Bottom", fallback.bottom * PT_PER_MM)? / PT_PER_MM,
        inside: number(item, "Left", fallback.inside * PT_PER_MM)? / PT_PER_MM,
        outside: number(item, "Right", fallback.outside * PT_PER_MM)? / PT_PER_MM,
    })
}

fn columns(node: Xml<'_, '_>, warnings: &mut BTreeSet<String>) -> Result<(), String> {
    if let Some(item) = child(node, "MarginPreference")
        && (number(item, "ColumnCount", 1.0)? != 1.0
            || child(item, "Properties")
                .and_then(|props| child(props, "ColumnsPositions"))
                .is_some())
    {
        warnings.insert("Page and parent column guides omitted.".into());
    }
    Ok(())
}

fn equal_margins(a: Margins, b: Margins) -> bool {
    close(a.top, b.top)
        && close(a.bottom, b.bottom)
        && close(a.inside, b.inside)
        && close(a.outside, b.outside)
}

struct Part {
    kind: String,
    path: String,
}

fn parts(root: Xml<'_, '_>, warnings: &mut BTreeSet<String>) -> Result<Vec<Part>, String> {
    let mut paths = BTreeSet::new();
    let mut result = Vec::new();
    for node in root
        .children()
        .filter(|node| node.is_element() && node.tag_name().namespace() == Some(NS))
    {
        let kind = node.tag_name().name();
        let path = attr(node, "src")?;
        let prefix = match kind {
            "Preferences" | "Graphic" | "Styles" | "Fonts" => "Resources/",
            "MasterSpread" => "MasterSpreads/",
            "Spread" => "Spreads/",
            "Story" => "Stories/",
            _ => {
                if !valid_path(path) {
                    return Err("unsafe IDML package reference".into());
                }
                warnings.insert("Unsupported IDML package resources omitted.".into());
                continue;
            }
        };
        if !valid_path(path)
            || !path.starts_with(prefix)
            || !path.ends_with(".xml")
            || !paths.insert(path.to_owned())
        {
            return Err(format!("invalid or duplicate IDML part reference {path:?}"));
        }
        result.push(Part {
            kind: kind.into(),
            path: path.into(),
        });
    }
    for kind in ["Preferences", "Graphic", "Styles", "Fonts"] {
        if result.iter().filter(|part| part.kind == kind).count() > 1 {
            return Err(format!("duplicate IDML {kind} part"));
        }
    }
    Ok(result)
}

fn package_node<'a, 'i>(root: Xml<'a, 'i>, kind: &str) -> Result<Xml<'a, 'i>, String> {
    if root.tag_name().name() != kind || root.tag_name().namespace() != Some(NS) {
        return Err(format!("invalid IDML {kind} package part"));
    }
    child(root, kind).ok_or_else(|| format!("IDML {kind} package part has no {kind}"))
}

pub(super) fn read(bytes: &[u8], recover: bool) -> Result<Layout, String> {
    let mut pkg = Package::open(bytes)?;
    let index = pkg.read("designmap.xml")?;
    let parsed = parse(&index)?;
    let root = parsed.root_element();
    if root.tag_name().name() != "Document" || root.tag_name().namespace().is_some() {
        return Err("IDML designmap does not describe an InDesign document".into());
    }
    let mut warnings = BTreeSet::new();
    let parts = parts(root, &mut warnings)?;
    let pref = parts
        .iter()
        .find(|part| part.kind == "Preferences")
        .ok_or("IDML document lacks Preferences")?;
    let preferences = pkg.read(&pref.path)?;
    let parsed = parse(&preferences)?;
    let pref = parsed.root_element();
    let paper = child(pref, "DocumentPreference").ok_or("IDML document lacks paper dimensions")?;
    let width = num(attr(paper, "PageWidth")?)?;
    let height = num(attr(paper, "PageHeight")?)?;
    if !(25.0..=420.0).contains(&(width / PT_PER_MM))
        || !(25.0..=420.0).contains(&(height / PT_PER_MM))
    {
        return Err("IDML publication page size must be 25–420 mm".into());
    }
    if paper
        .attribute("PageBinding")
        .is_some_and(|binding| binding != "LeftToRight")
    {
        return Err("right-to-left IDML page binding is unsupported".into());
    }
    for option in [
        "DocumentBleedTopOffset",
        "DocumentBleedBottomOffset",
        "DocumentBleedInsideOrLeftOffset",
        "DocumentBleedOutsideOrRightOffset",
        "SlugTopOffset",
        "SlugBottomOffset",
        "SlugInsideOrLeftOffset",
        "SlugRightOrOutsideOffset",
    ] {
        if number(paper, option, 0.0)? != 0.0 {
            warnings.insert("Bleed and slug guide metadata omitted.".into());
            break;
        }
    }
    let facing = flag(paper, "FacingPages", false)?;
    let default_margins = margins(
        pref,
        Margins {
            top: 0.0,
            bottom: 0.0,
            inside: 0.0,
            outside: 0.0,
        },
    )?;
    default_margins.validate(width / PT_PER_MM, height / PT_PER_MM)?;
    columns(pref, &mut warnings)?;
    let graphics = parts
        .iter()
        .find(|part| part.kind == "Graphic")
        .map(|part| pkg.read(&part.path))
        .transpose()?;
    let palette = Palette::new(graphics.as_deref())?;
    let styles = parts
        .iter()
        .find(|part| part.kind == "Styles")
        .map(|part| pkg.read(&part.path))
        .transpose()?;
    let styles = if recover {
        warnings.insert("Recovery uses the default font, style, columns and insets. Anchored objects and live notes are omitted from the layout.".into());
        Vec::new()
    } else {
        read_styles(styles.as_deref(), &palette, &mut warnings)?
    };
    let mut model = Layout {
        width,
        height,
        facing,
        side: Side::Right,
        start: 1,
        sections: BTreeMap::new(),
        margins: default_margins,
        parents: Vec::new(),
        pages: Vec::new(),
        styles,
        stories: Vec::new(),
        frames: Vec::new(),
        art: Vec::new(),
        warnings,
        recovered: recover,
        native_digest: None,
        linked_assets: Vec::new(),
        linked_source_groups: Default::default(),
    };
    let mut parents = BTreeMap::new();
    let mut ids = BTreeSet::new();
    let mut links = BTreeMap::new();
    for part in parts.iter().filter(|part| part.kind == "MasterSpread") {
        let input = pkg.read(&part.path)?;
        let parsed = parse(&input)?;
        let master = package_node(parsed.root_element(), "MasterSpread")?;
        let master_id = id(master)?;
        if !ids.insert(master_id.clone()) {
            return Err("duplicate IDML master identifier".into());
        }
        let mut slots = Vec::new();
        let mut master_margins = Vec::new();
        for page in children(master, "Page") {
            let rect = panel_bounds(page)?;
            same_size(rect, width, height)?;
            if page
                .attribute("AppliedMaster")
                .is_some_and(|value| value != NONE)
            {
                model
                    .warnings
                    .insert("Based-on parent relationships omitted.".into());
            }
            let margin = margins(page, default_margins)?;
            margin.validate(width / PT_PER_MM, height / PT_PER_MM)?;
            columns(page, &mut model.warnings)?;
            master_margins.push(margin);
            slots.push((id(page)?, rect));
        }
        if !(1..=2).contains(&slots.len()) {
            return Err("unsupported IDML master spread geometry".into());
        }
        if recover {
            recovery::record_assets(master, None, &mut model);
        }
        let mut art = vec![Vec::new(); slots.len()];
        for node in master.children().filter(Node::is_element) {
            if recover && recovery::omitted_parent_item(node, &mut model, &mut ids, &mut links)? {
                continue;
            }
            if let Some(mut item) = read_art(node, &slots, &palette, &mut model.warnings)? {
                let index = slots
                    .iter()
                    .position(|slot| slot.0 == item.board)
                    .expect("known master slot");
                if !ids.insert(item.id.clone()) {
                    return Err("duplicate IDML artwork identifier".into());
                }
                item.board.clear();
                art[index].push(item);
            }
        }
        let identical = art.len() == 1
            || art[0].len() == art[1].len()
                && art[0].iter().zip(&art[1]).all(|(a, b)| {
                    let mut a = a.clone();
                    a.id.clone_from(&b.id);
                    &a == b
                });
        let name = label(master, "Name", "Parent");
        if identical {
            model.parents.push(Template {
                id: master_id.clone(),
                name,
            });
            model
                .art
                .extend(art.swap_remove(0).into_iter().map(|mut item| {
                    item.board = master_id.clone();
                    item
                }));
            let right = *master_margins.last().expect("at least one parent page");
            parents.insert(
                master_id.clone(),
                [(master_id.clone(), master_margins[0]), (master_id, right)],
            );
        } else {
            model.warnings.insert("Different left and right parent artwork becomes two independently editable parents.".into());
            let side_ids = [format!("{master_id}-left"), format!("{master_id}-right")];
            for (index, slot_art) in art.into_iter().enumerate() {
                let side = &side_ids[index];
                model.parents.push(Template {
                    id: side.clone(),
                    name: format!("{name} ({})", if index == 0 { "left" } else { "right" }),
                });
                model.art.extend(slot_art.into_iter().map(|mut item| {
                    item.board = side.clone();
                    item
                }));
            }
            let [left, right] = side_ids;
            parents.insert(
                master_id,
                [(left, master_margins[0]), (right, master_margins[1])],
            );
        }
    }
    let mut spread_sizes = Vec::new();
    for part in parts.iter().filter(|part| part.kind == "Spread") {
        let input = pkg.read(&part.path)?;
        let parsed = parse(&input)?;
        let spread = package_node(parsed.root_element(), "Spread")?;
        translation(spread)?;
        if spread_sizes.is_empty() && facing && number(spread, "BindingLocation", 0.0)? > 0.0 {
            model.side = Side::Left;
        }
        let mut slots = Vec::new();
        for page in children(spread, "Page") {
            let rect = panel_bounds(page)?;
            same_size(rect, width, height)?;
            let id = id(page)?;
            if !ids.insert(id.clone()) {
                return Err("duplicate IDML page identifier".into());
            }
            let index = model.pages.len();
            let left = if model.side == Side::Left {
                index.is_multiple_of(2)
            } else {
                !index.is_multiple_of(2)
            };
            let parent = page
                .attribute("AppliedMaster")
                .filter(|value| *value != NONE)
                .map(|value| {
                    parents
                        .get(value)
                        .map(|ids| &ids[usize::from(!left)])
                        .ok_or_else(|| format!("unknown IDML parent {value:?}"))
                })
                .transpose()?;
            if page
                .attribute("OverrideList")
                .is_some_and(|value| !value.trim().is_empty())
            {
                model
                    .warnings
                    .insert("Parent override links become ordinary page artwork.".into());
            }
            let margin = margins(page, parent.map_or(default_margins, |(_, margin)| *margin))?;
            margin.validate(width / PT_PER_MM, height / PT_PER_MM)?;
            columns(page, &mut model.warnings)?;
            model.pages.push(Page {
                id: id.clone(),
                name: label(page, "Name", "Page"),
                parent: parent.map(|(id, _)| id.clone()),
                margins: (!equal_margins(margin, default_margins)).then_some(margin),
            });
            slots.push((id, rect));
        }
        if !(1..=2).contains(&slots.len()) {
            return Err("unsupported IDML spread size".into());
        }
        spread_sizes.push(slots.len());
        if recover {
            recovery::record_assets(spread, Some(&slots), &mut model);
            recovery::spread_items(spread, &slots, &palette, &mut model, &mut ids, &mut links)?;
            continue;
        }
        for node in spread.children().filter(Node::is_element) {
            if node.tag_name().name() == "TextFrame" {
                let (frame, link) = read_frame(node, &slots, &mut model.warnings)?;
                if !ids.insert(frame.id.clone()) {
                    return Err("duplicate IDML frame identifier".into());
                }
                links.insert(frame.id.clone(), link);
                model.frames.push(frame);
            } else if let Some(art) = read_art(node, &slots, &palette, &mut model.warnings)? {
                if !ids.insert(art.id.clone()) {
                    return Err("duplicate IDML artwork identifier".into());
                }
                model.art.push(art);
            }
        }
    }
    let expected = spread_counts(model.pages.len(), model.facing, model.side);
    if spread_sizes != expected {
        model.warnings.insert(
            "Custom spread grouping is regularized to the publication's facing-page order.".into(),
        );
    }
    for part in parts.iter().filter(|part| part.kind == "Story") {
        let text = pkg.read(&part.path)?;
        let parsed = parse(&text)?;
        let node = package_node(parsed.root_element(), "Story")?;
        let stories = if recover {
            recovery::record_assets(node, None, &mut model);
            recovery::story_parts(node, &mut model.warnings)?
        } else {
            vec![read_story(
                node,
                &palette,
                &mut model.styles,
                &mut model.warnings,
            )?]
        };
        for story in stories {
            if !ids.insert(story.id.clone()) {
                return Err("duplicate IDML story identifier".into());
            }
            model.stories.push(story);
        }
    }
    read_sections(root, &mut model)?;
    connect(&mut model, &links)?;
    retain_distinct_defaults(&mut model.styles, &model.stories);
    let has_native_body = model.styles.iter().any(|style| style.id == LIRIS_BODY);
    if has_native_body
        && !model
            .stories
            .iter()
            .any(|story| story.uses_style(BASE_STYLE))
    {
        model.styles.retain(|style| style.id != BASE_STYLE);
    }
    let has_body = model
        .styles
        .iter()
        .any(|style| matches!(style.id.as_str(), BASE_STYLE | LIRIS_BODY));
    if !(1..=64).contains(&model.pages.len())
        || model.parents.len() > 12
        || model.frames.len() > 96
        || model.stories.len() > 32
        || model.styles.len() + usize::from(!has_body) > 32
        || model.art.len() > 256
    {
        return Err("IDML publication exceeds the supported page, parent, story, frame, style, or artwork count".into());
    }
    Ok(model)
}

fn read_sections(root: Xml<'_, '_>, model: &mut Layout) -> Result<(), String> {
    use crate::publication::{PublicationNumberStyle, PublicationSection};

    let Some(first) = model.pages.first() else {
        return Ok(());
    };
    let mut seen = BTreeSet::new();
    for node in children(root, "Section") {
        let anchor = node.attribute("PageStart").unwrap_or(first.id.as_str());
        if !model.pages.iter().any(|page| page.id == anchor) || !seen.insert(anchor) {
            model.warnings.insert("An IDML numbering section has an unknown or duplicate page anchor and was omitted.".into());
            continue;
        }
        let style = child(node, "Properties")
            .and_then(|properties| child(properties, "PageNumberStyle"))
            .and_then(|style| style.text())
            .or_else(|| node.attribute("PageNumberStyle"))
            .unwrap_or("Arabic");
        let style = PublicationNumberStyle::from_idml(style).unwrap_or_else(|| {
            model.warnings.insert(format!("Unsupported IDML page numbering style {style:?}; used Arabic numbering for that section."));
            PublicationNumberStyle::Arabic
        });
        let start = if flag(node, "ContinueNumbering", false)? {
            None
        } else {
            node.attribute("PageNumberStart")
                .map(|raw| {
                    raw.parse::<u32>()
                        .map_err(|_| "invalid IDML section page number")
                })
                .transpose()?
                .or(Some(1))
        };
        let section = PublicationSection {
            start,
            style,
            prefix: node.attribute("SectionPrefix").unwrap_or("").to_owned(),
            include_prefix: flag(node, "IncludeSectionPrefix", false)?,
            marker: node.attribute("Marker").unwrap_or("").to_owned(),
        };
        if let Err(reason) = section.validate() {
            model.warnings.insert(format!(
                "An IDML section could not be represented: {reason}. Its numbering was omitted."
            ));
            continue;
        }
        if anchor == first.id
            && style == PublicationNumberStyle::Arabic
            && section.prefix.is_empty()
            && section.marker.is_empty()
            && !section.include_prefix
            && let Some(start @ 1..=9999) = start
        {
            model.start = start;
        } else {
            model.sections.insert(anchor.to_owned(), section);
        }
    }
    // Keep the rest of the layout editable when an imported continuation would
    // run past the native range. The loss must be acknowledged before import.
    let mut number = model.start;
    let mut style = PublicationNumberStyle::Arabic;
    for page in &model.pages {
        if let Some(section) = model.sections.get(&page.id) {
            number = section.start.unwrap_or(number);
            style = section.style;
        }
        let limit = if matches!(
            style,
            PublicationNumberStyle::UpperLetters | PublicationNumberStyle::LowerLetters
        ) {
            208
        } else {
            99_999
        };
        if number > limit {
            model.sections.clear();
            model.warnings.insert("IDML sections exceeded the supported continuation range; default numbering was retained.".into());
            break;
        }
        number += 1;
    }
    Ok(())
}

// Some writers regenerate both built-in styles and re-emit the same two
// styles under their display names. Share the built-in slot only
// when both are unused and all supported attributes match.
fn retain_distinct_defaults(styles: &mut Vec<Style>, stories: &[Story]) {
    for (builtin, alias) in [
        (BASE_STYLE, "ParagraphStyle/Base paragraph"),
        (
            "ParagraphStyle/$ID/NormalParagraphStyle",
            "ParagraphStyle/Basic paragraph",
        ),
    ] {
        if stories
            .iter()
            .any(|s| s.uses_style(builtin) || s.uses_style(alias))
        {
            continue;
        }
        let Some(standard) = styles.iter().find(|item| item.id == builtin) else {
            continue;
        };
        let Some(copy) = styles.iter().position(|item| {
            item.id == alias
                && item.name == standard.name
                && item.size == standard.size
                && item.leading == standard.leading
                && item.fill == standard.fill
                && item.align == standard.align
        }) else {
            continue;
        };
        styles.remove(copy);
    }
}

pub(super) fn spread_counts(pages: usize, facing: bool, side: Side) -> Vec<usize> {
    if !facing {
        return vec![1; pages];
    }
    let mut sizes = Vec::new();
    let first = usize::from(side == Side::Right && pages > 0);
    if first > 0 {
        sizes.push(1);
    }
    let rest = pages - first;
    sizes.extend(std::iter::repeat_n(2, rest / 2));
    if !rest.is_multiple_of(2) {
        sizes.push(1);
    }
    sizes
}

pub(super) struct Palette(BTreeMap<String, ([u8; 3], bool)>);

impl Palette {
    fn new(source: Option<&str>) -> Result<Self, String> {
        let mut colors = BTreeMap::new();
        if let Some(source) = source {
            let tree = parse(source)?;
            for node in tree.descendants().filter(|node| node.has_tag_name("Color")) {
                let paint = id(node)?;
                let (rgb, loss) = match node.attribute("Space") {
                    Some("RGB") => {
                        let values: [f64; 3] = list(attr(node, "ColorValue")?)?;
                        if !values.iter().all(|value| (0.0..=255.0).contains(value)) {
                            return Err("IDML RGB channel is outside its range".into());
                        }
                        (values.map(|value| value.round() as u8), false)
                    }
                    Some("CMYK") => {
                        let [c, m, y, k]: [f64; 4] = list(attr(node, "ColorValue")?)?;
                        if ![c, m, y, k]
                            .iter()
                            .all(|value| (0.0..=100.0001).contains(value))
                        {
                            return Err("IDML CMYK channel is outside its range".into());
                        }
                        (
                            [c, m, y].map(|value| {
                                (255.0 * (1.0 - value / 100.0) * (1.0 - k / 100.0)).round() as u8
                            }),
                            true,
                        )
                    }
                    _ => continue,
                };
                if colors.insert(paint, (rgb, loss)).is_some() {
                    return Err("duplicate IDML color identifier".into());
                }
            }
        }
        Ok(Self(colors))
    }

    pub(super) fn paint(&self, id: &str, warnings: &mut BTreeSet<String>) -> String {
        match id {
            NONE | "Swatch/None" | "Swatch/$ID/None" => "none".into(),
            "Color/Black" | "Color/$ID/Black" => "#000000".into(),
            "Color/Paper" | "Color/$ID/Paper" => "#ffffff".into(),
            _ => match self.0.get(id) {
                Some(([r, g, b], loss)) => {
                    if *loss {
                        warnings.insert(
                            "CMYK swatches are converted to approximate RGB colors.".into(),
                        );
                    }
                    format!("#{r:02x}{g:02x}{b:02x}")
                }
                None => {
                    warnings
                        .insert("Unresolved or unsupported paint is replaced with black.".into());
                    "#000000".into()
                }
            },
        }
    }
}

fn geometry(node: Xml<'_, '_>, ellipse: bool) -> Result<Rect, String> {
    let [dx, dy] = translation(node)?;
    let mut bounds = local_geometry(node, ellipse)?;
    bounds.x += dx;
    bounds.y += dy;
    Ok(bounds)
}

fn local_geometry(node: Xml<'_, '_>, ellipse: bool) -> Result<Rect, String> {
    let paths: Vec<_> = node
        .descendants()
        .filter(|node| node.has_tag_name("GeometryPathType"))
        .collect();
    if paths.len() != 1 || flag(paths[0], "PathOpen", false)? {
        return Err("IDML item needs a single closed path".into());
    }
    let points: Vec<_> = paths[0]
        .descendants()
        .filter(|node| node.has_tag_name("PathPointType"))
        .collect();
    if points.len() != 4 {
        return Err("IDML item needs four geometry anchors".into());
    }
    let anchors = points
        .iter()
        .map(|&point| list::<2>(attr(point, "Anchor")?))
        .collect::<Result<Vec<_>, _>>()?;
    let min_x = anchors.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
    let min_y = anchors.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
    let max_x = anchors
        .iter()
        .map(|p| p[0])
        .fold(f64::NEG_INFINITY, f64::max);
    let max_y = anchors
        .iter()
        .map(|p| p[1])
        .fold(f64::NEG_INFINITY, f64::max);
    if max_x - min_x < 0.75 || max_y - min_y < 0.75 {
        return Err("IDML artwork is below the minimum editable size".into());
    }
    let xs = [min_x, (min_x + max_x) / 2.0, max_x];
    let ys = [min_y, (min_y + max_y) / 2.0, max_y];
    let expected = if ellipse {
        [(0, 1), (1, 0), (2, 1), (1, 2)]
    } else {
        [(0, 0), (2, 0), (2, 2), (0, 2)]
    };
    let order = anchors
        .iter()
        .map(|p| {
            expected
                .iter()
                .position(|&(x, y)| close(p[0], xs[x]) && close(p[1], ys[y]))
                .ok_or("IDML artwork is not an axis-aligned rectangle or ellipse")
        })
        .collect::<Result<Vec<_>, _>>()?;
    if ![1, 3].iter().any(|step| {
        order
            .iter()
            .enumerate()
            .all(|(index, position)| *position == (order[0] + index * step) % 4)
    }) {
        return Err("IDML path anchors are out of order".into());
    }
    for (&point, anchor) in points.iter().zip(&anchors) {
        let direction = |name| point.attribute(name).map(list::<2>).transpose();
        let left = direction("LeftDirection")?.unwrap_or(*anchor);
        let right = direction("RightDirection")?.unwrap_or(*anchor);
        let handle = if !ellipse {
            [0.0, 0.0]
        } else if close(anchor[0], xs[1]) {
            [(max_x - min_x) * 0.2761423749153967, 0.0]
        } else {
            [0.0, (max_y - min_y) * 0.2761423749153967]
        };
        if !(0..2).all(|axis| {
            close((left[axis] - anchor[axis]).abs(), handle[axis])
                && close(left[axis] + right[axis], 2.0 * anchor[axis])
        }) {
            return Err("IDML path has unsupported curve handles".into());
        }
    }
    Ok(Rect {
        x: min_x,
        y: min_y,
        w: max_x - min_x,
        h: max_y - min_y,
    })
}

fn local(rect: Rect, slots: &[(String, Rect)]) -> Result<(String, Rect), String> {
    let x = rect.x + rect.w / 2.0;
    let y = rect.y + rect.h / 2.0;
    let (id, bounds) = slots
        .iter()
        .find(|(_, slot)| x >= slot.x && x < slot.x + slot.w && y >= slot.y && y < slot.y + slot.h)
        .ok_or("IDML item is outside the publication page trim")?;
    Ok((
        id.clone(),
        Rect {
            x: rect.x - bounds.x,
            y: rect.y - bounds.y,
            ..rect
        },
    ))
}

fn read_art(
    node: Xml<'_, '_>,
    slots: &[(String, Rect)],
    palette: &Palette,
    warnings: &mut BTreeSet<String>,
) -> Result<Option<Artwork>, String> {
    let name = node.tag_name().name();
    if matches!(name, "Page" | "Properties" | "FlattenerPreference") {
        return Ok(None);
    }
    if name == "Guide" {
        warnings.insert("Standalone page guides omitted.".into());
        return Ok(None);
    }
    if node.descendants().any(|child| {
        child.is_element()
            && matches!(
                child.tag_name().name(),
                "Image" | "PDF" | "EPS" | "SVG" | "PICT" | "Link" | "ImportedPage"
            )
    }) {
        return Err("linked or placed IDML graphic data is unsupported".into());
    }
    if node
        .descendants()
        .any(|child| child.has_tag_name("TextFrame"))
    {
        return Err("IDML parent, nested, or grouped text frames are unsupported".into());
    }
    if !matches!(name, "Rectangle" | "Oval" | "Ellipse") {
        warnings.insert("Unsupported IDML spread artwork or metadata omitted.".into());
        return Ok(None);
    }
    if flag(node, "Nonprinting", false)? {
        warnings.insert("Nonprinting IDML artwork omitted.".into());
        return Ok(None);
    }
    let ellipse = name != "Rectangle";
    let (board, rect) = match geometry(node, ellipse).and_then(|rect| local(rect, slots)) {
        Ok(value) => value,
        Err(_) => {
            warnings.insert("Transformed, complex, or pasteboard IDML artwork omitted.".into());
            return Ok(None);
        }
    };
    if number(node, "FillTint", 100.0)? != 100.0
        || number(node, "StrokeTint", 100.0)? != 100.0
        || node
            .attribute("StrokeType")
            .is_some_and(|kind| kind != "StrokeStyle/$ID/Solid")
        || node.descendants().any(|item| {
            item.has_tag_name("TextWrapPreference")
                && item
                    .attribute("TextWrapMode")
                    .is_some_and(|mode| mode != "None")
        })
        || node
            .descendants()
            .any(|item| item.has_tag_name("TransparencySetting"))
    {
        warnings
            .insert("Artwork tint, effects, non-solid stroke, or text wrapping omitted.".into());
    }
    let stroke_width = number(node, "StrokeWeight", 1.0)?;
    if stroke_width < 0.0 {
        return Err("IDML stroke weight cannot be negative".into());
    }
    let (stroke, stroke_width) = if stroke_width == 0.0 {
        ("none".to_owned(), 1.0)
    } else {
        (
            palette.paint(
                node.attribute("StrokeColor").unwrap_or("Swatch/None"),
                warnings,
            ),
            stroke_width,
        )
    };
    Ok(Some(Artwork {
        id: id(node)?,
        name: label(node, "Name", if ellipse { "Ellipse" } else { "Rectangle" }),
        board,
        rect,
        kind: if ellipse { "ellipse" } else { "rectangle" },
        fill: palette.paint(
            node.attribute("FillColor").unwrap_or("Swatch/None"),
            warnings,
        ),
        stroke,
        stroke_width,
        visible: flag(node, "Visible", true)?,
        locked: flag(node, "Locked", false)?,
    }))
}

struct Link {
    story: Option<String>,
    prev: Option<String>,
    next: Option<String>,
}

fn frame_link(node: Xml<'_, '_>) -> Link {
    let reference = |name| {
        node.attribute(name)
            .filter(|value| *value != NONE)
            .map(str::to_owned)
    };
    Link {
        story: reference("ParentStory"),
        prev: reference("PreviousTextFrame"),
        next: reference("NextTextFrame"),
    }
}

fn read_frame(
    node: Xml<'_, '_>,
    slots: &[(String, Rect)],
    warnings: &mut BTreeSet<String>,
) -> Result<(Frame, Link), String> {
    let (page, rect) = local(geometry(node, false)?, slots)?;
    if !flag(node, "Visible", true)? || flag(node, "Nonprinting", false)? {
        return Err("hidden or nonprinting IDML text frames require manual review".into());
    }
    if flag(node, "Locked", false)?
        || ["FillColor", "StrokeColor"].iter().any(|attribute| {
            node.attribute(*attribute)
                .is_some_and(|paint| paint != "Swatch/None")
        })
        || child(node, "TextWrapPreference")
            .and_then(|wrap| wrap.attribute("TextWrapMode"))
            .is_some_and(|mode| mode != "None")
    {
        warnings
            .insert("Text frame locks, background paint, and text wrap settings omitted.".into());
    }
    let mut padding = 0.0;
    let mut first_baseline = None;
    let mut column_count = 1;
    let default_gutter = DEFAULT_COLUMN_GUTTER_MM * super::PT_PER_MM;
    let mut column_gutter = default_gutter;
    if let Some(set) = child(node, "TextFramePreference") {
        let columns = number(set, "TextColumnCount", 1.0)?;
        if !(1.0..=MAX_FRAME_COLUMNS as f64).contains(&columns) || columns.fract() != 0.0 {
            return Err(format!(
                "IDML text frames require 1 to {MAX_FRAME_COLUMNS} whole columns"
            ));
        }
        column_count = columns as usize;
        if flag(set, "UseFixedColumnWidth", false)? || flag(set, "UseFlexibleColumnWidth", false)? {
            return Err("IDML fixed-width and flexible-width text columns are unsupported".into());
        }
        if column_count > 1 {
            if flag(set, "VerticalBalanceColumns", false)? {
                return Err("Balanced IDML text columns are unsupported".into());
            }
            if flag(set, "ColumnRuleOverride", false)? {
                return Err("IDML text column rules are unsupported".into());
            }
        }
        column_gutter = number(set, "TextColumnGutter", default_gutter)?;
        if set
            .attribute("VerticalJustification")
            .is_some_and(|value| value != "TopAlign")
            || set
                .attribute("AutoSizingType")
                .is_some_and(|value| value != "Off")
        {
            return Err("Auto-sized and non-top-aligned IDML text frames are unsupported".into());
        }
        let minimum = number(set, "MinimumFirstBaselineOffset", 0.0)?;
        if !(0.0..=8640.0).contains(&minimum) {
            return Err("IDML minimum first baseline offset must be between 0 and 8640 pt".into());
        }
        let baseline = match set.attribute("FirstBaselineOffset") {
            Some("AscentOffset") => Some(BaselineMode::Ascent),
            Some("CapHeight") => Some(BaselineMode::CapHeight),
            Some("XHeight") => Some(BaselineMode::XHeight),
            Some("EmboxHeight") => Some(BaselineMode::EmBox),
            Some("FixedHeight") => Some(BaselineMode::Fixed),
            Some("LeadingOffset") => Some(BaselineMode::Leading),
            None if minimum > 0.0 => Some(BaselineMode::Ascent),
            None => None,
            Some(_) => {
                warnings.insert("Unsupported first baseline offset mode is omitted.".into());
                None
            }
        };
        first_baseline = baseline.map(|mode| FirstBaseline {
            mode,
            minimum_mm: minimum / PT_PER_MM,
        });
        if let Some(insets) =
            child(set, "Properties").and_then(|props| child(props, "InsetSpacing"))
        {
            let insets: Vec<_> = children(insets, "ListItem")
                .map(|item| num(item.text().unwrap_or("")))
                .collect::<Result<_, _>>()?;
            let [top, left, bottom, right] = insets.as_slice() else {
                return Err("IDML text inset requires four amounts".into());
            };
            if ![left, bottom, right]
                .iter()
                .all(|amount| close(**amount, *top))
            {
                return Err("asymmetric IDML text insets are unsupported".into());
            }
            padding = *top;
        }
    }
    if column_gutter < 0.0 || column_gutter * (column_count - 1) as f64 >= rect.w - 2.0 * padding {
        return Err("IDML text column gutters must leave room for every column".into());
    }
    Ok((
        Frame {
            id: id(node)?,
            name: label(node, "Name", "Text frame"),
            page,
            rect,
            padding,
            first_baseline,
            column_count,
            column_gutter,
        },
        frame_link(node),
    ))
}

fn fixed_leading(raw: &str, warnings: &mut BTreeSet<String>) -> Result<Option<f64>, String> {
    if raw == "Auto" {
        return Ok(None);
    }
    let leading = num(raw)?;
    let range = 0.0..=MAX_FIXED_LEADING / super::PX_PER_PT;
    if !range.contains(&leading) {
        warnings.insert("Unsupported fixed leading is clamped to the Liris story range.".into());
    }
    Ok(Some(leading.clamp(*range.start(), *range.end())))
}

fn local_story_style(
    base: Option<&Style>,
    node: Xml<'_, '_>,
    paragraph: bool,
    palette: &Palette,
    warnings: &mut BTreeSet<String>,
) -> Result<Option<Style>, String> {
    let supported = |key| match key {
        "PointSize" | "AutoLeading" | "Leading" | "FillColor" => true,
        "AppliedParagraphStyle" | "Justification" => paragraph,
        "AppliedCharacterStyle" => !paragraph,
        _ => false,
    };
    let unsupported = node.attributes().any(|item| !supported(item.name()))
        || child(node, "Properties").is_some_and(|props| {
            props.children().filter(Node::is_element).any(|item| {
                !supported(item.tag_name().name())
                    || item.children().any(|child| child.is_element())
            })
        })
        || (!paragraph
            && node
                .attribute("AppliedCharacterStyle")
                .is_some_and(|value| !value.ends_with("[No character style]")));
    if unsupported {
        warnings.insert(if paragraph {
            "Unsupported inline paragraph overrides omitted.".into()
        } else {
            "Unsupported inline character formatting omitted.".into()
        });
    }
    let value = |key| setting(node, key);
    if !paragraph && value("AutoLeading").is_some() {
        warnings.insert(
            "Character AutoLeading percentages are omitted. Automatic character leading uses the paragraph's percentage."
                .into(),
        );
    }
    let Some(mut style) = base.cloned() else {
        if [
            "PointSize",
            "AutoLeading",
            "Leading",
            "FillColor",
            "Justification",
        ]
        .into_iter()
        .any(|key| value(key).is_some())
        {
            warnings.insert("Local formatting needs an available base paragraph style.".into());
        }
        return Ok(None);
    };
    if let Some(size) = value("PointSize").map(num).transpose()? {
        if !(4.5..=108.0).contains(&size) {
            return Err("IDML text size is outside 4.5–108 points".into());
        }
        style.size = size;
    }
    if paragraph && let Some(raw) = value("AutoLeading") {
        style.automatic_leading = num(raw)? / 100.0;
    }
    if let Some(raw) = value("Leading") {
        style.fixed_leading = fixed_leading(raw, warnings)?;
    }
    let leading = style
        .fixed_leading
        .map_or(style.automatic_leading, |fixed| fixed / style.size);
    if !(0.8..=3.0).contains(&style.automatic_leading) {
        warnings.insert("Unsupported leading is clamped to the Liris story range.".into());
    }
    style.leading = leading.clamp(0.8, 3.0);
    if paragraph && let Some(raw) = value("Justification") {
        style.align = paragraph_alignment(raw, warnings).into();
    }
    if let Some(raw) = value("FillColor") {
        let fill = palette.paint(raw, warnings);
        if fill == "none" {
            warnings.insert("Transparent story text is replaced with black.".into());
            style.fill = "#000000".into();
        } else {
            style.fill = fill;
        }
    }
    Ok(Some(style))
}

fn paragraph_alignment(raw: &str, warnings: &mut BTreeSet<String>) -> &'static str {
    match raw {
        "LeftAlign" => "left",
        "CenterAlign" => "center",
        "RightAlign" => "right",
        _ => {
            warnings.insert("Unsupported paragraph justification becomes left alignment.".into());
            "left"
        }
    }
}

struct LocalParagraph<'a> {
    id: &'a str,
    paragraph: Option<Style>,
    uniform: Option<Style>,
    has_text: bool,
    mixed: bool,
    runs: Vec<runs::Run>,
    run_leading: bool,
    start: usize,
    end: usize,
}

impl<'a> LocalParagraph<'a> {
    fn new(id: &'a str, style: Option<&Style>, start: usize) -> Self {
        Self {
            id,
            paragraph: style.cloned(),
            uniform: style.cloned(),
            has_text: false,
            mixed: false,
            runs: Vec::new(),
            run_leading: false,
            start,
            end: start,
        }
    }

    fn observe(
        &mut self,
        id: &str,
        style: Option<&Style>,
        has_text: bool,
        warnings: &mut BTreeSet<String>,
    ) {
        if self.id != id && has_text {
            warnings.insert(
                "Style changes within a single paragraph use its first paragraph style.".into(),
            );
        }
        if !self.has_text {
            self.uniform = style.cloned();
        } else if has_text
            && self
                .uniform
                .as_ref()
                .zip(style)
                .is_some_and(|(first, next)| !first.same_appearance(next))
        {
            self.mixed = true;
        }
        self.has_text |= has_text;
    }

    fn keeps_runs(&self) -> bool {
        if self.mixed {
            return true;
        }
        // Fixed formatting across the text and paragraph mark is a style override.
        // Automatic leading and independently formatted marks remain local.
        self.run_leading
            && !(self.has_text
                && self.uniform.is_some()
                && matches!(self.runs.as_slice(), [run]
                    if run.start == self.start && run.end == self.end
                        && matches!(run.appearance.leading, Some(runs::Leading::Fixed(_)))))
    }

    fn saved_style(self, styles: &mut Vec<Style>, keeps_runs: bool) -> Result<String, String> {
        let appearance = if keeps_runs {
            self.paragraph
        } else {
            self.uniform
        };
        let Some(mut appearance) = appearance else {
            return Ok(self.id.into());
        };
        if let Some(style) = styles
            .iter()
            .find(|style| style.id == self.id && style.same_appearance(&appearance))
        {
            return Ok(style.id.clone());
        }
        if let Some(style) = styles.iter().find(|style| {
            style.id.starts_with("liris:paragraph-override:") && style.same_appearance(&appearance)
        }) {
            return Ok(style.id.clone());
        }
        if styles.len() >= MAX_STYLES {
            return Err(
                "IDML paragraph overrides exceed the available editable publication styles".into(),
            );
        }
        let serial = (styles.len() + 1..)
            .find(|serial| {
                styles
                    .iter()
                    .all(|style| style.id != format!("liris:paragraph-override:{serial}"))
            })
            .expect("limited number of imported styles");
        appearance.id = format!("liris:paragraph-override:{serial}");
        appearance.name = format!(
            "{} override {serial}",
            appearance.name.chars().take(48).collect::<String>()
        );
        let id = appearance.id.clone();
        styles.push(appearance);
        Ok(id)
    }
}

fn read_story(
    node: Xml<'_, '_>,
    palette: &Palette,
    styles: &mut Vec<Style>,
    warnings: &mut BTreeSet<String>,
) -> Result<Story, String> {
    if flag(node, "TrackChanges", false)? {
        return Err("tracked changes in IDML stories are unsupported".into());
    }
    let mut text = String::new();
    let mut tables = Vec::new();
    let mut style = None;
    let mut number = 1;
    let mut characters = 0;
    let mut paragraphs = BTreeMap::new();
    for paragraph in node.children().filter(Node::is_element) {
        match paragraph.tag_name().name() {
            "StoryPreference" => {
                if paragraph
                    .attribute("StoryDirection")
                    .is_some_and(|value| value != "LeftToRightDirection")
                {
                    warnings.insert("Story direction is reset to the Liris default.".into());
                }
                if paragraph
                    .attribute("StoryOrientation")
                    .is_some_and(|value| value != "Horizontal")
                {
                    return Err("vertical IDML story orientation is unsupported".into());
                }
            }
            "Properties" | "InCopyExportOption" => {}
            "ParagraphStyleRange" => {
                let id = attr(paragraph, "AppliedParagraphStyle")?;
                style.get_or_insert(id);
                if let Some(table) = super::table::paragraph_table(paragraph)? {
                    let base = styles
                        .iter()
                        .find(|style| style.id == id)
                        .ok_or("unknown IDML table paragraph style")?;
                    let story_base = styles
                        .iter()
                        .find(|item| Some(item.id.as_str()) == style)
                        .ok_or("unknown IDML story style for table")?;
                    if !close(base.size, story_base.size)
                        || !close(base.leading, story_base.leading)
                        || base.fixed_leading != story_base.fixed_leading
                    {
                        return Err(
                            "IDML table text must use the story's base size and leading".into()
                        );
                    }
                    tables.push(super::table::read(table, characters, base, palette)?);
                    if tables.len() > crate::publication::story::tables::MAX_TABLES {
                        return Err("IDML story contains too many tables".into());
                    }
                    continue;
                }
                let base = styles.iter().find(|style| style.id == id);
                let base = local_story_style(base, paragraph, true, palette, warnings)?;
                let initial = text.len();
                for range in paragraph.children().filter(Node::is_element) {
                    match range.tag_name().name() {
                        "Properties" => continue,
                        "CharacterStyleRange" => {}
                        other => return Err(format!("unsupported story content {other:?}")),
                    }
                    let local = local_story_style(base.as_ref(), range, false, palette, warnings)?;
                    let character = runs::Appearance {
                        size: setting(range, "PointSize")
                            .map(num)
                            .transpose()?
                            .map(|size| size * super::PX_PER_PT),
                        fill: setting(range, "FillColor")
                            .map(|value| palette.paint(value, warnings))
                            .filter(|value| value != "none"),
                        leading: setting(range, "Leading")
                            .map(|value| {
                                fixed_leading(value, warnings).map(|fixed| {
                                    fixed.map_or(runs::Leading::Auto, |px| {
                                        runs::Leading::Fixed(px * super::PX_PER_PT)
                                    })
                                })
                            })
                            .transpose()?,
                    };
                    let start = text.len();
                    for part in range.children().filter(|part| {
                        part.is_element()
                            || part.is_pi()
                            || part.is_text() && !part.text().unwrap_or("").trim().is_empty()
                    }) {
                        if part.is_pi() {
                            return Err("special IDML story markers are unsupported".into());
                        }
                        match part.tag_name().name() {
                            "Content" => {
                                if part
                                    .children()
                                    .any(|item| item.is_element() || item.is_pi())
                                {
                                    return Err(
                                        "special content in IDML text is unsupported".into()
                                    );
                                }
                                for value in part.children().filter_map(|item| item.text()) {
                                    text.push_str(value);
                                }
                            }
                            "Br" => text.push('\n'),
                            "Properties" => {}
                            other => {
                                return Err(format!("unsupported IDML story content {other:?}"));
                            }
                        }
                    }
                    let inserted = &text[start..];
                    let mut character_start = characters;
                    characters += inserted.chars().count();
                    if characters > MAX_STORY_CHARS {
                        return Err(format!("IDML story exceeds {MAX_STORY_CHARS} characters"));
                    }
                    for part in inserted.split_inclusive('\n') {
                        let paragraph = paragraphs.entry(number).or_insert_with(|| {
                            LocalParagraph::new(id, base.as_ref(), character_start)
                        });
                        paragraph.observe(
                            id,
                            local.as_ref(),
                            !part.trim_end_matches('\n').is_empty(),
                            warnings,
                        );
                        let end = character_start + part.chars().count();
                        runs::push(&mut paragraph.runs, character_start, end, character.clone());
                        paragraph.end = end;
                        character_start = end;
                        paragraph.run_leading |= character.leading.is_some();
                        number += usize::from(part.ends_with('\n'));
                    }
                }
                if initial == text.len() && (text.is_empty() || text.ends_with('\n')) {
                    paragraphs
                        .entry(number)
                        .or_insert_with(|| LocalParagraph::new(id, base.as_ref(), characters));
                }
            }
            other => return Err(format!("unsupported IDML story content {other:?}")),
        }
    }
    let style = style.unwrap_or("");
    let mut paragraph_styles = BTreeMap::new();
    let mut character_runs = Vec::new();
    for (number, paragraph) in paragraphs {
        let mut paragraph = paragraph;
        let keeps_runs = paragraph.keeps_runs();
        if keeps_runs {
            for run in std::mem::take(&mut paragraph.runs) {
                runs::push(&mut character_runs, run.start, run.end, run.appearance);
            }
        }
        let id = paragraph.saved_style(styles, keeps_runs)?;
        if id != style {
            paragraph_styles.insert(number, id);
        }
    }
    Ok(Story {
        id: id(node)?,
        name: label(node, "StoryTitle", "Story"),
        text,
        style: style.into(),
        paragraph_styles,
        runs: character_runs,
        order: Vec::new(),
        tables,
    })
}

fn connect(layout: &mut Layout, links: &BTreeMap<String, Link>) -> Result<(), String> {
    let stories: BTreeSet<_> = layout
        .stories
        .iter()
        .map(|story| story.id.as_str())
        .collect();
    for link in links.values() {
        let invalid = link
            .story
            .as_ref()
            .is_some_and(|story| !stories.contains(story.as_str()))
            || link.story.is_none() && (link.prev.is_some() || link.next.is_some());
        if invalid && layout.recovered {
            layout.warnings.insert(
                "Text frames with missing stories or invalid threads may remain unassigned.".into(),
            );
        } else if invalid {
            return Err(match &link.story {
                Some(story) => format!("IDML frame references missing story {story:?}"),
                None => "unassigned IDML frame cannot have thread links".into(),
            });
        }
    }
    let placed: BTreeSet<_> = layout.frames.iter().map(|frame| &frame.id).collect();
    for story in &mut layout.stories {
        let members: BTreeSet<_> = links
            .iter()
            .filter(|(_, link)| link.story.as_ref() == Some(&story.id))
            .map(|(id, _)| id)
            .collect();
        if std::iter::once(&story.style)
            .chain(story.paragraph_styles.values())
            .any(|id| !id.is_empty() && !layout.styles.iter().any(|style| style.id == *id))
        {
            layout.warnings.insert(
                "A missing IDML paragraph style is replaced by the default story style.".into(),
            );
        }
        if members.is_empty() {
            continue;
        }
        let order = match thread_order(&members, links) {
            Ok(order) => order,
            Err(error) if !layout.recovered => return Err(error),
            Err(_) => {
                layout.warnings.insert(
                    "Unresolvable IDML text threads use publication reading order for their retained frames.".into()
                );
                layout
                    .frames
                    .iter()
                    .filter(|frame| members.contains(&frame.id))
                    .map(|frame| frame.id.clone())
                    .collect()
            }
        };
        story.order = order.into_iter().filter(|id| placed.contains(id)).collect();
    }
    Ok(())
}

fn thread_order(
    members: &BTreeSet<&String>,
    links: &BTreeMap<String, Link>,
) -> Result<Vec<String>, String> {
    let heads: Vec<_> = members
        .iter()
        .filter(|id| links[**id].prev.is_none())
        .collect();
    if heads.len() != 1 {
        return Err("IDML story must have one thread origin".into());
    }
    let mut order = Vec::new();
    let mut cursor = Some((*heads[0]).clone());
    let mut previous = None;
    let mut visited = BTreeSet::new();
    while let Some(id) = cursor {
        if !members.contains(&id) || !visited.insert(id.clone()) || links[&id].prev != previous {
            return Err("invalid cyclic, nonreciprocal, or disconnected IDML thread".into());
        }
        cursor = links[&id].next.clone();
        previous = Some(id.clone());
        order.push(id);
    }
    if visited.len() != members.len() {
        return Err("IDML story contains disconnected text frames".into());
    }
    Ok(order)
}

fn setting<'a>(node: Xml<'a, '_>, key: &str) -> Option<&'a str> {
    node.attribute(key).or_else(|| {
        child(node, "Properties")
            .and_then(|props| child(props, key))
            .and_then(|item| item.text())
    })
}

fn read_styles(
    source: Option<&str>,
    palette: &Palette,
    warnings: &mut BTreeSet<String>,
) -> Result<Vec<Style>, String> {
    let Some(source) = source else {
        return Ok(Vec::new());
    };
    let tree = parse(source)?;
    let mut nodes = BTreeMap::new();
    let mut names = BTreeMap::new();
    for node in tree
        .descendants()
        .filter(|node| node.has_tag_name("ParagraphStyle"))
    {
        let key = id(node)?;
        if nodes.insert(key.clone(), node).is_some() {
            return Err("duplicate IDML paragraph style".into());
        }
        if let Some(name) = node.attribute("Name") {
            names.entry(name).or_insert(key);
        }
    }
    let mut styles = Vec::new();
    for (id, node) in &nodes {
        let mut chain = vec![*node];
        let mut seen = BTreeSet::from([id.as_str()]);
        while let Some(base) =
            setting(*chain.last().expect("style"), "BasedOn").filter(|base| *base != NONE)
        {
            let key = if nodes.contains_key(base) {
                base
            } else {
                names.get(base).map(String::as_str).unwrap_or(base)
            };
            let Some(ancestor) = nodes.get(key) else {
                warnings.insert(
                    "Missing base paragraph styles are replaced with default settings.".into(),
                );
                break;
            };
            if !seen.insert(key) || chain.len() >= 16 {
                return Err("cyclic or excessive IDML paragraph style inheritance".into());
            }
            chain.push(*ancestor);
        }
        let value = |field| chain.iter().find_map(|node| setting(*node, field));
        let size = value("PointSize").map(num).transpose()?.unwrap_or(12.0);
        if !(4.5..=108.0).contains(&size) {
            return Err("IDML text size is outside 4.5–108 points".into());
        }
        let automatic = value("AutoLeading").map(num).transpose()?.unwrap_or(120.0) / 100.0;
        let fixed_leading = fixed_leading(value("Leading").unwrap_or("Auto"), warnings)?;
        let leading = fixed_leading.map_or(automatic, |leading| leading / size);
        let align = paragraph_alignment(value("Justification").unwrap_or("LeftAlign"), warnings);
        if value("AppliedFont").is_some_and(|face| !face.eq_ignore_ascii_case("DejaVu Sans"))
            || value("FontStyle").is_some_and(|style| style != "Regular" && style != "Book")
        {
            warnings
                .insert("Unavailable IDML font faces are replaced by bundled DejaVu Sans.".into());
        }
        if !(0.8..=3.0).contains(&automatic) {
            warnings.insert("Unsupported leading is clamped to the Liris story range.".into());
        }
        for option in [
            "LeftIndent",
            "RightIndent",
            "FirstLineIndent",
            "SpaceBefore",
            "SpaceAfter",
            "Tracking",
        ] {
            if value(option).map(num).transpose()?.unwrap_or(0.0) != 0.0 {
                warnings.insert(
                    "Unsupported paragraph spacing, indentation, or tracking omitted.".into(),
                );
            }
        }
        let color = palette.paint(value("FillColor").unwrap_or("Color/Black"), warnings);
        let name = label(*node, "Name", "Paragraph Style");
        let name = match name.as_str() {
            "$ID/[No paragraph style]" => "Base paragraph".into(),
            "$ID/NormalParagraphStyle" => "Basic paragraph".into(),
            _ => name,
        };
        styles.push(Style {
            id: id.clone(),
            name,
            size,
            leading: leading.clamp(0.8, 3.0),
            fixed_leading,
            automatic_leading: automatic,
            align: align.into(),
            fill: if color == "none" {
                "#000000".into()
            } else {
                color
            },
        });
    }
    Ok(styles)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paragraph_overrides_use_uniform_character_attributes_and_keep_mixed_paragraph_alignment() {
        let mut warnings = BTreeSet::new();
        let palette = Palette::new(Some(
            r#"<Graphic><Color Self="Color/Ink" Space="RGB" ColorValue="45 86 132"/></Graphic>"#,
        ))
        .unwrap();
        let mut styles = read_styles(Some(r#"<Styles><ParagraphStyle Self="body" Name="Text" PointSize="16" AutoLeading="125" Leading="30"/></Styles>"#), &palette, &mut warnings).unwrap();
        let xml = parse(r#"<Story Self="draft">
            <ParagraphStyleRange AppliedParagraphStyle="body" Justification="CenterAlign">
                <CharacterStyleRange PointSize="24" Leading="29" FillColor="Color/Ink"><Content>Café </Content></CharacterStyleRange>
                <CharacterStyleRange PointSize="24.0" Leading="29.0" FillColor="Color/Ink"><Content>marée</Content><Br/></CharacterStyleRange>
            </ParagraphStyleRange>
            <ParagraphStyleRange AppliedParagraphStyle="body">
                <Properties><Justification>RightAlign</Justification></Properties>
                <CharacterStyleRange><Content>One </Content></CharacterStyleRange>
                <CharacterStyleRange PointSize="24" Leading="26"><Content>second.</Content><Br/></CharacterStyleRange>
            </ParagraphStyleRange>
            <ParagraphStyleRange AppliedParagraphStyle="body" PointSize="13" Leading="Auto">
                <CharacterStyleRange FillColor="Color/Ink"><Content>Third.</Content><Br/></CharacterStyleRange>
            </ParagraphStyleRange>
            <ParagraphStyleRange AppliedParagraphStyle="body" PointSize="13" Leading="Auto">
                <CharacterStyleRange FillColor="Color/Ink"><Content>Third again.</Content></CharacterStyleRange>
            </ParagraphStyleRange>
        </Story>"#).unwrap();
        let story = read_story(xml.root_element(), &palette, &mut styles, &mut warnings).unwrap();
        assert_eq!(story.text, "Café marée\nOne second.\nThird.\nThird again.");
        assert!(warnings.is_empty());
        let uniform = styles
            .iter()
            .find(|style| style.id == story.paragraph_styles[&1])
            .unwrap();
        assert_eq!(
            (
                uniform.size,
                uniform.leading,
                uniform.align.as_str(),
                uniform.fill.as_str()
            ),
            (24.0, 29.0 / 24.0, "center", "#2d5684")
        );
        let mixed = styles
            .iter()
            .find(|style| style.id == story.paragraph_styles[&2])
            .unwrap();
        assert_eq!((mixed.size, mixed.align.as_str()), (16.0, "right"));
        assert_eq!(story.runs.len(), 1);
        assert_eq!((story.runs[0].start, story.runs[0].end), (15, 23));
        assert_eq!(story.runs[0].appearance.size, Some(32.0));
        assert_eq!(
            story.runs[0].appearance.leading,
            Some(runs::Leading::Fixed(26.0 * super::super::PX_PER_PT))
        );
        assert_ne!(story.paragraph_styles[&1], story.paragraph_styles[&3]);
        assert_eq!(story.paragraph_styles[&3], story.paragraph_styles[&4]);
        let repeated = styles
            .iter()
            .find(|style| style.id == story.paragraph_styles[&3])
            .unwrap();
        assert_eq!(
            (repeated.size, repeated.leading, repeated.fill.as_str()),
            (13.0, 1.25, "#2d5684")
        );
    }

    #[test]
    fn whole_paragraph_fixed_overrides_preserve_inherited_fields() {
        let mut warnings = BTreeSet::new();
        let palette = Palette::new(Some(
            r#"<Graphic><Color Self="Color/Ink" Space="RGB" ColorValue="45 86 132"/></Graphic>"#,
        ))
        .unwrap();
        let mut styles = read_styles(
            Some(r#"<Styles><ParagraphStyle Self="body" Name="Text" PointSize="16" Leading="30"/></Styles>"#),
            &palette,
            &mut warnings,
        )
        .unwrap();
        let xml = parse(r#"<Story Self="draft">
            <ParagraphStyleRange AppliedParagraphStyle="body">
                <CharacterStyleRange PointSize="24" Leading="29"><Content>Size</Content><Br/></CharacterStyleRange>
            </ParagraphStyleRange>
            <ParagraphStyleRange AppliedParagraphStyle="body">
                <CharacterStyleRange FillColor="Color/Ink" Leading="29"><Content>Color</Content><Br/></CharacterStyleRange>
            </ParagraphStyleRange>
            <ParagraphStyleRange AppliedParagraphStyle="body">
                <CharacterStyleRange Leading="Auto"><Content>Auto</Content><Br/></CharacterStyleRange>
            </ParagraphStyleRange>
            <ParagraphStyleRange AppliedParagraphStyle="body">
                <CharacterStyleRange Leading="29"><Br/></CharacterStyleRange>
            </ParagraphStyleRange>
            <ParagraphStyleRange AppliedParagraphStyle="body">
                <CharacterStyleRange Leading="29"><Content>Local</Content></CharacterStyleRange>
                <CharacterStyleRange><Br/></CharacterStyleRange>
            </ParagraphStyleRange>
        </Story>"#).unwrap();
        let story = read_story(xml.root_element(), &palette, &mut styles, &mut warnings).unwrap();
        let style = |number| {
            styles
                .iter()
                .find(|style| style.id == story.paragraph_styles[&number])
                .unwrap()
        };
        let (size, color) = (style(1), style(2));
        assert_eq!(
            (size.size, size.fixed_leading, size.fill.as_str()),
            (24.0, Some(29.0), "#000000")
        );
        assert_eq!(
            (color.size, color.fixed_leading, color.fill.as_str()),
            (16.0, Some(29.0), "#2d5684")
        );
        assert_eq!(story.paragraph_styles.len(), 2);
        assert_eq!(
            story
                .runs
                .iter()
                .map(|run| (run.start, run.end))
                .collect::<Vec<_>>(),
            vec![(11, 16), (16, 22)]
        );
        assert_eq!(story.runs[0].appearance.leading, Some(runs::Leading::Auto));
        assert_eq!(
            story.runs[1].appearance.leading,
            Some(runs::Leading::Fixed(29.0 * super::super::PX_PER_PT))
        );
    }

    #[test]
    fn regenerated_paragraph_defaults_only_coalesce_unassigned_equivalents() {
        let style = |id: &str, size: f64| Style {
            id: id.into(),
            name: "Base paragraph".into(),
            size,
            leading: 1.2,
            fixed_leading: None,
            automatic_leading: 1.2,
            fill: "#000000".into(),
            align: "left".into(),
        };
        let alias = "ParagraphStyle/Base paragraph";
        let mut styles = vec![
            style(BASE_STYLE, 12.0),
            style(alias, 12.0),
            style("ParagraphStyle/user", 12.0),
        ];
        retain_distinct_defaults(&mut styles, &[]);
        assert_eq!(styles.len(), 2);
        assert_eq!(styles[0].id, BASE_STYLE);
        assert_eq!(styles[1].id, "ParagraphStyle/user");
        styles.push(style(alias, 14.0));
        retain_distinct_defaults(&mut styles, &[]);
        assert_eq!(styles.len(), 3);
        styles[2].size = 12.0;
        let story = Story {
            id: "story".into(),
            name: "Sample".into(),
            text: "Title".into(),
            style: alias.into(),
            paragraph_styles: BTreeMap::new(),
            runs: Vec::new(),
            order: vec![],
            tables: Vec::new(),
        };
        retain_distinct_defaults(&mut styles, &[story]);
        assert_eq!(styles.len(), 3);
    }
}
