use std::fmt::Write as _;
use std::io::Write as _;

use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use super::{Document, SlideLayout, artwork::Palette};
use crate::bounded_output::LimitedOutput;

mod art;
mod footer;
mod import;
pub use import::PPTX_IMPORT_MAX_BYTES;
mod links;
mod master;
mod mastered;
mod media;
mod photo;
mod playback;
mod table;
pub use photo::{PhotoSlideLayout, PhotoSlidesOptions};

pub const PPTX_MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_XML_BYTES: usize = 64 * 1024 * 1024;
const XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>";
const DRAWING: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const PRESENTATION: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const RELATIONS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PACKAGE_RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const OFFICE_MEDIA_REL: &str = "http://schemas.microsoft.com/office/2007/relationships/media";
const OFFICE_MEDIA_NS: &str = "http://schemas.microsoft.com/office/powerpoint/2010/main";
const OFFICE_MEDIA_EXT: &str = "{DAA4B4D4-6D71-4841-9C94-3DE7FCFB9230}";
const CONTENT: &str = "application/vnd.openxmlformats-officedocument.presentationml";

const WIDTH: u32 = 960 * 12_700;
const HEIGHT: u32 = 540 * 12_700;
const NOTES_WIDTH: u32 = 540 * 12_700;
const NOTES_HEIGHT: u32 = 720 * 12_700;

const LAYOUTS: [SlideLayout; 6] = [
    SlideLayout::Title,
    SlideLayout::Content,
    SlideLayout::Section,
    SlideLayout::TwoColumn,
    SlideLayout::TitleOnly,
    SlideLayout::Blank,
];

impl SlideLayout {
    fn pptx_index(self) -> usize {
        match self {
            Self::Title => 1,
            Self::Content => 2,
            Self::Section => 3,
            Self::TwoColumn => 4,
            Self::TitleOnly => 5,
            Self::Blank => 6,
        }
    }

    fn pptx_type(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Content => "obj",
            Self::Section => "secHead",
            Self::TwoColumn => "twoObj",
            Self::TitleOnly => "titleOnly",
            Self::Blank => "blank",
        }
    }

    fn pptx_name(self) -> &'static str {
        match self {
            Self::Title => "Title",
            Self::Content => "Content",
            Self::Section => "Section",
            Self::TwoColumn => "Two Column",
            Self::TitleOnly => "Title Only",
            Self::Blank => "Blank",
        }
    }
}

/// Editable PowerPoint package kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PowerPointFormat {
    #[default]
    Presentation,
    Template,
    Show,
}

impl PowerPointFormat {
    fn mime(self) -> String {
        let kind = match self {
            Self::Presentation => "presentation",
            Self::Template => "template",
            Self::Show => "slideshow",
        };
        format!("{CONTENT}.{kind}.main+xml")
    }
}

