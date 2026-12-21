use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    io,
    sync::Arc,
};

use kurbo::{Affine, Point};

use crate::docs::slides::pdf::search::Search;

use super::{
    MAX_EXPORT_BYTES, Pdf, PdfAnnotation, PdfBox, PdfKind, Source, annotations as markup, display,
    ocr::Layer,
    pages::{self, Page},
    parse::{self, Value},
    placed_text,
};

pub(super) fn write(pdf: &Pdf, source: &Source) -> Result<Vec<u8>, String> {
    write_numbered(pdf, source, &[])
}

pub(super) fn write_numbered(
    pdf: &Pdf,
    source: &Source,
    labels: &[String],
) -> Result<Vec<u8>, String> {
    write_document(pdf, source, labels, None)
}

struct Extraction<'a> {
    resources: &'a BTreeMap<usize, Arc<Value>>,
    excluded_streams: &'a BTreeSet<usize>,
}

pub(super) fn write_extracted(
    pdf: &Pdf,
    source: &Source,
    resources: &BTreeMap<usize, Arc<Value>>,
    excluded_streams: &BTreeSet<usize>,
) -> Result<Vec<u8>, String> {
    write_document(
        pdf,
        source,
        &[],
        Some(Extraction {
            resources,
            excluded_streams,
        }),
    )
}

