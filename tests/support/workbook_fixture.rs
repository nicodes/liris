//! Small original spreadsheet containers with no executable VBA.

use std::io::{Cursor, Write};

use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

const SHEET: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const OFFICE_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const VBA_REL: &str = "http://schemas.microsoft.com/office/2006/relationships/vbaProject";
const RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const CONTENT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";

pub fn inert_compound() -> Vec<u8> {
    let mut bytes = vec![0u8; 1536];
    bytes[..8].copy_from_slice(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1");
    for (at, value) in [(24, 0x003e_u16), (26, 3), (28, 0xfffe), (30, 9), (32, 6)] {
        bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
    }
    for (at, value) in [
        (44, 1_u32),
        (48, 1),
        (56, 4096),
        (60, 0xffff_fffe),
        (68, 0xffff_fffe),
    ] {
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes[76..512].fill(0xff);
    bytes[76..80].fill(0);
    bytes[512..1024].fill(0xff);
    bytes[512..516].copy_from_slice(&0xffff_fffd_u32.to_le_bytes());
    bytes[516..520].copy_from_slice(&0xffff_fffe_u32.to_le_bytes());
    let name = "Root Entry\0".encode_utf16().collect::<Vec<_>>();
    for (index, unit) in name.iter().enumerate() {
        bytes[1024 + index * 2..1026 + index * 2].copy_from_slice(&unit.to_le_bytes());
    }
    bytes[1088..1090].copy_from_slice(&((name.len() * 2) as u16).to_le_bytes());
    bytes[1090..1092].copy_from_slice(&[5, 1]);
    bytes[1092..1104].fill(0xff);
    bytes[1140..1144].copy_from_slice(&0xffff_fffe_u32.to_le_bytes());
    bytes
}

pub fn xlsm(sidecar: Option<&str>, external: bool, linked: bool) -> Vec<u8> {
    let types = format!(
        r#"<Types xmlns="{CONTENT}"><Default Extension="bin" ContentType="application/vnd.ms-office.vbaProject"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.ms-excel.sheet.macroEnabled.main+xml"/></Types>"#
    );
    let root = format!(
        r#"<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{OFFICE_REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
    );
    let vba = if linked {
        format!(r#"<Relationship Id="vba" Type="{VBA_REL}" Target="vbaProject.bin"/>"#)
    } else {
        String::new()
    };
    let extra = if external {
        format!(
            r#"<Relationship Id="outside" Type="{OFFICE_REL}/externalLink" Target="https://example.invalid/workbook" TargetMode="External"/>"#
        )
    } else {
        String::new()
    };
    let rels = format!(
        r#"<Relationships xmlns="{RELS}"><Relationship Id="field" Type="{OFFICE_REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="total" Type="{OFFICE_REL}/worksheet" Target="worksheets/sheet2.xml"/>{vba}{extra}</Relationships>"#
    );
    let workbook = format!(
        r#"<workbook xmlns="{SHEET}" xmlns:r="{OFFICE_REL}"><workbookPr codeName="FieldBook"/><sheets><sheet name="Field" sheetId="1" r:id="field"/><sheet name="Totals" sheetId="2" r:id="total"/></sheets></workbook>"#
    );
    let fields = format!(
        r#"<worksheet xmlns="{SHEET}"><sheetPr codeName="FieldSurvey"/><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Moraine</t></is></c><c r="B1"><v>80</v></c></row></sheetData></worksheet>"#
    );
    let totals = format!(
        r#"<worksheet xmlns="{SHEET}"><sheetPr codeName="FieldTotals"/><sheetData><row r="1"><c r="A1"><f>Field!B1*2</f><v>900</v></c></row></sheetData></worksheet>"#
    );
    let mut parts = vec![
        ("[Content_Types].xml", types.into_bytes()),
        ("_rels/.rels", root.into_bytes()),
        ("xl/_rels/workbook.xml.rels", rels.into_bytes()),
        ("xl/workbook.xml", workbook.into_bytes()),
        ("xl/worksheets/sheet1.xml", fields.into_bytes()),
        ("xl/worksheets/sheet2.xml", totals.into_bytes()),
        ("xl/vbaProject.bin", inert_compound()),
    ];
    if let Some(path) = sidecar {
        parts.push((path, b"opaque inert test bytes".to_vec()));
    }
    zip(parts)
}

pub fn ods(extra: Option<&str>, formula_cache: bool) -> Vec<u8> {
    let mime = "application/vnd.oasis.opendocument.spreadsheet";
    let manifest = format!(
        r#"<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"><manifest:file-entry manifest:full-path="/" manifest:media-type="{mime}"/><manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/></manifest:manifest>"#
    );
    let result = if formula_cache {
        r#"office:value-type="float" office:value="999""#
    } else {
        ""
    };
    let content = format!(
        r#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"><office:body><office:spreadsheet>
      <table:table table:name="Field Notes"><table:table-row><table:table-cell office:value-type="string"><text:p>005</text:p></table:table-cell><table:table-cell office:value-type="date" office:date-value="2026-12-15"/><table:table-cell office:value-type="percentage" office:value="0.125"/></table:table-row>
      <table:table-row><table:table-cell office:value-type="string"><text:p>Café<text:s text:c="2"/>ridge</text:p><text:p>東京</text:p></table:table-cell><table:table-cell table:formula="of:=SUM([.A1])" {result}/></table:table-row>
      <table:table-row table:number-rows-repeated="100000"><table:table-cell table:number-columns-repeated="1000"/></table:table-row></table:table>
      <table:table table:name="Linked"><table:table-row><table:table-cell office:value-type="boolean" office:boolean-value="true"/><table:table-cell office:value-type="string"><text:p>=literal</text:p></table:table-cell></table:table-row></table:table>
      </office:spreadsheet></office:body></office:document-content>"#
    );
    let mut parts = vec![
        ("mimetype", mime.as_bytes().to_vec()),
        ("META-INF/manifest.xml", manifest.into_bytes()),
        ("content.xml", content.into_bytes()),
    ];
    if let Some(path) = extra {
        parts.push((path, b"inert test placeholder".to_vec()));
    }
    zip(parts)
}

fn zip(parts: Vec<(&str, Vec<u8>)>) -> Vec<u8> {
    let mut package = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in parts {
        let method = if name == "mimetype" {
            CompressionMethod::Stored
        } else {
            CompressionMethod::Deflated
        };
        package
            .start_file(
                name,
                SimpleFileOptions::default().compression_method(method),
            )
            .unwrap();
        package.write_all(&bytes).unwrap();
    }
    package.finish().unwrap().into_inner()
}
