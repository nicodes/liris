use std::collections::HashSet;

use roxmltree::Node;

use super::super::super::{
    chart::{
        Chart, Direction, GRID_MAX_CHART_CATEGORIES, GRID_MAX_CHART_SERIES,
        GRID_MAX_CHART_TITLE_BYTES, GRID_MAX_CHARTS, Kind, Legend,
    },
    valid_layer_id,
};
use super::{
    Address, Range, child,
    package::{MAX_MANIFEST, Package, REL_NS, STRICT_REL_NS, parse_xml},
};

const DRAWING: [&str; 2] = [
    "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing",
    "http://purl.oclc.org/ooxml/drawingml/spreadsheetDrawing",
];
const MAIN: [&str; 2] = [
    "http://schemas.openxmlformats.org/drawingml/2006/main",
    "http://purl.oclc.org/ooxml/drawingml/main",
];
const CHART: [&str; 2] = [
    "http://schemas.openxmlformats.org/drawingml/2006/chart",
    "http://purl.oclc.org/ooxml/drawingml/chart",
];

fn unsupported(reason: &str) -> String {
    format!("{reason}; retry with --without-charts to recover worksheet data")
}

pub(super) fn relationship_id<'a, 'input>(node: Node<'a, 'input>) -> Result<&'a str, String> {
    let mut ids = [REL_NS, STRICT_REL_NS]
        .into_iter()
        .filter_map(|ns| node.attribute((ns, "id")));
    let id = ids
        .next()
        .filter(|id| !id.is_empty())
        .ok_or("missing XLSX drawing relationship ID")?;
    if ids.next().is_some() {
        return Err("ambiguous XLSX drawing relationship ID".into());
    }
    Ok(id)
}

#[derive(Default)]
pub(super) struct Charts {
    used: HashSet<String>,
    count: usize,
}