fn write_document(
    pdf: &Pdf,
    source: &Source,
    labels: &[String],
    extraction: Option<Extraction<'_>>,
) -> Result<Vec<u8>, String> {
    if !labels.is_empty() && (labels.len() != pdf.pages.len() || !pdf.redactions.is_empty()) {
        return Err("Bates labels must cover exactly the retained, unredacted pages".into());
    }
    let bookmarks = pdf.outline(source)?.collect::<Vec<_>>();
    let mut output =
        crate::pdf_file::File::new(MAX_EXPORT_BYTES, "editable PDF").map_err(failure)?;
    let last = *source
        .file
        .objects
        .last_key_value()
        .ok_or("empty PDF object table")?
        .0;
    for _ in 0..last {
        output.reserve();
    }
    let page_tree = output.reserve();
    let page_objects: BTreeMap<_, _> = pdf
        .pages
        .iter()
        .map(|page| {
            let output_id = if page.backing.is_some() {
                output.reserve()
            } else {
                page.id
            };
            (page.id, output_id)
        })
        .collect();
    let courier_font = if labels.is_empty() && pdf.placed_text.is_empty() {
        None
    } else {
        let id = output.reserve();
        output
            .object(
                id,
                "<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>",
            )
            .map_err(failure)?;
        Some(id)
    };
    let bates_font = courier_font.filter(|_| !labels.is_empty());
    let catalog = source.file.root;
    let mut objects = BTreeMap::new();
    let mut required = BTreeSet::new();
    let page_ids = source
        .pages
        .iter()
        .map(|page| page.object)
        .collect::<BTreeSet<_>>();
    let forms = super::form::write(pdf, source, &mut output, &page_objects)?;
    let mut annotations = forms.widgets;

    let annotation_objects = pdf
        .annotations
        .iter()
        .map(|item| (item.id.as_str(), output.reserve()))
        .collect::<BTreeMap<_, _>>();
    for item in &pdf.annotations {
        let page = pdf.original_page(source, item.page)?;
        let id = annotation_objects[item.id.as_str()];
        let appearance = output.reserve();
        let preserved = markup::anchored(item, &page);
        let parent = preserved.and_then(|markup| markup.reply_to.as_deref()).map(|parent| {
            let parent = markup::linked_parent(&pdf.annotations,&page,parent)
                .ok_or("Imported PDF annotation reply has no matching parent. Remove the reply before exporting.")?;
            Ok::<_,String>(annotation_objects[parent.id.as_str()])
        }).transpose()?;
        write_annotation(
            &mut output,
            item,
            page.crop,
            AnnotationObjects {
                id,
                appearance,
                page: page_objects[&item.page],
                parent,
            },
            preserved,
        )
        .map_err(failure)?;
        annotations.entry(item.page).or_default().push(id);
    }

    let mut kids = String::new();
    let mut search = Search::default();
    let mut save_graphics = None;
    for (position, item) in pdf.pages.iter().enumerate() {
        let page = item.artwork(source)?;
        let placed = pdf.placed_on(item.id);
        for id in &page.contents {
            retain(*id, source, &page_ids, &mut required)?;
        }
        let base_resources = extraction
            .as_ref()
            .and_then(|selected| selected.resources.get(&item.id))
            .unwrap_or(&page.resources);
        for data in std::iter::once(base_resources.as_ref()).chain(page.extras.values()) {
            if extraction.is_some() {
                check_extracted_graphics(data)?;
            }
            references(data, source, &page_ids, &mut required)?;
        }
        let overlay = pdf
            .ocr
            .get(&item.id)
            .filter(|layer| !layer.words.is_empty())
            .map(|layer| {
                ocr_content(
                    source,
                    &page,
                    base_resources,
                    layer,
                    &mut output,
                    &mut search,
                )
            })
            .transpose()?;
        let mut contents = page.contents.clone();
        let has_ocr = overlay.is_some();
        if has_ocr || bates_font.is_some() || !placed.is_empty() {
            let prefix = if let Some(id) = save_graphics {
                id
            } else {
                let id = output.reserve();
                output.stream(id, b"q").map_err(failure)?;
                save_graphics = Some(id);
                id
            };
            contents.insert(0, prefix);
        }
        let mut resources = overlay.map(|(stream, resources)| {
            contents.push(stream);
            resources
        });
        if let Some(font) = courier_font.filter(|_| !placed.is_empty()) {
            super::text::check_overlay_state(&source.file, &page)?;
            let base = resources.as_ref().unwrap_or(base_resources.as_ref());
            let (with_font, name) = overlay_resources(source, base, font, "LirisText")?;
            let stream = output.reserve();
            let data = placed_text::paint(&placed, &name, !has_ocr)?;
            output.stream(stream, data.as_bytes()).map_err(failure)?;
            contents.push(stream);
            resources = Some(with_font);
        }
        if let Some(font) = bates_font {
            let base = resources.as_ref().unwrap_or(base_resources.as_ref());
            let (with_font, name) = overlay_resources(source, base, font, "LirisBates")?;
            let stamp = super::bates::paint(
                &page,
                item.rotation,
                &labels[position],
                &name,
                !has_ocr && placed.is_empty(),
            );
            let stream = output.reserve();
            output.stream(stream, stamp.as_bytes()).map_err(failure)?;
            contents.push(stream);
            resources = Some(with_font);
        }
        let page_object = format_page(
            &page,
            resources.as_ref().unwrap_or(base_resources.as_ref()),
            &contents,
            page_tree,
            item.rotation,
            annotations.get(&item.id).map_or(&[][..], Vec::as_slice),
        );
        let output_id = page_objects[&item.id];
        if item.backing.is_some() {
            output.object(output_id, page_object).map_err(failure)?;
        } else {
            objects.insert(output_id, page_object);
        }
        write!(kids, "{output_id} 0 R ").unwrap();
    }

    let form = forms
        .form
        .map_or_else(String::new, |id| format!(" /AcroForm {id} 0 R"));
    let outline = super::bookmarks::write(&bookmarks, &page_objects, &mut output)
        .map_err(failure)?
        .map_or_else(String::new, |id| format!(" /Outlines {id} 0 R"));
    let catalog_object = format!("<< /Type /Catalog /Pages {page_tree} 0 R{form}{outline} >>");
    objects.insert(catalog, catalog_object);
    output
        .object(
            page_tree,
            format!(
                "<< /Type /Pages /Count {} /Kids [{kids}] >>",
                pdf.pages.len()
            ),
        )
        .map_err(failure)?;

    if let Some(extraction) = extraction {
        for id in &required {
            if extraction.excluded_streams.contains(id) {
                return Err(
                    "A retained PDF resource refers to an omitted page content stream".into(),
                );
            }
            check_extracted_graphics(&source.file.object(*id)?.value)?;
        }
    }

    for id in 1..=last {
        if let Some(object) = objects.get(&id) {
            output.object(id, object).map_err(failure)?;
        } else if required.contains(&id) {
            let object = source.file.object(id)?;
            output
                .raw_object(id, &source.file.bytes[object.body.clone()])
                .map_err(failure)?;
        } else {
            output.object(id, "null").map_err(failure)?;
        }
    }
    search.finish(&mut output).map_err(failure)?;
    if pdf.pages.iter().any(|page| page.backing.is_some())
        && output.object_count() > parse::MAX_OBJECTS
    {
        return Err("PDF export with inserted pages exceeds the supported object count".into());
    }
    output.finish(catalog).map_err(failure)
}

