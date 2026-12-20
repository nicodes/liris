use std::collections::{BTreeMap, HashSet};

use roxmltree::Node;

use super::{
    Package, allow_children, attribute, is_a, is_p, one_child, parse_attribute, parse_xml,
    read_notes, read_text, rel_id, require_p, required_child, shapes,
};
use crate::docs::slides::{
    Deck, Document, MAX_DECK_TEXT_BYTES, MAX_SLIDE_FIELD_BYTES, MAX_SLIDES, Slide,
    masters::{
        Align, Font, Kind, Layout, Local, MAX_MASTERS, Master, Patch, Slot, Theme, Vertical,
    },
};

pub(super) fn read(mut package: Package<'_>) -> Result<Document, String> {
    let main = package.main.clone();
    let source = package.read(&main)?;
    let xml = parse_xml(&source)?;
    let root = xml.root_element();
    require_p(root, "presentation")?;
    allow_children(
        root,
        &[
            "sldMasterIdLst",
            "notesMasterIdLst",
            "sldIdLst",
            "sldSz",
            "notesSz",
            "defaultTextStyle",
            "extLst",
        ],
    )?;
    let dimensions = required_child(root, "sldSz")?;
    let cx: u32 = parse_attribute(dimensions, "cx")?;
    let cy: u32 = parse_attribute(dimensions, "cy")?;
    if cx == 0 || cy == 0 || u64::from(cx) * 9 != u64::from(cy) * 16 {
        return Err("editable masters require 16:9 PowerPoint slides".into());
    }
    let scale = [960.0 / f64::from(cx), 540.0 / f64::from(cy)];
    let rels = package.relations(&main)?;
    let masters = required_child(root, "sldMasterIdLst")?;
    allow_children(masters, &["sldMasterId"])?;
    let master_paths = masters
        .children()
        .filter(Node::is_element)
        .map(|node| rels.get(rel_id(node)?, "slideMaster").map(str::to_owned))
        .collect::<Result<Vec<_>, _>>()?;
    if master_paths.is_empty()
        || master_paths.len() > MAX_MASTERS
        || master_paths.len() != rels.count("slideMaster")
        || master_paths.iter().collect::<HashSet<_>>().len() != master_paths.len()
    {
        return Err("invalid or excessive PowerPoint slide master list".into());
    }
    let mut notes_master = None;
    if let Some(list) = one_child(root, "notesMasterIdLst")? {
        notes_master = Some(
            rels.get(
                rel_id(required_child(list, "notesMasterId")?)?,
                "notesMaster",
            )?
            .to_owned(),
        );
    }
    if rels.count("notesMaster") != usize::from(notes_master.is_some()) {
        return Err("inconsistent PowerPoint notes master".into());
    }
    let mut slides = Vec::new();
    if let Some(list) = one_child(root, "sldIdLst")? {
        allow_children(list, &["sldId"])?;
        let mut ids = HashSet::new();
        for node in list.children().filter(Node::is_element) {
            let id: u32 = parse_attribute(node, "id")?;
            if slides.len() == MAX_SLIDES || !ids.insert(id) {
                return Err("invalid or excessive PowerPoint slide list".into());
            }
            slides.push(rels.get(rel_id(node)?, "slide")?.to_owned());
        }
    }
    if slides.len() != rels.count("slide")
        || slides.iter().collect::<HashSet<_>>().len() != slides.len()
    {
        return Err("PowerPoint slide list disagrees with the slide relationships".into());
    }
    let mut used = HashSet::new();
    for slide in &slides {
        used.insert(
            package
                .relations(slide)?
                .one("slideLayout")?
                .ok_or("PowerPoint slide has no layout")?
                .to_owned(),
        );
    }
    let mut deck = Deck::default();
    let mut layout_by_path = BTreeMap::new();
    for (number, path) in master_paths.iter().enumerate() {
        let id = format!("master-{}", number + 1);
        let theme_id = format!("theme-{}", number + 1);
        let original = package.read(path)?;
        let original = parse_xml(&original)?;
        let root = original.root_element();
        require_p(root, "sldMaster")?;
        super::footer::check_template(root)?;
        let rels = package.relations(path)?;
        let theme_path = rels
            .one("theme")?
            .ok_or("PowerPoint master lacks a theme")?
            .to_owned();
        let list = required_child(root, "sldLayoutIdLst")?;
        allow_children(list, &["sldLayoutId"])?;
        let layout_paths = list
            .children()
            .filter(Node::is_element)
            .map(|node| rels.get(rel_id(node)?, "slideLayout").map(str::to_owned))
            .collect::<Result<Vec<_>, _>>()?;
        if layout_paths.len() != rels.count("slideLayout")
            || layout_paths.iter().collect::<HashSet<_>>().len() != layout_paths.len()
        {
            return Err("PowerPoint master relationships disagree with its layouts".into());
        }
        let mut theme = read_theme(&mut package, &theme_path)?;
        if let Some(color) = background(root)? {
            theme.background = match color.as_str() {
                "ink" => theme.ink.clone(),
                "accent" => theme.accent.clone(),
                "background" => theme.background,
                _ => color,
            };
        }
        let name = title(root).unwrap_or(&theme.name).to_owned();
        let mut slots = BTreeMap::new();
        for shape in shapes(root)? {
            let Some(ph) = placeholder_kind(shape)? else {
                continue;
            };
            let (key, kind) = ph;
            let mut slot = Slot {
                kind,
                ..Slot::default()
            };
            if kind == Kind::Title {
                slot.font = Font::Serif;
                slot.size = 52.0;
            }
            apply_master_text_defaults(root, &mut slot)?;
            read_patch(shape, scale)?.apply(&mut slot);
            if slots.insert(key, slot).is_some() {
                return Err("duplicate PowerPoint master placeholder".into());
            }
        }
        deck.masters.themes.insert(theme_id.clone(), theme);
        deck.masters.masters.insert(
            id.clone(),
            Master {
                name,
                theme: Some(theme_id),
                slots,
            },
        );
        for path in layout_paths {
            let layout_id = format!("layout-{}", layout_by_path.len() + 1);
            let master = &deck.masters.masters[&id];
            match read_layout(&mut package, &path, &id, master, scale) {
                Ok(layout) => {
                    if layout_by_path.insert(path, layout_id.clone()).is_some() {
                        return Err("shared PowerPoint layout relationships are ambiguous".into());
                    }
                    deck.masters.layouts.insert(layout_id, layout);
                }
                Err(error) if used.contains(&path) => return Err(error),
                Err(error) => {
                    let warning = format!("An unused PowerPoint layout was skipped. {error}");
                    deck.masters
                        .exchange_warnings
                        .push(warning.chars().take(128).collect());
                }
            }
        }
    }
    let slide_ids = slides
        .iter()
        .enumerate()
        .map(|(index, path)| (path.as_str(), format!("slide-{}", index + 1)))
        .collect::<BTreeMap<_, _>>();
    let mut text_size = 0usize;
    let mut notes_paths = HashSet::new();
    let mut footers = Vec::with_capacity(slides.len());
    let mut media_budget = super::media::ReadBudget::default();
    for (index, path) in slides.iter().enumerate() {
        let rels = package.relations(path)?;
        let layout_path = rels
            .one("slideLayout")?
            .ok_or("PowerPoint slide has no layout")?;
        let layout_id = layout_by_path
            .get(layout_path)
            .ok_or("PowerPoint slide references an unsupported layout")?;
        let note_path = rels.one("notesSlide")?.map(str::to_owned);
        let layout = &deck.masters.layouts[layout_id];
        let (_, slots) = deck.masters.layout_slots(layout)?;
        media_budget.next_slide();
        let (mut slide, footer) = read_slide(
            &mut package,
            path,
            layout_id,
            &slots,
            scale,
            &mut media_budget,
            &slide_ids,
        )?;
        footers.push(footer);
        slide.id = format!("slide-{}", index + 1);
        if let Some(note) = note_path {
            if !notes_paths.insert(note.clone()) {
                return Err("PowerPoint slides share a speaker notes part".into());
            }
            let master = notes_master
                .as_ref()
                .ok_or("PowerPoint speaker notes lack a notes master")?;
            slide.notes = read_notes(&mut package, &note, path, master)?;
        }
        slide.validate()?;
        text_size += slide.size();
        if text_size > MAX_DECK_TEXT_BYTES {
            return Err("PowerPoint exceeds the deck text limit".into());
        }
        deck.slides.push(slide);
    }
    if deck.masters.exchange_warnings.len() > 48 {
        deck.masters.exchange_warnings.truncate(48);
    }
    super::footer::apply(root, &mut deck, &footers)?;
    deck.validate()?;
    let mut document = Document::new_docs()?;
    document.docs.as_mut().expect("new Docs").deck = Some(deck);
    Ok(document)
}

