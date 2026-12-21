//! Select only the requested pages and the source objects they actually use.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use serde_json::{Value as Json, json};

use super::{
    Pdf, Source, exchange, page_id,
    pages::Page,
    parse::{Cursor, Dict, Value, get},
};

const MAX_DECODED_BYTES: usize = 32 * 1024 * 1024;
const MAX_PAGE_BYTES: usize = 4 * 1024 * 1024;
const MAX_OPERATORS_PER_PAGE: usize = 70_000;
type Used = BTreeMap<&'static [u8], BTreeSet<Vec<u8>>>;

pub(super) fn extract(
    pdf: &Pdf,
    source: &Source,
    ids: &[String],
) -> Result<(Vec<u8>, Json), String> {
    if !pdf.redactions.is_empty() {
        return Err(
            "Pending redactions prevent page extraction. Finish the redacted export first.".into(),
        );
    }
    if ids.is_empty() || ids.len() > super::PDF_MAX_PAGES || ids.iter().any(String::is_empty) {
        return Err("Choose a nonempty ordered set of saved PDF page IDs".into());
    }
    if !pdf.authored_fields.is_empty() {
        return Err("PDF page extraction does not support forms".into());
    }
    let catalog = source.file.dict(source.file.root)?;
    for key in [b"AcroForm".as_slice(), b"OCProperties", b"Perms"] {
        if get(catalog, key).is_some() {
            return Err(
                "PDF extraction does not support forms, optional layers or certified documents"
                    .into(),
            );
        }
    }
    let original_bookmarks = pdf.outline(source)?.count();
    let mut selected = pdf.clone();
    selected.pages.clear();
    let mut seen = BTreeSet::new();
    let mut order = Vec::new();
    for id in ids {
        let position = pdf.position(id)?;
        let page = &pdf.pages[position];
        if !seen.insert(page.id) {
            return Err(format!("Duplicate PDF page {id:?} in the extraction order"));
        }
        let source_page = page.artwork(source)?;
        selected.pages.push(page.clone());
        order.push(json!({"id":page_id(page.id),"source_position":position+1,
            "position":order.len()+1,"rotation":page.rotation,
            "annotations":pdf.annotations.iter().filter(|item|item.page==page.id).count(),
            "width_pt":source_page.crop.width(),"height_pt":source_page.crop.height()}));
    }
    selected
        .annotations
        .retain(|item| seen.contains(&item.page));
    selected
        .placed_text
        .retain(|item| seen.contains(&item.page));
    selected.locations.retain(|item| seen.contains(&item.page));
    selected.ocr.retain(|id, _| seen.contains(id));
    if let Some(items) = &mut selected.bookmarks {
        items.retain(|item| seen.contains(&item.page));
    }
    selected.validate(source)?;

    let selected_sources = selected
        .pages
        .iter()
        .filter_map(super::PageEdit::source_id)
        .collect::<BTreeSet<_>>();
    let included_streams: BTreeSet<_> = source
        .pages
        .iter()
        .filter(|page| selected_sources.contains(&page.object))
        .flat_map(|page| page.contents.iter().copied())
        .collect();
    let excluded_streams: BTreeSet<_> = source
        .pages
        .iter()
        .filter(|page| !selected_sources.contains(&page.object))
        .flat_map(|page| page.contents.iter().copied())
        .filter(|id| !included_streams.contains(id))
        .collect();
    let mut remaining = MAX_DECODED_BYTES;
    let mut resources = BTreeMap::new();
    for &id in &seen {
        let page = pdf.page(source, id)?;
        resources.insert(id, checked_resources(source, &page, &mut remaining)?);
    }
    let output = exchange::write_extracted(&selected, source, &resources, &excluded_streams)?;
    let report = json!({
        "pages":order,"page_count":order.len(),"annotations":selected.annotations.len(),
        "bookmarks":selected.outline(source)?.count(),"omitted_bookmarks":original_bookmarks-selected.outline(source)?.count(),
        "source_pages":pdf.pages.len(),"bytes":output.len()
    });
    Ok((output, report))
}

fn checked_resources(
    source: &Source,
    page: &Page,
    remaining: &mut usize,
) -> Result<Arc<Value>, String> {
    let mut data = Vec::new();
    for id in &page.contents {
        let left = MAX_PAGE_BYTES
            .checked_sub(data.len())
            .ok_or("PDF extraction page stream limit exceeded")?;
        let decoded = source.file.stream(*id, left.min(*remaining))?;
        *remaining -= decoded.len();
        data.extend(decoded);
        data.push(b'\n');
    }
    let mut used = scan(&data)?;
    let original = source
        .file
        .resolve(&page.resources)?
        .dict()
        .ok_or("Invalid PDF page resources")?;
    if let Some(group) = page.extras.get(b"Group".as_slice()) {
        let dict = source
            .file
            .resolve(group)?
            .dict()
            .ok_or("Invalid PDF page transparency group")?;
        record_space(
            &mut used,
            get(dict, b"CS")
                .map(|space| source.file.resolve(space))
                .transpose()?,
        );
    }
    if let Some(names) = used.get(b"XObject".as_slice()).cloned() {
        for name in names {
            let image = resource(source, original, b"XObject", &name)?;
            let object = image
                .reference()
                .ok_or("PDF image resource must reference a stream")?;
            let object = source.file.object(object)?;
            let dict = object.value.dict().ok_or("Invalid PDF image resource")?;
            if object.stream.is_none()
                || get(dict, b"Subtype").and_then(Value::name) != Some(b"Image")
            {
                return Err("PDF extraction supports image XObjects. Nested form graphics require a separate export.".into());
            }
            record_space(
                &mut used,
                get(dict, b"ColorSpace")
                    .map(|space| source.file.resolve(space))
                    .transpose()?,
            );
        }
    }
    if let Some(colors) = get(original, b"ColorSpace") {
        let colors = source
            .file
            .resolve(colors)?
            .dict()
            .ok_or("Invalid PDF color space resources")?;
        for name in [b"DefaultGray".as_slice(), b"DefaultRGB", b"DefaultCMYK"] {
            if colors.contains_key(name) {
                used.entry(b"ColorSpace").or_default().insert(name.to_vec());
            }
        }
    }
    let mut output = Dict::new();
    for (kind, names) in &used {
        let entries = names
            .iter()
            .map(|name| {
                resource(source, original, kind, name).map(|entry| (name.clone(), entry.clone()))
            })
            .collect::<Result<Dict, _>>()?;
        output.insert(kind.to_vec(), Value::Dict(entries));
    }
    Ok(Arc::new(Value::Dict(output)))
}

