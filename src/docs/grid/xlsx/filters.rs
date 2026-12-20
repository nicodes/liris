use std::{collections::BTreeSet, fmt::Write as _};

use roxmltree::Node;

use super::super::{
    GRID_MAX_CELLS, Range,
    filter::{Condition, Criterion, MAX_VALUES, Operator, RangeFilter, column_index, column_name},
};

fn elements<'a, 'input>(node: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children().filter(Node::is_element)
}

fn accepts(node: Node<'_, '_>, ns: &str, name: &str, attributes: &[&str]) -> bool {
    node.has_tag_name((ns, name))
        && node.attributes().all(|attribute| {
            attribute.namespace().is_none() && attributes.contains(&attribute.name())
        })
        && node
            .children()
            .all(|child| !child.is_text() || child.text().unwrap_or("").trim().is_empty())
}

fn leaf(node: Node<'_, '_>, ns: &str, name: &str, attributes: &[&str]) -> bool {
    accepts(node, ns, name, attributes) && elements(node).next().is_none()
}

pub(super) fn flag(value: Option<&str>) -> Result<bool, String> {
    match value {
        None | Some("0" | "false") => Ok(false),
        Some("1" | "true") => Ok(true),
        _ => Err("Invalid XLSX worksheet row visibility flag".into()),
    }
}

pub(super) fn read(root: Node<'_, '_>, ns: &str) -> Result<Option<RangeFilter>, String> {
    let unsupported = || "Unsupported XLSX worksheet AutoFilter or sort state";
    if root.descendants().filter(Node::is_element).any(|node| {
        node.tag_name().name() == "sortState"
            || node.tag_name().name() == "autoFilter"
                && (node.parent() != Some(root) || !node.has_tag_name((ns, "autoFilter")))
    }) {
        return Err(unsupported().into());
    }
    let mut filters = elements(root).filter(|node| node.has_tag_name((ns, "autoFilter")));
    let Some(filter) = filters.next() else {
        if let Some(properties) = elements(root).find(|node| node.has_tag_name((ns, "sheetPr")))
            && flag(properties.attribute("filterMode"))?
        {
            return Err("XLSX worksheet filter mode lacks supported criteria".into());
        }
        return Ok(None);
    };
    if filters.next().is_some() || !accepts(filter, ns, "autoFilter", &["ref"]) {
        return Err(unsupported().into());
    }
    if elements(root).any(|node| node.tag_name().name() == "mergeCells") {
        return Err("XLSX worksheet filters with merged cells are unsupported".into());
    }
    if elements(root).any(|node| node.tag_name().name() == "pivotTableParts") {
        return Err("XLSX worksheet filters with pivot tables are unsupported".into());
    }
    let range = Range::parse(filter.attribute("ref").ok_or_else(unsupported)?)?;
    let mut result = RangeFilter {
        range: range.canonical(),
        criteria: Vec::new(),
    };
    for node in elements(filter) {
        if result.criteria.len() == 16
            || !accepts(
                node,
                ns,
                "filterColumn",
                &["colId", "hiddenButton", "showButton"],
            )
            || flag(node.attribute("hiddenButton"))?
            || node.attribute("showButton").is_some() && !flag(node.attribute("showButton"))?
        {
            return Err(unsupported().into());
        }
        let index = node
            .attribute("colId")
            .and_then(|value| value.parse::<usize>().ok())
            .filter(|index| *index < range.cols())
            .ok_or_else(unsupported)?;
        let mut children = elements(node);
        let Some(condition) = children.next() else {
            continue;
        };
        if children.next().is_some() {
            return Err(unsupported().into());
        }
        let condition = if accepts(condition, ns, "filters", &["blank"]) {
            let blanks = flag(condition.attribute("blank"))?;
            let mut values = Vec::new();
            for value in elements(condition) {
                if values.len() == MAX_VALUES || !leaf(value, ns, "filter", &["val"]) {
                    return Err(unsupported().into());
                }
                values.push(super::import::decode_filter_value(
                    value.attribute("val").ok_or_else(unsupported)?,
                )?);
            }
            Condition::Text { values, blanks }
        } else if accepts(condition, ns, "customFilters", &["and"]) {
            flag(condition.attribute("and"))?;
            let mut comparisons = elements(condition);
            let comparison = comparisons.next().ok_or_else(unsupported)?;
            if comparisons.next().is_some()
                || !leaf(comparison, ns, "customFilter", &["operator", "val"])
            {
                return Err(unsupported().into());
            }
            let operator = match comparison.attribute("operator").unwrap_or("equal") {
                "equal" => Operator::Equal,
                "notEqual" => Operator::NotEqual,
                "lessThan" => Operator::LessThan,
                "lessThanOrEqual" => Operator::LessThanOrEqual,
                "greaterThan" => Operator::GreaterThan,
                "greaterThanOrEqual" => Operator::GreaterThanOrEqual,
                _ => return Err(unsupported().into()),
            };
            let value = comparison
                .attribute("val")
                .ok_or_else(unsupported)?
                .parse::<f64>()
                .map_err(|_| "Only finite numeric XLSX custom filters are supported")?;
            Condition::Number { operator, value }
        } else {
            return Err(unsupported().into());
        };
        result.criteria.push(Criterion {
            column: column_name(range.start.col() + index as u32),
            condition,
        });
    }
    result.normalize()?;
    Ok(Some(result))
}