fn read_theme(package: &mut Package<'_>, path: &str) -> Result<Theme, String> {
    let source = package.read(path)?;
    let xml = parse_xml(&source)?;
    let root = xml.root_element();
    if !is_a(root, "theme") {
        return Err("invalid PowerPoint theme part".into());
    }
    let scheme = root
        .descendants()
        .find(|node| is_a(*node, "clrScheme"))
        .ok_or("PowerPoint theme lacks a color scheme")?;
    let color = |role| -> Result<String, String> {
        let field = scheme
            .children()
            .find(|node| is_a(*node, role))
            .ok_or("missing PowerPoint theme color")?;
        let child = field
            .children()
            .find(Node::is_element)
            .ok_or("PowerPoint theme color is empty")?;
        if is_a(child, "srgbClr") {
            rgb(attribute(child, "val")?)
        } else if is_a(child, "sysClr") {
            rgb(attribute(child, "lastClr")?)
        } else {
            Err("unsupported PowerPoint theme color".into())
        }
    };
    Ok(Theme {
        name: root
            .attribute("name")
            .or(scheme.attribute("name"))
            .unwrap_or("PowerPoint")
            .into(),
        background: color("lt1")?,
        ink: color("dk1")?,
        accent: color("accent1")?,
    })
}

fn title<'a>(root: Node<'a, '_>) -> Option<&'a str> {
    root.children()
        .find(|item| is_p(*item, "cSld"))
        .and_then(|node| node.attribute("name"))
        .filter(|name| !name.trim().is_empty())
}

