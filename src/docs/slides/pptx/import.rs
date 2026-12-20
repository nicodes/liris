use std::collections::{HashMap, HashSet};

use roxmltree::Node;

use super::{
    super::{
        Deck, Document, MAX_DECK_TEXT_BYTES, MAX_SLIDE_FIELD_BYTES, MAX_SLIDE_TITLE_BYTES,
        MAX_SLIDES, Slide, SlideLayout, SlideTheme,
    },
    DRAWING, PRESENTATION, RELATIONS,
};

mod av;
mod footer;
mod links;
mod mastered;
mod media;
mod package;

use package::{Package, attribute, parse_xml};

pub const PPTX_IMPORT_MAX_BYTES: usize = 32 * 1024 * 1024;

const STRICT_P: &str = "http://purl.oclc.org/ooxml/presentationml/main";
const STRICT_A: &str = "http://purl.oclc.org/ooxml/drawingml/main";
const STRICT_REL: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";

impl Document {
    /// Reads a self-contained 16:9 PowerPoint deck as editable slide text, layout and notes.
    pub fn from_pptx(bytes: &[u8]) -> Result<Self, String> {
        let mut package = Package::open(bytes)?;
        let main = package.main.clone();
        let master = if package.has_media() || package.has_links() {
            None
        } else {
            let relations = package.relations(&main)?;
            if relations.count("slideMaster") == 1 {
                relations.one("slideMaster")?.map(str::to_owned)
            } else {
                None
            }
        };
        let legacy = if let Some(master) = master
            && !package.requires_editable_import()?
        {
            let relation = package.relations(&master)?;
            if master == "ppt/slideMasters/slideMaster1.xml" && relation.count("slideLayout") == 6 {
                let theme = relation
                    .one("theme")?
                    .ok_or("PPTX master lacks a theme")?
                    .to_owned();
                let source = package.read(&theme)?;
                let text = parse_xml(&source)?;
                text.descendants()
                    .any(|node| is_a(node, "fontScheme") && node.attribute("name") == Some("Liris"))
            } else {
                false
            }
        } else {
            false
        };
        if legacy {
            Self::from_legacy_pptx(package)
        } else {
            mastered::read(package)
        }
    }