pub(super) fn classify_rows(
    stored: &BTreeSet<u32>,
    excluded: &BTreeSet<u32>,
) -> Result<BTreeSet<u32>, String> {
    if !stored.is_empty() && !excluded.is_subset(stored) {
        return Err(
            "Saved XLSX row visibility conflicts with its worksheet filter criteria".into(),
        );
    }
    let independent: BTreeSet<_> = stored.difference(excluded).copied().collect();
    if independent.len() > GRID_MAX_CELLS {
        return Err("XLSX contains too many independently hidden worksheet rows".into());
    }
    Ok(independent)
}

pub(super) fn write(xml: &mut String, filter: &RangeFilter) -> Result<(), String> {
    let range = filter.bounds()?;
    if filter.criteria.is_empty() {
        write!(xml, r#"<autoFilter ref="{}"/>"#, range.canonical()).unwrap();
        return Ok(());
    }
    write!(xml, r#"<autoFilter ref="{}">"#, range.canonical()).unwrap();
    for criterion in &filter.criteria {
        let index = column_index(&criterion.column)? - range.start.col();
        write!(xml, r#"<filterColumn colId="{index}">"#).unwrap();
        match &criterion.condition {
            Condition::Text { values, blanks } => {
                xml.push_str(if *blanks {
                    r#"<filters blank="1">"#
                } else {
                    "<filters>"
                });
                for value in values {
                    xml.push_str(r#"<filter val=""#);
                    super::export::xml_text(xml, value);
                    xml.push_str(r#""/>"#);
                }
                xml.push_str("</filters>");
            }
            Condition::Number { operator, value } => {
                let operator = match operator {
                    Operator::Equal => "equal",
                    Operator::NotEqual => "notEqual",
                    Operator::LessThan => "lessThan",
                    Operator::LessThanOrEqual => "lessThanOrEqual",
                    Operator::GreaterThan => "greaterThan",
                    Operator::GreaterThanOrEqual => "greaterThanOrEqual",
                };
                write!(xml, r#"<customFilters and="1"><customFilter operator="{operator}" val="{value}"/></customFilters>"#).unwrap();
            }
        }
        xml.push_str("</filterColumn>");
    }
    xml.push_str("</autoFilter>");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_sort_color_merge_and_stale_flags_are_refused() {
        let ns = "urn:test";
        for (criteria, sibling) in [
            ("<sortState ref=\"A1:B4\"/>", ""),
            (
                "<filterColumn colId=\"0\"><colorFilter dxfId=\"0\"/></filterColumn>",
                "",
            ),
            ("", "<mergeCells><mergeCell ref=\"A1:B1\"/></mergeCells>"),
            (
                "<filterColumn colId=\"0\"><customFilters><customFilter val=\"1\"/><customFilter val=\"2\"/></customFilters></filterColumn>",
                "",
            ),
        ] {
            let xml = format!(
                "<worksheet xmlns=\"{ns}\"><autoFilter ref=\"A1:B4\">{criteria}</autoFilter>{sibling}</worksheet>"
            );
            let xml = roxmltree::Document::parse(&xml).unwrap();
            assert!(read(xml.root_element(), ns).is_err());
        }
        assert!(classify_rows(&BTreeSet::from([2, 4]), &BTreeSet::from([2, 3])).is_err());
    }
}
