use std::{collections::BTreeMap, fmt::Write as _};

use roxmltree::Node;

use super::{
    super::{
        Address, Sheet,
        sparklines::{Kind, MAX_PER_SHEET, Sparkline, normalized_range},
    },
    export::plain_xml,
};

const X14: &str = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";
const XM: &str = "http://schemas.microsoft.com/office/excel/2006/main";
const URI: &str = "{05C60535-1F16-4fd2-B633-F4F36F0B64E0}";

pub(super) fn write(xml: &mut String, sheet: &Sheet) {
    if sheet.sparklines.is_empty() {
        return;
    }
    write!(
        xml,
        r#"<extLst><ext uri="{URI}" xmlns:x14="{X14}"><x14:sparklineGroups xmlns:xm="{XM}">"#
    )
    .unwrap();
    let name = sheet.name.replace('\'', "''");
    for (cell, chart) in &sheet.sparklines {
        xml.push_str(r#"<x14:sparklineGroup displayEmptyCellsAs="gap""#);
        match chart.kind {
            Kind::Line => {}
            Kind::Column => xml.push_str(r#" type="column""#),
            Kind::WinLoss => xml.push_str(r#" type="stacked""#),
        }
        if chart.markers {
            xml.push_str(r#" markers="1""#);
        }
        xml.push_str(r#"><x14:colorSeries theme="4"/><x14:sparklines><x14:sparkline><xm:f>'"#);
        plain_xml(xml, &name);
        write!(
            xml,
            "'!{}</xm:f><xm:sqref>{cell}</xm:sqref></x14:sparkline></x14:sparklines></x14:sparklineGroup>",
            chart.range
        )
        .unwrap();
    }
    xml.push_str("</x14:sparklineGroups></ext></extLst>");
}

pub(super) fn read(
    root: Node<'_, '_>,
    ns: &str,
    name: &str,
) -> Result<BTreeMap<Address, Sparkline>, String> {
    let mut result = BTreeMap::new();
    let mut groups = root
        .descendants()
        .filter(|node| node.has_tag_name((X14, "sparklineGroups")));
    let Some(groups_node) = groups.next() else {
        if root.descendants().any(|node| {
            node.has_tag_name((ns, "ext"))
                && node
                    .attribute("uri")
                    .is_some_and(|uri| uri.eq_ignore_ascii_case(URI))
        }) {
            return Err("Missing worksheet sparkline groups".into());
        }
        return Ok(result);
    };
    let extension = groups_node.parent().ok_or("Missing sparkline extension")?;
    let extensions = extension.parent().ok_or("Missing worksheet extensions")?;
    if groups.next().is_some()
        || !extension.has_tag_name((ns, "ext"))
        || !extension
            .attribute("uri")
            .is_some_and(|uri| uri.eq_ignore_ascii_case(URI))
        || extension.children().filter(Node::is_element).count() != 1
        || !extensions.has_tag_name((ns, "extLst"))
        || extensions.parent() != Some(root)
        || groups_node.attributes().len() != 0
    {
        return Err("Unsupported XLSX sparkline extension structure".into());
    }
    for columns in root
        .children()
        .filter(|node| node.has_tag_name((ns, "cols")))
    {
        for column in columns
            .children()
            .filter(|node| node.has_tag_name((ns, "col")))
        {
            if super::filters::flag(column.attribute("hidden"))? {
                return Err("XLSX sparklines on sheets with hidden columns are unsupported".into());
            }
        }
    }
    for group in groups_node.children().filter(Node::is_element) {
        if !group.has_tag_name((X14, "sparklineGroup"))
            || group.attribute("displayEmptyCellsAs") != Some("gap")
        {
            return Err("Unsupported XLSX sparkline group".into());
        }
        for attr in group.attributes() {
            let supported = attr.namespace().is_none()
                && match attr.name() {
                    "type" | "markers" => true,
                    "displayEmptyCellsAs" => attr.value() == "gap",
                    "minAxisType" | "maxAxisType" => attr.value() == "individual",
                    "displayHidden" | "displayXAxis" | "rightToLeft" | "dateAxis" | "negative"
                    | "high" | "low" | "first" | "last" => {
                        !super::filters::flag(Some(attr.value()))?
                    }
                    _ => false,
                };
            if !supported {
                return Err(format!("Unsupported XLSX sparkline option {}", attr.name()));
            }
        }
        let kind = match group.attribute("type") {
            None | Some("line") => Kind::Line,
            Some("column") => Kind::Column,
            Some("stacked") => Kind::WinLoss,
            _ => return Err("Unsupported XLSX sparkline type".into()),
        };
        let markers = super::filters::flag(group.attribute("markers"))?;
        let mut children = group.children().filter(Node::is_element).peekable();
        if let Some(color) = children.next_if(|node| node.has_tag_name((X14, "colorSeries")))
            && (color.attribute("theme") != Some("4")
                || color.attributes().len() != 1
                || color.children().any(|node| node.is_element()))
        {
            return Err("Unsupported XLSX sparkline series color".into());
        }
        let charts = children
            .next()
            .filter(|node| node.has_tag_name((X14, "sparklines")));
        let charts = charts
            .filter(|node| node.attributes().len() == 0 && children.next().is_none())
            .ok_or("Unsupported XLSX sparkline styling or group extent")?;
        let mut any = false;
        for chart in charts.children().filter(Node::is_element) {
            any = true;
            if result.len() == MAX_PER_SHEET
                || !chart.has_tag_name((X14, "sparkline"))
                || chart.attributes().len() != 0
            {
                return Err("Invalid or excessive XLSX sparklines".into());
            }
            let mut fields = chart.children().filter(Node::is_element);
            let source = text(fields.next(), "f")?;
            let target = text(fields.next(), "sqref")?;
            if fields.next().is_some() {
                return Err("Unsupported XLSX sparkline fields".into());
            }
            let (source_sheet, range) = source
                .rsplit_once('!')
                .ok_or("Missing XLSX sparkline source sheet")?;
            let quoted = format!("'{}'", name.replace('\'', "''"));
            if source_sheet != name && source_sheet != quoted {
                return Err("XLSX sparklines require a same-sheet source range".into());
            }
            let (_, range) = normalized_range(range)?;
            let cell = Address::parse(target)?;
            if result
                .insert(
                    cell,
                    Sparkline {
                        range,
                        kind,
                        markers,
                    },
                )
                .is_some()
            {
                return Err(format!("Duplicate XLSX sparkline destination {cell}"));
            }
        }
        if !any {
            return Err("Empty XLSX sparkline group".into());
        }
    }
    if result.is_empty() {
        return Err("Empty XLSX sparkline extension".into());
    }
    Ok(result)
}

fn text<'a>(node: Option<Node<'a, '_>>, name: &str) -> Result<&'a str, String> {
    let node = node
        .filter(|node| node.has_tag_name((XM, name)) && node.attributes().len() == 0)
        .ok_or("Invalid XLSX sparkline fields")?;
    let mut children = node.children();
    let value = children
        .next()
        .filter(|child| child.is_text())
        .and_then(|child| child.text())
        .filter(|_| children.next().is_none());
    value
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| "Invalid XLSX sparkline reference".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_unrepresented_options_and_foreign_sources() {
        let ns = "urn:worksheet";
        let xml = format!(
            r#"<worksheet xmlns="{ns}"><extLst><ext uri="{URI}">
        <h:sparklineGroups xmlns:h="{X14}" xmlns:x="{XM}">
        <h:sparklineGroup displayEmptyCellsAs="gap"><h:colorSeries theme="4"/>
        <h:sparklines><h:sparkline><x:f>Plot!A1:B1</x:f><x:sqref>C1</x:sqref></h:sparkline></h:sparklines>
        </h:sparklineGroup></h:sparklineGroups></ext></extLst></worksheet>"#
        );
        let parse = |input: &str| {
            let doc = roxmltree::Document::parse(input).unwrap();
            read(doc.root_element(), ns, "Plot")
        };
        assert_eq!(parse(&xml).unwrap().len(), 1);
        assert!(parse(&xml.replace("Plot!", "Other!")).is_err());
        assert!(parse(&xml.replace("As=\"gap\"", "As=\"span\"")).is_err());
        assert!(parse(&xml.replace("theme=\"4\"", "rgb=\"FF556677\"")).is_err());
    }
}