    fn from_legacy_pptx(mut package: Package<'_>) -> Result<Self, String> {
        let story = package.read(&package.main.clone())?;
        let xml = parse_xml(&story)?;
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
        let size = required_child(root, "sldSz")?;
        let width: u32 = parse_attribute(size, "cx")?;
        let height: u32 = parse_attribute(size, "cy")?;
        if width == 0 || height == 0 || u64::from(width) * 9 != u64::from(height) * 16 {
            return Err("PPTX import requires 16:9 slides".into());
        }
        let main_rels = package.relations(&package.main)?;
        let master_list = required_child(root, "sldMasterIdLst")?;
        allow_children(master_list, &["sldMasterId"])?;
        let master = main_rels
            .get(
                rel_id(required_child(master_list, "sldMasterId")?)?,
                "slideMaster",
            )?
            .to_owned();
        if main_rels.count("slideMaster") != 1 {
            return Err("PPTX must declare exactly one slide master".into());
        }
        let notes_master = match one_child(root, "notesMasterIdLst")? {
            Some(list) => {
                allow_children(list, &["notesMasterId"])?;
                Some(
                    main_rels
                        .get(
                            rel_id(required_child(list, "notesMasterId")?)?,
                            "notesMaster",
                        )?
                        .to_owned(),
                )
            }
            None => None,
        };
        if main_rels.count("notesMaster") != usize::from(notes_master.is_some()) {
            return Err("PPTX notes master relationships disagree with the presentation".into());
        }
        let mut paths = Vec::new();
        let mut slide_ids = HashSet::new();
        let mut slide_paths = HashSet::new();
        if let Some(list) = one_child(root, "sldIdLst")? {
            allow_children(list, &["sldId"])?;
            for node in list.children().filter(Node::is_element) {
                if paths.len() == MAX_SLIDES {
                    return Err(format!("PPTX import exceeds {MAX_SLIDES} slides"));
                }
                if !slide_ids.insert(parse_attribute::<u32>(node, "id")?) {
                    return Err("duplicate PPTX slide ID".into());
                }
                let path = main_rels.get(rel_id(node)?, "slide")?;
                if !slide_paths.insert(path) {
                    return Err(format!("duplicate PPTX slide path {path:?}"));
                }
                paths.push(path.to_owned());
            }
        }
        if paths.len() != main_rels.count("slide") {
            return Err("PPTX slide relationships disagree with slide order".into());
        }
        let theme = read_master(&mut package, &master)?;
        if let Some(path) = &notes_master {
            validate_notes_master(&mut package, path)?;
        }

        let mut deck = Deck {
            theme,
            slides: Vec::with_capacity(paths.len()),
            ..Deck::default()
        };
        let mut layout_cache = HashMap::new();
        let mut notes_paths = HashSet::new();
        let mut text_size = 0;
        let mut footers = Vec::with_capacity(paths.len());
        for (index, path) in paths.iter().enumerate() {
            let story_rels = package.relations(path)?;
            let layout_path = story_rels
                .one("slideLayout")?
                .ok_or("PPTX slide has no layout")?
                .to_owned();
            let note_path = story_rels.one("notesSlide")?.map(str::to_owned);
            let layout = if let Some(layout) = layout_cache.get(&layout_path) {
                *layout
            } else {
                let layout = read_layout(&mut package, &layout_path, &master)?;
                layout_cache.insert(layout_path, layout);
                layout
            };
            let notes = if let Some(note) = note_path {
                if !notes_paths.insert(note.clone()) {
                    return Err("PPTX slides share a speaker notes part".into());
                }
                let expected = notes_master
                    .as_deref()
                    .ok_or("PPTX speaker notes lack a notes master")?;
                read_notes(&mut package, &note, path, expected)?
            } else {
                String::new()
            };
            let (mut slide, footer) = read_slide(&mut package, path, layout)?;
            footers.push(footer);
            slide.id = format!("slide-{}", index + 1);
            slide.notes = notes;
            slide.validate()?;
            text_size += slide.size();
            if text_size > MAX_DECK_TEXT_BYTES {
                return Err("PPTX exceeds the deck text limit".into());
            }
            deck.slides.push(slide);
        }
        footer::apply(root, &mut deck, &footers)?;
        let mut document = Document::new_docs()?;
        document.docs.as_mut().expect("new Docs document").deck = Some(deck);
        Ok(document)
    }
}

fn read_master(package: &mut Package<'_>, path: &str) -> Result<SlideTheme, String> {
    let source = package.read(path)?;
    let parsed = parse_xml(&source)?;
    let root = parsed.root_element();
    require_p(root, "sldMaster")?;
    allow_children(
        root,
        &["cSld", "clrMap", "sldLayoutIdLst", "hf", "txStyles"],
    )?;
    footer::check_template(root)?;
    validate_template(root)?;
    let rels = package.relations(path)?;
    let layouts = required_child(root, "sldLayoutIdLst")?;
    allow_children(layouts, &["sldLayoutId"])?;
    let mut ids = HashSet::new();
    let mut paths = HashSet::new();
    for layout in layouts.children().filter(Node::is_element) {
        if !ids.insert(parse_attribute::<u32>(layout, "id")?)
            || !paths.insert(rels.get(rel_id(layout)?, "slideLayout")?)
        {
            return Err("duplicate PPTX master layout ID or path".into());
        }
    }
    if rels.count("slideLayout") != paths.len() {
        return Err("PPTX slide layout relationships disagree with master layout list".into());
    }
    let theme = rels
        .one("theme")?
        .ok_or("PPTX master has no theme")?
        .to_owned();
    let source = package.read(&theme)?;
    let xml = parse_xml(&source)?;
    let root = xml.root_element();
    if !is_a(root, "theme") {
        return Err("invalid PPTX theme root".into());
    }
    Ok(match root.attribute("name") {
        Some("Midnight") => SlideTheme::Midnight,
        Some("Citrus") => SlideTheme::Citrus,
        _ => SlideTheme::Paper,
    })
}