impl Charts {
    pub(super) fn read_sheet(
        &mut self,
        package: &mut Package<'_>,
        sheet_part: &str,
        drawing_id: &str,
        sheet: &str,
    ) -> Result<Vec<Chart>, String> {
        let drawings = package.drawing_relationships(sheet_part, "drawing")?;
        let drawing = &drawings
            .get(drawing_id)
            .ok_or("missing XLSX worksheet drawing relationship")?
            .target;
        if !self.used.insert(drawing.clone()) {
            return Err("reused XLSX drawing part".into());
        }
        let contents = package.read(drawing, MAX_MANIFEST)?;
        let xml = parse_xml(&contents, 8192)?;
        let root = xml.root_element();
        let dialect = DRAWING
            .iter()
            .position(|ns| root.has_tag_name((*ns, "wsDr")))
            .ok_or("invalid XLSX drawing root")?;
        let (drawing_ns, main, chart_ns) = (DRAWING[dialect], MAIN[dialect], CHART[dialect]);
        let graphic_links = root
            .descendants()
            .filter(|node| {
                node.is_element()
                    && node.tag_name().name() == "chart"
                    && node
                        .tag_name()
                        .namespace()
                        .is_some_and(|ns| CHART.contains(&ns))
            })
            .count();
        if root.descendants().any(|node| {
            node.is_element()
                && node.tag_name().name() == "graphicData"
                && node.attribute("uri")
                    == Some("http://schemas.microsoft.com/office/drawing/2014/chartex")
        }) {
            return Err(unsupported("extended XLSX charts are unsupported"));
        }
        let mut pending = Vec::new();
        let mut ids = HashSet::new();
        for anchor in root.children().filter(Node::is_element) {
            for frame in anchor
                .children()
                .filter(|node| node.has_tag_name((drawing_ns, "graphicFrame")))
            {
                let Some(graphic) = child(frame, main, "graphic")? else {
                    continue;
                };
                let Some(data) = child(graphic, main, "graphicData")? else {
                    continue;
                };
                let link = child(data, chart_ns, "chart")?;
                if link.is_none() && data.attribute("uri") != Some(chart_ns) {
                    continue;
                }
                let link = link
                    .filter(|_| data.attribute("uri") == Some(chart_ns))
                    .ok_or("invalid XLSX chart graphic")?;
                if !["oneCellAnchor", "twoCellAnchor"]
                    .iter()
                    .any(|name| anchor.has_tag_name((drawing_ns, *name)))
                {
                    return Err(unsupported("unsupported XLSX chart anchor"));
                }
                let id = match child(frame, drawing_ns, "nvGraphicFramePr")? {
                    Some(props) => child(props, drawing_ns, "cNvPr")?
                        .and_then(|node| node.attribute("name"))
                        .and_then(|name| name.strip_prefix("Liris chart: "))
                        .filter(|id| valid_layer_id(id)),
                    None => None,
                };
                if let Some(id) = id
                    && !ids.insert(id.to_owned())
                {
                    return Err("duplicate Liris chart ID in XLSX drawing".into());
                }
                pending.push((relationship_id(link)?, id));
                if self.count + pending.len() > GRID_MAX_CHARTS {
                    return Err(unsupported("XLSX chart count exceeds the workbook limit"));
                }
            }
        }
        if pending.len() != graphic_links {
            return Err(unsupported("unsupported XLSX chart drawing structure"));
        }
        if pending.is_empty() {
            return Ok(Vec::new());
        }
        let relations = package.drawing_relationships(drawing, "chart")?;
        let mut charts = Vec::new();
        let mut next_id = 1;
        for (link, id) in pending {
            let part = &relations
                .get(link)
                .ok_or("missing XLSX chart relationship")?
                .target;
            if !self.used.insert(part.clone()) {
                return Err("reused XLSX chart part".into());
            }
            let id = match id {
                Some(id) => id.to_owned(),
                None => loop {
                    let candidate = format!("chart-{next_id}");
                    next_id += 1;
                    if ids.insert(candidate.clone()) {
                        break candidate;
                    }
                },
            };
            let xml = package.read(part, 2 * 1024 * 1024)?;
            charts.push(parse_chart(&xml, sheet, id)?);
        }
        self.count += charts.len();
        Ok(charts)
    }
}

