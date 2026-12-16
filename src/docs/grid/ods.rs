//! Static value import for OpenDocument spreadsheets.

use std::{
    collections::HashSet,
    io::{Cursor, Read},
};

use roxmltree::{Document as Xml, Node, ParsingOptions};
use zip::{CompressionMethod, ZipArchive};

use super::{
    Address, Document, GRID_MAX_CELLS, GRID_MAX_COLUMNS, GRID_MAX_INPUT_BYTES, GRID_MAX_ROWS,
    GRID_MAX_SHEETS, GRID_MAX_STYLED_CELLS, GRID_MAX_TOTAL_INPUT_BYTES, Scalar, evaluate,
    format::{CellStyle, NumberFormat},
};

pub const MIME: &str = "application/vnd.oasis.opendocument.spreadsheet";
const OFFICE: &str = "urn:oasis:names:tc:opendocument:xmlns:office:1.0";
const TABLE: &str = "urn:oasis:names:tc:opendocument:xmlns:table:1.0";
const TEXT: &str = "urn:oasis:names:tc:opendocument:xmlns:text:1.0";
const MANIFEST: &str = "urn:oasis:names:tc:opendocument:xmlns:manifest:1.0";
const MAX_XML: usize = 8 * 1024 * 1024;
const MAX_EXPANDED: u64 = 32 * 1024 * 1024;
const MAX_ROWS: u32 = 1_048_576;
const MAX_COLUMNS: u32 = 16_384;

impl Document {
    /// Imports saved ODS values, without restoring or evaluating formulas.
    pub fn from_ods(bytes: &[u8]) -> Result<Self, String> {
        let mut archive = open(bytes)?;
        if part(&mut archive, "mimetype")? != MIME {
            return Err("unsupported ODS MIME type".into());
        }
        manifest(&part(&mut archive, "META-INF/manifest.xml")?)?;
        let data = part(&mut archive, "content.xml")?;
        let xml = xml(&data)?;
        let root = xml.root_element();
        if !root.has_tag_name((OFFICE, "document-content")) {
            return Err("invalid ODS content document".into());
        }
        if child(root, OFFICE, "scripts").is_some_and(|node| elements(node).next().is_some()) {
            return Err("active ODS content is unsupported".into());
        }
        let body = child(root, OFFICE, "body")
            .and_then(|node| child(node, OFFICE, "spreadsheet"))
            .ok_or("ODS content lacks a spreadsheet")?;
        let mut document = Self::new_docs()?;
        let mut cells = 0;
        let mut styled = 0;
        let mut text_bytes = 0;
        let mut sheet_count = 0;
        for table in elements(body) {
            if table.has_tag_name((TABLE, "named-expressions"))
                || table.has_tag_name((TABLE, "database-ranges"))
            {
                continue;
            }
            if !table.has_tag_name((TABLE, "table")) {
                return Err("unsupported ODS workbook content".into());
            }
            sheet_count += 1;
            if sheet_count > GRID_MAX_SHEETS {
                return Err(format!("ODS exceeds {GRID_MAX_SHEETS} sheets"));
            }
            let name = attr(table, TABLE, "name")?.to_owned();
            document.add_sheet(format!("sheet-{sheet_count}"), Some(name.clone()))?;
            let mut row_position = 0;
            let sheet =
                &mut document.docs.as_mut().expect("new Docs workbook").sheets[sheet_count - 1];
            for row in elements(table) {
                if row.has_tag_name((TABLE, "table-column"))
                    || row.has_tag_name((TABLE, "table-header-columns"))
                {
                    continue;
                }
                if row.has_tag_name((TABLE, "table-header-rows")) {
                    for row in elements(row) {
                        load_row(
                            row,
                            &mut row_position,
                            sheet,
                            &mut cells,
                            &mut styled,
                            &mut text_bytes,
                        )
                        .map_err(|error| format!("ODS sheet {name:?}: {error}"))?;
                    }
                } else {
                    load_row(
                        row,
                        &mut row_position,
                        sheet,
                        &mut cells,
                        &mut styled,
                        &mut text_bytes,
                    )
                    .map_err(|error| format!("ODS sheet {name:?}: {error}"))?;
                }
            }
        }
        if sheet_count == 0 {
            return Err("ODS contains no worksheets".into());
        }
        let docs = document.docs.as_mut().expect("new Docs workbook");
        docs.grid_dirty = true;
        docs.calculate_grid()?;
        Ok(document)
    }
}

