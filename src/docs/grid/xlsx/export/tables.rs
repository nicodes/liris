use std::{fmt::Write as _, io::Cursor};

use zip::ZipWriter;

use super::{MAIN, MIME, XML, entry, plain_xml, xml_text};
use crate::docs::grid::table::Table;

pub(super) fn write_parts(
    archive: &mut ZipWriter<Cursor<Vec<u8>>>,
    types: &mut String,
    tables: &[Table],
    table_count: &mut usize,
) -> Result<(), String> {
    for table in tables {
        *table_count += 1;
        let number = *table_count;
        let path = format!("xl/tables/table{number}.xml");
        write!(
            types,
            r#"<Override PartName="/{path}" ContentType="{MIME}.table+xml"/>"#
        )
        .unwrap();
        entry(archive, &path, &table_xml(table, number))?;
    }
    Ok(())
}

fn table_xml(table: &Table, number: usize) -> String {
    let mut xml = format!(r#"{XML}<table xmlns="{MAIN}" id="{number}" name=""#);
    plain_xml(&mut xml, &table.name);
    xml.push_str(r#"" displayName=""#);
    plain_xml(&mut xml, &table.name);
    let range = &table.range;
    let count = table.columns.len();
    write!(
        xml,
        r#"" ref="{range}" headerRowCount="1" totalsRowShown="0"><autoFilter ref="{range}"/><tableColumns count="{count}">"#
    )
    .unwrap();
    for (index, name) in table.columns.iter().enumerate() {
        write!(xml, r#"<tableColumn id="{}" name=""#, index + 1).unwrap();
        xml_text(&mut xml, name);
        xml.push_str(r#""/>"#);
    }
    let style = &table.style;
    let first = u8::from(table.first_column);
    let last = u8::from(table.last_column);
    let rows = u8::from(table.banded_rows);
    let columns = u8::from(table.banded_columns);
    write!(
        xml,
        r#"</tableColumns><tableStyleInfo name="{style}" showFirstColumn="{first}" showLastColumn="{last}" showRowStripes="{rows}" showColumnStripes="{columns}"/></table>"#
    )
    .unwrap();
    xml
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Document;
    use roxmltree::Document as Xml;
    use serde_json::json;
    use std::io::Read as _;
    use zip::ZipArchive;

    #[test]
    fn xlsx_export_tables_share_worksheets_with_drawings() {
        let mut doc = Document::new(32, 32).unwrap();
        doc.edit(&[
            json!({"op":"add_sheet","id":"catalog"}),
            json!({"op":"add_sheet","id":"standalone"}),
            json!({"op":"add_sheet","id":"plain"}),
            json!({"op":"set_range","sheet":"catalog","start":"A1","values":[
                ["'=Price","'00123","_x0041_ & \"quoted\""],["Hat",3,"=B2*2"],["Coat",5,"=B3*2"]
            ]}),
            json!({"op":"set_range","sheet":"catalog","start":"F1","values":[
                ["City","Orders"],["New York",2],["Zürich",3]
            ]}),
            json!({"op":"set_range","sheet":"standalone","start":"A3","values":[
                ["Month","Count"],["April",4],["May",9]
            ]}),
            json!({"op":"add_chart","sheet":"catalog","id":"orders_chart","range":"F1:G3"}),
        ])
        .unwrap();
        let without_tables = doc.export_xlsx().unwrap();
        doc.edit(&[
            json!({"op":"add_table","sheet":"catalog","id":"orders","range":"F1:G3","name":"Orders"}),
            json!({"op":"add_table","sheet":"catalog","id":"items","range":"A1:C3","name":"_x0041_",
                "style":"TableStyleMedium4","banded_rows":false,"banded_columns":true,
                "first_column":true,"last_column":true}),
            json!({"op":"add_table","sheet":"standalone","id":"monthly","range":"A3:B5","name":"Monthly"}),
        ]).unwrap();
        let bytes = doc.export_xlsx().unwrap();
        assert_eq!(doc.export_xlsx().unwrap(), bytes);
        let read = |zip: &mut ZipArchive<Cursor<Vec<u8>>>, path: &str| {
            let mut xml = String::new();
            zip.by_name(path).unwrap().read_to_string(&mut xml).unwrap();
            xml
        };
        let mut base = ZipArchive::new(Cursor::new(without_tables)).unwrap();
        assert!(
            !base
                .file_names()
                .map(Result::unwrap)
                .any(|name| name.contains("/tables/"))
        );
        let mut zip = ZipArchive::new(Cursor::new(bytes.clone())).unwrap();
        for path in [
            "xl/worksheets/sheet3.xml",
            "xl/charts/chart1.xml",
            "xl/drawings/drawing1.xml",
        ] {
            assert_eq!(read(&mut zip, path), read(&mut base, path));
        }
        let mixed = read(&mut zip, "xl/worksheets/sheet1.xml");
        assert!(mixed.contains(r#"<drawing r:id="rId1"/><tableParts count="2"><tablePart r:id="rId2"/><tablePart r:id="rId3"/></tableParts>"#));
        assert!(mixed.contains("<f>B2*2</f><v>6</v>"));
        let relationships = read(&mut zip, "xl/worksheets/_rels/sheet1.xml.rels");
        for (rid, suffix, file) in [
            (1, "drawing", "../drawings/drawing1.xml"),
            (2, "table", "../tables/table1.xml"),
            (3, "table", "../tables/table2.xml"),
        ] {
            assert!(relationships.contains(&format!(
                r#"Id="rId{rid}" Type="{}/{suffix}" Target="{file}""#,
                super::super::REL
            )));
        }
        let table_only = read(&mut zip, "xl/worksheets/sheet2.xml");
        assert!(
            table_only.contains(r#"<tableParts count="1"><tablePart r:id="rId1"/></tableParts>"#)
        );
        assert!(
            read(&mut zip, "xl/worksheets/_rels/sheet2.xml.rels").contains("../tables/table3.xml")
        );

        let table = read(&mut zip, "xl/tables/table2.xml");
        let xml = Xml::parse(&table).unwrap();
        let root = xml.root_element();
        assert_eq!(root.tag_name().namespace(), Some(MAIN));
        assert_eq!(root.attribute("id"), Some("2"));
        assert_eq!(root.attribute("name"), Some("_x0041_"));
        assert_eq!(root.attribute("displayName"), Some("_x0041_"));
        assert_eq!(root.attribute("ref"), Some("A1:C3"));
        assert_eq!(
            root.first_element_child().unwrap().attribute("ref"),
            Some("A1:C3")
        );
        let headings: Vec<_> = root
            .descendants()
            .filter(|node| node.has_tag_name((MAIN, "tableColumn")))
            .map(|node| node.attribute("name").unwrap())
            .collect();
        assert_eq!(headings, ["=Price", "00123", "_x005F_x0041_ & \"quoted\""]);
        let style = root.last_element_child().unwrap();
        assert_eq!(style.attribute("name"), Some("TableStyleMedium4"));
        assert_eq!(style.attribute("showFirstColumn"), Some("1"));
        assert_eq!(style.attribute("showLastColumn"), Some("1"));
        assert_eq!(style.attribute("showRowStripes"), Some("0"));
        assert_eq!(style.attribute("showColumnStripes"), Some("1"));
        assert!(read(&mut zip, "[Content_Types].xml").contains(&format!(
            r#"PartName="/xl/tables/table2.xml" ContentType="{MIME}.table+xml""#
        )));

        let reopened = Document::from_xlsx(&bytes).unwrap();
        let original = doc.inspect();
        let inspected = reopened.inspect();
        for sheet in [0, 1] {
            let native = original["docs"]["sheets"][sheet]["tables"]
                .as_array()
                .unwrap();
            let exported = inspected["docs"]["sheets"][sheet]["tables"]
                .as_array()
                .unwrap();
            assert_eq!(native.len(), exported.len());
            for (index, (native, exported)) in native.iter().zip(exported).enumerate() {
                let mut expected = native.clone();
                expected["id"] = json!(format!("table-{}", index + 1));
                assert_eq!(&expected, exported);
            }
        }
        let source = &inspected["docs"]["sheets"][0];
        assert_eq!(source["charts"][0]["id"], "orders_chart");
        assert_eq!(source["cells"]["C2"]["input"], "=B2*2");
        assert_eq!(source["cells"]["C2"]["value"].as_f64(), Some(6.0));
    }
}
