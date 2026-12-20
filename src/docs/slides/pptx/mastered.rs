use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    io::Write as _,
};

use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use super::{
    CONTENT, HEIGHT, LAYOUTS, MAX_XML_BYTES, NOTES_HEIGHT, NOTES_WIDTH, PPTX_MAX_BYTES, Palette,
    PowerPointFormat, WIDTH, art, content_types, master, open_xml, part_type, relation,
    relationships, zip_error,
};
use crate::{
    bounded_output::LimitedOutput,
    docs::slides::{
        Deck, Slide,
        masters::{Align, Font, Kind, MAX_MASTERS, Patch, Slot, Vertical},
    },
};

pub(super) fn encode(
    deck: &Deck,
    slides: &[&Slide],
    notes: bool,
    format: PowerPointFormat,
) -> Result<Vec<u8>, String> {
    deck.validate()?;
    let mut archive =
        ZipWriter::new_stream(LimitedOutput::new(PPTX_MAX_BYTES as u64, "PowerPoint"));
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default());
    let mut left = MAX_XML_BYTES;
    let mut write = |name: &str, xml: &str| -> Result<(), String> {
        left = left
            .checked_sub(xml.len())
            .ok_or("PowerPoint exceeds the expanded XML budget")?;
        archive.start_file(name, options).map_err(zip_error)?;
        archive
            .write_all(xml.as_bytes())
            .map_err(|error| format!("cannot write PowerPoint part: {error}"))
    };
    let base_master =
        deck.masters.masters.is_empty() || slides.iter().any(|slide| slide.custom.is_none());
    if base_master && deck.masters.masters.len() == MAX_MASTERS {
        return Err("editable PowerPoint allows at most 16 masters, including the master for built-in slides".into());
    }
    let mut types = content_types(notes, false, base_master)
        .replace(&PowerPointFormat::Presentation.mime(), &format.mime());
    let base = Palette::from(deck.theme);
    if base_master || notes {
        write("ppt/theme/theme1.xml", &master::theme(&base))?;
    }
    if base_master {
        write(
            "ppt/slideMasters/slideMaster1.xml",
            &master::slide_master(&base),
        )?;
        let mut base_rels = relationships();
        relation(&mut base_rels, 1, "theme", "../theme/theme1.xml");
        for layout in LAYOUTS {
            let number = layout.pptx_index();
            let path = format!("ppt/slideLayouts/slideLayout{number}.xml");
            part_type(&mut types, &path, &format!("{CONTENT}.slideLayout+xml"));
            let mut xml = art::layout(layout, &base)?;
            super::footer::add_layout(&mut xml, deck)?;
            write(&path, &xml)?;
            relation(
                &mut base_rels,
                number + 1,
                "slideLayout",
                &format!("../slideLayouts/slideLayout{number}.xml"),
            );
            write(
                &format!("ppt/slideLayouts/_rels/slideLayout{number}.xml.rels"),
                &layout_relationships(1),
            )?;
        }
        base_rels.push_str("</Relationships>");
        write("ppt/slideMasters/_rels/slideMaster1.xml.rels", &base_rels)?;
    }

    let mut media = super::media::Parts::default();
    let mut presentation = open_xml("presentation", "");
    let mut main_rels = relationships();
    presentation.push_str("<p:sldMasterIdLst>");
    if base_master {
        master_relation(&mut presentation, &mut main_rels, 1);
    }
    let mut layout_parts = BTreeMap::new();
    let masters: Vec<_> = deck.masters.masters.iter().collect();
    let mut next_layout = LAYOUTS.len() + 1;
    for (index, (master_key, item)) in masters.iter().enumerate() {
        let number = index + 2;
        let layouts = deck
            .masters
            .layouts
            .iter()
            .filter(|(_, layout)| layout.master == **master_key)
            .collect::<Vec<_>>();
        if layouts.is_empty() {
            return Err(format!(
                "editable PowerPoint export requires a layout for master {master_key:?}"
            ));
        }
        let mut holder = BTreeSet::new();
        holder.extend(item.slots.keys().map(String::as_str));
        for (_, layout) in &layouts {
            holder.extend(layout.slots.keys().map(String::as_str));
        }
        let slot_indices = holder
            .into_iter()
            .enumerate()
            .map(|(index, id)| (id, index + 1))
            .collect::<BTreeMap<_, _>>();
        let path = format!("ppt/slideMasters/slideMaster{number}.xml");
        part_type(&mut types, &path, &format!("{CONTENT}.slideMaster+xml"));
        let theme_path = format!("ppt/theme/theme{number}.xml");
        part_type(
            &mut types,
            &theme_path,
            "application/vnd.openxmlformats-officedocument.theme+xml",
        );
        let theme = item
            .theme
            .as_ref()
            .and_then(|id| deck.masters.themes.get(id));
        let mut theme_name = String::new();
        art::escape(
            &mut theme_name,
            theme.map_or(base.name, |theme| theme.name.as_str()),
        )?;
        let theme_file = master::theme_values(
            &theme_name,
            theme.map_or(base.ink, |theme| rgb(&theme.ink)),
            theme.map_or(base.background, |theme| rgb(&theme.background)),
            theme.map_or(base.accent, |theme| rgb(&theme.accent)),
        );
        write(&theme_path, &theme_file)?;
        master_relation(&mut presentation, &mut main_rels, number);
        let mut xml = open_xml("sldMaster", "");
        open_common(&mut xml, &item.name, Some("background"))?;
        for (key, slot) in &item.slots {
            write_placeholder(
                &mut xml,
                key,
                slot_indices[key.as_str()],
                slot.kind,
                "",
                &full(slot),
                &[],
            )?;
        }
        xml.push_str("</p:spTree></p:cSld>");
        xml.push_str(art::COLOR_MAP);
        xml.push_str("<p:sldLayoutIdLst>");
        let mut rels = relationships();
        relation(
            &mut rels,
            1,
            "theme",
            &format!("../theme/theme{number}.xml"),
        );
        for (offset, (key, layout)) in layouts.into_iter().enumerate() {
            let layout_number = next_layout;
            next_layout += 1;
            let relationship = offset + 2;
            let _ = write!(
                xml,
                "<p:sldLayoutId id=\"{}\" r:id=\"rId{relationship}\"/>",
                2_147_483_648usize + layout_number
            );
            relation(
                &mut rels,
                relationship,
                "slideLayout",
                &format!("../slideLayouts/slideLayout{layout_number}.xml"),
            );
            let path = format!("ppt/slideLayouts/slideLayout{layout_number}.xml");
            part_type(&mut types, &path, &format!("{CONTENT}.slideLayout+xml"));
            let (_, slots) = deck.masters.layout_slots(layout)?;
            let kind = if layout.title_slide { "title" } else { "cust" };
            let mut layout_xml = open_xml("sldLayout", &format!(r#" type="{kind}" preserve="1""#));
            open_common(&mut layout_xml, &layout.name, layout.background.as_deref())?;
            for (key, slot) in slots {
                let empty = Patch::default();
                let patch = layout.slots.get(&key).unwrap_or(&empty);
                write_placeholder(
                    &mut layout_xml,
                    &key,
                    slot_indices[key.as_str()],
                    slot.kind,
                    "",
                    patch,
                    &[],
                )?;
            }
            layout_xml.push_str("</p:spTree></p:cSld>");
            layout_xml.push_str(art::COLOR_OVERRIDE);
            layout_xml.push_str("</p:sldLayout>");
            super::footer::add_layout(&mut layout_xml, deck)?;
            write(&path, &layout_xml)?;
            write(
                &format!("ppt/slideLayouts/_rels/slideLayout{layout_number}.xml.rels"),
                &layout_relationships(number),
            )?;
            layout_parts.insert(key.as_str(), (layout_number, slot_indices.clone()));
        }
        xml.push_str("</p:sldLayoutIdLst><p:txStyles><p:titleStyle/><p:bodyStyle/><p:otherStyle/></p:txStyles></p:sldMaster>");
        rels.push_str("</Relationships>");
        write(&path, &xml)?;
        write(
            &format!("ppt/slideMasters/_rels/slideMaster{number}.xml.rels"),
            &rels,
        )?;
    }
    presentation.push_str("</p:sldMasterIdLst>");
    let note_relationship = masters.len() + 2;
    if notes {
        let _ = write!(
            presentation,
            "<p:notesMasterIdLst><p:notesMasterId r:id=\"rId{note_relationship}\"/></p:notesMasterIdLst>"
        );
        relation(
            &mut main_rels,
            note_relationship,
            "notesMaster",
            "notesMasters/notesMaster1.xml",
        );
        write(
            "ppt/notesMasters/notesMaster1.xml",
            &master::notes_master()?,
        )?;
        let mut rels = relationships();
        relation(&mut rels, 1, "theme", "../theme/theme1.xml");
        rels.push_str("</Relationships>");
        write("ppt/notesMasters/_rels/notesMaster1.xml.rels", &rels)?;
    }
    presentation.push_str("<p:sldIdLst>");
    let slide_numbers = slides
        .iter()
        .enumerate()
        .map(|(index, slide)| (slide.id.as_str(), index + 1))
        .collect::<BTreeMap<_, _>>();
    for (index, slide) in slides.iter().enumerate() {
        let slide_number = index + 1;
        let relationship = note_relationship + slide_number;
        let slide_id = index + 256;
        let _ = write!(
            presentation,
            "<p:sldId id=\"{slide_id}\" r:id=\"rId{relationship}\"/>"
        );
        relation(
            &mut main_rels,
            relationship,
            "slide",
            &format!("slides/slide{slide_number}.xml"),
        );
        let (layout_number, mut body, background) = if let Some(local) = &slide.custom {
            let (number, indices) = &layout_parts[local.layout.as_str()];
            let mut xml = open_xml("sld", if slide.hidden { r#" show="0""# } else { "" });
            open_common(&mut xml, "", local.background.as_deref())?;
            let resolved = deck
                .masters
                .resolve(deck, slide)?
                .ok_or("missing custom slide configuration")?;
            for (key, item) in resolved.slots {
                let empty = Patch::default();
                let patch = local.slots.get(&key).unwrap_or(&empty);
                write_placeholder(
                    &mut xml,
                    &key,
                    indices[key.as_str()],
                    item.slot.kind,
                    item.text,
                    patch,
                    &slide.links,
                )?;
            }
            xml.push_str("</p:spTree></p:cSld>");
            xml.push_str(art::COLOR_OVERRIDE);
            xml.push_str("</p:sld>");
            (*number, xml, resolved.background)
        } else {
            let artwork = crate::docs::slides::artwork::Artwork::new(slide.layout, &base);
            (
                slide.layout.pptx_index(),
                art::slide(slide, &base)?,
                artwork.background.into(),
            )
        };
        super::footer::add_slide(&mut body, deck, slide, slide_number, &background)?;
        let path = format!("ppt/slides/slide{slide_number}.xml");
        part_type(&mut types, &path, &format!("{CONTENT}.slide+xml"));
        let mut rels = relationships();
        relation(
            &mut rels,
            1,
            "slideLayout",
            &format!("../slideLayouts/slideLayout{layout_number}.xml"),
        );
        if !slide.objects.is_empty() {
            media.add(slide, &mut body, &mut rels, &mut types, &mut write)?;
        }
        if !slide.clips.is_empty() {
            media.add_clips(slide, &mut body, &mut rels, &mut types)?;
        }
        super::playback::write_slide(&mut body, slide)?;
        write(&path, &body)?;
        if notes && !slide.notes.is_empty() {
            relation(
                &mut rels,
                2,
                "notesSlide",
                &format!("../notesSlides/notesSlide{slide_number}.xml"),
            );
            let path = format!("ppt/notesSlides/notesSlide{slide_number}.xml");
            part_type(&mut types, &path, &format!("{CONTENT}.notesSlide+xml"));
            write(&path, &master::notes_slide(&slide.notes)?)?;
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
                &format!("../slides/slide{slide_number}.xml"),
            );
            note_rels.push_str("</Relationships>");
            write(
                &format!("ppt/notesSlides/_rels/notesSlide{slide_number}.xml.rels"),
                &note_rels,
            )?;
        }
        super::links::relationships(&mut rels, &slide.links, &slide_numbers)?;
        rels.push_str("</Relationships>");
        write(
            &format!("ppt/slides/_rels/slide{slide_number}.xml.rels"),
            &rels,
        )?;
    }
    let _ = write!(
        presentation,
        "</p:sldIdLst><p:sldSz cx=\"{WIDTH}\" cy=\"{HEIGHT}\"/><p:notesSz cx=\"{NOTES_WIDTH}\" cy=\"{NOTES_HEIGHT}\"/>"
    );
    super::footer::metadata(&mut presentation, &deck.footer)?;
    presentation.push_str("</p:presentation>");
    if media.tables {
        super::table::write_styles(&mut main_rels, &mut types, &mut write)?;
    }
    main_rels.push_str("</Relationships>");
    types.push_str("</Types>");
    write("ppt/presentation.xml", &presentation)?;
    write("ppt/_rels/presentation.xml.rels", &main_rels)?;
    write("[Content_Types].xml", &types)?;
    let mut root = relationships();
    relation(&mut root, 1, "officeDocument", "ppt/presentation.xml");
    root.push_str("</Relationships>");
    write("_rels/.rels", &root)?;
    media.finish(&mut archive, options)?;
    Ok(archive.finish().map_err(zip_error)?.into_inner().bytes)
}

fn master_relation(main: &mut String, rels: &mut String, id: usize) {
    let _ = write!(
        main,
        "<p:sldMasterId id=\"{}\" r:id=\"rId{id}\"/>",
        2_147_483_648usize + id
    );
    relation(
        rels,
        id,
        "slideMaster",
        &format!("slideMasters/slideMaster{id}.xml"),
    );
}

fn layout_relationships(master: usize) -> String {
    let mut xml = relationships();
    relation(
        &mut xml,
        1,
        "slideMaster",
        &format!("../slideMasters/slideMaster{master}.xml"),
    );
    xml.push_str("</Relationships>");
    xml
}

fn open_common(xml: &mut String, name: &str, background: Option<&str>) -> Result<(), String> {
    xml.push_str("<p:cSld name=\"");
    art::escape(xml, name)?;
    xml.push_str("\">");
    if let Some(color) = background {
        xml.push_str("<p:bg><p:bgPr>");
        paint(xml, color);
        xml.push_str("<a:effectLst/></p:bgPr></p:bg>");
    }
    art::start_tree(xml);
    Ok(())
}

fn paint(xml: &mut String, color: &str) {
    let paint = match color {
        "ink" => Some("tx1"),
        "accent" => Some("accent1"),
        "background" => Some("bg1"),
        _ => None,
    };
    if let Some(role) = paint {
        let _ = write!(
            xml,
            "<a:solidFill><a:schemeClr val=\"{role}\"/></a:solidFill>"
        );
    } else {
        let _ = write!(
            xml,
            "<a:solidFill><a:srgbClr val=\"{}\"/></a:solidFill>",
            rgb(color)
        );
    }
}

fn rgb(color: &str) -> &str {
    color.trim_start_matches('#')
}

fn full(slot: &Slot) -> Patch {
    Patch {
        kind: Some(slot.kind),
        bounds: Some(slot.bounds),
        font: Some(slot.font),
        size: Some(slot.size),
        color: Some(slot.color.clone()),
        align: Some(slot.align),
        vertical: Some(slot.vertical),
        visible: Some(slot.visible),
    }
}

fn write_placeholder(
    xml: &mut String,
    name: &str,
    index: usize,
    kind: Kind,
    value: &str,
    patch: &Patch,
    links: &[crate::docs::slides::links::Link],
) -> Result<(), String> {
    let kind = match kind {
        Kind::Title => "title",
        Kind::Body => "body",
        Kind::Text => "obj",
    };
    let hidden = if patch.visible == Some(false) {
        r#" hidden="1""#
    } else {
        ""
    };
    let _ = write!(xml, "<p:sp><p:nvSpPr><p:cNvPr id=\"{}\" name=\"", index + 1);
    art::escape(xml, &format!("LirisSlot:{name}"))?;
    let _ = write!(
        xml,
        "\"{hidden}/><p:cNvSpPr/><p:nvPr><p:ph type=\"{kind}\" idx=\"{index}\"/></p:nvPr></p:nvSpPr><p:spPr>"
    );
    if let Some([x, y, w, h]) = patch.bounds {
        let emu = |point: f32| (f64::from(point) * 12_700.0).round() as u32;
        let _ = write!(
            xml,
            "<a:xfrm><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/></a:xfrm>",
            emu(x),
            emu(y),
            emu(w),
            emu(h)
        );
    }
    xml.push_str("</p:spPr><p:txBody><a:bodyPr");
    if let Some(vertical) = patch.vertical {
        let vertical = match vertical {
            Vertical::Top => "t",
            Vertical::Middle => "ctr",
            Vertical::Bottom => "b",
        };
        let _ = write!(
            xml,
            " anchor=\"{vertical}\" lIns=\"0\" tIns=\"0\" rIns=\"0\" bIns=\"0\""
        );
    }
    xml.push_str("/><a:lstStyle>");
    if patch.align.is_some()
        || patch.size.is_some()
        || patch.color.is_some()
        || patch.font.is_some()
    {
        xml.push_str("<a:lvl1pPr");
        if let Some(align) = patch.align {
            let align = match align {
                Align::Left => "l",
                Align::Center => "ctr",
                Align::Right => "r",
            };
            let _ = write!(xml, " algn=\"{align}\"");
        }
        xml.push_str("><a:lnSpc><a:spcPct val=\"120000\"/></a:lnSpc><a:defRPr");
        if let Some(size) = patch.size {
            let _ = write!(xml, " sz=\"{}\"", (size * 100.0).round() as u32);
        }
        if let Some(font) = patch.font {
            let _ = write!(xml, " b=\"{}\"", u8::from(font == Font::Serif));
        }
        xml.push('>');
        if let Some(color) = &patch.color {
            paint(xml, color);
        }
        if let Some(font) = patch.font {
            let _ = write!(
                xml,
                "<a:latin typeface=\"{}\"/>",
                if font == Font::Serif {
                    "DejaVu Serif"
                } else {
                    "DejaVu Sans"
                }
            );
        }
        xml.push_str("</a:defRPr></a:lvl1pPr>");
    }
    xml.push_str("</a:lstStyle>");
    super::links::paragraphs(xml, value, name, links)?;
    xml.push_str("</p:txBody></p:sp>");
    Ok(())
}
