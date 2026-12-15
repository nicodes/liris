use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    io,
};

use super::{
    MAX_EXPORT_BYTES, Pdf, PdfAnnotation, PdfBox, PdfKind, Source,
    pages::{self, Page},
    parse::{self, Value},
};

pub(super) fn write(pdf: &Pdf, source: &Source) -> Result<Vec<u8>, String> {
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
    let catalog = source.file.root;
    let mut objects = BTreeMap::new();
    let mut required = BTreeSet::new();
    let page_ids = source
        .pages
        .iter()
        .map(|page| page.object)
        .collect::<BTreeSet<_>>();
    let forms = super::form::write(pdf, source, &mut output)?;
    let mut annotations = forms.widgets;

    for item in &pdf.annotations {
        let page = source.page(item.page)?;
        let id = output.reserve();
        let appearance = output.reserve();
        write_annotation(&mut output, item, page.crop, id, appearance).map_err(failure)?;
        annotations.entry(item.page).or_default().push(id);
    }

    let mut kids = String::new();
    for item in &pdf.pages {
        let page = source.page(item.id)?;
        for id in &page.contents {
            retain(*id, source, &page_ids, &mut required)?;
        }
        for data in std::iter::once(page.resources.as_ref()).chain(page.extras.values()) {
            references(data, source, &page_ids, &mut required)?;
        }
        let page_object = format_page(
            page,
            page_tree,
            item.rotation,
            annotations.get(&item.id).map_or(&[][..], Vec::as_slice),
        );
        objects.insert(item.id, page_object);
        write!(kids, "{} 0 R ", item.id).unwrap();
    }

    let form = forms
        .form
        .map_or_else(String::new, |id| format!(" /AcroForm {id} 0 R"));
    let catalog_object = format!("<< /Type /Catalog /Pages {page_tree} 0 R{form} >>");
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
    output.finish(catalog).map_err(failure)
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

fn format_page(page: &Page, parent: usize, rotation: i32, annotations: &[usize]) -> String {
    let mut output = format!(
        "<< /Type /Page /Parent {parent} 0 R /MediaBox {} /CropBox {} /Rotate {rotation} /Resources ",
        rectangle(page.media),
        rectangle(page.crop)
    );
    page.resources.write(&mut output);
    for (key, value) in &page.extras {
        output.push(' ');
        // Only the fixed PDF geometry keys from page import occur here.
        write!(output, "/{} ", String::from_utf8_lossy(key)).unwrap();
        value.write(&mut output);
    }
    if !page.contents.is_empty() {
        output.push_str(" /Contents [");
        for item in &page.contents {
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

fn write_annotation(
    output: &mut crate::pdf_file::File,
    item: &PdfAnnotation,
    crop: PdfBox,
    id: usize,
    appearance: usize,
) -> io::Result<()> {
    let bounds = crop.pdf_bounds(item.bounds);
    let [x0, y0, x1, y1] = bounds.0;
    let width = bounds.width();
    let height = bounds.height();
    let mut name = String::new();
    parse::write_hex(&mut name, item.id.as_bytes());
    let text = pages::encode_string(&item.text);
    let (subtype, extra, graphic) = match item.kind {
        PdfKind::Note => (
            "Text",
            " /Name /Comment".to_owned(),
            format!(
                "q 1 0.80 0.24 rg 0 0 {width} {height} re f 0.28 0.23 0.08 RG 0.6 w 0.4 0.4 {} {} re S Q",
                (width - 0.8).max(0.0),
                (height - 0.8).max(0.0)
            ),
        ),
        PdfKind::Highlight => (
            "Highlight",
            format!(" /QuadPoints [{x0} {y1} {x1} {y1} {x0} {y0} {x1} {y0}]"),
            format!("q /Tint gs 1 0.86 0.22 rg 0 0 {width} {height} re f Q"),
        ),
    };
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
        "<< /Type /Annot /Subtype /{subtype} /P {} 0 R /Rect {} /NM {name} /Contents {text} /F 4 /C [1 0.86 0.22] /AP << /N {appearance} 0 R >>{extra} >>",
        item.page, rectangle(bounds)
    ))
}