fn parse_chart(xml: &str, sheet: &str, id: String) -> Result<Chart, String> {
    let xml = parse_xml(xml, 65_536)?;
    let root = xml.root_element();
    let dialect = CHART
        .iter()
        .position(|ns| root.has_tag_name((*ns, "chartSpace")))
        .ok_or("invalid XLSX chart root")?;
    let ns = CHART[dialect];
    if child(root, ns, "externalData")?.is_some() {
        return Err("external XLSX chart data is unsupported".into());
    }
    let chart = child(root, ns, "chart")?.ok_or("missing XLSX chart element")?;
    let plot = child(chart, ns, "plotArea")?.ok_or("missing XLSX chart plot area")?;
    let mut kinds = plot.children().filter(|n| {
        n.tag_name().namespace() == Some(ns)
            && (n.tag_name().name().ends_with("Chart") || n.tag_name().name().ends_with("Chart3D"))
    });
    let source = kinds
        .next()
        .ok_or_else(|| unsupported("unsupported XLSX chart kind"))?;
    if kinds.next().is_some() {
        return Err(unsupported("combined XLSX charts are unsupported"));
    }
    let kind = match source.tag_name().name() {
        "barChart" => match child(source, ns, "barDir")?.and_then(|n| n.attribute("val")) {
            Some("col") => Kind::Column,
            Some("bar") => Kind::Bar,
            _ => return Err(unsupported("unsupported XLSX bar direction")),
        },
        "lineChart" => Kind::Line,
        "areaChart" => Kind::Area,
        _ => return Err(unsupported("unsupported XLSX chart kind")),
    };
    let expected = if matches!(kind, Kind::Bar | Kind::Column) {
        "clustered"
    } else {
        "standard"
    };
    if let Some(grouping) = child(source, ns, "grouping")?
        && grouping.attribute("val") != Some(expected)
    {
        return Err(unsupported("unsupported XLSX chart grouping"));
    }
    let mut series = Vec::new();
    for node in source.children().filter(|n| n.has_tag_name((ns, "ser"))) {
        if series.len() == GRID_MAX_CHART_SERIES {
            return Err(unsupported("XLSX chart exceeds the series limit"));
        }
        let order = child(node, ns, "order")?
            .map(|n| {
                n.attribute("val")
                    .and_then(|v| v.parse::<u32>().ok())
                    .ok_or("invalid XLSX chart series order")
            })
            .transpose()?;
        series.push((order, node));
    }
    if series.is_empty() {
        return Err(unsupported("XLSX chart has no series"));
    }
    if series.iter().any(|(order, _)| order.is_some()) {
        series.sort_by_key(|(order, _)| *order);
        if series[0].0.is_none() || series.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Err("ambiguous XLSX chart series order".into());
        }
    }
    let series: Vec<_> = series
        .into_iter()
        .enumerate()
        .map(|(index, (_, node))| read_series(node, ns, sheet, index))
        .collect::<Result<_, _>>()?;
    let (by, range, names, categories) = [Direction::Columns, Direction::Rows]
        .into_iter()
        .find_map(|by| {
            geometry(&series, by).map(|(range, names, categories)| (by, range, names, categories))
        })
        .ok_or_else(|| {
            unsupported(
                "XLSX chart sources must form a contiguous same-sheet range with adjacent headers",
            )
        })?;
    let title = chart_title(chart, ns, MAIN[dialect])?;
    let legend = if child(chart, ns, "legend")?.is_some() {
        Legend::Bottom
    } else {
        Legend::None
    };
    let (header_row, header_column) = if by == Direction::Columns {
        (names, categories)
    } else {
        (categories, names)
    };
    let chart = Chart {
        id,
        kind,
        by,
        range: range.canonical(),
        title,
        legend,
        header_row,
        header_column,
    };
    chart.validate().map_err(|error| unsupported(&error))?;
    Ok(chart)
}

struct Source {
    values: Range,
    categories: Option<Range>,
    name: Option<Address>,
}

fn read_series(node: Node<'_, '_>, ns: &str, sheet: &str, index: usize) -> Result<Source, String> {
    let values = child(node, ns, "val")?
        .and_then(only_element)
        .filter(|n| n.has_tag_name((ns, "numRef")))
        .ok_or_else(|| unsupported("XLSX chart values must reference live numeric cells"))?;
    let values = reference(values, ns, sheet)?;
    if values.area() > GRID_MAX_CHART_CATEGORIES
        || (values.start.row() != values.end.row() && values.start.col() != values.end.col())
    {
        return Err(unsupported(
            "XLSX chart values exceed the category limit or are not a line of cells",
        ));
    }
    let name = if let Some(name) = child(node, ns, "tx")? {
        let name =
            only_element(name).ok_or_else(|| unsupported("unsupported XLSX chart series name"))?;
        if name.has_tag_name((ns, "strRef")) {
            let range = reference(name, ns, sheet)?;
            if range.start != range.end {
                return Err(unsupported(
                    "XLSX chart series name must reference a single cell",
                ));
            }
            Some(range.start)
        } else if name.has_tag_name((ns, "v")) && text(name)? == format!("Series {}", index + 1) {
            None
        } else {
            return Err(unsupported(
                "XLSX chart series name must be a live header or a generated name",
            ));
        }
    } else {
        None
    };
    let categories = if let Some(category) = child(node, ns, "cat")? {
        let category = only_element(category)
            .ok_or_else(|| unsupported("unsupported XLSX chart categories"))?;
        if category.has_tag_name((ns, "strRef")) || category.has_tag_name((ns, "numRef")) {
            Some(reference(category, ns, sheet)?)
        } else if category.has_tag_name((ns, "numLit"))
            && generated_categories(category, ns, values.area())?
        {
            None
        } else {
            return Err(unsupported(
                "XLSX chart categories must be live headers or generated indices",
            ));
        }
    } else {
        None
    };
    Ok(Source {
        values,
        categories,
        name,
    })
}