fn load_row(
    node: Node<'_, '_>,
    position: &mut u32,
    sheet: &mut super::Sheet,
    cell_count: &mut usize,
    style_count: &mut usize,
    byte_count: &mut usize,
) -> Result<(), String> {
    if !node.has_tag_name((TABLE, "table-row")) {
        return Err("unsupported ODS worksheet row".into());
    }
    let height = repeat(node, "number-rows-repeated", MAX_ROWS)?;
    let end = position
        .checked_add(height)
        .filter(|value| *value <= MAX_ROWS)
        .ok_or("too many ODS rows")?;
    let mut column = 0u32;
    for cell in elements(node) {
        if !cell.has_tag_name((TABLE, "table-cell")) {
            return Err("merged or non-cell ODS entries are unsupported".into());
        }
        if [
            "number-rows-spanned",
            "number-columns-spanned",
            "number-matrix-rows-spanned",
            "number-matrix-columns-spanned",
        ]
        .iter()
        .any(|key| {
            cell.attribute((TABLE, *key))
                .is_some_and(|value| value != "1")
        }) {
            return Err("merged and array-spanning ODS cells are unsupported".into());
        }
        let width = repeat(cell, "number-columns-repeated", MAX_COLUMNS)?;
        let right = column
            .checked_add(width)
            .filter(|value| *value <= MAX_COLUMNS)
            .ok_or("too many ODS columns")?;
        if let Some((input, style)) = read_cell(cell)? {
            if right > GRID_MAX_COLUMNS || end > GRID_MAX_ROWS {
                return Err("ODS populated cells exceed A1:IV65536".into());
            }
            let duplicated = (width as usize) * (height as usize);
            *cell_count += duplicated;
            *byte_count += duplicated * input.len();
            if *cell_count > GRID_MAX_CELLS || *byte_count > GRID_MAX_TOTAL_INPUT_BYTES {
                return Err("ODS repeated cells exceed the native workbook budget".into());
            }
            if style.is_some() {
                *style_count += duplicated;
                if *style_count > GRID_MAX_STYLED_CELLS {
                    return Err("ODS values exceed the native formatting budget".into());
                }
            }
            for row in *position..end {
                for col in column..right {
                    let address = Address::new(row, col);
                    sheet.cells.insert(address, input.clone());
                    if let Some(style) = &style {
                        sheet.styles.insert(address, style.clone());
                    }
                }
            }
        }
        column = right;
    }
    *position = end;
    Ok(())
}

fn read_cell(node: Node<'_, '_>) -> Result<Option<(String, Option<CellStyle>)>, String> {
    let formula = node.attribute((TABLE, "formula")).is_some();
    let mut style = None;
    let input = match node.attribute((OFFICE, "value-type")) {
        None => {
            if formula {
                return Err("ODS formula is missing a saved result".into());
            }
            let value = cell_text(node)?;
            if value.is_empty() {
                return Ok(None);
            }
            literal(value)
        }
        Some("string") => literal(match node.attribute((OFFICE, "string-value")) {
            Some(value) => {
                cell_text(node)?;
                value.to_owned()
            }
            None => cell_text(node)?,
        }),
        Some("float" | "currency" | "percentage") => {
            cell_text(node)?;
            let kind = attr(node, OFFICE, "value-type")?;
            let number = finite(attr(node, OFFICE, "value")?)?;
            if kind == "percentage"
                || kind == "currency" && node.attribute((OFFICE, "currency")) == Some("USD")
            {
                style = Some(CellStyle {
                    number_format: if kind == "percentage" {
                        NumberFormat::Percent
                    } else {
                        NumberFormat::Currency
                    },
                    decimals: Some(2),
                    ..CellStyle::default()
                });
            }
            number.to_string()
        }
        Some("boolean") => {
            cell_text(node)?;
            match attr(node, OFFICE, "boolean-value")? {
                "true" => "TRUE".into(),
                "false" => "FALSE".into(),
                _ => return Err("invalid ODS boolean cell".into()),
            }
        }
        Some("date") => {
            cell_text(node)?;
            date_serial(attr(node, OFFICE, "date-value")?)?.to_string()
        }
        Some("time") => {
            cell_text(node)?;
            time_serial(attr(node, OFFICE, "time-value")?)?.to_string()
        }
        _ => return Err("unsupported ODS saved cell type".into()),
    };
    if input.len() > GRID_MAX_INPUT_BYTES {
        return Err("ODS cell exceeds the native text size limit".into());
    }
    Ok(Some((input, style)))
}

