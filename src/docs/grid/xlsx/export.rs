mod charts;
mod styles;
mod tables;

use std::{
    collections::BTreeSet,
    fmt::Write as _,
    io::{Cursor, Write as _},
};

use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use super::super::{Address, CalculatedCells, Cell, Error, Scalar, Sheet};
use crate::{Document, MAX_FILE_BYTES};
use styles::Styles;

const XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PACKAGE_REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const CONTENT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const MIME: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml";

impl Document {
    /// Writes all sheets as an XLSX workbook with calculated caches and supported formulas.
    pub fn export_xlsx(&self) -> Result<Vec<u8>, String> {
        self.export_ooxml_workbook(false, false)
    }

    /// Writes an XLSM workbook with any retained opaque VBA project bytes.
    pub fn export_xlsm(&self, preserve_vba: bool) -> Result<Vec<u8>, String> {
        self.export_ooxml_workbook(true, preserve_vba)
    }

    fn export_ooxml_workbook(&self, xlsm: bool, preserve_vba: bool) -> Result<Vec<u8>, String> {
        let docs = self.docs.as_ref().ok_or("document has no Docs sheets")?;
        let macros = docs.workbook_macros.as_ref();
        if macros.is_some() && !xlsm {
            return Err("XLSX cannot retain the VBA project. Export XLSM or explicitly remove the workbook VBA project first.".into());
        }
        if let Some(macros) = macros {
            if !preserve_vba {
                return Err("XLSM export contains opaque VBA. Explicitly confirm retention with --preserve-vba or the Studio download prompt.".into());
            }
            macros.validate(&docs.sheets)?;
        }
        if docs.sheets.is_empty() {
            return Err("document has no Docs sheets".into());
        }
        let count = docs.sheets.len();
        let mut workbook = format!(r#"{XML}<workbook xmlns="{MAIN}" xmlns:r="{REL}">"#);
        if let Some(code) = macros.and_then(|macros| macros.workbook_code()) {
            write!(workbook, r#"<workbookPr codeName="{code}"/>"#).unwrap();
        }
        if docs
            .sheets
            .iter()
            .any(|sheet| !sheet.freeze_panes.is_clear())
        {
            workbook.push_str(r#"<bookViews><workbookView activeTab="0"/></bookViews>"#);
        }
        workbook.push_str("<sheets>");
        for (index, sheet) in docs.sheets.iter().enumerate() {
            let name = &sheet.name;
            if name.encode_utf16().count() > 31
                || name.contains([':', '\\', '/', '?', '*', '[', ']'])
                || name.starts_with('\'')
                || name.ends_with('\'')
                || name.chars().any(illegal_xml_character)
            {
                return Err(format!("sheet name {name:?} is not valid for XLSX"));
            }
            let number = index + 1;
            workbook.push_str("<sheet name=\"");
            plain_xml(&mut workbook, name);
            write!(workbook, r#"" sheetId="{number}" r:id="rId{number}"/>"#).unwrap();
        }
        workbook.push_str("</sheets>");
        let validation_sources = super::validation::ExportSources::new(&docs.sheets);
        validation_sources.write_names(&mut workbook, &docs.sheets)?;
        workbook.push_str(r#"<calcPr calcId="191029"/></workbook>"#);

        let workbook_type = if xlsm {
            "application/vnd.ms-excel.sheet.macroEnabled.main+xml".to_owned()
        } else {
            format!("{MIME}.sheet.main+xml")
        };
        let mut types = format!(
            r#"{XML}<Types xmlns="{CONTENT}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="{workbook_type}"/>"#
        );
        let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
        let mut has_dynamic = false;
        let mut styles = Styles::default();
        let mut chart_count = 0;
        let mut table_count = 0;
        for (index, cells) in docs.calculated_grid()?.iter().enumerate() {
            let sheet = &docs.sheets[index];
            let has_drawing = !sheet.charts.is_empty();
            let (worksheet, dynamic) = worksheet(
                cells,
                sheet,
                &mut styles,
                macros.and_then(|macros| macros.sheet_code(index)),
                &validation_sources,
            )?;
            has_dynamic |= dynamic;
            entry(
                &mut archive,
                &format!("xl/worksheets/sheet{}.xml", index + 1),
                &worksheet,
            )?;
            charts::write_parts(
                &mut archive,
                &mut types,
                index + 1,
                &sheet.name,
                &sheet.charts,
                cells,
                &mut chart_count,
            )?;
            tables::write_parts(&mut archive, &mut types, &sheet.tables, &mut table_count)?;
            write_sheet_relationships(
                &mut archive,
                index + 1,
                has_drawing,
                sheet.tables.len(),
                table_count,
            )?;
        }
        entry(&mut archive, "xl/workbook.xml", &workbook)?;

        let mut rels = format!(r#"{XML}<Relationships xmlns="{PACKAGE_REL}">"#);
        for number in 1..=count {
            write!(types, r#"<Override PartName="/xl/worksheets/sheet{number}.xml" ContentType="{MIME}.worksheet+xml"/>"#).unwrap();
            write!(rels, r#"<Relationship Id="rId{number}" Type="{REL}/worksheet" Target="worksheets/sheet{number}.xml"/>"#).unwrap();
        }
        if has_dynamic {
            types.push_str(
                r#"<Override PartName="/xl/metadata.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheetMetadata+xml"/>"#,
            );
            write!(
                rels,
                r#"<Relationship Id="rId{}" Type="{REL}/sheetMetadata" Target="metadata.xml"/>"#,
                count + 1
            )
            .unwrap();
            entry(&mut archive, "xl/metadata.xml", &array_metadata())?;
        }
        if let Some(xml) = styles.xml() {
            types.push_str(&format!(
                r#"<Override PartName="/xl/styles.xml" ContentType="{MIME}.styles+xml"/>"#
            ));
            write!(
                rels,
                r#"<Relationship Id="rId{}" Type="{REL}/styles" Target="styles.xml"/>"#,
                count + 1 + usize::from(has_dynamic)
            )
            .unwrap();
            entry(&mut archive, "xl/styles.xml", &xml)?;
        }
        if let Some(macros) = macros {
            types.push_str(r#"<Override PartName="/xl/vbaProject.bin" ContentType="application/vnd.ms-office.vbaProject"/>"#);
            rels.push_str(r#"<Relationship Id="vbaProject" Type="http://schemas.microsoft.com/office/2006/relationships/vbaProject" Target="vbaProject.bin"/>"#);
            binary_entry(&mut archive, "xl/vbaProject.bin", macros.bytes())?;
        }
        types.push_str("</Types>");
        rels.push_str("</Relationships>");
        entry(&mut archive, "[Content_Types].xml", &types)?;
        entry(
            &mut archive,
            "_rels/.rels",
            &format!(
                r#"{XML}<Relationships xmlns="{PACKAGE_REL}"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
            ),
        )?;
        entry(&mut archive, "xl/_rels/workbook.xml.rels", &rels)?;
        let bytes = archive.finish().map_err(package_error)?.into_inner();
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err("XLSX output exceeds the project file size limit".into());
        }
        Ok(bytes)
    }
}

fn write_sheet_relationships(
    archive: &mut ZipWriter<Cursor<Vec<u8>>>,
    sheet_number: usize,
    has_drawing: bool,
    tables: usize,
    last_table_number: usize,
) -> Result<(), String> {
    if !has_drawing && tables == 0 {
        return Ok(());
    }
    let mut rels = format!(r#"{XML}<Relationships xmlns="{PACKAGE_REL}">"#);
    if has_drawing {
        write!(rels, r#"<Relationship Id="rId1" Type="{REL}/drawing" Target="../drawings/drawing{sheet_number}.xml"/>"#).unwrap();
    }
    for index in 0..tables {
        let relationship = index + usize::from(has_drawing) + 1;
        let number = last_table_number - tables + index + 1;
        write!(rels, r#"<Relationship Id="rId{relationship}" Type="{REL}/table" Target="../tables/table{number}.xml"/>"#).unwrap();
    }
    rels.push_str("</Relationships>");
    entry(
        archive,
        &format!("xl/worksheets/_rels/sheet{sheet_number}.xml.rels"),
        &rels,
    )
}

fn entry(
    archive: &mut ZipWriter<Cursor<Vec<u8>>>,
    name: &str,
    content: &str,
) -> Result<(), String> {
    binary_entry(archive, name, content.as_bytes())
}

fn binary_entry(
    archive: &mut ZipWriter<Cursor<Vec<u8>>>,
    name: &str,
    content: &[u8],
) -> Result<(), String> {
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default());
    archive.start_file(name, options).map_err(package_error)?;
    archive.write_all(content).map_err(package_error)
}

fn package_error(error: impl std::fmt::Display) -> String {
    format!("cannot write XLSX package: {error}")
}

fn array_metadata() -> String {
    format!(
        r#"{XML}<metadata xmlns="{MAIN}" xmlns:xda="http://schemas.microsoft.com/office/spreadsheetml/2017/dynamicarray"><metadataTypes count="1"><metadataType name="XLDAPR" minSupportedVersion="120000" cellMeta="1"/></metadataTypes><futureMetadata name="XLDAPR" count="1"><bk><extLst><ext uri="{{bdbb8cdc-fa1e-496e-a857-3c3f30c029c3}}"><xda:dynamicArrayProperties fDynamic="1" fCollapsed="0"/></ext></extLst></bk></futureMetadata><cellMetadata count="1"><bk><rc t="1" v="0"/></bk></cellMetadata></metadata>"#
    )
}

fn worksheet<'a>(
    cells: &CalculatedCells,
    sheet: &'a Sheet,
    style_table: &mut Styles<'a>,
    code_name: Option<&str>,
    validation_sources: &super::validation::ExportSources<'_>,
) -> Result<(String, bool), String> {
    let sheet_name = &sheet.name;
    let styles = &sheet.styles;
    let has_drawing = !sheet.charts.is_empty();
    let tables = sheet.tables.len();
    let mut xml = if has_drawing || tables > 0 {
        format!(r#"{XML}<worksheet xmlns="{MAIN}" xmlns:r="{REL}">"#)
    } else {
        format!(r#"{XML}<worksheet xmlns="{MAIN}">"#)
    };
    let has_criteria = sheet
        .range_filter
        .as_ref()
        .is_some_and(|filter| !filter.criteria.is_empty());
    if code_name.is_some() || has_criteria || sheet.outline.summary_below.is_some() {
        xml.push_str("<sheetPr");
        if let Some(code) = code_name {
            write!(xml, r#" codeName="{code}""#).unwrap();
        }
        if has_criteria {
            xml.push_str(r#" filterMode="1""#);
        }
        if let Some(summary_below) = sheet.outline.summary_below {
            write!(
                xml,
                r#"><outlinePr summaryBelow="{}"/></sheetPr>"#,
                u8::from(summary_below)
            )
            .unwrap();
        } else {
            xml.push_str("/>");
        }
    }
    super::panes::write(&mut xml, sheet.freeze_panes);
    if let Some(level) = sheet
        .outline
        .rows
        .values()
        .map(|row| row.level)
        .max()
        .filter(|&level| level > 0)
    {
        write!(
            xml,
            r#"<sheetFormatPr defaultRowHeight="15" outlineLevelRow="{level}"/>"#
        )
        .unwrap();
    }
    xml.push_str("<sheetData>");
    let mut previous_row = None;
    let mut any_dynamic = false;
    let mut hidden = sheet.filtered_rows(cells)?;
    if !hidden.is_disjoint(&sheet.manually_hidden_rows) {
        return Err(format!(
            "XLSX sheet {sheet_name:?}: manually hidden rows also fail the filter. Clear or revise the filter to preserve independent hiding."
        ));
    }
    hidden.extend(&sheet.manually_hidden_rows);
    let mut addresses: BTreeSet<_> = cells.keys().chain(styles.keys()).copied().collect();
    addresses.extend(
        hidden
            .iter()
            .chain(sheet.outline.rows.keys())
            .map(|row| Address::new(row - 1, 0)),
    );
    for address in addresses {
        let row = address.row() + 1;
        if previous_row != Some(row) {
            if previous_row.is_some() {
                xml.push_str("</row>");
            }
            write!(xml, "<row r=\"{row}\"").unwrap();
            if hidden.contains(&row) {
                xml.push_str(r#" hidden="1""#);
            }
            if let Some(outline) = sheet.outline.rows.get(&row) {
                if outline.level > 0 {
                    write!(xml, r#" outlineLevel="{}""#, outline.level).unwrap();
                }
                if outline.collapsed {
                    xml.push_str(r#" collapsed="1""#);
                }
            }
            xml.push('>');
            previous_row = Some(row);
        }
        if !cells.contains_key(&address) && !styles.contains_key(&address) {
            continue;
        }
        write!(xml, "<c r=\"{address}\"").unwrap();
        if let Some(style) = styles.get(&address) {
            let index = style_table.index(style)?;
            if index != 0 {
                write!(xml, r#" s="{index}""#).unwrap();
            }
        }
        let Some(cell) = cells.get(&address) else {
            xml.push_str("/>");
            continue;
        };
        let formula = cell
            .input
            .as_deref()
            .and_then(|input| input.strip_prefix('='));
        let formula = formula
            .map(|input| {
                export_formula(input).ok_or_else(|| {
                    format!("cannot export formula in sheet {sheet_name:?} cell {address}: unsupported function or formula")
                })
            })
            .transpose()?;
        let dynamic = formula
            .as_ref()
            .is_some_and(|formula| formula.root_sequence || cell.spill_range.is_some());
        any_dynamic |= dynamic;
        cell_attributes(&mut xml, cell, formula.is_some());
        if dynamic {
            xml.push_str(" cm=\"1\"");
        }
        xml.push('>');
        if let Some(formula) = &formula {
            if dynamic {
                write!(
                    xml,
                    r#"<f t="array" ref="{}">"#,
                    cell.spill_range.as_deref().unwrap_or(&address.to_string())
                )
                .unwrap();
            } else {
                xml.push_str("<f>");
            }
            plain_xml(&mut xml, &formula.text);
            xml.push_str("</f>");
        }
        write_cache(&mut xml, cell, formula.is_some());
        xml.push_str("</c>");
    }
    if previous_row.is_some() {
        xml.push_str("</row>");
    }
    xml.push_str("</sheetData>");
    if let Some(filter) = &sheet.range_filter {
        super::filters::write(&mut xml, filter)?;
    }
    for (index, rule) in sheet.highlight_rules.iter().enumerate() {
        let style = style_table.add_differential(&rule.colors);
        super::conditional::write_rule(&mut xml, rule, index + 1, style);
    }
    super::validation::write(&mut xml, sheet, validation_sources)?;
    if has_drawing {
        xml.push_str(r#"<drawing r:id="rId1"/>"#);
    }
    if tables > 0 {
        write!(xml, r#"<tableParts count="{tables}">"#).unwrap();
        for index in 0..tables {
            let relationship = index + usize::from(has_drawing) + 1;
            write!(xml, r#"<tablePart r:id="rId{relationship}"/>"#).unwrap();
        }
        xml.push_str("</tableParts>");
    }
    super::sparklines::write(&mut xml, sheet);
    xml.push_str("</worksheet>");
    Ok((xml, any_dynamic))
}

fn cell_attributes(xml: &mut String, cell: &Cell, formula: bool) {
    let kind = match (&cell.value, cell.error) {
        (_, Some(_)) => "e",
        (Scalar::Bool(_), _) => "b",
        (Scalar::Text(_), _) if formula => "str",
        (Scalar::Text(_), _) => "inlineStr",
        _ => return,
    };
    write!(xml, r#" t="{kind}""#).unwrap();
}

fn write_cache(xml: &mut String, cell: &Cell, formula: bool) {
    let error = match cell.error {
        Some(Error::Division) => "#DIV/0!",
        Some(Error::Value | Error::Circular | Error::Spill | Error::Calc) => "#VALUE!",
        Some(Error::Reference) => "#REF!",
        Some(Error::Name) => "#NAME?",
        Some(Error::Number) => "#NUM!",
        Some(Error::NotAvailable) => "#N/A",
        None => "",
    };
    if !error.is_empty() {
        write!(xml, "<v>{error}</v>").unwrap();
        return;
    }
    match &cell.value {
        Scalar::Number(number) => write!(xml, "<v>{number}</v>").unwrap(),
        Scalar::Bool(boolean) => write!(xml, "<v>{}</v>", u8::from(*boolean)).unwrap(),
        Scalar::Text(text) if !formula => {
            xml.push_str(r#"<is><t xml:space="preserve">"#);
            xml_text(xml, text);
            xml.push_str("</t></is>");
        }
        Scalar::Text(text) => {
            xml.push_str("<v>");
            xml_text(xml, text);
            xml.push_str("</v>");
        }
        Scalar::Empty => {}
    }
}

fn illegal_xml_character(ch: char) -> bool {
    matches!(ch, '\0'..='\u{8}' | '\u{b}'..='\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}')
}

fn xml_character(xml: &mut String, ch: char) {
    match ch {
        '&' => xml.push_str("&amp;"),
        '<' => xml.push_str("&lt;"),
        '>' => xml.push_str("&gt;"),
        '"' => xml.push_str("&quot;"),
        '\'' => xml.push_str("&apos;"),
        '\n' => xml.push_str("&#10;"),
        '\r' => xml.push_str("&#13;"),
        '\t' => xml.push_str("&#9;"),
        _ => xml.push(ch),
    }
}

// Workbook names and formula source use XML escaping without ST_Xstring rewriting.
pub(super) fn plain_xml(xml: &mut String, text: &str) {
    for ch in text.chars() {
        xml_character(xml, ch);
    }
}

// Cell text values use OOXML escaped strings.
pub(super) fn xml_text(xml: &mut String, text: &str) {
    for (offset, ch) in text.char_indices() {
        if illegal_xml_character(ch) {
            write!(xml, "_x{:04X}_", u32::from(ch)).unwrap();
        } else if ch == '_'
            && matches!(text.as_bytes().get(offset..offset + 7), Some([b'_', b'x' | b'X', a,b,c,d,b'_'])
                if [a,b,c,d].into_iter().all(u8::is_ascii_hexdigit))
        {
            xml.push_str("_x005F_");
        } else {
            xml_character(xml, ch);
        }
    }
}

struct Formula {
    text: String,
    root_sequence: bool,
}

fn name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'$')
}

fn quoted_end(bytes: &[u8], start: usize, quote: u8) -> Option<usize> {
    let mut end = start + 1;
    while let Some(&byte) = bytes.get(end) {
        end += 1;
        if byte == quote {
            if bytes.get(end) != Some(&quote) {
                return Some(end);
            }
            end += 1;
        }
    }
    None
}

fn export_formula(input: &str) -> Option<Formula> {
    if input.chars().any(illegal_xml_character) {
        return None;
    }
    let mut output = String::with_capacity(input.len());
    let mut previous_token = 0;
    let mut reference_start = 0;
    let mut qualifier = None;
    let mut root_sequence = false;
    let mut position = 0;
    let bytes = input.as_bytes();
    while let Some(&byte) = bytes.get(position) {
        let start = position;
        match byte {
            b'"' | b'\'' => {
                position = quoted_end(bytes, position, byte)?;
                // An Excel workbook qualifier can refer to an external file.
                if byte == b'\''
                    && input[position..].trim_start().starts_with('!')
                    && input[start + 1..position - 1].contains(['[', ']'])
                {
                    return None;
                }
                previous_token = output.len();
                output.push_str(&input[start..position]);
                qualifier = None;
            }
            b'!' => {
                qualifier = Some(previous_token);
                output.push('!');
                position += 1;
            }
            b'#' => {
                let errors = [
                    "#DIV/0!", "#VALUE!", "#REF!", "#NAME?", "#NUM!", "#N/A", "#SPILL!", "#CALC!",
                    "#CIRC!",
                ];
                if let Some(error) = errors.into_iter().find(|error| {
                    bytes
                        .get(start..start + error.len())
                        .is_some_and(|token| token.eq_ignore_ascii_case(error.as_bytes()))
                }) {
                    // A circular reference is a calculated Excel state, not an error literal.
                    if error == "#CIRC!" {
                        return None;
                    }
                    output.push_str(error);
                    position += error.len();
                } else {
                    let reference = output.split_off(reference_start);
                    write!(output, "_xlfn.ANCHORARRAY({})", reference.trim_end()).unwrap();
                    position += 1;
                }
                qualifier = None;
            }
            byte if name_byte(byte) => {
                position += 1;
                while bytes.get(position).is_some_and(|&byte| name_byte(byte)) {
                    position += 1;
                }
                let name = &input[start..position];
                previous_token = output.len();
                reference_start = qualifier.take().unwrap_or(previous_token);
                if input[position..].trim_start().starts_with('(') {
                    let function = name.to_ascii_uppercase();
                    match function.as_str() {
                        "SEQUENCE" => {
                            output.push_str("_xlfn.");
                            root_sequence |= input[..start].trim().is_empty();
                        }
                        "XLOOKUP" => output.push_str("_xlfn."),
                        "SUMPRODUCT" | "INDEX" | "MATCH" | "COUNTIF" | "COUNTIFS" | "SUMIF"
                        | "SUMIFS" | "SUM" | "SUBTOTAL" | "ISBLANK" | "AVERAGE" | "MIN" | "MAX"
                        | "COUNT" | "IF" | "IFERROR" => {}
                        // An unknown native function must not become active in Excel.
                        _ => return None,
                    }
                    output.push_str(&function);
                } else {
                    output.push_str(name);
                }
            }
            _ => {
                let ch = input[position..].chars().next()?;
                position += ch.len_utf8();
                output.push(ch);
                if !ch.is_whitespace() {
                    qualifier = None;
                }
            }
        }
    }
    Some(Formula {
        text: output,
        root_sequence,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_supported_function_and_reference_tokens_are_rewritten() {
        let formula =
            export_formula(r#"IF(TRUE,"SEQUENCE(A1#)",SUM('Mira''s Café'!$F$1#))"#).unwrap();
        assert_eq!(
            formula.text,
            r#"IF(TRUE,"SEQUENCE(A1#)",SUM(_xlfn.ANCHORARRAY('Mira''s Café'!$F$1)))"#
        );
        assert!(!formula.root_sequence);
        let array = export_formula("sequence (2,3)").unwrap();
        assert_eq!(array.text, "_xlfn.SEQUENCE (2,3)");
        assert!(array.root_sequence);
        assert_eq!(export_formula("COUNT(#ref!)").unwrap().text, "COUNT(#REF!)");
        assert_eq!(export_formula("#div/0!").unwrap().text, "#DIV/0!");
        assert!(!export_formula("SUM(SEQUENCE(2))").unwrap().root_sequence);
        let product = export_formula("sumproduct(SEQUENCE(2),A1#)").unwrap();
        assert_eq!(
            product.text,
            "SUMPRODUCT(_xlfn.SEQUENCE(2),_xlfn.ANCHORARRAY(A1))"
        );
        assert!(!product.root_sequence);
        assert!(export_formula(r#"IF(FALSE,WEBSERVICE("unused"),1)"#).is_none());
        assert!(export_formula("'[external.xlsx]Sheet'!A1").is_none());
        assert!(export_formula("\"\x01\"").is_none());
    }

    #[test]
    fn ooxml_literal_escapes_distinguish_controls_and_marker_strings() {
        let mut xml = String::new();
        xml_text(&mut xml, "<&\"'\n\x01 _x0041_ Ō");
        assert_eq!(xml, "&lt;&amp;&quot;&apos;&#10;_x0001_ _x005F_x0041_ Ō");
        xml.clear();
        plain_xml(&mut xml, "\"_x0041_\"");
        assert_eq!(xml, "&quot;_x0041_&quot;");
    }
}