fn ocr_content(
    source: &Source,
    page: &Page,
    base_resources: &Value,
    layer: &Layer,
    output: &mut crate::pdf_file::File,
    search: &mut Search,
) -> Result<(usize, Value), String> {
    let mut used = BTreeSet::new();
    let mut data = b"Q q\n".to_vec();
    let matrix = display(page.crop, layer.rotation);
    let inverse = Affine::new(matrix).inverse();
    let [a, b, c, d, _, _] = inverse.as_coeffs();
    for (index, word) in layer.words.iter().enumerate() {
        let box_in_display = word.bounds.transformed(matrix);
        let [x, _, _, bottom] = box_in_display.0;
        let size = box_in_display.height();
        let point = inverse * Point::new(x, bottom - 0.2 * size);
        let (x, y) = (page.crop.0[0] + point.x, page.crop.0[3] - point.y);
        let sx = box_in_display.width() / (word.text.chars().count() as f64 * 0.6 * size);
        // Some readers concatenate touching text runs without inferring spaces.
        let text = if layer
            .words
            .get(index + 1)
            .is_some_and(|next| next.line == word.line)
        {
            std::borrow::Cow::Owned(format!("{} ", word.text))
        } else {
            std::borrow::Cow::Borrowed(word.text.as_str())
        };
        search
            .run(
                output,
                &mut data,
                &mut used,
                &text,
                format_args!(
                    "{:.7} {:.7} {:.0} {:.0} {x:.5} {y:.5}",
                    a * sx,
                    -b * sx,
                    -c,
                    d
                ),
                size,
            )
            .map_err(failure)?;
    }
    data.extend_from_slice(b"Q");
    let id = output.reserve();
    output.stream(id, &data).map_err(failure)?;
    let mut resources = base_resources
        .dict()
        .ok_or("invalid PDF resources")?
        .clone();
    let mut fonts = resources
        .get(b"Font".as_slice())
        .map(|item| {
            source
                .file
                .resolve(item)?
                .dict()
                .cloned()
                .ok_or_else(|| "invalid PDF font resources".to_owned())
        })
        .transpose()?
        .unwrap_or_default();
    for font in used {
        if fonts
            .insert(format!("F{font}").into_bytes(), Value::Ref(font))
            .is_some()
        {
            return Err("PDF OCR font name collides with a source resource".into());
        }
    }
    resources.insert(b"Font".to_vec(), Value::Dict(fonts));
    Ok((id, Value::Dict(resources)))
}

fn overlay_resources(
    source: &Source,
    base: &Value,
    font: usize,
    prefix: &str,
) -> Result<(Value, String), String> {
    let mut resources = base.dict().ok_or("invalid PDF resources")?.clone();
    let mut fonts = resources
        .get(b"Font".as_slice())
        .map(|fonts| {
            source
                .file
                .resolve(fonts)?
                .dict()
                .cloned()
                .ok_or_else(|| "invalid PDF font resources".to_owned())
        })
        .transpose()?
        .unwrap_or_default();
    let name = (1..)
        .map(|index| format!("{prefix}{index}"))
        .find(|name| !fonts.contains_key(name.as_bytes()))
        .expect("bounded PDF font resources");
    fonts.insert(name.as_bytes().to_vec(), Value::Ref(font));
    resources.insert(b"Font".to_vec(), Value::Dict(fonts));
    Ok((Value::Dict(resources), name))
}