fn resource<'a>(
    source: &'a Source,
    original: &'a Dict,
    kind: &[u8],
    name: &[u8],
) -> Result<&'a Value, String> {
    let category =
        get(original, kind).ok_or("PDF content refers to an absent resource category")?;
    source
        .file
        .resolve(category)?
        .dict()
        .and_then(|dict| get(dict, name))
        .ok_or_else(|| {
            format!(
                "PDF content refers to missing {} resource {:?}",
                String::from_utf8_lossy(kind),
                String::from_utf8_lossy(name)
            )
        })
}

fn remember(used: &mut Used, kind: &'static [u8], value: Option<&Value>) -> Result<(), String> {
    let name = value
        .and_then(Value::name)
        .ok_or("PDF resource operator is missing its name")?;
    used.entry(kind).or_default().insert(name.to_vec());
    Ok(())
}

fn record_space(used: &mut Used, value: Option<&Value>) {
    if let Some(name) = value.and_then(Value::name)
        && !matches!(
            name,
            b"DeviceGray" | b"DeviceRGB" | b"DeviceCMYK" | b"Pattern" | b"G" | b"RGB" | b"CMYK"
        )
    {
        used.entry(b"ColorSpace").or_default().insert(name.to_vec());
    }
}

fn indirect(value: &Value) -> bool {
    match value {
        Value::Ref(_) => true,
        Value::Array(items) => items.iter().any(indirect),
        Value::Dict(items) => items.values().any(indirect),
        _ => false,
    }
}

fn scan(data: &[u8]) -> Result<Used, String> {
    let mut cursor = Cursor::at(data, 0);
    let mut budget = 250_000;
    let mut operations = 0;
    let mut operands = Vec::new();
    let mut used = Used::new();
    while let Some(byte) = cursor.peek() {
        if matches!(
            byte,
            b'/' | b'(' | b'[' | b'<' | b'+' | b'-' | b'.' | b'0'..=b'9'
        ) {
            if operands.len() >= 64 {
                return Err("PDF extraction operator operand limit exceeded".into());
            }
            let value = cursor.value(&mut budget)?;
            if indirect(&value) {
                return Err("Indirect operands are outside the PDF extraction subset".into());
            }
            operands.push(value);
            continue;
        }
        let operator = cursor.word()?;
        operations += 1;
        if operations > MAX_OPERATORS_PER_PAGE {
            return Err("PDF extraction operator limit exceeded".into());
        }
        match operator {
            b"Tf" => remember(&mut used, b"Font", operands.first())?,
            b"Do" => remember(&mut used, b"XObject", operands.first())?,
            b"gs" => remember(&mut used, b"ExtGState", operands.first())?,
            b"sh" => remember(&mut used, b"Shading", operands.first())?,
            b"cs" | b"CS" => record_space(&mut used, operands.first()),
            b"scn" | b"SCN" => {
                if let Some(value @ Value::Name(_)) = operands.last() {
                    remember(&mut used, b"Pattern", Some(value))?;
                }
            }
            b"BDC" | b"DP" => {
                if operands.first().and_then(Value::name) == Some(b"OC") {
                    return Err("Optional content is outside the PDF extraction subset".into());
                }
                if let Some(value @ Value::Name(_)) = operands.get(1) {
                    remember(&mut used, b"Properties", Some(value))?;
                }
            }
            b"BMC" | b"MP" if operands.first().and_then(Value::name) == Some(b"OC") => {
                return Err("Optional content is outside the PDF extraction subset".into());
            }
            b"BI" | b"ID" | b"EI" => {
                return Err("Inline images are outside the PDF extraction subset".into());
            }
            b"q" | b"Q" | b"cm" | b"w" | b"J" | b"j" | b"M" | b"d" | b"ri" | b"i" | b"m" | b"l"
            | b"c" | b"v" | b"y" | b"h" | b"re" | b"S" | b"s" | b"f" | b"F" | b"f*" | b"B"
            | b"B*" | b"b" | b"b*" | b"n" | b"W" | b"W*" | b"G" | b"g" | b"RG" | b"rg" | b"K"
            | b"k" | b"SC" | b"sc" | b"BT" | b"ET" | b"Tc" | b"Tw" | b"Tz" | b"TL" | b"Tr"
            | b"Ts" | b"Td" | b"TD" | b"Tm" | b"T*" | b"Tj" | b"TJ" | b"'" | b"\"" | b"BMC"
            | b"MP" | b"EMC" => {}
            _ => {
                return Err(format!(
                    "Unsupported PDF extraction operator {:?}",
                    String::from_utf8_lossy(operator)
                ));
            }
        }
        operands.clear();
    }
    if !operands.is_empty() {
        return Err("Unconsumed operands in PDF page content".into());
    }
    Ok(used)
}
