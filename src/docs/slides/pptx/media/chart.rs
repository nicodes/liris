use std::fmt::Write as _;

use super::{CHART_NS, Chart, ChartKind, DRAWING, Legend, RELATIONS, art};

pub(super) fn encode(chart: &Chart) -> Result<String, String> {
    let tag = match chart.kind {
        ChartKind::Column | ChartKind::Bar => "barChart",
        ChartKind::Line => "lineChart",
        ChartKind::Area => "areaChart",
    };
    let mut out = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><c:chartSpace xmlns:c="{CHART_NS}" xmlns:a="{DRAWING}" xmlns:r="{RELATIONS}"><c:chart>"#
    );
    if !chart.title.is_empty() {
        out.push_str("<c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>");
        art::escape(&mut out, &chart.title)?;
        out.push_str("</a:t></a:r></a:p></c:rich></c:tx><c:overlay val=\"0\"/></c:title>");
    } else {
        out.push_str("<c:autoTitleDeleted val=\"1\"/>");
    }
    let _ = write!(out, "<c:plotArea><c:layout/><c:{tag}>");
    if tag == "barChart" {
        let direction = if chart.kind == ChartKind::Bar {
            "bar"
        } else {
            "col"
        };
        let _ = write!(
            out,
            r#"<c:barDir val="{direction}"/><c:grouping val="clustered"/><c:varyColors val="0"/>"#
        );
    } else {
        out.push_str("<c:grouping val=\"standard\"/><c:varyColors val=\"0\"/>");
    }
    let end = chart.categories.len() + 1;
    for (i, series) in chart.series.iter().enumerate() {
        let col = char::from(b'B' + i as u8);
        let _ = write!(
            out,
            r#"<c:ser><c:idx val="{i}"/><c:order val="{i}"/><c:tx><c:strRef><c:f>Sheet1!${col}$1</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>"#
        );
        art::escape(&mut out, &series.name)?;
        out.push_str("</c:v></c:pt></c:strCache></c:strRef></c:tx>");
        if tag == "barChart" {
            out.push_str("<c:invertIfNegative val=\"0\"/>");
        }
        let _ = write!(
            out,
            r#"<c:cat><c:strRef><c:f>Sheet1!$A$2:$A${end}</c:f><c:strCache><c:ptCount val="{}"/>"#,
            chart.categories.len()
        );
        for (i, category) in chart.categories.iter().enumerate() {
            let _ = write!(out, r#"<c:pt idx="{i}"><c:v>"#);
            art::escape(&mut out, category)?;
            out.push_str("</c:v></c:pt>");
        }
        out.push_str("</c:strCache></c:strRef></c:cat>");
        let _ = write!(
            out,
            r#"<c:val><c:numRef><c:f>Sheet1!${col}$2:${col}${end}</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="{}"/>"#,
            series.values.len()
        );
        for (i, value) in series.values.iter().enumerate() {
            if let Some(value) = value {
                let _ = write!(out, r#"<c:pt idx="{i}"><c:v>{value}</c:v></c:pt>"#);
            }
        }
        out.push_str("</c:numCache></c:numRef></c:val></c:ser>");
    }
    if chart.data_labels {
        out.push_str("<c:dLbls><c:showVal val=\"1\"/></c:dLbls>");
    }
    if tag == "barChart" {
        out.push_str("<c:gapWidth val=\"130\"/><c:overlap val=\"0\"/>");
    }
    let _ = write!(
        out,
        r#"<c:axId val="50001"/><c:axId val="50002"/></c:{tag}>"#
    );
    let (category, value) = if chart.kind == ChartKind::Bar {
        ("l", "b")
    } else {
        ("b", "l")
    };
    let grid = if chart.gridlines {
        "<c:majorGridlines/>"
    } else {
        ""
    };
    let _ = write!(
        out,
        r#"<c:catAx><c:axId val="50001"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:axPos val="{category}"/><c:crossAx val="50002"/><c:crosses val="autoZero"/><c:auto val="1"/><c:lblAlgn val="ctr"/><c:lblOffset val="100"/></c:catAx><c:valAx><c:axId val="50002"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:axPos val="{value}"/>{grid}<c:crossAx val="50001"/><c:crosses val="autoZero"/><c:crossBetween val="between"/></c:valAx></c:plotArea>"#
    );
    let legend = match chart.legend {
        Legend::Bottom => Some("b"),
        Legend::Top => Some("t"),
        Legend::Left => Some("l"),
        Legend::Right => Some("r"),
        Legend::None => None,
    };
    if let Some(legend) = legend {
        let _ = write!(
            out,
            r#"<c:legend><c:legendPos val="{legend}"/><c:overlay val="0"/></c:legend>"#
        );
    }
    out.push_str(r#"<c:plotVisOnly val="1"/><c:dispBlanksAs val="gap"/></c:chart><c:externalData r:id="rId1"><c:autoUpdate val="0"/></c:externalData></c:chartSpace>"#);
    Ok(out)
}