fn validate_template(root: Node<'_, '_>) -> Result<(), String> {
    for shape in shapes(root)? {
        placeholder(shape)?;
    }
    Ok(())
}

fn validate_notes_master(package: &mut Package<'_>, path: &str) -> Result<(), String> {
    let source = package.read(path)?;
    let parsed = parse_xml(&source)?;
    let root = parsed.root_element();
    require_p(root, "notesMaster")?;
    allow_children(root, &["cSld", "clrMap", "hf", "notesStyle"])?;
    validate_template(root)?;
    let theme = package
        .relations(path)?
        .one("theme")?
        .ok_or("PPTX notes master has no theme")?
        .to_owned();
    let source = package.read(&theme)?;
    if !is_a(parse_xml(&source)?.root_element(), "theme") {
        return Err("invalid PPTX notes theme".into());
    }
    Ok(())
}

fn read_layout(package: &mut Package<'_>, path: &str, master: &str) -> Result<SlideLayout, String> {
    if package.relations(path)?.one("slideMaster")? != Some(master)
        || !package.relations(master)?.has_path("slideLayout", path)
    {
        return Err("PPTX layout and master relationships disagree".into());
    }
    let source = package.read(path)?;
    let xml = parse_xml(&source)?;
    let root = xml.root_element();
    require_p(root, "sldLayout")?;
    allow_children(root, &["cSld", "clrMapOvr", "hf"])?;
    footer::check_template(root)?;
    validate_template(root)?;
    let layout = match attribute(root, "type")? {
        "title" => SlideLayout::Title,
        "obj" => SlideLayout::Content,
        "secHead" => SlideLayout::Section,
        "twoObj" => SlideLayout::TwoColumn,
        "titleOnly" => SlideLayout::TitleOnly,
        "blank" => SlideLayout::Blank,
        other => return Err(format!("unsupported PPTX slide layout {other:?}")),
    };
    Ok(layout)
}

fn read_slide(
    package: &mut Package<'_>,
    path: &str,
    layout: SlideLayout,
) -> Result<(Slide, footer::Fields), String> {
    let source = package.read(path)?;
    let xml = parse_xml(&source)?;
    let root = xml.root_element();
    require_p(root, "sld")?;
    allow_children(root, &["cSld", "clrMapOvr"])?;
    let hidden = match root.attribute("show") {
        None | Some("1" | "true") => false,
        Some("0" | "false") => true,
        Some(_) => return Err("invalid PPTX slide visibility".into()),
    };
    let mut slide = Slide {
        layout,
        hidden,
        ..Slide::default()
    };
    let mut seen = HashSet::new();
    let mut fields = footer::Fields::default();
    for shape in shapes(root)? {
        let ph = placeholder(shape)?;
        if fields.read(shape, ph)? {
            continue;
        }
        let kind = ph.attribute("type").unwrap_or("obj");
        let column = ph
            .attribute("idx")
            .map(str::parse::<u32>)
            .transpose()
            .map_err(|_| "invalid PPTX placeholder index")?;
        let (role, text, limit) = match (kind, column) {
            ("title" | "ctrTitle", None | Some(0)) if !matches!(layout, SlideLayout::Blank) => {
                ("title", &mut slide.title, MAX_SLIDE_TITLE_BYTES)
            }
            ("body" | "subTitle" | "obj", None | Some(1))
                if !matches!(layout, SlideLayout::Blank | SlideLayout::TitleOnly) =>
            {
                ("body", &mut slide.body, MAX_SLIDE_FIELD_BYTES)
            }
            ("body" | "obj", Some(2)) if matches!(layout, SlideLayout::TwoColumn) => {
                ("secondary", &mut slide.secondary, MAX_SLIDE_FIELD_BYTES)
            }
            _ => {
                return Err(format!(
                    "unsupported PPTX placeholder {kind:?} on layout {:?}",
                    layout.pptx_name()
                ));
            }
        };
        if !seen.insert(role) {
            return Err(format!("duplicate PPTX {role} placeholder"));
        }
        *text = read_text(shape, limit)?;
    }
    Ok((slide, fields))
}