fn read_layout(
    package: &mut Package<'_>,
    path: &str,
    master_id: &str,
    master: &Master,
    scale: [f64; 2],
) -> Result<Layout, String> {
    let source = package.read(path)?;
    let xml = parse_xml(&source)?;
    let root = xml.root_element();
    require_p(root, "sldLayout")?;
    super::footer::check_template(root)?;
    let mut layout = Layout {
        name: title(root).unwrap_or("Imported layout").into(),
        master: master_id.into(),
        background: background(root)?,
        slots: BTreeMap::new(),
        title_slide: root.attribute("type") == Some("title"),
    };
    let mut keys = HashSet::new();
    for shape in shapes(root)? {
        let Some((key, kind)) = placeholder_kind(shape)? else {
            continue;
        };
        if !keys.insert(key.clone()) {
            return Err("duplicate PowerPoint layout placeholder".into());
        }
        let mut patch = read_patch(shape, scale)?;
        if master.slots.get(&key).is_none_or(|slot| slot.kind != kind) {
            patch.kind = Some(kind);
        }
        if patch.bounds.is_none() && !master.slots.contains_key(&key) {
            return Err("PowerPoint layout placeholder lacks inherited geometry".into());
        }
        let mut frame = master.slots.get(&key).cloned().unwrap_or_default();
        patch.apply(&mut frame);
        frame.validate()?;
        layout.slots.insert(key, patch);
    }
    for name in master.slots.keys().filter(|name| !keys.contains(*name)) {
        layout.slots.insert(
            name.clone(),
            Patch {
                visible: Some(false),
                ..Patch::default()
            },
        );
    }
    Ok(layout)
}

