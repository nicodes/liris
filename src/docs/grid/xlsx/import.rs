use std::collections::{BTreeMap, HashSet};

use roxmltree::Node;

use super::super::{
    Address, Document, GRID_MAX_CELLS, GRID_MAX_COLUMNS, GRID_MAX_INPUT_BYTES, GRID_MAX_ROWS,
    GRID_MAX_SHEETS, GRID_MAX_TOTAL_INPUT_BYTES, Range, Scalar, evaluate,
    formula::{self, Expr},
    validate_input,
};

mod package;
mod worksheet;
use package::{MAX_MANIFEST, MAX_PART, Package, REL_NS, STRICT_REL_NS, parse_xml};
use worksheet::{parse_sheet, shared_strings};

const NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const STRICT_NS: &str = "http://purl.oclc.org/ooxml/spreadsheetml/main";

impl Document {
    /// Opens a data-only XLSX workbook as editable native sheets.
    pub fn from_xlsx(bytes: &[u8]) -> Result<Self, String> {
        let mut package = Package::open(bytes)?;
        let roots = package.relationships("")?;
        let mut main_parts = roots.values().filter(|part| part.kind == "officeDocument");
        let workbook = &main_parts
            .next()
            .ok_or("missing XLSX workbook relationship")?
            .target;
        if main_parts.next().is_some() {
            return Err("multiple XLSX workbook relationships".into());
        }
        package.check_workbook_type(workbook)?;
        let parts = package.relationships(workbook)?;
        if parts
            .values()
            .any(|part| part.kind == "externalLink" || part.kind == "vbaProject")
        {
            return Err("external links and macros are unsupported in XLSX".into());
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
        if child(root, ns, "externalReferences")?.is_some() {
            return Err("external XLSX workbook links are unsupported".into());
        }
        let sheets = child(root, ns, "sheets")?.ok_or("XLSX workbook lacks sheets")?;
        let mut strings_parts = parts.values().filter(|part| part.kind == "sharedStrings");
        let strings = match strings_parts.next() {
            Some(part) => shared_strings(&package.read(&part.target, MAX_PART)?, ns)?,
            None => Vec::new(),
        };
        if strings_parts.next().is_some() {
            return Err("multiple XLSX shared string tables".into());
        }

        let mut document = Self::new_docs()?;
        let mut seen_targets = HashSet::new();
        let mut input_bytes = 0;
        let mut input_cells = 0;
        for (index, sheet) in sheets.children().filter(Node::is_element).enumerate() {
            if index == GRID_MAX_SHEETS {
                return Err(format!("XLSX exceeds the {GRID_MAX_SHEETS} sheet limit"));
            }
            if !sheet.has_tag_name((ns, "sheet")) {
                return Err("unsupported item in XLSX sheet list".into());
            }
            let name = sheet.attribute("name").ok_or("missing XLSX sheet name")?;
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
            let cells = parse_sheet(&source, ns, &strings, &mut input_bytes, &mut input_cells)
                .map_err(|error| format!("XLSX sheet {name:?}: {error}"))?;
            document.docs.as_mut().expect("new Docs project").sheets[index].cells = cells;
        }
        if seen_targets.is_empty() {
            return Err("XLSX workbook contains no worksheets".into());
        }
        let docs = document.docs.as_mut().expect("new Docs project");
        docs.grid_dirty = true;
        docs.calculate_grid()?;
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
    use std::io::{Cursor, Write};
    use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

    fn workbook(cells: &str, shared: &str, macro_enabled: bool) -> Vec<u8> {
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
        let rels = format!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="first" Type="{REL_NS}/worksheet" Target="a.xml"/><Relationship Id="strings" Type="{REL_NS}/sharedStrings" Target="words.xml"/><Relationship Id="second" Type="{REL_NS}/worksheet" Target="/xl/b.xml"/></Relationships>"#
        );
        let book = format!(
            r#"<workbook xmlns="{NS}" xmlns:r="{REL_NS}"><sheets><sheet name="Café" sheetId="7" r:id="first"/><sheet name="Mix &amp; café" sheetId="2" r:id="second"/></sheets></workbook>"#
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
        zip.finish().unwrap().into_inner()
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