fn literal(mut value: String) -> String {
    if value.is_empty()
        || value.starts_with(['=', '\''])
        || !matches!(evaluate::literal(&value), Scalar::Text(_))
    {
        value.insert(0, '\'');
    }
    value
}

fn cell_text(cell: Node<'_, '_>) -> Result<String, String> {
    let mut output = String::new();
    for (i, line) in elements(cell).enumerate() {
        if !line.has_tag_name((TEXT, "p")) {
            return Err("ODS objects, comments and nested tables are unsupported".into());
        }
        if i > 0 {
            output.push('\n');
        }
        append_text(line, &mut output, 0)?;
    }
    Ok(output)
}

fn append_text(node: Node<'_, '_>, output: &mut String, depth: usize) -> Result<(), String> {
    if depth == 24 {
        return Err("ODS text nesting exceeds 24 levels".into());
    }
    for child in node.children() {
        if child.is_text() {
            let value = child.text().unwrap_or("");
            if output.len() + value.len() > GRID_MAX_INPUT_BYTES {
                return Err("ODS cell exceeds the native text size limit".into());
            }
            output.push_str(value);
        } else if child.has_tag_name((TEXT, "s")) {
            let count = child
                .attribute((TEXT, "c"))
                .unwrap_or("1")
                .parse::<usize>()
                .map_err(|_| "invalid ODS space count")?;
            if !(1..=GRID_MAX_INPUT_BYTES).contains(&count)
                || output.len() + count > GRID_MAX_INPUT_BYTES
            {
                return Err("ODS cell exceeds the native text size limit".into());
            }
            output.extend(std::iter::repeat_n(' ', count));
        } else if child.has_tag_name((TEXT, "span")) {
            append_text(child, output, depth + 1)?;
        } else if child.has_tag_name((TEXT, "tab")) {
            output.push('\t');
        } else if child.has_tag_name((TEXT, "line-break")) {
            output.push('\n');
        } else if child.is_element() {
            return Err("unsupported markup in ODS cell text".into());
        }
        if output.len() > GRID_MAX_INPUT_BYTES {
            return Err("ODS cell exceeds the native text size limit".into());
        }
    }
    Ok(())
}

fn date_serial(value: &str) -> Result<f64, String> {
    let (date, time) = value
        .split_once('T')
        .map_or((value, None), |(date, time)| (date, Some(time)));
    let mut parts = date.split('-');
    let mut component = || {
        parts
            .next()
            .and_then(|value| value.parse::<i64>().ok())
            .ok_or("invalid ODS date")
    };
    let (year, month, day) = (component()?, component()?, component()?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let month_days = [
        31,
        28 + i64::from(leap),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=month_days[(month - 1) as usize]).contains(&day)
        || parts.next().is_some()
    {
        return Err("invalid ODS date".into());
    }
    let prior = year - 1;
    let days = 365 * prior + prior / 4 - prior / 100
        + prior / 400
        + month_days[..(month - 1) as usize].iter().sum::<i64>()
        + day
        - 1;
    let mut serial = days - 693594;
    if (year, month, day) >= (1900, 3, 1) {
        serial += 1;
    }
    let fraction = if let Some(time) = time {
        let fields: Vec<_> = time.split(':').collect();
        let [hour, minute, second] = fields.as_slice() else {
            return Err("invalid ODS date time part".into());
        };
        let (hour, minute, second) = (finite(hour)?, finite(minute)?, finite(second)?);
        if !(0.0..24.0).contains(&hour)
            || !(0.0..60.0).contains(&minute)
            || !(0.0..60.0).contains(&second)
        {
            return Err("invalid ODS date time part".into());
        }
        (hour * 3600.0 + minute * 60.0 + second) / 86400.0
    } else {
        0.0
    };
    Ok(serial as f64 + fraction)
}

fn time_serial(value: &str) -> Result<f64, String> {
    let mut value = value.strip_prefix("PT").ok_or("unsupported ODS duration")?;
    let mut seconds = 0.0;
    for (unit, factor) in [('H', 3600.0), ('M', 60.0), ('S', 1.0)] {
        if let Some((measure, rest)) = value.split_once(unit) {
            seconds += finite(measure)? * factor;
            value = rest;
        }
    }
    if !value.is_empty() || !(0.0..=31_536_000.0).contains(&seconds) {
        return Err("unsupported ODS duration".into());
    }
    Ok(seconds / 86400.0)
}

fn finite(value: &str) -> Result<f64, String> {
    let number = value
        .parse::<f64>()
        .map_err(|_| "invalid ODS numeric value")?;
    if number.is_finite() {
        Ok(number)
    } else {
        Err("nonfinite ODS numeric value".into())
    }
}

fn xml(data: &str) -> Result<Xml<'_>, String> {
    Xml::parse_with_options(
        data,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: 300_000,
            ..Default::default()
        },
    )
    .map_err(|error| format!("invalid ODS XML: {error}"))
}