fn read_slide(
    package: &mut Package<'_>,
    path: &str,
    layout: &str,
    slots: &BTreeMap<String, Slot>,
    scale: [f64; 2],
    media_budget: &mut super::media::ReadBudget,
    slide_ids: &BTreeMap<&str, String>,
) -> Result<(Slide, super::footer::Fields), String> {
    let source = package.read(path)?;
    let xml = parse_xml(&source)?;
    let root = xml.root_element();
    require_p(root, "sld")?;
    if root.children().filter(Node::is_element).any(|node| {
        !["cSld", "clrMapOvr", "transition", "timing"]
            .into_iter()
            .any(|name| super::is_p(node, name))
            && !node.has_tag_name((
                "http://schemas.openxmlformats.org/markup-compatibility/2006",
                "AlternateContent",
            ))
    }) {
        return Err("unsupported PowerPoint slide element".into());
    }
    let mut slide = Slide {
        hidden: matches!(root.attribute("show"), Some("0" | "false")),
        ..Slide::default()
    };
    let mut local = Local {
        layout: layout.into(),
        background: background(root)?,
        ..Local::default()
    };
    let mut keys = HashSet::new();
    let mut shape_ids = BTreeMap::new();
    let mut media_ids = HashSet::new();
    let mut fields = super::footer::Fields::default();
    for shape in super::media::slide_shapes(root)? {
        let is_placeholder =
            super::is_p(shape, "sp") && shape.descendants().any(|n| super::is_p(n, "ph"));
        if !is_placeholder {
            let properties = shape
                .descendants()
                .find(|node| super::is_p(*node, "cNvPr"))
                .ok_or("missing slide shape ID")?;
            let shape_id = properties.attribute("id").ok_or("missing slide shape ID")?;
            if !media_ids.insert(shape_id) {
                return Err("duplicate PowerPoint shape ID".into());
            }
            if let Some(clip) = super::av::read_clip(package, path, shape, scale, media_budget)? {
                if slide.clips.len() >= 4 {
                    return Err("PowerPoint slide exceeds four playback clips".into());
                }
                slide.clips.push(clip);
                continue;
            }
            let object = super::media::read_object(package, path, shape, scale, media_budget)?;
            if slide
                .clips
                .iter()
                .any(|clip| frames_overlap(clip.powerpoint_frame(), object.bounds))
            {
                return Err(
                    "PowerPoint pictures and charts above overlapping media clips are unsupported"
                        .into(),
                );
            }
            super::links::shape(
                &mut slide,
                package.relations(path)?,
                properties,
                &object.id,
                slide_ids,
            )?;
            shape_ids.insert(shape_id.to_owned(), object.id.clone());
            slide.objects.push(object);
            continue;
        }
        let ph = shape.descendants().find(|node| super::is_p(*node, "ph"));
        if ph.is_some_and(|node| {
            matches!(
                node.attribute("type"),
                Some("dt" | "hdr" | "ftr" | "sldNum")
            )
        }) {
            fields.read(shape, super::placeholder(shape)?)?;
            continue;
        }
        super::media::check_links(shape, "text")?;
        let Some((key, _)) = placeholder_kind(shape)? else {
            return Err("editable PowerPoint slides support text placeholders only".into());
        };
        if !keys.insert(key.clone()) {
            return Err("duplicate PowerPoint slide placeholder".into());
        }
        if !slots.contains_key(&key) {
            return Err(format!(
                "PowerPoint slide placeholder {key:?} is missing from its layout"
            ));
        }
        let patch = read_patch(shape, scale)?;
        let text = read_text(
            shape,
            if key == "title" {
                1024
            } else {
                MAX_SLIDE_FIELD_BYTES
            },
        )?;
        let before = slide.links.len();
        super::links::text(&mut slide, package.relations(path)?, shape, &key, slide_ids)?;
        if slide.links.len() - before
            != shape
                .descendants()
                .filter(|node| is_a(*node, "hlinkClick"))
                .count()
        {
            return Err("Unsupported hyperlink placement in PowerPoint text".into());
        }
        if !patch.empty() {
            local.slots.insert(key.clone(), patch);
        }
        match key.as_str() {
            "title" => slide.title = text,
            "body" => slide.body = text,
            "secondary" => slide.secondary = text,
            _ if !text.is_empty() => {
                local.text.insert(key, text);
            }
            _ => (),
        }
    }
    slide.custom = Some(local);
    slide.playback = super::super::playback::read(root, &shape_ids)?;
    Ok((slide, fields))
}

