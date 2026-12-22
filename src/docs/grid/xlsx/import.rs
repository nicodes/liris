use std::collections::{BTreeMap, HashSet};

use roxmltree::Node;

use super::super::{
    Address, Document, GRID_MAX_CELLS, GRID_MAX_COLUMNS, GRID_MAX_INPUT_BYTES, GRID_MAX_ROWS,
    GRID_MAX_SHEETS, GRID_MAX_STYLED_CELLS, GRID_MAX_TOTAL_INPUT_BYTES, Range, Scalar, evaluate,
    format::CellStyle,
    formula::{self, Expr},
    macros::WorkbookMacros,
    validate_input,
};

mod charts;
mod package;
mod styles;
mod tables;
mod worksheet;
pub(super) fn decode_filter_value(text: &str) -> Result<String, String> {
    worksheet::decode_string(text)
}
use package::{MAX_MANIFEST, MAX_PART, Package, REL_NS, STRICT_REL_NS, VBA_REL, parse_xml};
use styles::Styles;
use worksheet::{Totals, parse_sheet, shared_strings};

const NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const STRICT_NS: &str = "http://purl.oclc.org/ooxml/spreadsheetml/main";

impl Document {
    /// Opens an XLSX workbook as editable cells, styles and supported charts and tables.
    pub fn from_xlsx(bytes: &[u8]) -> Result<Self, String> {
        Self::from_xlsx_with_options(bytes, false, false)
    }

    /// Opens XLSX cells and styles without processing chart drawings.
    pub fn from_xlsx_without_charts(bytes: &[u8]) -> Result<Self, String> {
        Self::from_xlsx_with_options(bytes, true, false)
    }

    /// Opens XLSX, optionally skipping chart or table definitions independently.
    pub fn from_xlsx_with_options(
        bytes: &[u8],
        without_charts: bool,
        without_tables: bool,
    ) -> Result<Self, String> {
        Self::from_ooxml_workbook(bytes, without_charts, without_tables, false, false)
    }

    /// Opens an XLSM workbook while retaining one opaque VBA project as binary data.
    pub fn from_xlsm(
        bytes: &[u8],
        without_charts: bool,
        without_tables: bool,
        preserve_vba: bool,
    ) -> Result<Self, String> {
        Self::from_ooxml_workbook(bytes, without_charts, without_tables, true, preserve_vba)
    }