enum SlidePart<'a> {
    Text(&'a super::Slide),
    Photos(&'a photo::Page<'a>),
    Publication(&'a (String, Option<usize>)),
}

impl Document {
    /// Exports editable slides as a self-contained PowerPoint presentation.
    pub fn export_pptx(&self, visible: bool) -> Result<Vec<u8>, String> {
        self.export_powerpoint(visible, PowerPointFormat::Presentation)
    }

    /// Exports editable PowerPoint slides in the selected presentation, template or slideshow container.
    pub fn export_powerpoint(
        &self,
        visible: bool,
        format: PowerPointFormat,
    ) -> Result<Vec<u8>, String> {
        self.export_powerpoint_selection(visible, format, None)
            .map(|(bytes, _)| bytes)
    }

    /// Exports selected slide numbers and reports links whose destination was excluded.
    pub fn export_powerpoint_selection(
        &self,
        visible: bool,
        format: PowerPointFormat,
        selection: Option<&str>,
    ) -> Result<(Vec<u8>, usize), String> {
        use std::{borrow::Cow, collections::HashSet};
        let deck = self
            .docs
            .as_ref()
            .and_then(|docs| docs.deck.as_ref())
            .ok_or("document has no slide deck")?;
        let selected = if selection.is_some() {
            deck.selected_slides(selection, !visible)?
        } else {
            deck.slides
                .iter()
                .filter(|slide| !(visible && slide.hidden))
                .collect()
        };
        if selected.is_empty() && format != PowerPointFormat::Template {
            return Err("PPTX export requires at least one selected slide".into());
        }
        let ids = selected
            .iter()
            .map(|slide| slide.id.as_str())
            .collect::<HashSet<_>>();
        if deck
            .comments
            .iter()
            .any(|thread| ids.contains(thread.slide.as_str()))
        {
            return Err("editable PowerPoint export cannot preserve local slide comments. Select slides without review threads or export a presentation PDF.".into());
        }
        let mut omitted = 0;
        let included =
            |link: &super::links::Link| link.slide_id.as_deref().is_none_or(|id| ids.contains(id));
        let filtered = selected
            .iter()
            .map(|&slide| {
                let lost = slide.links.iter().filter(|link| !included(link)).count();
                if lost == 0 {
                    Cow::Borrowed(slide)
                } else {
                    omitted += lost;
                    let mut slide = slide.clone();
                    slide.links.retain(included);
                    Cow::Owned(slide)
                }
            })
            .collect::<Vec<_>>();
        let slides = filtered.iter().map(Cow::as_ref).collect::<Vec<_>>();
        let notes = !visible && slides.iter().any(|slide| !slide.notes.is_empty());
        let bytes = if !deck.masters.is_empty()
            || slides.iter().any(|slide| {
                !slide.objects.is_empty()
                    || !slide.clips.is_empty()
                    || !slide.playback.is_default()
                    || !slide.links.is_empty()
            })
            || format != PowerPointFormat::Presentation
        {
            mastered::encode(deck, &slides, notes, format)?
        } else {
            Self::encode_deck(
                slides.into_iter().map(SlidePart::Text),
                &Palette::from(deck.theme),
                notes,
                &[],
                None,
                Some(deck),
            )?
        };
        Ok((bytes, omitted))
    }

    pub(crate) fn encode_publication_slides(
        slides: &[(String, Option<usize>)],
        media: &[&[u8]],
        size: [u32; 2],
        title: &str,
        author: &str,
    ) -> Result<Vec<u8>, String> {
        Self::encode_deck(
            slides.iter().map(SlidePart::Publication),
            &Palette::from(crate::docs::SlideTheme::Paper),
            false,
            media,
            Some((size, title, author)),
            None,
        )
    }

    fn encode_deck<'a>(
        slides: impl Iterator<Item = SlidePart<'a>>,
        palette: &Palette,
        notes: bool,
        media: &[&[u8]],
        publication: Option<([u32; 2], &str, &str)>,
        deck: Option<&super::Deck>,
    ) -> Result<Vec<u8>, String> {
        let output = LimitedOutput::new(PPTX_MAX_BYTES as u64, "PPTX");
        let mut zip = ZipWriter::new_stream(output);
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .last_modified_time(zip::DateTime::default());
        let mut remaining_xml = MAX_XML_BYTES;
        let mut write = |name: &str, contents: &str| -> Result<(), String> {
            remaining_xml = remaining_xml
                .checked_sub(contents.len())
                .ok_or("PPTX exceeds the expanded XML budget")?;
            zip.start_file(name, options).map_err(zip_error)?;
            zip.write_all(contents.as_bytes())
                .map_err(|error| format!("cannot write PPTX: {error}"))
        };

        let mut types = content_types(notes, !media.is_empty(), true);
        let mut presentation = open_xml("presentation", "");
        presentation.push_str(
            "<p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>",
        );
        let mut presentation_rels = relationships();
        relation(
            &mut presentation_rels,
            1,
            "slideMaster",
            "slideMasters/slideMaster1.xml",
        );
        if notes {
            presentation.push_str(
                "<p:notesMasterIdLst><p:notesMasterId r:id=\"rId2\"/></p:notesMasterIdLst>",
            );
            relation(
                &mut presentation_rels,
                2,
                "notesMaster",
                "notesMasters/notesMaster1.xml",
            );
        }
        presentation.push_str("<p:sldIdLst>");
        for (index, slide) in slides.enumerate() {
            let number = index + 1;
            let slide_rels = index + 3;
            let slide_id = index + 256;
            let _ = write!(
                presentation,
                "<p:sldId id=\"{slide_id}\" r:id=\"rId{slide_rels}\"/>"
            );
            relation(
                &mut presentation_rels,
                slide_rels,
                "slide",
                &format!("slides/slide{number}.xml"),
            );
            let part = format!("ppt/slides/slide{number}.xml");
            part_type(&mut types, &part, &format!("{CONTENT}.slide+xml"));
            let mut rels = relationships();
            let (layout, note_text) = match slide {
                SlidePart::Text(slide) => {
                    let mut xml = art::slide(slide, palette)?;
                    if let Some(deck) = deck {
                        let artwork = super::artwork::Artwork::new(slide.layout, palette);
                        footer::add_slide(&mut xml, deck, slide, number, artwork.background)?;
                    }
                    write(&part, &xml)?;
                    (
                        slide.layout,
                        notes
                            .then_some(slide.notes.as_str())
                            .filter(|text| !text.is_empty()),
                    )
                }
                SlidePart::Photos(page) => {
                    write(&part, &photo::slide_xml(page)?)?;
                    for (index, picture) in page.pictures.iter().enumerate() {
                        relation(
                            &mut rels,
                            index + 2,
                            "image",
                            &format!("../media/image{}.png", picture.media),
                        );
                    }
                    (SlideLayout::Blank, None)
                }
                SlidePart::Publication((xml, poster)) => {
                    write(&part, xml)?;
                    if let Some(number) = poster {
                        relation(
                            &mut rels,
                            2,
                            "image",
                            &format!("../media/image{number}.png"),
                        );
                    }
                    (SlideLayout::Blank, None)
                }
            };
            relation(
                &mut rels,
                1,
                "slideLayout",
                &format!("../slideLayouts/slideLayout{}.xml", layout.pptx_index()),
            );
            if let Some(note_text) = note_text {
                relation(
                    &mut rels,
                    2,
                    "notesSlide",
                    &format!("../notesSlides/notesSlide{number}.xml"),
                );
                let part = format!("ppt/notesSlides/notesSlide{number}.xml");
                part_type(&mut types, &part, &format!("{CONTENT}.notesSlide+xml"));
                write(&part, &master::notes_slide(note_text)?)?;
                let mut note_rels = relationships();
                relation(
                    &mut note_rels,
                    1,
                    "notesMaster",
                    "../notesMasters/notesMaster1.xml",
                );
                relation(
                    &mut note_rels,
                    2,
                    "slide",
                    &format!("../slides/slide{number}.xml"),
                );
                note_rels.push_str("</Relationships>");
                write(
                    &format!("ppt/notesSlides/_rels/notesSlide{number}.xml.rels"),
                    &note_rels,
                )?;
            }
            rels.push_str("</Relationships>");
            write(&format!("ppt/slides/_rels/slide{number}.xml.rels"), &rels)?;
        }

        let [width, height] = publication.map_or([WIDTH, HEIGHT], |item| item.0);
        let _ = write!(
            presentation,
            "</p:sldIdLst><p:sldSz cx=\"{width}\" cy=\"{height}\"/><p:notesSz cx=\"{NOTES_WIDTH}\" cy=\"{NOTES_HEIGHT}\"/>"
        );
        if let Some(deck) = deck {
            footer::metadata(&mut presentation, &deck.footer)?;
        }
        presentation.push_str("</p:presentation>");
        presentation_rels.push_str("</Relationships>");
        write("ppt/presentation.xml", &presentation)?;
        write("ppt/_rels/presentation.xml.rels", &presentation_rels)?;
        write(
            "ppt/slideMasters/slideMaster1.xml",
            &master::slide_master(palette),
        )?;
        let mut rels = relationships();
        relation(&mut rels, 1, "theme", "../theme/theme1.xml");
        for layout in LAYOUTS {
            let index = layout.pptx_index();
            let part = format!("ppt/slideLayouts/slideLayout{index}.xml");
            part_type(&mut types, &part, &format!("{CONTENT}.slideLayout+xml"));
            let mut xml = art::layout(layout, palette)?;
            if let Some(deck) = deck {
                footer::add_layout(&mut xml, deck)?;
            }
            write(&part, &xml)?;
            relation(
                &mut rels,
                index + 1,
                "slideLayout",
                &format!("../slideLayouts/slideLayout{index}.xml"),
            );
            let mut layout_rels = relationships();
            relation(
                &mut layout_rels,
                1,
                "slideMaster",
                "../slideMasters/slideMaster1.xml",
            );
            layout_rels.push_str("</Relationships>");
            write(
                &format!("ppt/slideLayouts/_rels/slideLayout{index}.xml.rels"),
                &layout_rels,
            )?;
        }
        rels.push_str("</Relationships>");
        write("ppt/slideMasters/_rels/slideMaster1.xml.rels", &rels)?;
        write("ppt/theme/theme1.xml", &master::theme(palette))?;
        if notes {
            write(
                "ppt/notesMasters/notesMaster1.xml",
                &master::notes_master()?,
            )?;
            let mut rels = relationships();
            relation(&mut rels, 1, "theme", "../theme/theme1.xml");
            rels.push_str("</Relationships>");
            write("ppt/notesMasters/_rels/notesMaster1.xml.rels", &rels)?;
        }
        if let Some((_, title, author)) = publication {
            let mut metadata = format!(
                r#"{XML}<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>"#
            );
            art::escape(&mut metadata, title)?;
            metadata.push_str("</dc:title><dc:creator>");
            art::escape(&mut metadata, author)?;
            metadata.push_str("</dc:creator></cp:coreProperties>");
            part_type(
                &mut types,
                "docProps/core.xml",
                "application/vnd.openxmlformats-package.core-properties+xml",
            );
            write("docProps/core.xml", &metadata)?;
        }
        types.push_str("</Types>");
        write("[Content_Types].xml", &types)?;
        let mut root = relationships();
        relation(&mut root, 1, "officeDocument", "ppt/presentation.xml");
        if publication.is_some() {
            let _ = write!(
                root,
                r#"<Relationship Id="rId2" Type="{PACKAGE_RELS}/metadata/core-properties" Target="docProps/core.xml"/>"#
            );
        }
        root.push_str("</Relationships>");
        write("_rels/.rels", &root)?;
        let image_options = options.compression_method(CompressionMethod::Stored);
        for (index, image) in media.iter().enumerate() {
            zip.start_file(format!("ppt/media/image{}.png", index + 1), image_options)
                .map_err(zip_error)?;
            zip.write_all(image)
                .map_err(|err| format!("cannot write PPTX picture: {err}"))?;
        }
        Ok(zip.finish().map_err(zip_error)?.into_inner().bytes)
    }
}

