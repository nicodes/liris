use std::collections::HashSet;

use roxmltree::Node;

use super::super::super::{
    GRID_MAX_COLUMNS, GRID_MAX_TABLE_HEADER_BYTES, GRID_MAX_TABLES, GRID_TABLE_STYLES,
    table::{Table, check_header, check_info},
};
use super::{
    Address, Range, child,
    package::{Package, parse_xml, relationship_id},
    worksheet::decode_string,
};

const MAX_TABLE_PART_BYTES: usize = 512 * 1024;

fn unsupported(reason: &str) -> String {
    format!("{reason}; retry with --without-tables to recover worksheet data")
}

pub(super) fn relationships(root: Node<'_, '_>, ns: &str) -> Result<Vec<String>, String> {
    let Some(parts) = child(root, ns, "tableParts")? else {
        return Ok(Vec::new());
    };
    let declared = optional_u32(parts, "count")?;
    let mut ids = Vec::new();
    for part in parts.children().filter(Node::is_element) {
        if !part.has_tag_name((ns, "tablePart")) || part.children().any(|n| n.is_element()) {
            return Err("invalid XLSX worksheet table reference".into());
        }
        let id = relationship_id(part)?;
        if ids.iter().any(|other| other == id) {
            return Err("duplicate XLSX worksheet table relationship ID".into());
        }
        if ids.len() == GRID_MAX_TABLES {
            return Err(unsupported("XLSX tables exceed the workbook table limit"));
        }
        ids.push(id.to_owned());
    }
    if declared.is_some_and(|count| count as usize != ids.len()) {
        return Err("XLSX tableParts count does not match its references".into());
    }
    Ok(ids)
}

#[derive(Default)]
pub(super) struct Tables {
    parts: HashSet<String>,
    ids: HashSet<u32>,
}

impl Tables {
    pub(super) fn read_sheet(
        &mut self,
        package: &mut Package<'_>,
        sheet: &str,
        ids: &[String],
        ns: &str,
    ) -> Result<Vec<Table>, String> {
        if self.parts.len() + ids.len() > GRID_MAX_TABLES {
            return Err(unsupported("XLSX tables exceed the workbook table limit"));
        }
        let parts = package.part_relationships(sheet, "table")?;
        ids.iter()
            .enumerate()
            .map(|(index, id)| {
                let part = &parts
                    .get(id)
                    .ok_or("missing XLSX table relationship")?
                    .target;
                if !self.parts.insert(part.clone()) {
                    return Err("reused XLSX table part".into());
                }
                let content = package.read(part, MAX_TABLE_PART_BYTES)?;
                let (numeric_id, table) =
                    parse_table(&content, ns, format!("table-{}", index + 1))?;
                if !self.ids.insert(numeric_id) {
                    return Err("duplicate XLSX table numeric ID".into());
                }
                Ok(table)
            })
            .collect()
    }
}

fn optional_u32(node: Node<'_, '_>, attr: &str) -> Result<Option<u32>, String> {
    node.attribute(attr)
        .map(|v| {
            v.parse::<u32>()
                .map_err(|_| format!("invalid XLSX table {attr} attribute"))
        })
        .transpose()
}

fn positive_id(node: Node<'_, '_>) -> Result<u32, String> {
    optional_u32(node, "id")?
        .filter(|v| *v > 0)
        .ok_or_else(|| "missing or zero XLSX table ID".into())
}

fn flag(node: Node<'_, '_>, attr: &str, default: bool) -> Result<bool, String> {
    match node.attribute(attr) {
        None => Ok(default),
        Some("0" | "false") => Ok(false),
        Some("1" | "true") => Ok(true),
        _ => Err(format!("invalid XLSX table {attr} flag")),
    }
}

fn address(value: &str) -> Result<Address, String> {
    if let Ok(address) = Address::parse(value) {
        return Ok(address);
    }
    let value = value.strip_prefix('$').unwrap_or(value);
    let letters = value.bytes().take_while(u8::is_ascii_alphabetic).count();
    if (1..=3).contains(&letters) {
        let (column, row) = value.split_at(letters);
        let row = row.strip_prefix('$').unwrap_or(row);
        let column = column.bytes().fold(0u32, |sum, letter| {
            sum * 26 + u32::from(letter.to_ascii_uppercase() - b'A' + 1)
        });
        if column <= 16384
            && row.bytes().all(|byte| byte.is_ascii_digit())
            && row
                .parse::<u32>()
                .is_ok_and(|row| (1..=1_048_576).contains(&row))
        {
            return Err(unsupported(
                "XLSX table range is outside the supported grid",
            ));
        }
    }
    Err("invalid XLSX table address".into())
}