fn read_notes(
    package: &mut Package<'_>,
    path: &str,
    slide: &str,
    master: &str,
) -> Result<String, String> {
    let rels = package.relations(path)?;
    if rels.one("slide")? != Some(slide) || rels.one("notesMaster")? != Some(master) {
        return Err("PPTX notes do not refer back to the owning slide and notes master".into());
    }
    let source = package.read(path)?;
    let xml = parse_xml(&source)?;
    let root = xml.root_element();
    require_p(root, "notes")?;
    allow_children(root, &["cSld", "clrMapOvr"])?;
    let mut notes = None;
    for shape in shapes(root)? {
        let ph = placeholder(shape)?;
        match ph.attribute("type") {
            Some("sldImg") if read_text(shape, MAX_SLIDE_FIELD_BYTES)?.is_empty() => {}
            Some("body") if notes.is_none() => {
                notes = Some(read_text(shape, MAX_SLIDE_FIELD_BYTES)?)
            }
            _ => return Err("unsupported or duplicate PPTX notes placeholder".into()),
        }
    }
    Ok(notes.unwrap_or_default())
}

fn shapes<'a, 'input>(
    root: Node<'a, 'input>,
) -> Result<impl Iterator<Item = Node<'a, 'input>>, String> {
    let slide = required_child(root, "cSld")?;
    allow_children(slide, &["bg", "spTree"])?;
    if slide.descendants().any(|node| {
        node.attributes()
            .any(|attribute| matches!(attribute.namespace(), Some(RELATIONS | STRICT_REL)))
            || (node.is_element() && is_a(node, "blip"))
    }) {
        return Err("embedded objects or linked resources in PPTX artwork are unsupported".into());
    }
    let tree = required_child(slide, "spTree")?;
    allow_children(tree, &["nvGrpSpPr", "grpSpPr", "sp"])?;
    Ok(tree.children().filter(|child| is_p(*child, "sp")))
}

fn placeholder<'a, 'input>(shape: Node<'a, 'input>) -> Result<Node<'a, 'input>, String> {
    allow_children(shape, &["nvSpPr", "spPr", "style", "txBody"])?;
    let properties = required_child(required_child(shape, "nvSpPr")?, "nvPr")?;
    let ph = required_child(properties, "ph")?;
    if ph
        .attribute("orient")
        .is_some_and(|orient| orient != "horz")
    {
        return Err("vertical PPTX text placeholders are unsupported".into());
    }
    Ok(ph)
}

fn read_text(shape: Node<'_, '_>, limit: usize) -> Result<String, String> {
    let Some(body) = one_child(shape, "txBody")? else {
        return Ok(String::new());
    };
    let mut output = String::new();
    let mut has_paragraph = false;
    for paragraph in body.children().filter(Node::is_element) {
        if is_a(paragraph, "bodyPr") || is_a(paragraph, "lstStyle") {
            continue;
        }
        if !is_a(paragraph, "p") {
            return Err("unsupported PPTX text body element".into());
        }
        if has_paragraph {
            push_text(&mut output, "\n", limit)?;
        }
        has_paragraph = true;
        for run in paragraph.children().filter(Node::is_element) {
            if is_a(run, "pPr") || is_a(run, "endParaRPr") {
                // Lists and other run styling are represented as plain editable text.
            } else if is_a(run, "br") {
                push_text(&mut output, "\n", limit)?;
            } else if is_a(run, "r") {
                let mut text = None;
                for child in run.children().filter(Node::is_element) {
                    if is_a(child, "rPr") {
                        continue;
                    }
                    if !is_a(child, "t")
                        || text.is_some()
                        || child.children().any(|n| n.is_element())
                    {
                        return Err("invalid PPTX text run".into());
                    }
                    text = Some(child);
                }
                let text = text.ok_or("missing PPTX run text")?;
                for part in text.children().filter(Node::is_text) {
                    push_text(&mut output, part.text().unwrap_or_default(), limit)?;
                }
            } else {
                return Err(format!(
                    "unsupported PPTX text element {:?}",
                    run.tag_name().name()
                ));
            }
        }
    }
    Ok(output)
}

