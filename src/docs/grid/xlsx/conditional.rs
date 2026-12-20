//! OOXML conditional formulas and cell comparisons with differential colors.
use std::{collections::BTreeMap, fmt::Write as _};

use roxmltree::Node;

use super::super::{
    Range,
    highlight::{Colors, Comparison, MAX_RULES, Rule},
};

const UNSUPPORTED_RULE: &str = "unsupported XLSX conditional formatting; expected a single range and a supported expression or numeric cell comparison";
const UNSUPPORTED_STYLE: &str =
    "unsupported XLSX conditional format style; expected RGB text or a solid RGB fill";
type Differential = Result<Colors, String>;

const COMPARISONS: [(Comparison, &str); 8] = [
    (Comparison::GreaterThan, "greaterThan"),
    (Comparison::GreaterThanOrEqual, "greaterThanOrEqual"),
    (Comparison::LessThan, "lessThan"),
    (Comparison::LessThanOrEqual, "lessThanOrEqual"),
    (Comparison::Equal, "equal"),
    (Comparison::NotEqual, "notEqual"),
    (Comparison::Between, "between"),
    (Comparison::NotBetween, "notBetween"),
];

pub(super) fn read_styles(root: Node<'_, '_>, ns: &str) -> Result<Vec<Differential>, String> {
    let mut groups = root
        .children()
        .filter(|node| node.has_tag_name((ns, "dxfs")));
    let Some(group) = groups.next() else {
        return Ok(Vec::new());
    };
    if groups.next().is_some() {
        return Err("multiple XLSX differential style tables".into());
    }
    let mut styles = Vec::new();
    for node in group.children().filter(Node::is_element) {
        if styles.len() == 4096 || !node.has_tag_name((ns, "dxf")) {
            return Err("invalid or excessive XLSX differential style records".into());
        }
        // Other objects, such as table styles, can use distinct records. Only
        // differential styles referenced by a supported rule must be editable.
        styles.push(read_colors(node, ns));
    }
    if group
        .attribute("count")
        .is_some_and(|count| count.parse::<usize>().ok() != Some(styles.len()))
    {
        return Err("XLSX differential style count does not match its records".into());
    }
    Ok(styles)
}

fn read_colors(node: Node<'_, '_>, ns: &str) -> Differential {
    let mut colors = Colors::default();
    if node.attributes().len() > 0 {
        return Err(UNSUPPORTED_STYLE.into());
    }
    for part in node.children().filter(Node::is_element) {
        if part.attributes().len() > 0 {
            return Err(UNSUPPORTED_STYLE.into());
        }
        if part.has_tag_name((ns, "font")) && colors.color.is_none() {
            let color = one_child(part, ns, "color")?;
            colors.color = Some(rgb(color)?);
        } else if part.has_tag_name((ns, "fill")) && colors.fill.is_none() {
            let pattern = one_child(part, ns, "patternFill")?;
            if !matches!(pattern.attribute("patternType"), None | Some("solid"))
                || pattern
                    .attributes()
                    .any(|attr| attr.namespace().is_some() || attr.name() != "patternType")
            {
                return Err(UNSUPPORTED_STYLE.into());
            }
            let mut foreground = None;
            let mut background = None;
            for item in pattern.children().filter(Node::is_element) {
                if item.has_tag_name((ns, "fgColor")) && foreground.is_none() {
                    foreground = Some(rgb(item)?);
                } else if item.has_tag_name((ns, "bgColor")) && background.is_none() {
                    background = Some(rgb(item)?);
                } else {
                    return Err(UNSUPPORTED_STYLE.into());
                }
            }
            if foreground
                .as_ref()
                .zip(background.as_ref())
                .is_some_and(|(a, b)| a != b)
            {
                return Err(UNSUPPORTED_STYLE.into());
            }
            colors.fill = Some(foreground.or(background).ok_or(UNSUPPORTED_STYLE)?);
        } else {
            return Err(UNSUPPORTED_STYLE.into());
        }
    }
    colors.validate()?;
    Ok(colors)
}

fn one_child<'a, 'input>(
    node: Node<'a, 'input>,
    ns: &str,
    name: &str,
) -> Result<Node<'a, 'input>, String> {
    let mut children = node.children().filter(Node::is_element);
    let child = children.next().ok_or(UNSUPPORTED_STYLE)?;
    if !child.has_tag_name((ns, name)) || children.next().is_some() {
        return Err(UNSUPPORTED_STYLE.into());
    }
    Ok(child)
}