fn child<'a, 'b>(node: Node<'a, 'b>, ns: &str, name: &str) -> Option<Node<'a, 'b>> {
    elements(node).find(|node| node.has_tag_name((ns, name)))
}

fn elements<'a, 'b>(node: Node<'a, 'b>) -> impl Iterator<Item = Node<'a, 'b>> {
    node.children().filter(Node::is_element)
}

fn attr<'a>(node: Node<'a, '_>, ns: &str, name: &str) -> Result<&'a str, String> {
    node.attribute((ns, name))
        .ok_or_else(|| format!("missing ODS {name}"))
}

fn repeat(node: Node<'_, '_>, name: &str, max: u32) -> Result<u32, String> {
    let count = node
        .attribute((TABLE, name))
        .unwrap_or("1")
        .parse::<u32>()
        .map_err(|_| "invalid ODS repetition count")?;
    if (1..=max).contains(&count) {
        Ok(count)
    } else {
        Err("ODS repetition count exceeds its limit".into())
    }
}

fn open(bytes: &[u8]) -> Result<ZipArchive<Cursor<&[u8]>>, String> {
    if bytes.len() > super::XLSX_IMPORT_MAX_BYTES {
        return Err("ODS input exceeds 16 MiB".into());
    }
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(zip_error)?;
    if archive.len() > 128 {
        return Err("ODS archive exceeds 128 entries".into());
    }
    archive.validate_header_consistency().map_err(zip_error)?;
    let mut names = HashSet::new();
    let mut total = 0u64;
    for index in 0..archive.len() {
        let member = archive.by_index_raw(index).map_err(zip_error)?;
        let name = member.name().map_err(zip_error)?;
        if !allowed(&name)
            || member.name_raw() != name.as_bytes()
            || member.encrypted()
            || member.is_symlink()
            || !matches!(
                member.compression(),
                CompressionMethod::Stored | CompressionMethod::Deflated
            )
            || !names.insert(name.to_ascii_lowercase())
        {
            return Err(format!("invalid or unsupported ODS part {name:?}"));
        }
        total = total
            .checked_add(member.size())
            .ok_or("invalid ODS part size")?;
        if total > MAX_EXPANDED {
            return Err("ODS archive exceeds 32 MiB expanded".into());
        }
    }
    Ok(archive)
}

fn allowed(name: &str) -> bool {
    matches!(
        name,
        "mimetype"
            | "META-INF/manifest.xml"
            | "content.xml"
            | "styles.xml"
            | "settings.xml"
            | "meta.xml"
            | "Thumbnails/thumbnail.png"
    )
}

fn manifest(source: &str) -> Result<(), String> {
    let xml = xml(source)?;
    let root = xml.root_element();
    if !root.has_tag_name((MANIFEST, "manifest")) {
        return Err("invalid ODS manifest".into());
    }
    let mut names = HashSet::new();
    for member in elements(root) {
        if !member.has_tag_name((MANIFEST, "file-entry")) || elements(member).next().is_some() {
            return Err("encrypted or active ODS content is unsupported".into());
        }
        let name = attr(member, MANIFEST, "full-path")?;
        let kind = attr(member, MANIFEST, "media-type")?;
        if !names.insert(name) || (name == "/" && kind != MIME) || (name != "/" && !allowed(name)) {
            return Err("unexpected ODS manifest entry".into());
        }
    }
    if !names.contains("/") || !names.contains("content.xml") {
        return Err("missing ODS manifest declarations".into());
    }
    Ok(())
}

fn part(archive: &mut ZipArchive<Cursor<&[u8]>>, name: &str) -> Result<String, String> {
    let member = archive.by_name(name).map_err(zip_error)?;
    let size = member.size();
    if member.is_dir() || size > MAX_XML as u64 {
        return Err("invalid or oversized ODS XML part".into());
    }
    let mut text = String::with_capacity(size as usize);
    member
        .take(MAX_XML as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|error| format!("cannot read ODS part {name:?}: {error}"))?;
    if text.len() as u64 != size {
        return Err("invalid ODS expanded part size".into());
    }
    Ok(text)
}

fn zip_error(error: zip::result::ZipError) -> String {
    format!("invalid ODS ZIP: {error}")
}
