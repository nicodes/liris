use std::fmt::Write as _;

use roxmltree::Node;

use super::super::{
    Range,
    validation::{ListRule, MAX_LIST_LENGTH, MAX_RULES, Policy, validate_rules},
};

pub(super) fn read(worksheet: Node<'_, '_>, ns: &str) -> Result<Vec<ListRule>, String> {
    let is_validation =
        |node: Node<'_, '_>| matches!(node.tag_name().name(), "dataValidations" | "dataValidation");
    if worksheet
        .descendants()
        .filter(Node::is_element)
        .any(|node| {
            is_validation(node)
                && (node.tag_name().namespace() != Some(ns)
                    || match node.tag_name().name() {
                        "dataValidations" => node.parent() != Some(worksheet),
                        _ => node.parent().is_none_or(|parent| {
                            !parent.has_tag_name((ns, "dataValidations"))
                                || parent.parent() != Some(worksheet)
                        }),
                    })
        })
    {
        return Err("Unsupported extended worksheet data validation".into());
    }
    let mut groups = worksheet
        .children()
        .filter(|node| node.has_tag_name((ns, "dataValidations")));
    let Some(group) = groups.next() else {
        return Ok(Vec::new());
    };
    if groups.next().is_some()
        || group
            .attributes()
            .any(|attr| attr.namespace().is_some() || attr.name() != "count")
    {
        return Err("Unsupported XLSX data validation collection".into());
    }
    let mut rules = Vec::new();
    let mut count = 0;
    for node in group.children().filter(Node::is_element) {
        if !node.has_tag_name((ns, "dataValidation"))
            || node.attribute("type") != Some("list")
            || node.attributes().any(|attr| {
                attr.namespace().is_some()
                    || !matches!(
                        attr.name(),
                        "type"
                            | "sqref"
                            | "allowBlank"
                            | "showDropDown"
                            | "showErrorMessage"
                            | "showInputMessage"
                            | "errorStyle"
                    )
            })
            || flag(node, "showDropDown")?
            || !flag(node, "showErrorMessage")?
        {
            return Err("Unsupported XLSX data validation. Expected an inline list with a dropdown and Stop or Warning behavior".into());
        }
        // A prompt switch without prompt text has no visible effect.
        flag(node, "showInputMessage")?;
        let policy = match node.attribute("errorStyle").unwrap_or("stop") {
            "stop" => Policy::Stop,
            "warning" => Policy::Warn,
            _ => return Err("Unsupported XLSX validation error style".into()),
        };
        let allow_blank = flag(node, "allowBlank")?;
        let mut children = node.children().filter(Node::is_element);
        let formula = children
            .next()
            .ok_or("XLSX list validation has no formula1")?;
        if !formula.has_tag_name((ns, "formula1"))
            || children.next().is_some()
            || formula.attributes().len() != 0
            || formula.children().any(|child| !child.is_text())
        {
            return Err("Unsupported XLSX list validation formula".into());
        }
        let expression = formula.text().unwrap_or_default();
        let literal = expression
            .strip_prefix('"')
            .and_then(|text| text.strip_suffix('"'))
            .ok_or("Unsupported XLSX list validation source. Expected a quoted inline list")?;
        if literal.encode_utf16().take(MAX_LIST_LENGTH + 1).count() > MAX_LIST_LENGTH {
            return Err("XLSX inline list validation exceeds 255 UTF-16 units".into());
        }
        let values = literal.split(',').map(str::to_owned).collect::<Vec<_>>();
        let mut ranges = node
            .attribute("sqref")
            .ok_or("XLSX list validation has no target range")?
            .split_ascii_whitespace()
            .peekable();
        if ranges.peek().is_none() {
            return Err("XLSX list validation has an empty range".into());
        }
        for range in ranges {
            if rules.len() == MAX_RULES {
                return Err(format!("XLSX list validation exceeds {MAX_RULES} ranges"));
            }
            rules.push(ListRule {
                range: Range::parse(range)?,
                values: values.clone(),
                allow_blank,
                policy,
            });
        }
        count += 1;
    }
    if group
        .attribute("count")
        .is_some_and(|attr| attr.parse::<usize>().ok() != Some(count))
    {
        return Err("XLSX data validation count does not match its rules".into());
    }
    rules.sort_by_key(|rule| rule.range.start);
    validate_rules(&rules)?;
    Ok(rules)
}

fn flag(node: Node<'_, '_>, name: &str) -> Result<bool, String> {
    match node.attribute(name) {
        None | Some("0" | "false") => Ok(false),
        Some("1" | "true") => Ok(true),
        _ => Err(format!("Invalid XLSX data validation {name}")),
    }
}

pub(super) fn write(xml: &mut String, rules: &[ListRule]) -> Result<(), String> {
    if rules.is_empty() {
        return Ok(());
    }
    validate_rules(rules)?;
    write!(xml, r#"<dataValidations count="{}">"#, rules.len()).unwrap();
    for rule in rules {
        let policy = match rule.policy {
            Policy::Stop => "stop",
            Policy::Warn => "warning",
        };
        write!(xml,
            r#"<dataValidation type="list" errorStyle="{policy}" allowBlank="{}" showDropDown="0" showErrorMessage="1" sqref="{}"><formula1>""#,
            u8::from(rule.allow_blank),
            rule.range.canonical(),
        ).unwrap();
        super::export::plain_xml(xml, &rule.values.join(","));
        xml.push_str("\"</formula1></dataValidation>");
    }
    xml.push_str("</dataValidations>");
    Ok(())
}