fn frames_overlap([a_x, a_y, a_w, a_h]: [f32; 4], [b_x, b_y, b_w, b_h]: [f32; 4]) -> bool {
    a_x < b_x + b_w && b_x < a_x + a_w && a_y < b_y + b_h && b_y < a_y + a_h
}

fn placeholder_kind(shape: Node<'_, '_>) -> Result<Option<(String, Kind)>, String> {
    let properties = required_child(shape, "nvSpPr")?;
    let named = required_child(properties, "cNvPr")?;
    let nv = required_child(properties, "nvPr")?;
    let Some(ph) = one_child(nv, "ph")? else {
        return Err("editable PowerPoint masters exclude decorative non-placeholder shapes".into());
    };
    if ph.attribute("orient").is_some_and(|value| value != "horz") {
        return Err("vertical PowerPoint placeholders are unsupported".into());
    }
    let kind = match ph.attribute("type").unwrap_or("obj") {
        "title" | "ctrTitle" => Kind::Title,
        "body" | "subTitle" => Kind::Body,
        "obj" => Kind::Text,
        "dt" | "ftr" | "hdr" | "sldNum" => return Ok(None),
        _ => return Err("PowerPoint media and non-text placeholders are unsupported".into()),
    };
    let index = ph
        .attribute("idx")
        .map(str::parse::<u32>)
        .transpose()
        .map_err(|_| "invalid PowerPoint placeholder index")?;
    let key = if let Some(key) = named
        .attribute("name")
        .and_then(|name| name.strip_prefix("LirisSlot:"))
    {
        if !crate::valid_layer_id(key) || key.len() > 64 {
            return Err("invalid native PowerPoint placeholder ID".into());
        }
        key.into()
    } else if kind == Kind::Title {
        "title".into()
    } else {
        match index {
            Some(1) | None => "body".into(),
            Some(2) => "secondary".into(),
            Some(index) => format!("text-{index}"),
        }
    };
    Ok(Some((key, kind)))
}

fn background(root: Node<'_, '_>) -> Result<Option<String>, String> {
    let Some(bg) = one_child(required_child(root, "cSld")?, "bg")? else {
        return Ok(None);
    };
    if let Some(props) = one_child(bg, "bgPr")? {
        return color(props);
    }
    if let Some(reference) = one_child(bg, "bgRef")? {
        return direct_color(reference);
    }
    Err("unsupported PowerPoint slide background".into())
}

fn color(node: Node<'_, '_>) -> Result<Option<String>, String> {
    if let Some(fill) = node.children().find(|node| is_a(*node, "solidFill")) {
        direct_color(fill)
    } else {
        Ok(None)
    }
}

fn direct_color(node: Node<'_, '_>) -> Result<Option<String>, String> {
    let Some(color) = node.children().find(Node::is_element) else {
        return Ok(None);
    };
    if is_a(color, "srgbClr") {
        return rgb(attribute(color, "val")?).map(Some);
    }
    if is_a(color, "schemeClr") {
        return match attribute(color, "val")? {
            "tx1" | "dk1" => Ok(Some("ink".into())),
            "bg1" | "lt1" => Ok(Some("background".into())),
            "accent1" => Ok(Some("accent".into())),
            _ => Ok(None),
        };
    }
    Ok(None)
}

fn rgb(text: &str) -> Result<String, String> {
    if text.len() != 6 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("invalid PowerPoint RGB color".into());
    }
    Ok(format!("#{text}"))
}

fn apply_master_text_defaults(root: Node<'_, '_>, slot: &mut Slot) -> Result<(), String> {
    let Some(styles) = one_child(root, "txStyles")? else {
        return Ok(());
    };
    let name = match slot.kind {
        Kind::Title => "titleStyle",
        Kind::Body => "bodyStyle",
        Kind::Text => "otherStyle",
    };
    if let Some(style) = one_child(styles, name)?
        .and_then(|node| node.children().find(|child| is_a(*child, "lvl1pPr")))
    {
        let mut patch = Patch::default();
        paragraph_style(style, &mut patch)?;
        patch.apply(slot);
    }
    Ok(())
}