fn zip_error(error: zip::result::ZipError) -> String {
    format!("cannot write PPTX ZIP: {error}")
}

fn relationships() -> String {
    format!("{XML}<Relationships xmlns=\"{PACKAGE_RELS}\">")
}

fn relation(xml: &mut String, id: usize, relationship: &str, path: &str) {
    let _ = write!(
        xml,
        "<Relationship Id=\"rId{id}\" Type=\"{RELATIONS}/{relationship}\" Target=\"{path}\"/>"
    );
}

fn open_xml(root: &str, attributes: &str) -> String {
    format!(
        "{XML}<p:{root} xmlns:a=\"{DRAWING}\" xmlns:r=\"{RELATIONS}\" xmlns:p=\"{PRESENTATION}\"{attributes}>"
    )
}

fn content_types(notes: bool, images: bool, base_master: bool) -> String {
    let mut types = format!(
        "{XML}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/>"
    );
    if images {
        types.push_str(r#"<Default Extension="png" ContentType="image/png"/>"#);
    }
    part_type(
        &mut types,
        "ppt/presentation.xml",
        &format!("{CONTENT}.presentation.main+xml"),
    );
    if base_master {
        part_type(
            &mut types,
            "ppt/slideMasters/slideMaster1.xml",
            &format!("{CONTENT}.slideMaster+xml"),
        );
    }
    if base_master || notes {
        part_type(
            &mut types,
            "ppt/theme/theme1.xml",
            "application/vnd.openxmlformats-officedocument.theme+xml",
        );
    }
    if notes {
        part_type(
            &mut types,
            "ppt/notesMasters/notesMaster1.xml",
            &format!("{CONTENT}.notesMaster+xml"),
        );
    }
    types
}

fn part_type(xml: &mut String, name: &str, mime: &str) {
    let _ = write!(
        xml,
        "<Override PartName=\"/{name}\" ContentType=\"{mime}\"/>"
    );
}

#[cfg(test)]
mod tests {
    use std::{
        collections::BTreeMap,
        io::{Cursor, Read},
    };

    use serde_json::json;

    use super::*;

    fn parts(data: &[u8]) -> BTreeMap<String, String> {
        let mut archive = zip::ZipArchive::new(Cursor::new(data)).unwrap();
        let mut parts = BTreeMap::new();
        for index in 0..archive.len() {
            let mut part = archive.by_index(index).unwrap();
            let key = part.name().unwrap().into_owned();
            let mut xml = String::new();
            part.read_to_string(&mut xml).unwrap();
            roxmltree::Document::parse(&xml).unwrap();
            assert!(parts.insert(key, xml).is_none());
        }
        parts
    }

    #[test]
    fn exports_valid_relationships_and_editable_native_layout_placeholders() {
        let mut doc = Document::new_docs().unwrap();
        doc.edit(&[json!({"op":"set_slide_theme","theme":"citrus"})])
            .unwrap();
        for (index, layout) in [
            "title",
            "content",
            "section",
            "two-column",
            "title-only",
            "blank",
        ]
        .into_iter()
        .enumerate()
        {
            doc.edit(&[
                json!({"op":"add_slide","id":format!("private-slide-{index}"),"layout":layout,
                "title":"  Title <&> 🚲","body":"Body\nNext line","notes":"Speaker\nnotes",
                "secondary":"Column two","hidden":index==1}),
            ])
            .unwrap();
        }
        let encoded = doc.export_pptx(false).unwrap();
        assert_eq!(encoded, doc.export_pptx(false).unwrap());
        let full = parts(&encoded);
        assert_eq!(
            full.keys()
                .filter(|path| path.starts_with("ppt/slideLayouts/slideLayout"))
                .count(),
            6
        );
        let pres = &full["ppt/presentation.xml"];
        assert!(pres.contains("cx=\"12192000\" cy=\"6858000\""));
        assert!(full["ppt/theme/theme1.xml"].contains("F1F5A9"));
        for (index, kinds) in [
            &["ctrTitle", "subTitle"][..],
            &["title", "body"],
            &["title", "body"],
            &["title", "body", "body"],
            &["title"],
            &[],
        ]
        .into_iter()
        .enumerate()
        {
            let slide = &full[&format!("ppt/slides/slide{}.xml", index + 1)];
            let xml = roxmltree::Document::parse(slide).unwrap();
            assert_eq!(
                xml.root_element().attribute("show"),
                (index == 1).then_some("0")
            );
            let present: Vec<_> = xml
                .descendants()
                .filter(|node| node.has_tag_name((PRESENTATION, "ph")))
                .map(|node| node.attribute("type").unwrap())
                .collect();
            assert_eq!(present, kinds);
            assert_eq!(slide.contains("Column two"), index == 3);
            assert_eq!(slide.contains("Next line"), index < 4);
            assert!(!slide.contains("private-slide"));
            assert!(!slide.contains("Speaker"));
        }
        assert!(full["ppt/notesSlides/notesSlide2.xml"].contains("Speaker"));
        let notes = roxmltree::Document::parse(&full["ppt/notesSlides/notesSlide2.xml"]).unwrap();
        let paragraphs: Vec<_> = notes
            .descendants()
            .filter(|node| node.has_tag_name((DRAWING, "p")))
            .collect();
        assert_eq!(paragraphs.len(), 3);
        assert!(
            paragraphs[1]
                .descendants()
                .any(|node| node.text() == Some("Speaker"))
        );
        assert!(
            paragraphs[2]
                .descendants()
                .any(|node| node.text() == Some("notes"))
        );

        for (file, xml) in &full {
            if !file.ends_with(".rels") {
                continue;
            }
            let dir = file
                .split("/_rels/")
                .next()
                .filter(|_| file.contains("/_rels/"))
                .unwrap_or("");
            let rels = roxmltree::Document::parse(xml).unwrap();
            for relationship in rels
                .root_element()
                .children()
                .filter(roxmltree::Node::is_element)
            {
                let mut path: Vec<_> = dir.split('/').filter(|part| !part.is_empty()).collect();
                for part in relationship.attribute("Target").unwrap().split('/') {
                    if part == ".." {
                        path.pop().unwrap();
                    } else {
                        path.push(part);
                    }
                }
                assert!(
                    full.contains_key(&path.join("/")),
                    "dangling {file}: {path:?}"
                );
            }
        }

        let visible = parts(&doc.export_pptx(true).unwrap());
        assert_eq!(
            visible
                .keys()
                .filter(|path| path.starts_with("ppt/slides/slide"))
                .count(),
            5
        );
        assert!(!visible.keys().any(|path| path.starts_with("ppt/notes")));
        assert!(!visible["ppt/presentation.xml"].contains("notesMasterIdLst"));
        assert!(visible.values().all(|part| !part.contains("Speaker")));
    }

    #[test]
    fn rejects_empty_filtered_decks_and_pathological_xml_expansion() {
        let mut doc = Document::new_docs().unwrap();
        assert!(doc.export_pptx(false).is_err());
        doc.edit(&[json!({"op":"add_slide","id":"hidden","hidden":true})])
            .unwrap();
        assert!(doc.export_pptx(true).is_err());
        let dense = "&\n".repeat(32 * 1024);
        doc.edit(
            &[json!({"op":"set_slide","id":"hidden","layout":"two-column",
            "body":dense,"secondary":dense})],
        )
        .unwrap();
        assert!(
            doc.export_pptx(false)
                .unwrap_err()
                .contains("per-part limit")
        );
    }
}