fn only_element<'a, 'input>(node: Node<'a, 'input>) -> Option<Node<'a, 'input>> {
    let mut children = node.children().filter(Node::is_element);
    let first = children.next()?;
    children.next().is_none().then_some(first)
}

fn generated_categories(node: Node<'_, '_>, ns: &str, count: usize) -> Result<bool, String> {
    let Some(declared) = child(node, ns, "ptCount")? else {
        return Ok(false);
    };
    if declared
        .attribute("val")
        .and_then(|v| v.parse::<usize>().ok())
        != Some(count)
    {
        return Ok(false);
    }
    let mut seen = [false; GRID_MAX_CHART_CATEGORIES];
    for point in node.children().filter(|n| n.has_tag_name((ns, "pt"))) {
        let Some(index) = point
            .attribute("idx")
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|i| *i < count)
        else {
            return Ok(false);
        };
        let Some(value) = child(point, ns, "v")? else {
            return Ok(false);
        };
        if seen[index] || text(value)?.parse::<f64>().ok() != Some((index + 1) as f64) {
            return Ok(false);
        }
        seen[index] = true;
    }
    Ok(seen[..count].iter().all(|&has| has))
}

fn text(node: Node<'_, '_>) -> Result<String, String> {
    if node.children().any(|n| n.is_element()) {
        return Err("invalid nested XLSX chart text".into());
    }
    Ok(node
        .children()
        .filter(Node::is_text)
        .filter_map(|n| n.text())
        .collect())
}

fn reference(node: Node<'_, '_>, ns: &str, sheet: &str) -> Result<Range, String> {
    let formula = text(child(node, ns, "f")?.ok_or("missing XLSX chart cell reference")?)?;
    let invalid = || unsupported("XLSX chart requires a same-sheet A1 cell reference");
    let (name, location) = formula.trim().rsplit_once('!').ok_or_else(invalid)?;
    let decoded;
    let name = if let Some(quoted) = name.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')) {
        if quoted.split("''").any(|part| part.contains('\'')) {
            return Err(invalid());
        }
        decoded = quoted.replace("''", "'");
        &decoded
    } else if name.contains(['\'', '!', '[', ']', ':']) {
        return Err(invalid());
    } else {
        name
    };
    if name.contains(['[', ']', ':']) || name.to_lowercase() != sheet.to_lowercase() {
        return Err(invalid());
    }
    let (a, b) = location.split_once(':').unwrap_or((location, location));
    let start = Address::parse(a).map_err(|_| invalid())?;
    let end = Address::parse(b).map_err(|_| invalid())?;
    if start.row() > end.row() || start.col() > end.col() {
        return Err(invalid());
    }
    Ok(Range::new(start, end))
}

fn geometry(sources: &[Source], direction: Direction) -> Option<(Range, bool, bool)> {
    let axes = |address: Address| {
        if direction == Direction::Columns {
            (address.row(), address.col())
        } else {
            (address.col(), address.row())
        }
    };
    let address = |along, across| {
        if direction == Direction::Columns {
            Address::new(along, across)
        } else {
            Address::new(across, along)
        }
    };
    let first = &sources[0];
    let (start, first_series) = axes(first.values.start);
    let (end, _) = axes(first.values.end);
    let names = first.name.is_some();
    let categories = first.categories.is_some();
    let header = if names { start.checked_sub(1)? } else { start };
    let side = if categories {
        first_series.checked_sub(1)?
    } else {
        first_series
    };
    for (index, source) in sources.iter().enumerate() {
        let across = first_series + index as u32;
        if axes(source.values.start) != (start, across)
            || axes(source.values.end) != (end, across)
            || source.name != names.then(|| address(header, across))
            || source.categories.map(|c| (axes(c.start), axes(c.end)))
                != categories.then_some(((start, side), (end, side)))
        {
            return None;
        }
    }
    Some((
        Range::new(
            address(header, side),
            address(end, first_series + sources.len() as u32 - 1),
        ),
        names,
        categories,
    ))
}