fn read_patch(shape: Node<'_, '_>, scale: [f64; 2]) -> Result<Patch, String> {
    let mut patch = Patch::default();
    let properties = required_child(shape, "nvSpPr")?;
    let named = required_child(properties, "cNvPr")?;
    if matches!(named.attribute("hidden"), Some("1" | "true")) {
        patch.visible = Some(false);
    }
    if let Some(sp) = one_child(shape, "spPr")? {
        if let Some(transform) = sp.children().find(|node| is_a(*node, "xfrm")) {
            if ["rot", "flipH", "flipV"].iter().any(|name| {
                transform
                    .attribute(*name)
                    .is_some_and(|value| !matches!(value, "0" | "false"))
            }) {
                return Err("rotated and mirrored PowerPoint placeholders are unsupported".into());
            }
            let offset = transform
                .children()
                .find(|node| is_a(*node, "off"))
                .ok_or("PowerPoint placeholder lacks position")?;
            let dimensions = transform
                .children()
                .find(|node| is_a(*node, "ext"))
                .ok_or("PowerPoint placeholder lacks dimensions")?;
            patch.bounds = Some([
                (parse_attribute::<i64>(offset, "x")? as f64 * scale[0]) as f32,
                (parse_attribute::<i64>(offset, "y")? as f64 * scale[1]) as f32,
                (parse_attribute::<i64>(dimensions, "cx")? as f64 * scale[0]) as f32,
                (parse_attribute::<i64>(dimensions, "cy")? as f64 * scale[1]) as f32,
            ]);
        }
        if sp.children().any(|node| {
            is_a(node, "blipFill")
                || is_a(node, "solidFill")
                || is_a(node, "gradFill")
                || is_a(node, "pattFill")
        }) {
            return Err("painted PowerPoint placeholder frames are unsupported".into());
        }
    }
    if let Some(body) = one_child(shape, "txBody")? {
        if let Some(properties) = body.children().find(|node| is_a(*node, "bodyPr")) {
            patch.vertical = match properties.attribute("anchor") {
                Some("b") => Some(Vertical::Bottom),
                Some("ctr") => Some(Vertical::Middle),
                Some("t") => Some(Vertical::Top),
                _ => None,
            };
            if properties
                .attribute("vert")
                .is_some_and(|value| value != "horz")
            {
                return Err("vertical PowerPoint body text is unsupported".into());
            }
        }
        let paragraph = body
            .children()
            .find(|node| is_a(*node, "lstStyle"))
            .and_then(|node| node.children().find(|item| is_a(*item, "lvl1pPr")))
            .or_else(|| {
                body.children()
                    .find(|node| is_a(*node, "p"))
                    .and_then(|node| node.children().find(|item| is_a(*item, "pPr")))
            });
        if let Some(paragraph) = paragraph {
            paragraph_style(paragraph, &mut patch)?;
        }
        if let Some(properties) = body.descendants().find(|node| is_a(*node, "rPr")) {
            run_style(properties, &mut patch)?;
        }
    }
    Ok(patch)
}

fn paragraph_style(node: Node<'_, '_>, patch: &mut Patch) -> Result<(), String> {
    if let Some(align) = node.attribute("algn") {
        patch.align = Some(match align {
            "l" => Align::Left,
            "ctr" => Align::Center,
            "r" => Align::Right,
            _ => return Err("unsupported PowerPoint text alignment".into()),
        });
    }
    if let Some(run) = node.children().find(|node| is_a(*node, "defRPr")) {
        run_style(run, patch)?;
    }
    Ok(())
}

fn run_style(node: Node<'_, '_>, patch: &mut Patch) -> Result<(), String> {
    if let Some(size) = node.attribute("sz") {
        patch.size = Some(
            size.parse::<u32>()
                .map_err(|_| "invalid PowerPoint font size")? as f32
                / 100.0,
        );
    }
    if let Some(paint) = color(node)? {
        patch.color = Some(paint);
    }
    if let Some(font) = node
        .children()
        .find(|node| is_a(*node, "latin"))
        .and_then(|font| font.attribute("typeface"))
    {
        patch.font = Some(
            if matches!(
                font,
                "+mj-lt" | "DejaVu Serif" | "Georgia" | "Playfair Display" | "Times New Roman"
            ) {
                Font::Serif
            } else {
                Font::Sans
            },
        );
    }
    Ok(())
}