fn parse_table(xml: &str, ns: &str, id: String) -> Result<(u32, Table), String> {
    let document = parse_xml(xml, 4096)?;
    let root = document.root_element();
    if !root.has_tag_name((ns, "table")) {
        return Err("invalid XLSX table part root".into());
    }
    let numeric_id = positive_id(root)?;
    let name = root
        .attribute("displayName")
        .ok_or("missing XLSX table display name")?;
    if root.attribute("name").is_some_and(|value| value != name) {
        return Err("conflicting XLSX table name and display name".into());
    }
    check_info(&id, name, GRID_TABLE_STYLES[0])?;
    let range = root.attribute("ref").ok_or("missing XLSX table range")?;
    let (from, to) = range.split_once(':').unwrap_or((range, range));
    let a = address(from)?;
    let b = address(to)?;
    if a.row() > b.row() || a.col() > b.col() {
        return Err("reversed XLSX table range".into());
    }
    let range = Range::new(a, b);
    range.check_size().map_err(|error| unsupported(&error))?;

    let columns = child(root, ns, "tableColumns")?.ok_or("missing XLSX table columns")?;
    let expected = range.cols();
    if optional_u32(columns, "count")?.is_some_and(|value| value as usize != expected) {
        return Err("XLSX table column count does not match its range".into());
    }
    let mut numeric_columns = HashSet::new();
    let mut names = Vec::new();
    let mut unique_names = HashSet::new();
    let mut custom_column = false;
    for column in columns.children().filter(Node::is_element) {
        if !column.has_tag_name((ns, "tableColumn")) || names.len() >= GRID_MAX_COLUMNS as usize {
            return Err("unexpected XLSX table column element".into());
        }
        if !numeric_columns.insert(positive_id(column)?) {
            return Err("duplicate XLSX table column ID".into());
        }
        let heading = decode_string(
            column
                .attribute("name")
                .ok_or("missing XLSX table column name")?,
        )?;
        if heading.len() > GRID_MAX_TABLE_HEADER_BYTES {
            return Err(unsupported(
                "XLSX table column header exceeds the native limit",
            ));
        }
        check_header(&heading)?;
        if !unique_names.insert(heading.to_lowercase()) {
            return Err("duplicate XLSX table column name".into());
        }
        names.push(heading);
        custom_column |= column.children().any(|n| n.is_element())
            || column
                .attributes()
                .any(|attr| matches!(attr.name(), "totalsRowFunction" | "totalsRowLabel"));
    }
    if names.len() != expected {
        return Err("XLSX table columns do not match its range".into());
    }

    let header_count = optional_u32(root, "headerRowCount")?.unwrap_or(1);
    let totals_count = optional_u32(root, "totalsRowCount")?.unwrap_or(0);
    let totals_shown = flag(root, "totalsRowShown", false)?;
    let filter = child(root, ns, "autoFilter")?;
    if let Some(filter) = filter {
        let value = filter
            .attribute("ref")
            .ok_or("missing XLSX table filter range")?;
        let (from, to) = value.split_once(':').unwrap_or((value, value));
        let start = address(from)?;
        let end = address(to)?;
        if start != a
            || end.col() != b.col()
            || end.row() > b.row()
            || end.row() < start.row()
            || (totals_count == 0 && !totals_shown && end != b)
        {
            return Err("XLSX table filter range does not match its table".into());
        }
    }
    if header_count != 1
        || a.row() == b.row()
        || totals_count != 0
        || totals_shown
        || custom_column
        || filter.is_some_and(|node| node.children().any(|n| n.is_element()))
        || root.children().filter(Node::is_element).any(|n| {
            !["autoFilter", "tableColumns", "tableStyleInfo"]
                .iter()
                .any(|tag| n.has_tag_name((ns, *tag)))
        })
        || !matches!(root.attribute("tableType"), None | Some("worksheet"))
    {
        return Err(unsupported(
            "unsupported XLSX table headers, filters, totals or column features",
        ));
    }

    let style = child(root, ns, "tableStyleInfo")?;
    let palette = style
        .and_then(|node| node.attribute("name"))
        .unwrap_or(GRID_TABLE_STYLES[0]);
    let (banded_rows, banded_columns, first_column, last_column) = if let Some(style) = style {
        if style.children().any(|n| n.is_element()) {
            return Err("invalid nested XLSX table style".into());
        }
        (
            flag(style, "showRowStripes", false)?,
            flag(style, "showColumnStripes", false)?,
            flag(style, "showFirstColumn", false)?,
            flag(style, "showLastColumn", false)?,
        )
    } else {
        (true, false, false, false)
    };
    if !GRID_TABLE_STYLES.contains(&palette) {
        return Err(unsupported("unsupported XLSX table style"));
    }
    Ok((
        numeric_id,
        Table {
            id,
            range: range.canonical(),
            name: name.to_owned(),
            style: palette.to_owned(),
            banded_rows,
            banded_columns,
            first_column,
            last_column,
            columns: names,
        },
    ))
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read, Write};

    use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

    use super::*;
    use crate::Document;

    const NS: &str = super::super::NS;
    const REL_NS: &str = super::super::REL_NS;

    fn xml(style: &str) -> String {
        format!(
            r#"<table xmlns="{NS}" id="8" name="Items_x0041_" displayName="Items_x0041_" ref="A1:D2" totalsRowShown="0"><autoFilter ref="A1:D2"/><tableColumns count="4"><tableColumn id="4" name="001"/><tableColumn id="1" name="=SUM(A1)"/><tableColumn id="7" name="Quote &quot;&amp; Café&quot;"/><tableColumn id="11" name="_x005F_x0041_"/></tableColumns><tableStyleInfo name="{style}" showRowStripes="false" showColumnStripes="true" showFirstColumn="1" showLastColumn="0"/></table>"#
        )
    }

    fn workbook(table: String, chart_kind: &str, target: &str, table_count: usize) -> Vec<u8> {
        use super::super::charts::tests::{package, sample_chart};
        let chart = sample_chart(chart_kind, "Café!B2", "", "");
        let original = package(chart, "../charts/chart.xml", false);
        let mut base = ZipArchive::new(Cursor::new(original)).unwrap();
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let table_parts: String = (0..table_count)
            .map(|i| format!(r#"<tablePart r:id="tb{i}"/>"#))
            .collect();
        let links: String = (0..table_count)
            .map(|i| {
                format!(r#"<Relationship Id="tb{i}" Type="{REL_NS}/table" Target="{target}"/>"#)
            })
            .collect();
        for i in 0..base.len() {
            let mut part = base.by_index(i).unwrap();
            let name = part.name().unwrap().into_owned();
            let mut content = String::new();
            part.read_to_string(&mut content).unwrap();
            if name == "xl/a.xml" {
                content = content.replace("<sheetData>",r#"<sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>001</t></is></c><c r="B1" t="inlineStr"><is><t>=SUM(A1)</t></is></c><c r="C1" t="inlineStr"><is><t>Quote "&amp; Café"</t></is></c><c r="D1" t="inlineStr"><is><t>_x005F_x0041_</t></is></c></row>"#);
                content = content.replace("</worksheet>",&format!(r#"<tableParts xmlns:r="{REL_NS}" count="{table_count}">{table_parts}</tableParts></worksheet>"#));
            }
            if name == "xl/_rels/a.xml.rels" {
                content = content.replace("</Relationships>", &format!("{links}</Relationships>"));
            }
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        zip.start_file("xl/tables/table.xml", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(table.as_bytes()).unwrap();
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn imports_table_and_chart_with_live_cells_and_literal_headers() {
        let bytes = workbook(xml("TableStyleMedium4"), "barChart", "tables/table.xml", 1);
        let mut doc = Document::from_xlsx(&bytes).unwrap();
        let view = doc.sheet_table("sheet-1", "table-1").unwrap();
        assert_eq!(view["table"]["name"], "Items_x0041_");
        assert_eq!(
            view["table"]["columns"],
            serde_json::json!(["001", "=SUM(A1)", "Quote \"& Café\"", "_x0041_"])
        );
        assert_eq!(view["table"]["style"], "TableStyleMedium4");
        assert_eq!(view["table"]["banded_columns"], true);
        assert_eq!(view["table"]["first_column"], true);
        assert_eq!(view["rows"][0][1]["value"], 3.0);
        assert_eq!(
            doc.sheet_chart("sheet-1", "sample").unwrap()["series"][0]["values"][0],
            3.0
        );
        doc.edit(&[
            serde_json::json!({"op":"set_cell","sheet":"sheet-1","cell":"B2","input":"=6+8"}),
        ])
        .unwrap();
        assert_eq!(
            doc.sheet_table("sheet-1", "table-1").unwrap()["rows"][0][1]["value"],
            14.0
        );
        assert_eq!(
            doc.sheet_chart("sheet-1", "sample").unwrap()["series"][0]["values"][0],
            14.0
        );
    }

    #[test]
    fn chart_and_table_fallbacks_are_explicit_and_independent() {
        let table_only = workbook(
            xml("TableStyleMedium4"),
            "pieChart",
            "/xl/tables/table.xml",
            1,
        );
        assert!(
            Document::from_xlsx(&table_only)
                .err()
                .unwrap()
                .contains("--without-charts")
        );
        let doc = Document::from_xlsx_without_charts(&table_only).unwrap();
        assert!(doc.sheet_table("sheet-1", "table-1").is_ok());

        let chart_only = workbook(xml("TableStyleDark4"), "barChart", "tables/table.xml", 1);
        assert!(
            Document::from_xlsx(&chart_only)
                .err()
                .unwrap()
                .contains("--without-tables")
        );
        let doc = Document::from_xlsx_with_options(&chart_only, false, true).unwrap();
        assert!(doc.sheet_table("sheet-1", "table-1").is_err());
        assert!(doc.sheet_chart("sheet-1", "sample").is_ok());

        let both = workbook(xml("TableStyleDark4"), "pieChart", "tables/table.xml", 1);
        assert!(
            Document::from_xlsx_with_options(&both, false, true)
                .err()
                .unwrap()
                .contains("--without-charts")
        );
        assert!(
            Document::from_xlsx_with_options(&both, true, false)
                .err()
                .unwrap()
                .contains("--without-tables")
        );
        assert!(Document::from_xlsx_with_options(&both, true, true).is_ok());
    }

    #[test]
    fn totals_and_active_filters_offer_recovery_but_malformed_references_do_not() {
        let source = xml("TableStyleMedium2");
        let totals = source
            .replace(
                "totalsRowShown=\"0\"",
                "totalsRowShown=\"1\" totalsRowCount=\"1\"",
            )
            .replace("ref=\"A1:D2\"", "ref=\"A1:D3\"")
            .replace("autoFilter ref=\"A1:D3\"", "autoFilter ref=\"A1:D2\"");
        let criteria = source.replace(r#"<autoFilter ref="A1:D2"/>"#,
            r#"<autoFilter ref="A1:D2"><filterColumn colId="0"><filters><filter val="001"/></filters></filterColumn></autoFilter>"#);
        for unsupported in [totals, criteria] {
            let error = parse_table(&unsupported, NS, "table-1".into())
                .err()
                .unwrap();
            assert!(error.contains("--without-tables"), "{error}");
        }
        let malformed = source.replace("A1:D2", "xD:D2");
        let error = parse_table(&malformed, NS, "table-1".into()).err().unwrap();
        assert!(!error.contains("--without-tables"), "{error}");
        let duplicate = source.replace("_x005F_x0041_", "quote &quot;&amp; CAFÉ&quot;");
        let error = parse_table(&duplicate, NS, "table-1".into()).err().unwrap();
        assert!(
            error.contains("duplicate XLSX table column name"),
            "{error}"
        );
    }

    #[test]
    fn rejects_unsafe_targets_duplicate_parts_and_inconsistent_headers() {
        for (table, target, count) in [
            (xml("TableStyleMedium2"), "../../../outside.xml", 1),
            (xml("TableStyleMedium2"), "tables/table.xml", 2),
            (
                xml("TableStyleMedium2").replace("001", "009"),
                "tables/table.xml",
                1,
            ),
            (
                xml("TableStyleMedium2").replace("A1:D2", "A1:D!"),
                "tables/table.xml",
                1,
            ),
        ] {
            let bytes = workbook(table, "barChart", target, count);
            let error = Document::from_xlsx(&bytes).err().unwrap();
            assert!(!error.contains("--without-tables"), "{error}");
        }
        let bytes = workbook(
            xml("TableStyleMedium2"),
            "barChart",
            "tables/table.xml",
            GRID_MAX_TABLES + 1,
        );
        assert!(
            Document::from_xlsx(&bytes)
                .err()
                .unwrap()
                .contains("--without-tables")
        );
    }
}