fn push_text(output: &mut String, text: &str, limit: usize) -> Result<(), String> {
    if output.len() + text.len() > limit {
        return Err(format!("PPTX slide text field exceeds {limit} UTF-8 bytes"));
    }
    output.push_str(text);
    Ok(())
}

pub(super) fn is_p(node: Node<'_, '_>, name: &str) -> bool {
    node.has_tag_name((PRESENTATION, name)) || node.has_tag_name((STRICT_P, name))
}

fn is_a(node: Node<'_, '_>, name: &str) -> bool {
    node.has_tag_name((DRAWING, name)) || node.has_tag_name((STRICT_A, name))
}

fn require_p(node: Node<'_, '_>, name: &str) -> Result<(), String> {
    if !is_p(node, name) {
        return Err(format!("PPTX part requires {name:?} root element"));
    }
    Ok(())
}

fn allow_children(node: Node<'_, '_>, allowed: &[&str]) -> Result<(), String> {
    for child in node.children().filter(Node::is_element) {
        if !allowed.iter().any(|name| is_p(child, name)) {
            return Err(format!(
                "unsupported PPTX element {:?} in {:?}",
                child.tag_name().name(),
                node.tag_name().name()
            ));
        }
    }
    Ok(())
}

fn one_child<'a, 'input>(
    node: Node<'a, 'input>,
    name: &str,
) -> Result<Option<Node<'a, 'input>>, String> {
    let mut children = node.children().filter(|child| is_p(*child, name));
    let first = children.next();
    if children.next().is_some() {
        return Err(format!("duplicate PPTX element {name:?}"));
    }
    Ok(first)
}

fn required_child<'a, 'input>(
    node: Node<'a, 'input>,
    name: &str,
) -> Result<Node<'a, 'input>, String> {
    one_child(node, name)?.ok_or_else(|| format!("missing PPTX element {name:?}"))
}

fn rel_id<'a>(node: Node<'a, '_>) -> Result<&'a str, String> {
    match (
        node.attribute((RELATIONS, "id")),
        node.attribute((STRICT_REL, "id")),
    ) {
        (Some(id), None) | (None, Some(id)) => Ok(id),
        _ => Err("missing or ambiguous PPTX relationship ID".into()),
    }
}