fn check_extracted_graphics(item: &Value) -> Result<(), String> {
    match item {
        Value::Array(items) => {
            for item in items {
                check_extracted_graphics(item)?;
            }
        }
        Value::Dict(dict) => {
            if matches!(
                parse::get(dict, b"Subtype").and_then(Value::name),
                Some(b"Form" | b"Type3")
            ) || parse::get(dict, b"PatternType").and_then(Value::integer) == Some(1)
                || dict.contains_key(b"Resources".as_slice())
            {
                return Err("A retained PDF resource contains nested graphics outside the extraction subset".into());
            }
            for item in dict.values() {
                check_extracted_graphics(item)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn failure(error: io::Error) -> String {
    format!("could not write editable PDF: {error}")
}

fn references(
    item: &Value,
    source: &Source,
    pages: &BTreeSet<usize>,
    required: &mut BTreeSet<usize>,
) -> Result<(), String> {
    let mut pending = vec![item];
    visit(&mut pending, source, pages, required)
}

fn retain(
    id: usize,
    source: &Source,
    pages: &BTreeSet<usize>,
    required: &mut BTreeSet<usize>,
) -> Result<(), String> {
    references(&Value::Ref(id), source, pages, required)
}

fn visit<'a>(
    pending: &mut Vec<&'a Value>,
    source: &'a Source,
    pages: &BTreeSet<usize>,
    required: &mut BTreeSet<usize>,
) -> Result<(), String> {
    while let Some(item) = pending.pop() {
        match item {
            Value::Array(items) => pending.extend(items),
            Value::Dict(items) => pending.extend(items.values()),
            Value::Ref(id) if required.insert(*id) => {
                if *id == source.file.root || pages.contains(id) {
                    return Err("PDF resource refers back to its page tree".into());
                }
                let object = source.file.object(*id)?;
                if object
                    .value
                    .dict()
                    .and_then(|dict| parse::get(dict, b"Type"))
                    .and_then(Value::name)
                    == Some(b"Pages")
                {
                    return Err("PDF resource refers back to its page tree".into());
                }
                pending.push(&object.value);
            }
            _ => {}
        }
    }
    Ok(())
}

fn format_page(
    page: &Page,
    resources: &Value,
    contents: &[usize],
    parent: usize,
    rotation: i32,
    annotations: &[usize],
) -> String {
    let mut output = format!(
        "<< /Type /Page /Parent {parent} 0 R /MediaBox {} /CropBox {} /Rotate {rotation} /Resources ",
        rectangle(page.media),
        rectangle(page.crop)
    );
    resources.write(&mut output);
    for (key, value) in &page.extras {
        output.push(' ');
        // Only the fixed PDF geometry keys from page import occur here.
        write!(output, "/{} ", String::from_utf8_lossy(key)).unwrap();
        value.write(&mut output);
    }
    if !contents.is_empty() {
        output.push_str(" /Contents [");
        for item in contents {
            write!(output, "{item} 0 R ").unwrap();
        }
        output.push(']');
    }
    if !annotations.is_empty() {
        output.push_str(" /Annots [");
        for item in annotations {
            write!(output, "{item} 0 R ").unwrap();
        }
        output.push(']');
    }
    output.push_str(" >>");
    output
}

fn rectangle(bounds: PdfBox) -> String {
    let [x0, y0, x1, y1] = bounds.0;
    format!("[{x0} {y0} {x1} {y1}]")
}

struct AnnotationObjects {
    id: usize,
    appearance: usize,
    page: usize,
    parent: Option<usize>,
}

fn write_annotation(
    output: &mut crate::pdf_file::File,
    item: &PdfAnnotation,
    crop: PdfBox,
    objects: AnnotationObjects,
    preserved: Option<&markup::Markup>,
) -> io::Result<()> {
    let AnnotationObjects {
        id,
        appearance,
        page,
        parent,
    } = objects;
    let bounds = crop.pdf_bounds(item.bounds);
    let [x0, y0, x1, y1] = bounds.0;
    let width = bounds.width();
    let height = bounds.height();
    let mut name = String::new();
    parse::write_hex(&mut name, item.id.as_bytes());
    let text = pages::encode_string(&item.text);
    let mut extra = String::new();
    let (subtype, graphic) = match item.kind {
        PdfKind::Note => {
            extra.push_str(" /Name /Comment");
            (
                "Text",
                format!(
                    "q 1 0.80 0.24 rg 0 0 {width} {height} re f 0.28 0.23 0.08 RG 0.6 w 0.4 0.4 {} {} re S Q",
                    (width - 0.8).max(0.0),
                    (height - 0.8).max(0.0)
                ),
            )
        }
        PdfKind::Highlight => {
            let mut graphic = "q /Tint gs 1 0.86 0.22 rg ".to_owned();
            if let Some(preserved) = preserved.filter(|markup| !markup.quads.is_empty()) {
                extra.push_str(" /QuadPoints [");
                for quad in &preserved.quads {
                    for point in quad.chunks_exact(2) {
                        write!(extra, "{} {} ", crop.0[0] + point[0], crop.0[3] - point[1])
                            .unwrap();
                    }
                    for (index, [x, y]) in markup::polygon(*quad).into_iter().enumerate() {
                        let op = if index == 0 { 'm' } else { 'l' };
                        write!(
                            graphic,
                            "{} {} {op} ",
                            crop.0[0] + x - x0,
                            crop.0[3] - y - y0
                        )
                        .unwrap();
                    }
                    graphic.push_str("h f ");
                }
                extra.push(']');
            } else {
                write!(
                    extra,
                    " /QuadPoints [{x0} {y1} {x1} {y1} {x0} {y0} {x1} {y0}]"
                )
                .unwrap();
                write!(graphic, "0 0 {width} {height} re f ").unwrap();
            }
            graphic.push('Q');
            ("Highlight", graphic)
        }
    };
    if let Some(author) = preserved.and_then(|markup| markup.author.as_deref()) {
        write!(extra, " /T {}", pages::encode_string(author)).unwrap();
    }
    if let Some(parent) = parent {
        write!(extra, " /IRT {parent} 0 R /RT /R").unwrap();
    }
    let resources = if item.kind == PdfKind::Highlight {
        " /Resources << /ExtGState << /Tint << /Type /ExtGState /ca 0.32 /BM /Multiply >> >> >>"
    } else {
        ""
    };
    let form = format!(
        "<< /Type /XObject /Subtype /Form /BBox [0 0 {width} {height}]{resources} /Length {} >>\nstream\n{graphic}\nendstream",
        graphic.len()
    );
    output.raw_object(appearance, form.as_bytes())?;
    output.object(id, format!(
        "<< /Type /Annot /Subtype /{subtype} /P {page} 0 R /Rect {} /NM {name} /Contents {text} /F 4 /C [1 0.86 0.22] /AP << /N {appearance} 0 R >>{extra} >>",
        rectangle(bounds)
    ))
}