    fn from_ooxml_workbook(
        bytes: &[u8],
        without_charts: bool,
        without_tables: bool,
        xlsm: bool,
        preserve_vba: bool,
    ) -> Result<Self, String> {
        let mut package = Package::open(bytes, xlsm)?;
        let roots = package.relationships("")?;
        let mut main_parts = roots.values().filter(|part| part.kind == "officeDocument");
        let workbook = &main_parts
            .next()
            .ok_or("missing XLSX workbook relationship")?
            .target;
        if main_parts.next().is_some() {
            return Err("multiple XLSX workbook relationships".into());
        }
        let declared_vba = package.check_workbook_type(workbook, xlsm)?;
        let parts = package.relationships(workbook)?;
        if parts.values().any(|part| {
            part.kind == "externalLink"
                || part.kind == "vbaProject"
                || part.kind.ends_with("/vbaProjectSignature")
        }) {
            return Err("external links and macros are unsupported in XLSX".into());
        }
        let mut vba_parts = parts.values().filter(|part| part.kind == VBA_REL);
        let vba = if xlsm {
            package.vba(declared_vba, vba_parts.next())?
        } else if vba_parts.next().is_some() {
            return Err("VBA requires an explicit XLSM import".into());
        } else {
            None
        };
        if vba_parts.next().is_some() {
            return Err("XLSM has multiple VBA project relationships".into());
        }
        if vba.is_some() && !preserve_vba {
            return Err("XLSM contains opaque VBA. Explicitly confirm retention with --preserve-vba or the Studio import prompt.".into());
        }
        let xml = package.read(workbook, MAX_MANIFEST)?;
        let xml = parse_xml(&xml, 8192)?;
        let root = xml.root_element();
        let ns = root
            .tag_name()
            .namespace()
            .filter(|ns| matches!(*ns, NS | STRICT_NS))
            .ok_or("invalid XLSX spreadsheet namespace")?;
        if !root.has_tag_name((ns, "workbook")) {
            return Err("invalid XLSX workbook".into());
        }
        if let Some(properties) = child(root, ns, "workbookPr")? {
            match properties.attribute("date1904") {
                None | Some("0" | "false") => {}
                Some("1" | "true") => return Err("XLSX 1904 date system is unsupported. Use a workbook with the Excel 1900 date system.".into()),
                _ => return Err("invalid XLSX date1904 Boolean".into()),
            }
        }
        if child(root, ns, "externalReferences")?.is_some() {
            return Err("external XLSX workbook links are unsupported".into());
        }
        let sheets = child(root, ns, "sheets")?.ok_or("XLSX workbook lacks sheets")?;
        let validation_sources = super::validation::ImportSources::new(
            sheets
                .children()
                .filter(Node::is_element)
                .map(|sheet| sheet.attribute("name").unwrap_or_default().to_owned())
                .collect(),
            child(root, ns, "definedNames")?,
            ns,
        );
        let mut strings_parts = parts.values().filter(|part| part.kind == "sharedStrings");
        let strings = match strings_parts.next() {
            Some(part) => shared_strings(&package.read(&part.target, MAX_PART)?, ns)?,
            None => Vec::new(),
        };
        if strings_parts.next().is_some() {
            return Err("multiple XLSX shared string tables".into());
        }

        let mut style_parts = parts.values().filter(|part| part.kind == "styles");
        let styles = match style_parts.next() {
            Some(part) => Styles::parse(&package.read(&part.target, MAX_PART)?, ns)?,
            None => Styles::default(),
        };
        if style_parts.next().is_some() {
            return Err("multiple XLSX stylesheet relationships".into());
        }

        let mut document = Self::new_docs()?;
        let mut seen_targets = HashSet::new();
        let mut code_names = Vec::new();
        let mut stored_hidden_rows = Vec::new();
        let mut totals = Totals::default();
        let mut charts = charts::Charts::default();
        let mut tables = tables::Tables::default();
        for (index, sheet) in sheets.children().filter(Node::is_element).enumerate() {
            if index == GRID_MAX_SHEETS {
                return Err(format!("XLSX exceeds the {GRID_MAX_SHEETS} sheet limit"));
            }
            if !sheet.has_tag_name((ns, "sheet")) {
                return Err("unsupported item in XLSX sheet list".into());
            }
            let name = sheet.attribute("name").ok_or("missing XLSX sheet name")?;
            if vba.is_some() && !matches!(sheet.attribute("state"), None | Some("visible")) {
                return Err("XLSM VBA retention requires visible worksheets".into());
            }
            let rel = sheet
                .attribute((REL_NS, "id"))
                .or_else(|| sheet.attribute((STRICT_REL_NS, "id")))
                .ok_or("missing XLSX worksheet relationship ID")?;
            let part = parts
                .get(rel)
                .filter(|part| part.kind == "worksheet")
                .ok_or("missing or unsupported XLSX worksheet part")?;
            if !seen_targets.insert(part.target.as_str()) {
                return Err("duplicate XLSX worksheet part".into());
            }
            document.add_sheet(format!("sheet-{}", index + 1), Some(name.to_owned()))?;
            let source = package.read(&part.target, MAX_PART)?;
            if vba.is_some() {
                let ws = parse_xml(&source, 300_000)?;
                let ws = ws.root_element();
                if child(ws, ns, "oleObjects")?.is_some()
                    || child(ws, ns, "controls")?.is_some()
                    || child(ws, ns, "legacyDrawing")?.is_some()
                {
                    return Err(
                        "XLSM worksheet contains unsupported active or legacy controls".into(),
                    );
                }
                code_names.push(
                    child(ws, ns, "sheetPr")?
                        .and_then(|part| part.attribute("codeName"))
                        .map(str::to_owned),
                );
            }
            let imported = parse_sheet(
                &source,
                (ns, name),
                &strings,
                &styles,
                &mut totals,
                (!without_charts, !without_tables),
                validation_sources.site(index),
            )
            .map_err(|error| format!("XLSX sheet {name:?}: {error}"))?;
            let sheet = &mut document.docs.as_mut().expect("new Docs project").sheets[index];
            sheet.cells = imported.cells;
            sheet.sparklines = imported.sparklines;
            sheet.styles = imported.styles;
            sheet.list_validation = imported.list_validation;
            sheet.highlight_rules = imported.highlight_rules;
            sheet.freeze_panes = imported.freeze_panes;
            sheet.range_filter = imported.range_filter;
            sheet.xlsx_source_merges = imported.source_merges;
            stored_hidden_rows.push(imported.hidden_rows);
            sheet.outline = imported.outline;
            sheet.freeze_import_warning = imported.freeze_import_warning;
            if !imported.tables.is_empty() {
                sheet.tables = tables
                    .read_sheet(&mut package, &part.target, &imported.tables, ns)
                    .map_err(|error| format!("XLSX sheet {name:?}: {error}"))?;
            }
            if let Some(drawing) = imported.drawing {
                sheet.charts = charts
                    .read_sheet(&mut package, &part.target, &drawing, name)
                    .map_err(|error| format!("XLSX sheet {name:?}: {error}"))?;
            }
        }
        if seen_targets.is_empty() {
            return Err("XLSX workbook contains no worksheets".into());
        }
        let docs = document.docs.as_mut().expect("new Docs project");
        if let Some(vba) = vba {
            let code_name = child(root, ns, "workbookPr")?
                .and_then(|part| part.attribute("codeName"))
                .map(str::to_owned);
            docs.workbook_macros = Some(WorkbookMacros::new(
                vba,
                code_name,
                &docs.sheets,
                code_names,
            )?);
        }
        docs.grid_dirty = true;
        docs.calculate_grid()?;
        let manual_rows = docs
            .sheets
            .iter()
            .zip(docs.calculated_grid()?)
            .zip(stored_hidden_rows)
            .map(|((sheet, cells), stored)| {
                super::filters::classify_rows(&stored, &sheet.filtered_rows(cells)?)
                    .map_err(|error| format!("XLSX sheet {:?}: {error}", sheet.name))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let mut has_hidden = false;
        for (sheet, rows) in docs.sheets.iter_mut().zip(manual_rows) {
            has_hidden |= !rows.is_empty();
            sheet.manually_hidden_rows = rows;
        }
        if has_hidden {
            docs.grid_dirty = true;
            docs.calculate_grid()?;
        }
        Ok(document)
    }
}

fn child<'a, 'input>(
    node: Node<'a, 'input>,
    ns: &str,
    name: &str,
) -> Result<Option<Node<'a, 'input>>, String> {
    let mut iter = node.children().filter(|node| node.has_tag_name((ns, name)));
    let first = iter.next();
    if iter.next().is_some() {
        return Err(format!("duplicate XLSX {name} element"));
    }
    Ok(first)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{Cursor, Write};
    use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

    pub(super) fn workbook(cells: &str, shared: &str, macro_enabled: bool) -> Vec<u8> {
        workbook_with_styles(cells, shared, macro_enabled, None)
    }

    fn workbook_with_styles(
        cells: &str,
        shared: &str,
        macro_enabled: bool,
        styles: Option<&str>,
    ) -> Vec<u8> {
        workbook_with_style_properties(cells, shared, macro_enabled, styles, "")
    }

    fn workbook_with_style_properties(
        cells: &str,
        shared: &str,
        macro_enabled: bool,
        styles: Option<&str>,
        properties: &str,
    ) -> Vec<u8> {
        let mime = if macro_enabled {
            "application/vnd.ms-excel.sheet.macroEnabled.main+xml"
        } else {
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"
        };
        let types = format!(
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/xl/book.xml" ContentType="{mime}"/></Types>"#
        );
        let roots = format!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="main" Type="{REL_NS}/officeDocument" Target="xl/book.xml"/></Relationships>"#
        );
        let style_relationship = if styles.is_some() {
            format!(
                r#"<Relationship Id="styles" Type="{REL_NS}/styles" Target="/xl/types/cell-style.xml"/>"#
            )
        } else {
            String::new()
        };
        let rels = format!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="first" Type="{REL_NS}/worksheet" Target="a.xml"/><Relationship Id="strings" Type="{REL_NS}/sharedStrings" Target="words.xml"/><Relationship Id="second" Type="{REL_NS}/worksheet" Target="/xl/b.xml"/>{style_relationship}</Relationships>"#
        );
        let book = format!(
            r#"<workbook xmlns="{NS}" xmlns:r="{REL_NS}">{properties}<sheets><sheet name="Café" sheetId="7" r:id="first"/><sheet name="Mix &amp; café" sheetId="2" r:id="second"/></sheets></workbook>"#
        );
        let first =
            format!(r#"<worksheet xmlns="{NS}"><sheetData>{cells}</sheetData></worksheet>"#);
        let second = format!(r#"<worksheet xmlns="{NS}"><sheetData/></worksheet>"#);
        let strings = format!(r#"<sst xmlns="{NS}">{shared}</sst>"#);
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (path, xml, compression) in [
            ("[Content_Types].xml", types, CompressionMethod::Stored),
            ("_rels/.rels", roots, CompressionMethod::Stored),
            ("xl/_rels/book.xml.rels", rels, CompressionMethod::Stored),
            ("xl/book.xml", book, CompressionMethod::Stored),
            ("xl/a.xml", first, CompressionMethod::Deflated),
            ("xl/b.xml", second, CompressionMethod::Stored),
            ("xl/words.xml", strings, CompressionMethod::Deflated),
        ] {
            zip.start_file(
                path,
                SimpleFileOptions::default().compression_method(compression),
            )
            .unwrap();
            zip.write_all(xml.as_bytes()).unwrap();
        }
        if let Some(styles) = styles {
            zip.start_file("xl/types/cell-style.xml", SimpleFileOptions::default())
                .unwrap();
            zip.write_all(styles.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn retains_opaque_custom_codes_and_builtin_ids_and_refuses_1904_epoch() {
        let styles = format!(
            r#"<styleSheet xmlns="{NS}">
            <numFmts><numFmt numFmtId="164" formatCode="&quot;&lt;A&amp;B&gt;&quot;0"/>
                <numFmt numFmtId="165" formatCode="[h]:mm"/></numFmts>
            <cellXfs><xf/><xf numFmtId="164"/><xf numFmtId="165"/><xf numFmtId="11"/><xf numFmtId="14"/></cellXfs>
            </styleSheet>"#
        );
        let cells = r#"<row><c r="A1" s="1"><v>12</v></c><c r="B1" s="2"><v>1.5</v></c>
            <c r="C1" s="3"><v>100</v></c><c r="D1" s="4"><v>60</v></c></row>"#;
        let bytes = workbook_with_style_properties(
            cells,
            "",
            false,
            Some(&styles),
            r#"<workbookPr date1904="false"/>"#,
        );
        let workbook = Document::from_xlsx(&bytes).unwrap();
        let range = workbook.sheet_range("sheet-1", "A1:D1").unwrap();
        assert_eq!(range["styles"]["A1"]["format_code"], r#""<A&B>"0"#);
        assert_eq!(range["styles"]["B1"]["format_code"], "[h]:mm");
        assert_eq!(range["styles"]["C1"]["xlsx_format_id"], 11);
        assert_eq!(range["rows"][0][3]["display"], "2/29/00");
        for col in 0..3 {
            assert!(range["rows"][0][col].get("display").is_none());
            assert!(range["rows"][0][col]["display_warning"].is_string());
        }
        let reopened = Document::from_xlsx(&workbook.export_xlsx().unwrap()).unwrap();
        assert_eq!(reopened.sheet_range("sheet-1", "A1:D1").unwrap(), range);

        let epoch = workbook_with_style_properties(
            cells,
            "",
            false,
            Some(&styles),
            r#"<workbookPr date1904="1"/>"#,
        );
        assert!(
            Document::from_xlsx(&epoch)
                .err()
                .unwrap()
                .contains("1904 date system")
        );
    }

    #[test]
    fn reads_proven_scalar_index_array_wrappers_without_accepting_array_selection() {
        let rows = r#"<row r="1"><c r="A1"><v>5</v></c><c r="B1"><v>11</v></c>
            <c r="C1" cm="1"><f t="array" ref="C1">INDEX(A1:B1,"1","2")</f><v>0</v></c>
            <c r="D1" cm="1" t="e"><f t="array" ref="D1">INDEX(A1:B1,-1,2)</f><v>#VALUE!</v></c>
            </row>"#;
        let book = Document::from_xlsx(&workbook(rows, "", false)).unwrap();
        let state = book.sheet_range("sheet-1", "C1:D1").unwrap();
        assert_eq!(state["rows"][0][0]["value"], 11.0);
        assert_eq!(state["rows"][0][1]["error"], "#VALUE!");
        for (reference, formula) in [
            ("C1:D1", "INDEX(A1:B1,1,2)"),
            ("C1", "INDEX(A1:B2,1)"),
            ("C1", "INDEX(A1:B2,1,0)"),
            ("C1", "INDEX(A1:B2,1,A1)"),
            ("C1", "XLOOKUP(5,A1:A2,A1:B2)"),
        ] {
            let rows = format!(
                r#"<row r="1"><c r="C1"><f t="array" ref="{reference}">{formula}</f><v>0</v></c></row>"#
            );
            assert!(
                Document::from_xlsx(&workbook(&rows, "", false))
                    .err()
                    .unwrap()
                    .contains("unsupported array formula")
            );
        }
    }

    #[test]
    fn imports_direct_cell_styles_on_values_blank_cells_and_spill_children() {
        let styles = format!(
            r#"<styleSheet xmlns="{NS}">
            <numFmts count="3">
              <numFmt numFmtId="164" formatCode="&quot;$&quot;#,##0.000"/>
              <numFmt numFmtId="165" formatCode="0.0%"/>
              <numFmt numFmtId="166" formatCode="yyyy-mm-dd"/>
            </numFmts>
            <fonts count="2"><font/><font><b/><i val="true"/><u val="single"/><strike/><color rgb="ff22abec"/></font></fonts>
            <fills count="2"><fill><patternFill patternType="none"/></fill>
              <fill><patternFill patternType="solid"><fgColor rgb="FFAABBCC"/></patternFill></fill></fills>
            <cellXfs count="5"><xf/><xf fontId="1" fillId="1" numFmtId="164"><alignment horizontal="center"/></xf>
            <xf numFmtId="165"/><xf numFmtId="166"/><xf fontId="1" applyFont="0" fillId="1" applyFill="0"/></cellXfs>
            </styleSheet>"#
        );
        let rows = r#"<row r="1">
          <c r="A1" s="1"><v>-1234.55</v></c>
          <c r="B1" s="1"/>
          <c r="C1" s="2"><f t="array" ref="C1:D1">_xlfn.SEQUENCE(1,2,0.1,0.05)</f><v>777</v></c>
          <c r="D1" s="2"><v>999</v></c>
          <c r="E1" s="3"><v>45000</v></c>
          <c r="F1" s="4"><v>11</v></c>
          </row>"#;
        let bytes = workbook_with_styles(rows, "", false, Some(&styles));
        let doc = Document::from_xlsx(&bytes).unwrap();
        let range = doc.sheet_range("sheet-1", "A1:F1").unwrap();
        assert_eq!(range["rows"][0][0]["display"], "-$1,234.550");
        assert!(range["rows"][0][1].is_null());
        assert_eq!(
            range["styles"]["A1"],
            json!({"bold":true,"italic":true,"underline":true,"strike":true,"color":"#22ABEC","fill":"#AABBCC","align":"center","number_format":"currency","decimals":3})
        );
        assert_eq!(range["styles"]["B1"], range["styles"]["A1"]);
        assert_eq!(range["rows"][0][3]["spill_from"], "C1");
        assert_eq!(range["rows"][0][3]["display"], "15.0%");
        assert_eq!(
            range["styles"]["D1"],
            json!({"number_format":"percent","decimals":1})
        );
        assert_eq!(
            range["styles"]["E1"],
            json!({"number_format":"custom","format_code":"yyyy-mm-dd"})
        );
        assert_eq!(range["rows"][0][4]["display"], "2023-03-15");
        assert!(range["styles"].get("F1").is_none());
        assert_eq!(range["rows"][0][4]["value"], 45000.0);
        let reopened = Document::from_xlsx(&doc.export_xlsx().unwrap()).unwrap();
        assert_eq!(reopened.sheet_range("sheet-1", "A1:F1").unwrap(), range);
    }

    #[test]
    fn rejects_malformed_style_tables_and_out_of_range_references() {
        let row = r#"<row><c r="A1" s="1"><v>42</v></c></row>"#;
        for body in [
            r#"<cellXfs><xf/></cellXfs>"#,
            r#"<cellXfs><xf/><xf fontId="1"/></cellXfs>"#,
            r#"<cellXfs><xf/><xf fillId="1"/></cellXfs>"#,
            r#"<cellXfs><xf/><xf numFmtId="164"/></cellXfs>"#,
            r#"<cellXfs><xf/><xf xfId="1"/></cellXfs>"#,
            r#"<cellXfs count="3"><xf/><xf/></cellXfs>"#,
            r#"<cellXfs><xf/><xf/></cellXfs><cellXfs><xf/></cellXfs>"#,
            r#"<numFmts><numFmt numFmtId="164" formatCode="0"/><numFmt numFmtId="164" formatCode="0.00"/></numFmts><cellXfs><xf/><xf/></cellXfs>"#,
        ] {
            let styles = format!(r#"<styleSheet xmlns="{NS}">{body}</styleSheet>"#);
            assert!(
                Document::from_xlsx(&workbook_with_styles(row, "", false, Some(&styles))).is_err(),
                "{body}"
            );
        }
        assert!(Document::from_xlsx(&workbook(row, "", false)).is_err());
        let zero = r#"<row><c r="A1" s="0"><v>42</v></c></row>"#;
        assert_eq!(
            Document::from_xlsx(&workbook(zero, "", false))
                .unwrap()
                .sheet_range("sheet-1", "A1")
                .unwrap()["rows"][0][0]["value"],
            42.0
        );
    }
    #[test]
    fn imports_editable_ordered_workbook_with_literal_values_and_live_spills() {
        let bytes = workbook(
            r#"<row r="1">
                <c r="A1" t="s"><v>0</v></c>
                <c r="B1" t="inlineStr"><is><t xml:space="preserve"> leading_x000D_🪻</t></is></c>
                <c r="C1" t="inlineStr"><is><t>001</t></is></c>
                <c r="D1" t="b"><v>1</v></c>
                <c r="F1"><f t="array" ref="F1:G2">_xlfn.SEQUENCE(D1+1,2,5,3)</f><v>555</v></c>
                <c r="G1"><v>888</v></c>
                <c r="H1"><f>SUM(_xlfn.ANCHORARRAY(F1))</f><v>2345</v></c>
                <c r="I1" t="str"><f>"_xlfn.ANCHORARRAY(F1)"</f><v>stale</v></c>
               </row><row r="2"><c r="F2"><v>100</v></c><c r="G2"><v>100</v></c></row>"#,
            r#"<si><r><t>=</t></r><r><t>1+1</t></r></si>"#,
            false,
        );
        let project = Document::from_xlsx(&bytes).unwrap();
        let view = project.inspect();
        let sheets = view["docs"]["sheets"].as_array().unwrap();
        assert_eq!(sheets[0]["id"], "sheet-1");
        assert_eq!(sheets[0]["name"], "Café");
        assert_eq!(sheets[1]["id"], "sheet-2");
        assert_eq!(sheets[1]["name"], "Mix & café");
        let cells = &sheets[0]["cells"];
        assert_eq!(cells["A1"]["value"], "=1+1");
        assert_eq!(cells["B1"]["value"], " leading\r🪻");
        assert_eq!(cells["C1"]["value"], "001");
        assert_eq!(cells["D1"]["value"], true);
        assert_eq!(cells["F1"]["input"], "=SEQUENCE(D1+1,2,5,3)");
        assert_eq!(cells["G2"]["value"].as_f64(), Some(14.0));
        assert_eq!(cells["G2"]["spill_from"], "F1");
        assert_eq!(cells["H1"]["value"].as_f64(), Some(38.0));
        assert_eq!(cells["I1"]["value"], "_xlfn.ANCHORARRAY(F1)");
        let persisted = serde_json::to_value(project).unwrap();
        assert!(persisted["docs"]["sheets"][0]["cells"].get("G2").is_none());
        let reloaded: Document = serde_json::from_value(persisted).unwrap();
        assert_eq!(reloaded.inspect()["docs"], view["docs"]);
    }

    #[test]
    fn expands_shared_formula_members_and_ignores_stale_formula_caches() {
        let bytes = workbook(
            r#"<row><c><v>3</v></c><c><v>2</v></c><c><v>4</v></c></row>
               <row><c><v>1</v></c><c><v>5</v></c><c><v>9</v></c>
                 <c r="D2"><f t="shared" si="7" ref="D2:E3">SUM(A2:B2)+$A2*B$1+$A$1+IF("A1"="A1",'Mix &amp; café'!B2,0)</f><v>123</v></c>
                 <c r="E2"><f t="shared" si="7"/><v>123</v></c></row>
               <row><c><v>2</v></c><c><v>7</v></c><c><v>11</v></c>
                 <c r="D3"><f t="shared" si="7"/><v>123</v></c>
                 <c r="E3"><f t="shared" si="7"/><v>123</v></c></row>"#,
            "",
            false,
        );
        let doc = Document::from_xlsx(&bytes).unwrap();
        let view = doc.inspect();
        let cells = &view["docs"]["sheets"][0]["cells"];
        assert_eq!(
            cells["E3"]["input"],
            r#"=SUM(B3:C3)+$A3*C$1+$A$1+IF("A1"="A1",'Mix & café'!C3,0)"#,
        );
        assert_eq!(cells["D2"]["value"].as_f64(), Some(11.0));
        assert_eq!(cells["E3"]["value"].as_f64(), Some(29.0));
        let reopened = Document::from_xlsx(&doc.export_xlsx().unwrap()).unwrap();
        assert_eq!(reopened.inspect()["docs"], view["docs"]);
    }

    #[test]
    fn rejects_invalid_shared_formula_members() {
        for (source, expected) in [
            (
                r#"<row><c><f t="shared" ref="A1">1</f></c></row>"#,
                "invalid XLSX shared formula ID",
            ),
            (
                r#"<row><c><f t="shared" si="3"/></c></row>"#,
                "missing XLSX shared formula master",
            ),
            (
                r#"<row><c><f t="shared" si="3" ref="A1:B1">1</f></c><c><f t="shared" si="3" ref="A1:B1">2</f></c></row>"#,
                "duplicate XLSX shared formula master",
            ),
            (
                r#"<row><c><f t="shared" si="3" ref="B1">1</f></c></row>"#,
                "master lies outside",
            ),
            (
                r#"<row><c><f t="shared" si="3" ref="A1">1</f></c><c><f t="shared" si="3"/></c></row>"#,
                "slave lies outside",
            ),
            (
                r#"<row><c><f t="shared" si="3" ref="A1:B1">1</f></c><c><f t="shared" si="3">2</f></c></row>"#,
                "ambiguous XLSX shared formula slave",
            ),
            (
                r#"<row><c><f t="shared" si="3" ref="A1:B1">IV1</f></c><c><f t="shared" si="3"/></c></row>"#,
                "grid bounds",
            ),
        ] {
            let error = Document::from_xlsx(&workbook(source, "", false)).unwrap_err();
            assert!(error.contains(expected), "{error}");
        }
    }

    #[test]
    fn rejects_unsupported_and_malformed_workbook_data() {
        for (source, expected) in [
            (r#"<row><c t="s"><v>1</v></c></row>"#, "shared string"),
            (r#"<row><c t="b"><v>yes</v></c></row>"#, "cell type"),
            (r#"<row><c t="n"><v>NaN</v></c></row>"#, "finite"),
            (
                r#"<row><c><f t="shared" si="1">1+2</f></c></row>"#,
                "shared",
            ),
            (r#"<row><c><f>A1+</f></c></row>"#, "formula"),
            (
                r#"<row><c><f t="array" ref="A1:B2">SUM(1)</f></c></row>"#,
                "array formula",
            ),
            (
                r#"<row><c><f t="array" ref="A1:B1">SEQUENCE(1,2)</f></c><c><f>1</f></c></row>"#,
                "dynamic array cache",
            ),
            (r#"<row><c r="A1"/><c r="A1"/></row>"#, "duplicate"),
            (r#"<row><c r="XFD1048576"><v>1</v></c></row>"#, "address"),
        ] {
            let error = Document::from_xlsx(&workbook(source, "", false)).unwrap_err();
            assert!(error.contains(expected), "{error}");
        }
        let macro_error = Document::from_xlsx(&workbook("", "", true)).unwrap_err();
        assert!(macro_error.contains("macro-enabled"));
        assert!(Document::from_xlsx(b"not a ZIP").is_err());
    }

    #[test]
    fn accepts_nested_dynamic_arrays_and_rejects_unknown_functions() {
        let bytes = workbook(
            r#"<row><c r="A1"><f t="array" ref="A1:B1">IF(TRUE,_xlfn.SEQUENCE(1,2,4),0)</f><v>93</v></c>
            <c r="B1"><v>88</v></c>
            <c r="D1"><f t="array" ref="D1:E1">IFERROR(_xlfn.ANCHORARRAY(A1),0)</f><v>93</v></c>
            <c r="E1"><v>98</v></c>
            <c r="F1"><f>IFERROR(1/0,SUM(A1:B1))</f><v>17</v></c>
            <c r="G1" t="e"><f t="array" ref="G1">_xlfn.SEQUENCE(1,2)</f><v>#SPILL!</v></c>
            <c r="H1"><v>15</v></c></row>"#,
            "",
            false,
        );
        let doc = Document::from_xlsx(&bytes).unwrap();
        let view = doc.inspect();
        let cells = &view["docs"]["sheets"][0]["cells"];
        assert_eq!(cells["B1"]["value"].as_f64(), Some(5.0));
        assert_eq!(cells["F1"]["value"].as_f64(), Some(9.0));
        assert_eq!(cells["D1"]["input"], "=IFERROR(A1#,0)");
        assert_eq!(cells["E1"]["value"].as_f64(), Some(5.0));
        assert_eq!(cells["E1"]["spill_from"], "D1");
        assert_eq!(cells["E1"].get("input"), None);
        assert_eq!(cells["G1"]["error"], "#SPILL!");
        assert_eq!(cells["H1"]["value"].as_f64(), Some(15.0));

        let bytes = workbook(
            r#"<row><c><f>IF(TRUE,ROUND(1.1,1),0)</f><v>1.1</v></c></row>"#,
            "",
            false,
        );
        let error = Document::from_xlsx(&bytes).unwrap_err();
        assert!(
            error.contains("cell A1") && error.contains("ROUND"),
            "{error}"
        );
    }

    #[test]
    fn normalizes_qualified_spill_refs_without_mutating_quoted_strings() {
        let input = r#"SUM(_xlfn.ANCHORARRAY('Mira''s Café (new)'!$F$1)) & "_xlfn.SEQUENCE(1)""#;
        assert_eq!(
            worksheet::translate_formula(input).unwrap(),
            r#"=SUM('Mira''s Café (new)'!$F$1#) & "_xlfn.SEQUENCE(1)""#,
        );
        assert_eq!(
            worksheet::decode_string("_x005F_x0020__xD83C__xDF3B_").unwrap(),
            "_x0020_🌻"
        );
    }
}