fn rgb(node: Node<'_, '_>) -> Result<String, String> {
    let value = node.attribute("rgb").ok_or(UNSUPPORTED_STYLE)?;
    if node.attributes().len() != 1
        || node.children().any(|child| child.is_element())
        || !matches!(value.len(), 6 | 8)
        || !value.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(UNSUPPORTED_STYLE.into());
    }
    Ok(format!(
        "#{}",
        value[value.len() - 6..].to_ascii_uppercase()
    ))
}

pub(super) fn read_rules(
    root: Node<'_, '_>,
    ns: &str,
    styles: &[Differential],
) -> Result<Vec<Rule>, String> {
    let mut rules = BTreeMap::new();
    for group in root.descendants().filter(Node::is_element).filter(|node| {
        matches!(
            node.tag_name().name(),
            "conditionalFormatting" | "conditionalFormattings" | "cfRule"
        )
    }) {
        if group.has_tag_name((ns, "cfRule"))
            && group
                .parent()
                .is_some_and(|parent| parent.has_tag_name((ns, "conditionalFormatting")))
        {
            continue;
        }
        if !group.has_tag_name((ns, "conditionalFormatting"))
            || group.parent() != Some(root)
            || group.attributes().len() != 1
        {
            return Err("unsupported extended XLSX conditional formatting".into());
        }
        let range = Range::parse(group.attribute("sqref").ok_or(UNSUPPORTED_RULE)?)?.canonical();
        let mut children = group.children().filter(Node::is_element).peekable();
        if children.peek().is_none() {
            return Err(UNSUPPORTED_RULE.into());
        }
        for node in children {
            if rules.len() == MAX_RULES {
                return Err(format!("XLSX sheet exceeds {MAX_RULES} highlight rules"));
            }
            if !node.has_tag_name((ns, "cfRule"))
                || node.attributes().any(|attr| {
                    attr.namespace().is_some()
                        || !matches!(
                            attr.name(),
                            "type" | "dxfId" | "priority" | "operator" | "stopIfTrue"
                        )
                })
            {
                return Err(UNSUPPORTED_RULE.into());
            }
            let priority = node
                .attribute("priority")
                .and_then(|value| value.parse::<u32>().ok())
                .filter(|&priority| priority > 0)
                .ok_or("invalid XLSX conditional format priority")?;
            let index = node
                .attribute("dxfId")
                .and_then(|value| value.parse::<usize>().ok())
                .ok_or(UNSUPPORTED_STYLE)?;
            let colors = styles.get(index).ok_or(UNSUPPORTED_STYLE)?.clone()?;
            let stop_if_true = match node.attribute("stopIfTrue") {
                None | Some("0" | "false") => false,
                Some("1" | "true") => true,
                _ => return Err(UNSUPPORTED_RULE.into()),
            };
            let mut children = node.children().filter(Node::is_element);
            let first = formula_text(children.next().ok_or(UNSUPPORTED_RULE)?, ns)?;
            let second = children
                .next()
                .map(|child| formula_text(child, ns))
                .transpose()?;
            if children.next().is_some() {
                return Err(UNSUPPORTED_RULE.into());
            }
            let (comparison, threshold, upper, formula) = match node.attribute("type") {
                Some("cellIs") => {
                    let operator = COMPARISONS
                        .iter()
                        .find(|(_, name)| node.attribute("operator") == Some(*name))
                        .map(|(comparison, _)| *comparison)
                        .ok_or(UNSUPPORTED_RULE)?;
                    (
                        Some(operator),
                        Some(numeric_threshold(first)?),
                        second.map(numeric_threshold).transpose()?,
                        None,
                    )
                }
                Some("expression") if second.is_none() && node.attribute("operator").is_none() => {
                    let source = first.trim();
                    (
                        None,
                        None,
                        None,
                        Some(format!("={}", source.strip_prefix('=').unwrap_or(source))),
                    )
                }
                _ => return Err(UNSUPPORTED_RULE.into()),
            };
            let rule = Rule {
                range: range.clone(),
                comparison,
                threshold,
                upper,
                formula,
                colors,
                stop_if_true,
            };
            rule.validate()?;
            if rules.insert(priority, rule).is_some() {
                return Err("duplicate XLSX conditional format priority".into());
            }
        }
    }
    Ok(rules.into_values().collect())
}

