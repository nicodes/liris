use std::{fmt::Write as _, io::Cursor};

use zip::ZipWriter;

use super::{PACKAGE_REL, REL, XML, entry, illegal_xml_character, plain_xml, xml_text};
use crate::docs::grid::{
    Address, CalculatedCells, Range,
    chart::{Chart, Direction, Kind, Legend},
};

const DRAWING: &str = "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing";
const GRAPHICS: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const CHART: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const DRAWING_MIME: &str = "application/vnd.openxmlformats-officedocument.drawing+xml";
const CHART_MIME: &str = "application/vnd.openxmlformats-officedocument.drawingml.chart+xml";

pub(super) fn write_parts(
    archive: &mut ZipWriter<Cursor<Vec<u8>>>,
    types: &mut String,
    sheet_number: usize,
    sheet_name: &str,
    charts: &[Chart],
    cells: &CalculatedCells,
    chart_count: &mut usize,
) -> Result<(), String> {
    if charts.is_empty() {
        return Ok(());
    }
    let mut drawing = format!(
        r#"{XML}<xdr:wsDr xmlns:xdr="{DRAWING}" xmlns:a="{GRAPHICS}" xmlns:c="{CHART}" xmlns:r="{REL}">"#
    );
    let mut chart_rels = format!(r#"{XML}<Relationships xmlns="{PACKAGE_REL}">"#);
    for (index, chart) in charts.iter().enumerate() {
        *chart_count += 1;
        let part = *chart_count;
        let relationship = index + 1;
        let top = index * 25 + 1;
        let bottom = top + 23;
        let range = Range::parse(&chart.range)?;
        let left = range.end.col() + 2;
        let right = left + 10;
        write!(drawing, r#"<xdr:twoCellAnchor><xdr:from><xdr:col>{left}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{top}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:to><xdr:col>{right}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{bottom}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to><xdr:graphicFrame><xdr:nvGraphicFramePr><xdr:cNvPr id="{relationship}" name="Liris chart: "#).unwrap();
        plain_xml(&mut drawing, &chart.id);
        write!(drawing, r#""/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/></xdr:xfrm><a:graphic><a:graphicData uri="{CHART}"><c:chart r:id="rId{relationship}"/></a:graphicData></a:graphic></xdr:graphicFrame><xdr:clientData/></xdr:twoCellAnchor>"#).unwrap();

        write!(chart_rels, r#"<Relationship Id="rId{relationship}" Type="{REL}/chart" Target="../charts/chart{part}.xml"/>"#).unwrap();
        write!(
            types,
            r#"<Override PartName="/xl/charts/chart{part}.xml" ContentType="{CHART_MIME}"/>"#
        )
        .unwrap();
        let xml = chart_xml(chart, sheet_name, range, cells)?;
        entry(archive, &format!("xl/charts/chart{part}.xml"), &xml)?;
    }
    drawing.push_str("</xdr:wsDr>");
    chart_rels.push_str("</Relationships>");
    write!(types, r#"<Override PartName="/xl/drawings/drawing{sheet_number}.xml" ContentType="{DRAWING_MIME}"/>"#).unwrap();
    entry(
        archive,
        &format!("xl/drawings/drawing{sheet_number}.xml"),
        &drawing,
    )?;
    entry(
        archive,
        &format!("xl/drawings/_rels/drawing{sheet_number}.xml.rels"),
        &chart_rels,
    )?;
    entry(
        archive,
        &format!("xl/worksheets/_rels/sheet{sheet_number}.xml.rels"),
        &format!(
            r#"{XML}<Relationships xmlns="{PACKAGE_REL}"><Relationship Id="rId1" Type="{REL}/drawing" Target="../drawings/drawing{sheet_number}.xml"/></Relationships>"#
        ),
    )
}

fn chart_xml(
    chart: &Chart,
    sheet: &str,
    range: Range,
    cells: &CalculatedCells,
) -> Result<String, String> {
    let data = chart.data(cells)?;
    let mut xml = format!(r#"{XML}<c:chartSpace xmlns:c="{CHART}" xmlns:a="{GRAPHICS}"><c:chart>"#);
    if chart.title.chars().any(illegal_xml_character) {
        return Err(format!(
            "chart title on {:?} contains a character unsupported by XLSX XML",
            chart.id
        ));
    }
    if !chart.title.is_empty() {
        xml.push_str("<c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>");
        plain_xml(&mut xml, &chart.title);
        xml.push_str(r#"</a:t></a:r></a:p></c:rich></c:tx><c:overlay val="0"/></c:title>"#);
    }
    xml.push_str("<c:plotArea><c:layout/>");

    let horizontal = chart.kind == Kind::Bar;
    let element = match chart.kind {
        Kind::Column | Kind::Bar => {
            let direction = if horizontal { "bar" } else { "col" };
            write!(
                xml,
                r#"<c:barChart><c:barDir val="{direction}"/><c:grouping val="clustered"/>"#
            )
            .unwrap();
            "barChart"
        }
        Kind::Line => {
            xml.push_str(r#"<c:lineChart><c:grouping val="standard"/>"#);
            "lineChart"
        }
        Kind::Area => {
            xml.push_str(r#"<c:areaChart><c:grouping val="standard"/>"#);
            "areaChart"
        }
    };

    let by_rows = chart.by == Direction::Rows;
    let (names, categories) = if by_rows {
        (chart.header_column, chart.header_row)
    } else {
        (chart.header_row, chart.header_column)
    };
    let row_offset = u32::from(names);
    let col_offset = u32::from(categories);
    let address = |category, series| {
        let (row, col) = if by_rows {
            (series, category)
        } else {
            (category, series)
        };
        Address::new(range.start.row() + row, range.start.col() + col)
    };
    let last_category = row_offset + data.categories.len() as u32 - 1;
    for (index, series) in data.series.iter().enumerate() {
        let column = col_offset + index as u32;
        write!(
            xml,
            r#"<c:ser><c:idx val="{index}"/><c:order val="{index}"/><c:tx>"#
        )
        .unwrap();
        if names {
            let cell = address(0, column);
            string_reference(
                &mut xml,
                sheet,
                cell,
                cell,
                std::iter::once(series.name.as_str()),
            );
        } else {
            xml.push_str("<c:v>");
            xml_text(&mut xml, &series.name);
            xml.push_str("</c:v>");
        }
        xml.push_str("</c:tx><c:cat>");
        if categories {
            string_reference(
                &mut xml,
                sheet,
                address(row_offset, 0),
                address(last_category, 0),
                data.categories.iter().map(String::as_str),
            );
        } else {
            xml.push_str("<c:numLit>");
            numbers(
                &mut xml,
                (0..data.categories.len()).map(|index| Some((index + 1) as f64)),
            );
            xml.push_str("</c:numLit>");
        }
        xml.push_str("</c:cat><c:val><c:numRef>");
        reference(
            &mut xml,
            sheet,
            address(row_offset, column),
            address(last_category, column),
        );
        xml.push_str("<c:numCache>");
        numbers(&mut xml, series.values.iter().copied());
        xml.push_str("</c:numCache></c:numRef></c:val></c:ser>");
    }
    write!(
        xml,
        r#"<c:axId val="50010001"/><c:axId val="50010002"/></c:{element}>"#
    )
    .unwrap();
    let (cat_pos, val_pos) = if horizontal { ("l", "b") } else { ("b", "l") };
    write!(xml, r#"<c:catAx><c:axId val="50010001"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:axPos val="{cat_pos}"/><c:tickLblPos val="nextTo"/><c:crossAx val="50010002"/><c:crosses val="autoZero"/><c:auto val="1"/><c:lblAlgn val="ctr"/><c:lblOffset val="100"/></c:catAx><c:valAx><c:axId val="50010002"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:axPos val="{val_pos}"/><c:majorGridlines/><c:tickLblPos val="nextTo"/><c:crossAx val="50010001"/><c:crosses val="autoZero"/><c:crossBetween val="between"/></c:valAx></c:plotArea>"#).unwrap();
    if chart.legend == Legend::Bottom {
        xml.push_str(r#"<c:legend><c:legendPos val="b"/><c:overlay val="0"/></c:legend>"#);
    }
    xml.push_str(r#"<c:plotVisOnly val="1"/><c:dispBlanksAs val="gap"/></c:chart></c:chartSpace>"#);
    Ok(xml)
}

fn reference(xml: &mut String, sheet: &str, start: Address, end: Address) {
    fn absolute(address: Address) -> String {
        let label = address.to_string();
        let (column, row) = label.split_at(label.find(|ch: char| ch.is_ascii_digit()).unwrap());
        format!("${column}${row}")
    }
    xml.push_str("<c:f>");
    plain_xml(xml, &format!("'{}'!", sheet.replace('\'', "''")));
    xml.push_str(&absolute(start));
    if start != end {
        xml.push(':');
        xml.push_str(&absolute(end));
    }
    xml.push_str("</c:f>");
}

fn string_reference<'a>(
    xml: &mut String,
    sheet: &str,
    start: Address,
    end: Address,
    values: impl ExactSizeIterator<Item = &'a str>,
) {
    xml.push_str("<c:strRef>");
    reference(xml, sheet, start, end);
    write!(xml, r#"<c:strCache><c:ptCount val="{}"/>"#, values.len()).unwrap();
    for (index, value) in values.enumerate() {
        write!(xml, r#"<c:pt idx="{index}"><c:v>"#).unwrap();
        xml_text(xml, value);
        xml.push_str("</c:v></c:pt>");
    }
    xml.push_str("</c:strCache></c:strRef>");
}

fn numbers(xml: &mut String, values: impl ExactSizeIterator<Item = Option<f64>>) {
    write!(
        xml,
        r#"<c:formatCode>General</c:formatCode><c:ptCount val="{}"/>"#,
        values.len()
    )
    .unwrap();
    for (index, value) in values.enumerate() {
        if let Some(value) = value {
            write!(xml, r#"<c:pt idx="{index}"><c:v>{value}</c:v></c:pt>"#).unwrap();
        }
    }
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
    fn xlsx_export_embeds_live_charts_with_references_caches_and_anchors() {
        let mut doc = Document::new(32, 32).unwrap();
        doc.edit(&[
            json!({"op":"add_sheet","id":"source","name":"Mira's Café & Tea"}),
            json!({"op":"add_sheet","id":"numeric"}),
            json!({"op":"add_sheet","id":"plain"}),
            json!({"op":"set_range","sheet":"source","start":"B2","values":[
                ["Month","Sales","Costs"],["April & May",4,8],["June",null,3],["July","=B5+C3","=D3+D4"]
            ]}),
            json!({"op":"set_range","sheet":"numeric","start":"E3","values":[[1,2,3]]}),
        ]).unwrap();
        let no_charts = doc.export_xlsx().unwrap();
        let mut clean = ZipArchive::new(Cursor::new(no_charts)).unwrap();
        assert!(
            !clean
                .file_names()
                .map(Result::unwrap)
                .any(|name| name.contains("chart") || name.contains("drawing"))
        );
        doc.edit(&[
            json!({"op":"add_chart","sheet":"source","id":"column","range":"B2:D5","title":"Room _x0041_ & A <B>"}),
            json!({"op":"add_chart","sheet":"source","id":"area","range":"B2:D5","kind":"area","by":"rows","legend":"none"}),
            json!({"op":"add_chart","sheet":"numeric","id":"line","range":"E3:G3","kind":"line"}),
            json!({"op":"add_chart","sheet":"numeric","id":"bar","range":"E3:G3","kind":"bar"}),
        ]).unwrap();

        let bytes = doc.export_xlsx().unwrap();
        assert_eq!(bytes, doc.export_xlsx().unwrap());
        let reopened = Document::from_xlsx(&bytes).unwrap().inspect();
        let original = doc.inspect();
        for (saved, loaded) in original["docs"]["sheets"]
            .as_array()
            .unwrap()
            .iter()
            .zip(reopened["docs"]["sheets"].as_array().unwrap())
        {
            assert_eq!(saved["name"], loaded["name"]);
            assert_eq!(saved["charts"], loaded["charts"]);
        }

        let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
        let read = |zip: &mut ZipArchive<Cursor<Vec<u8>>>, part: &str| {
            let mut text = String::new();
            zip.by_name(part)
                .unwrap()
                .read_to_string(&mut text)
                .unwrap();
            text
        };
        let types = read(&mut zip, "[Content_Types].xml");
        assert!(types.contains("/xl/charts/chart3.xml"));
        assert!(
            types.contains("application/vnd.openxmlformats-officedocument.drawingml.chart+xml")
        );
        assert!(types.contains("application/vnd.openxmlformats-officedocument.drawing+xml"));
        assert!(!types.contains("drawing3.xml"));

        let plain = "xl/worksheets/sheet3.xml";
        assert_eq!(read(&mut zip, plain), read(&mut clean, plain));
        let worksheet = read(&mut zip, "xl/worksheets/sheet1.xml");
        assert!(worksheet.contains(r#"<drawing r:id="rId1"/>"#));
        assert!(worksheet.contains("<f>D3+D4</f>"));
        assert!(!worksheet.contains("dimension"));
        assert!(
            read(&mut zip, "xl/worksheets/_rels/sheet1.xml.rels")
                .contains("../drawings/drawing1.xml")
        );
        let drawing = read(&mut zip, "xl/drawings/drawing1.xml");
        let drawing = Xml::parse(&drawing).unwrap();
        let names: Vec<_> = drawing
            .descendants()
            .filter(|node| node.has_tag_name((DRAWING, "cNvPr")))
            .filter_map(|node| node.attribute("name"))
            .collect();
        assert_eq!(names, ["Liris chart: column", "Liris chart: area"]);
        let rows: Vec<_> = drawing
            .descendants()
            .filter(|node| node.has_tag_name((DRAWING, "row")))
            .filter_map(|node| node.text())
            .collect();
        assert_eq!(rows, ["1", "24", "26", "49"]);

        let xml = read(&mut zip, "xl/charts/chart1.xml");
        let chart = Xml::parse(&xml).unwrap();
        assert!(
            chart
                .descendants()
                .any(|node| node.has_tag_name((GRAPHICS, "t"))
                    && node.text() == Some("Room _x0041_ & A <B>"))
        );
        assert!(
            chart
                .descendants()
                .any(|node| node.has_tag_name((CHART, "legendPos"))
                    && node.attribute("val") == Some("b"))
        );
        let refs: Vec<_> = chart
            .descendants()
            .filter(|node| node.has_tag_name((CHART, "f")))
            .filter_map(|node| node.text())
            .collect();
        assert_eq!(
            refs[..3],
            [
                "'Mira''s Café & Tea'!$C$2",
                "'Mira''s Café & Tea'!$B$3:$B$5",
                "'Mira''s Café & Tea'!$C$3:$C$5"
            ]
        );
        let caches: Vec<_> = chart
            .descendants()
            .filter(|node| node.has_tag_name((CHART, "numCache")))
            .map(|cache| {
                cache
                    .children()
                    .filter(|node| node.has_tag_name((CHART, "pt")))
                    .map(|point| {
                        (
                            point.attribute("idx").unwrap(),
                            point.first_element_child().unwrap().text().unwrap(),
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        assert_eq!(
            caches,
            [vec![("0", "4")], vec![("0", "8"), ("1", "3"), ("2", "11")]]
        );

        let xml = read(&mut zip, "xl/charts/chart2.xml");
        let chart = Xml::parse(&xml).unwrap();
        assert!(
            !chart
                .descendants()
                .any(|node| node.has_tag_name((CHART, "legend")))
        );
        let refs: Vec<_> = chart
            .descendants()
            .filter(|node| node.has_tag_name((CHART, "f")))
            .filter_map(|node| node.text())
            .collect();
        assert_eq!(
            refs[..3],
            [
                "'Mira''s Café & Tea'!$B$3",
                "'Mira''s Café & Tea'!$C$2:$D$2",
                "'Mira''s Café & Tea'!$C$3:$D$3"
            ]
        );

        let xml = read(&mut zip, "xl/charts/chart3.xml");
        assert!(xml.contains("<c:lineChart>"));
        assert!(xml.contains("<c:numLit>"));
        assert!(xml.contains("&apos;numeric&apos;!$E$3:$G$3"));
        let bar = read(&mut zip, "xl/charts/chart4.xml");
        assert!(bar.contains(r#"<c:barChart><c:barDir val="bar"/><c:grouping val="clustered"/>"#));
    }
}