fn parse_attribute<T: std::str::FromStr>(node: Node<'_, '_>, name: &str) -> Result<T, String> {
    attribute(node, name)?
        .parse()
        .map_err(|_| format!("invalid PPTX {name} value"))
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read, Write};

    use serde_json::json;
    use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

    use super::*;

    fn exported() -> Vec<u8> {
        exported_with_title("Hello <&> 🌍")
    }

    fn exported_with_title(title: &str) -> Vec<u8> {
        let mut deck = Document::new_docs().unwrap();
        deck.edit(&[
            json!({"op":"set_slide_theme","theme":"midnight"}),
            json!({"op":"add_slide","id":"overview","layout":"title","title":title,"body":"  Snow\n\nWater\n"}),
            json!({"op":"add_slide","id":"work","layout":"two-column","title":"Columns","body":"Left","secondary":"Right","hidden":true,"notes":"Talk\n\nPause"}),
            json!({"op":"add_slide","id":"blank","layout":"blank","title":"Unused","body":"Unused","notes":"Visible speaker notes"}),
        ]).unwrap();
        deck.export_pptx(false).unwrap()
    }

    fn rewrite(
        input: &[u8],
        edit: impl Fn(&str, &mut String),
        add: Option<(&str, &[u8])>,
    ) -> Vec<u8> {
        let mut archive = ZipArchive::new(Cursor::new(input)).unwrap();
        let mut output = ZipWriter::new(Cursor::new(Vec::new()));
        for index in 0..archive.len() {
            let mut part = archive.by_index(index).unwrap();
            let name = part.name().unwrap().into_owned();
            let mut xml = String::new();
            part.read_to_string(&mut xml).unwrap();
            edit(&name, &mut xml);
            output
                .start_file(name, SimpleFileOptions::default())
                .unwrap();
            output.write_all(xml.as_bytes()).unwrap();
        }
        if let Some((path, bytes)) = add {
            output
                .start_file(path, SimpleFileOptions::default())
                .unwrap();
            output.write_all(bytes).unwrap();
        }
        output.finish().unwrap().into_inner()
    }

    #[test]
    fn round_trips_editable_content_notes_and_presentation_order() {
        let src = exported();
        let deck = Document::from_pptx(&src).unwrap();
        let view = deck.slides(false);
        assert_eq!(view["theme"], "midnight");
        assert_eq!(view["slides"][0]["title"], "Hello <&> 🌍");
        assert_eq!(view["slides"][0]["body"], "  Snow\n\nWater\n");
        assert_eq!(view["slides"][1]["id"], "slide-2");
        assert_eq!(view["slides"][1]["secondary"], "Right");
        assert_eq!(view["slides"][1]["hidden"], true);
        assert_eq!(view["slides"][1]["notes"], "Talk\n\nPause");
        assert_eq!(view["slides"][2]["layout"], "blank");
        assert_eq!(view["slides"][2]["title"], "");
        assert_eq!(view["slides"][2]["notes"], "Visible speaker notes");
        let reordered = rewrite(
            &src,
            |path, xml| {
                if path == "ppt/presentation.xml" {
                    *xml = xml
                        .replace("r:id=\"rId3\"", "r:id=\"TEMP\"")
                        .replace("r:id=\"rId4\"", "r:id=\"rId3\"")
                        .replace("r:id=\"TEMP\"", "r:id=\"rId4\"");
                }
            },
            None,
        );
        let deck = Document::from_pptx(&reordered).unwrap();
        assert_eq!(deck.slides(false)["slides"][0]["title"], "Columns");
    }

    #[test]
    fn footer_round_trips_with_native_numbers_and_keeps_hidden_positions() {
        // The bundled slide font cannot render the shared import fixture's emoji.
        let mut doc = Document::from_pptx(&exported_with_title("Hello <&>")).unwrap();
        let footer = json!({"text":"  Field & copy  ","numbers":true,"skip_title":true});
        let png = |doc: &Document, slide| {
            doc.render_slide(slide, 1, crate::docs::SlideImageFormat::TransparentPng)
                .unwrap()
        };
        let cover = png(&doc, "slide-1");
        let blank = png(&doc, "slide-3");
        doc.edit(&[json!({"op":"set_slide_footer","footer":footer})])
            .unwrap();
        assert_eq!(png(&doc, "slide-1"), cover);
        assert_ne!(png(&doc, "slide-3"), blank);
        let original = png(&doc, "slide-3");
        let deck = Document::from_pptx(&doc.export_pptx(false).unwrap()).unwrap();
        assert_eq!(deck.slides(false)["footer"], footer);
        assert_eq!(png(&deck, "slide-3"), original);

        doc.edit(&[json!({"op":"move_slide","id":"slide-3","index":0})])
            .unwrap();
        assert_ne!(png(&doc, "slide-3"), original);
        assert_eq!(png(&doc, "slide-1"), cover);
        let bytes = doc.export_pptx(false).unwrap();
        let mut zip = ZipArchive::new(Cursor::new(&bytes)).unwrap();
        let mut first = String::new();
        zip.by_name("ppt/slides/slide1.xml")
            .unwrap()
            .read_to_string(&mut first)
            .unwrap();
        let xml = parse_xml(&first).unwrap();
        let fld = xml.descendants().find(|node| is_a(*node, "fld")).unwrap();
        assert_eq!(fld.attribute("type"), Some("slidenum"));
        assert_eq!(
            fld.children().find(|node| is_a(*node, "t")).unwrap().text(),
            Some("1")
        );
        let foreign = rewrite(
            &bytes,
            |path, xml| {
                if path == "ppt/presentation.xml" {
                    let start = xml.find("<p:extLst>").unwrap();
                    let end = xml.find("</p:extLst>").unwrap() + "</p:extLst>".len();
                    xml.replace_range(start..end, "");
                }
            },
            None,
        );
        assert_eq!(
            Document::from_pptx(&foreign).unwrap().slides(false)["footer"],
            footer
        );

        let incompatible = rewrite(
            &foreign,
            |path, xml| {
                if path == "ppt/slides/slide3.xml" {
                    *xml = xml.replace("Field &amp; copy", "Different");
                }
            },
            None,
        );
        assert!(
            Document::from_pptx(&incompatible)
                .unwrap_err()
                .contains("uniform")
        );
        let unsupported = rewrite(
            &bytes,
            |path, xml| {
                if path == "ppt/slides/slide1.xml" {
                    *xml = xml.replace("type=\"ftr\"", "type=\"dt\"");
                }
            },
            None,
        );
        assert!(
            Document::from_pptx(&unsupported)
                .unwrap_err()
                .contains("dates")
        );

        let (filtered, _) = doc
            .export_powerpoint_selection(
                false,
                crate::docs::PowerPointFormat::Presentation,
                Some("2"),
            )
            .unwrap();
        assert_eq!(
            Document::from_pptx(&filtered).unwrap().slides(false)["footer"],
            footer
        );
    }

    #[test]
    fn preserves_text_around_comments_and_flattens_list_formatting() {
        let changed = rewrite(
            &exported(),
            |path, xml| {
                if path == "ppt/slides/slide1.xml" {
                    *xml = xml
                        .replace(
                            "Snow",
                            "Sn<!-- invisible comment -->ow &amp; wi<![CDATA[nd]]>",
                        )
                        .replace(
                            "<a:p><a:r>",
                            "<a:p><a:pPr><a:buChar char=\"•\"/></a:pPr><a:r>",
                        );
                }
            },
            None,
        );
        let deck = Document::from_pptx(&changed).unwrap();
        assert_eq!(
            deck.slides(false)["slides"][0]["body"],
            "  Snow & wind\n\nWater\n"
        );
    }

    #[test]
    fn allows_an_unread_package_thumbnail_but_rejects_slide_media() {
        let src = exported();
        let with_thumbnail = rewrite(
            &src,
            |path, xml| {
                if path == "_rels/.rels" {
                    *xml = xml.replace("</Relationships>",
                    r#"<Relationship Id="thumb" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/thumbnail" Target="docProps/thumbnail.jpeg"/></Relationships>"#);
                }
            },
            Some(("docProps/thumbnail.jpeg", b"ignored thumbnail")),
        );
        assert!(Document::from_pptx(&with_thumbnail).is_ok());
        let media = rewrite(&src, |_, _| {}, Some(("ppt/media/image1.png", b"media")));
        assert!(
            Document::from_pptx(&media)
                .unwrap_err()
                .contains("unsupported")
        );
    }

    #[test]
    fn rejects_external_relationships_duplicate_ids_and_unsupported_visuals() {
        let src = exported();
        for (part, old, new) in [
            (
                "_rels/.rels",
                r#"Target="ppt/presentation.xml""#,
                r#"TargetMode="External" Target="https://example.invalid/""#,
            ),
            (
                "ppt/_rels/presentation.xml.rels",
                r#"Id="rId4""#,
                r#"Id="rId3""#,
            ),
            (
                "ppt/slides/_rels/slide1.xml.rels",
                "../slideLayouts/slideLayout1.xml",
                "../../../unknown.xml",
            ),
            (
                "ppt/slides/slide1.xml",
                "</p:sld>",
                "<p:transition><p:push/></p:transition></p:sld>",
            ),
            (
                "ppt/slides/slide1.xml",
                "</p:spTree>",
                "<p:pic/></p:spTree>",
            ),
            ("ppt/slides/slide1.xml", "<p:sld ", "<!DOCTYPE d><p:sld "),
            (
                "[Content_Types].xml",
                "presentationml.presentation.main+xml",
                "presentationml.presentation.macroEnabled.main+xml",
            ),
        ] {
            let changed = rewrite(
                &src,
                |path, xml| {
                    if path == part {
                        assert!(xml.contains(old), "{part}: {old}");
                        *xml = xml.replace(old, new);
                    }
                },
                None,
            );
            assert!(Document::from_pptx(&changed).is_err(), "{part}: {new}");
        }
    }
}