fn formula_text<'a>(node: Node<'a, '_>, ns: &str) -> Result<&'a str, String> {
    if !node.has_tag_name((ns, "formula"))
        || node.attributes().len() != 0
        || node.children().count() != 1
    {
        return Err(UNSUPPORTED_RULE.into());
    }
    node.text().ok_or_else(|| UNSUPPORTED_RULE.into())
}

fn numeric_threshold(text: &str) -> Result<f64, String> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .ok_or_else(|| "XLSX highlight thresholds must be finite numeric constants".into())
}

pub(super) fn write_rule(xml: &mut String, rule: &Rule, priority: usize, style: usize) {
    let stop = if rule.stop_if_true {
        r#" stopIfTrue="1""#
    } else {
        ""
    };
    write!(xml, r#"<conditionalFormatting sqref="{}">"#, rule.range).unwrap();
    if let Some(formula) = &rule.formula {
        write!(
            xml,
            r#"<cfRule type="expression" dxfId="{style}" priority="{priority}"{stop}><formula>"#
        )
        .unwrap();
        super::export::plain_xml(xml, &formula[1..]);
        xml.push_str("</formula>");
    } else {
        let operator = COMPARISONS
            .iter()
            .find(|(comparison, _)| Some(*comparison) == rule.comparison)
            .expect("each supported comparison has an OOXML operator")
            .1;
        let threshold = rule
            .threshold
            .expect("validated numeric highlight threshold");
        write!(xml, r#"<cfRule type="cellIs" dxfId="{style}" priority="{priority}" operator="{operator}"{stop}><formula>{threshold}</formula>"#).unwrap();
        if let Some(upper) = rule.upper {
            write!(xml, "<formula>{upper}</formula>").unwrap();
        }
    }
    xml.push_str("</cfRule></conditionalFormatting>");
}

pub(super) fn write_styles(xml: &mut String, styles: &[&Colors]) {
    if styles.is_empty() {
        return;
    }
    write!(xml, r#"<dxfs count="{}">"#, styles.len()).unwrap();
    for style in styles {
        xml.push_str("<dxf>");
        if let Some(color) = &style.color {
            write!(xml, r#"<font><color rgb="FF{}"/></font>"#, &color[1..]).unwrap();
        }
        if let Some(fill) = &style.fill {
            let rgb = &fill[1..];
            write!(xml, r#"<fill><patternFill patternType="solid"><fgColor rgb="FF{rgb}"/><bgColor rgb="FF{rgb}"/></patternFill></fill>"#).unwrap();
        }
        xml.push_str("</dxf>");
    }
    xml.push_str("</dxfs>");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlight_validation_refuses_unrepresented_xlsx_behavior() {
        let ns = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
        let styles = vec![Ok(Colors {
            fill: Some("#FFC7CE".into()),
            color: None,
        })];
        for (range, priority, rule_type, formula) in [
            ("A1 A2", "1", "cellIs", "5"),
            ("A1", "0", "cellIs", "5"),
            ("A1", "1", "expression", "5"),
            ("A1", "1", "cellIs", "$B$5"),
            ("A1", "1", "cellIs", "5<!--split-->&#43;A1"),
            ("A1", "1", "cellIs", "\"5\""),
        ] {
            let xml = format!(
                r#"<worksheet xmlns="{ns}"><conditionalFormatting sqref="{range}">
                <cfRule type="{rule_type}" operator="greaterThan" priority="{priority}" dxfId="0">
                <formula>{formula}</formula></cfRule></conditionalFormatting></worksheet>"#
            );
            let doc = roxmltree::Document::parse(&xml).unwrap();
            assert!(
                read_rules(doc.root_element(), ns, &styles).is_err(),
                "{xml}"
            );
        }
        let xml = format!(
            r#"<styleSheet xmlns="{ns}"><dxfs count="1"><dxf>
            <font><b/><color rgb="FF990000"/></font></dxf></dxfs></styleSheet>"#
        );
        let doc = roxmltree::Document::parse(&xml).unwrap();
        assert!(read_styles(doc.root_element(), ns).unwrap()[0].is_err());
    }
}