fn chart_title(chart: Node<'_, '_>, ns: &str, main: &str) -> Result<String, String> {
    let Some(title) = child(chart, ns, "title")? else {
        return Ok(String::new());
    };
    let Some(tx) = child(title, ns, "tx")? else {
        return Ok(String::new());
    };
    let rich = only_element(tx)
        .filter(|n| n.has_tag_name((ns, "rich")))
        .ok_or_else(|| unsupported("linked XLSX chart titles are unsupported"))?;
    let mut title = String::new();
    for (index, paragraph) in rich
        .children()
        .filter(|n| n.has_tag_name((main, "p")))
        .enumerate()
    {
        if index > 0 {
            title.push(' ');
        }
        for node in paragraph
            .descendants()
            .filter(|n| n.has_tag_name((main, "t")))
        {
            let fragment = text(node)?;
            if title.len() + fragment.len() > GRID_MAX_CHART_TITLE_BYTES {
                return Err(unsupported("XLSX chart title exceeds the title limit"));
            }
            title.push_str(&fragment);
        }
    }
    Ok(title)
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read, Write};

    use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

    use super::*;
    use crate::Document;

    fn sample_chart(kind: &str, values: &str, categories: &str, names: &str) -> String {
        let tags = if kind == "barChart" {
            r#"<c:barDir val="col"/><c:grouping val="clustered"/>"#
        } else {
            ""
        };
        format!(
            r#"<c:chartSpace xmlns:c="{}" xmlns:a="{}"><c:chart><c:title><c:tx><c:rich><a:p><a:r><a:t>Sh<!-- scenic -->ore &amp; _x0041_</a:t></a:r></a:p></c:rich></c:tx></c:title><c:plotArea><c:{kind}>{tags}<c:ser><c:order val="0"/>{names}{categories}<c:val><c:numRef><c:f>{values}</c:f><c:numCache><c:pt idx="0"><c:v>999</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser></c:{kind}></c:plotArea><c:legend><c:legendPos val="t"/></c:legend></c:chart></c:chartSpace>"#,
            CHART[0], MAIN[0]
        )
    }

    fn package(chart: String, target: &str, with_picture: bool) -> Vec<u8> {
        let original = super::super::tests::workbook(
            r#"<row r="2"><c r="B2"><f>1+2</f><v>777</v></c></row>"#,
            "",
            false,
        );
        let mut base = ZipArchive::new(Cursor::new(original)).unwrap();
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..base.len() {
            let mut part = base.by_index(i).unwrap();
            let path = part.name().unwrap().into_owned();
            let mut content = String::new();
            part.read_to_string(&mut content).unwrap();
            if path == "xl/a.xml" {
                content = content.replace(
                    "</worksheet>",
                    &format!(r#"<drawing xmlns:r="{REL_NS}" r:id="rd"/></worksheet>"#),
                );
            }
            zip.start_file(path, SimpleFileOptions::default()).unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        let photo = if with_picture {
            r#"<Relationship Id="pic" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="https://invalid.local/image.png" TargetMode="External"/>"#
        } else {
            ""
        };
        let rels = "http://schemas.openxmlformats.org/package/2006/relationships";
        for (path, content) in [
            (
                "xl/_rels/a.xml.rels",
                format!(
                    r#"<Relationships xmlns="{rels}"><Relationship Id="rd" Type="{REL_NS}/drawing" Target="drawings/drawing.xml"/></Relationships>"#
                ),
            ),
            (
                "xl/drawings/drawing.xml",
                format!(
                    r#"<d:wsDr xmlns:d="{}" xmlns:a="{}" xmlns:c="{}" xmlns:r="{REL_NS}"><d:oneCellAnchor><d:graphicFrame><d:nvGraphicFramePr><d:cNvPr name="Liris chart: sample"/></d:nvGraphicFramePr><a:graphic><a:graphicData uri="{}"><c:chart r:id="chart"/></a:graphicData></a:graphic></d:graphicFrame></d:oneCellAnchor></d:wsDr>"#,
                    DRAWING[0], MAIN[0], CHART[0], CHART[0]
                ),
            ),
            (
                "xl/drawings/_rels/drawing.xml.rels",
                format!(
                    r#"<Relationships xmlns="{rels}"><Relationship Id="chart" Type="{REL_NS}/chart" Target="{target}"/>{photo}</Relationships>"#
                ),
            ),
            ("xl/charts/chart.xml", chart),
        ] {
            zip.start_file(path, SimpleFileOptions::default()).unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn loads_live_rows_with_quoted_sheet_and_adjacent_headers() {
        let chart = sample_chart(
            "barChart",
            "'Café'!$B$2:$D$2",
            "<c:cat><c:numRef><c:f>Café!$B$1:$D$1</c:f></c:numRef></c:cat>",
            "<c:tx><c:strRef><c:f>Café!$A$2</c:f></c:strRef></c:tx>",
        );
        let bytes = package(chart, "../charts/chart.xml", true);
        let doc = Document::from_xlsx(&bytes).unwrap();
        let sheets = &doc.docs.as_ref().unwrap().sheets;
        let chart = &sheets[0].charts[0];
        assert_eq!(chart.id, "sample");
        assert_eq!(chart.by, Direction::Rows);
        assert_eq!(chart.range, "A1:D2");
        assert_eq!(chart.title, "Shore & _x0041_");
        assert_eq!(chart.legend, Legend::Bottom);
        let data = doc.sheet_chart("sheet-1", "sample").unwrap();
        assert_eq!(data["series"][0]["values"][0], 3.0);
        let skip = Document::from_xlsx_without_charts(&bytes).unwrap();
        assert!(skip.docs.unwrap().sheets[0].charts.is_empty());
    }

    #[test]
    fn recognizes_generated_singleton_and_external_quoted_names() {
        let chart = sample_chart(
            "lineChart",
            "'Mira''s Café'!$B$2:$B$2",
            r#"<c:cat><c:numLit><c:ptCount val="1"/><c:pt idx="0"><c:v>1</c:v></c:pt></c:numLit></c:cat>"#,
            "<c:tx><c:v>Series 1</c:v></c:tx>",
        );
        let chart = parse_chart(&chart, "Mira's Café", "chart-1".to_owned()).unwrap();
        assert_eq!(chart.range, "B2");
        assert_eq!(chart.by, Direction::Columns);
        assert!(!chart.header_row && !chart.header_column);
    }

    #[test]
    fn explicit_skip_works_for_unsupported_charts_without_weakening_paths() {
        let chart = sample_chart("pieChart", "Café!B2", "", "");
        let bytes = package(chart.clone(), "/xl/charts/chart.xml", false);
        assert!(
            Document::from_xlsx(&bytes)
                .err()
                .unwrap()
                .contains("--without-charts")
        );
        assert!(Document::from_xlsx_without_charts(&bytes).is_ok());
        let unsafe_paths = package(chart, "../../../../danger.xml", false);
        let error = Document::from_xlsx(&unsafe_paths).err().unwrap();
        assert!(error.contains("escapes the archive root"));
        assert!(!error.contains("--without-charts"));
    }
}
