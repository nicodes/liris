use std::{collections::BTreeMap, fmt::Write as _};

use roxmltree::Node;

use super::super::{
    Address, Range, Sheet,
    validation::{ListRule, ListSource, MAX_LIST_LENGTH, MAX_RULES, Policy, validate_rules},
};

pub(super) struct ImportSources {
    sheets: Vec<String>,
    names: Vec<DefinedName>,
}

struct DefinedName {
    name: String,
    scope: Option<usize>,
    target: String,
}

pub(super) struct ImportSite<'a> {
    sources: &'a ImportSources,
    index: usize,
}

impl ImportSources {
    pub(super) fn new(sheets: Vec<String>, names: Option<Node<'_, '_>>, ns: &str) -> Self {
        let names = names
            .into_iter()
            .flat_map(|node| node.children())
            .filter(|node| node.has_tag_name((ns, "definedName")))
            .filter_map(|node| {
                let scope = node
                    .attribute("localSheetId")
                    .map(str::parse::<usize>)
                    .transpose()
                    .ok()?;
                Some(DefinedName {
                    name: node.attribute("name")?.to_lowercase(),
                    scope,
                    target: node.text()?.to_owned(),
                })
            })
            .collect();
        Self { sheets, names }
    }

    pub(super) fn site(&self, index: usize) -> ImportSite<'_> {
        ImportSite {
            sources: self,
            index,
        }
    }
}

impl ImportSite<'_> {
    fn source(&self, expression: &str) -> Result<ListSource, String> {
        let expression = expression
            .trim()
            .strip_prefix('=')
            .unwrap_or(expression.trim());
        if let Some(source) = self.reference(expression, Some(self.index))? {
            return Ok(source);
        }
        let name = expression.to_lowercase();
        for scope in [Some(self.index), None] {
            let mut definitions = self
                .sources
                .names
                .iter()
                .filter(|definition| definition.scope == scope && definition.name == name);
            if let Some(definition) = definitions.next() {
                if definitions.next().is_some() {
                    return Err("Ambiguous XLSX validation source name".into());
                }
                let target = definition.target.trim();
                let target = target.strip_prefix('=').unwrap_or(target);
                return self.reference(target, scope)?.ok_or_else(|| {
                    "XLSX validation names must refer to one absolute worksheet range".into()
                });
            }
        }
        Err("Unsupported XLSX list validation source. Expected a literal or absolute worksheet range".into())
    }

    fn reference(
        &self,
        expression: &str,
        fallback: Option<usize>,
    ) -> Result<Option<ListSource>, String> {
        let (sheet, range) = if let Some((name, range)) = expression.rsplit_once('!') {
            let name = match name.strip_prefix('\'') {
                Some(name) => name
                    .strip_suffix('\'')
                    .ok_or("Invalid XLSX validation sheet reference")?
                    .replace("''", "'"),
                None => name.to_owned(),
            };
            if name.contains(['[', ']', ':']) {
                return Err(
                    "External or three-dimensional XLSX validation sources are unsupported".into(),
                );
            }
            let name = name.to_lowercase();
            let sheet = self
                .sources
                .sheets
                .iter()
                .position(|sheet| sheet.to_lowercase() == name)
                .ok_or("XLSX validation source references an unknown worksheet")?;
            (Some(sheet), range)
        } else {
            (fallback, expression)
        };
        if !range.starts_with('$') {
            return Ok(None);
        }
        let is_absolute = |value: &str| {
            value.strip_prefix('$').is_some_and(|tail| {
                tail.split_once('$').is_some_and(|(column, row)| {
                    !column.is_empty()
                        && column.bytes().all(|ch| ch.is_ascii_alphabetic())
                        && !row.is_empty()
                        && row.bytes().all(|ch| ch.is_ascii_digit())
                })
            })
        };
        let (first, last) = range.split_once(':').unwrap_or((range, range));
        if !is_absolute(first) || !is_absolute(last) {
            return Err("XLSX validation source ranges must use absolute addresses".into());
        }
        let sheet =
            sheet.ok_or("A workbook-scoped XLSX validation source must identify its sheet")?;
        Ok(Some(ListSource {
            sheet: format!("sheet-{}", sheet + 1),
            range: Range::parse(range)?,
        }))
    }
}

pub(super) struct ExportSources<'a> {
    sheets: BTreeMap<&'a str, (usize, &'a str)>,
}

impl<'a> ExportSources<'a> {
    pub(super) fn new(sheets: &'a [Sheet]) -> Self {
        Self {
            sheets: sheets
                .iter()
                .enumerate()
                .map(|(index, sheet)| (sheet.id.as_str(), (index + 1, sheet.name.as_str())))
                .collect(),
        }
    }

    fn name(&self, source: &ListSource) -> Result<String, String> {
        let (index, _) = self
            .sheets
            .get(source.sheet.as_str())
            .ok_or("Unknown XLSX validation source sheet")?;
        Ok(format!(
            "_LirisList_{index}_{}_{}",
            source.range.start, source.range.end
        ))
    }

    pub(super) fn write_names(&self, xml: &mut String, sheets: &[Sheet]) -> Result<(), String> {
        let mut definitions = BTreeMap::new();
        for sheet in sheets {
            for rule in &sheet.list_validation {
                if let Some(source) = rule
                    .source
                    .as_ref()
                    .filter(|source| source.sheet != sheet.id)
                {
                    let name = self.name(source)?;
                    let (_, sheet) = self.sheets[source.sheet.as_str()];
                    let range = absolute_range(source.range);
                    definitions.insert(name, format!("'{}'!{range}", sheet.replace('\'', "''")));
                }
            }
        }
        if !definitions.is_empty() || sheets.iter().any(|sheet| sheet.range_filter.is_some()) {
            xml.push_str("<definedNames>");
            for (name, definition) in definitions {
                write!(xml, "<definedName name=\"{name}\">").unwrap();
                super::export::plain_xml(xml, &definition);
                xml.push_str("</definedName>");
            }
            for (index, sheet) in sheets.iter().enumerate() {
                if let Some(filter) = &sheet.range_filter {
                    let range = absolute_range(filter.bounds()?);
                    write!(xml, r#"<definedName name="_xlnm._FilterDatabase" localSheetId="{index}" hidden="1">"#).unwrap();
                    super::export::plain_xml(
                        xml,
                        &format!("'{}'!{range}", sheet.name.replace('\'', "''")),
                    );
                    xml.push_str("</definedName>");
                }
            }
            xml.push_str("</definedNames>");
        }
        Ok(())
    }
}

fn absolute_range(range: Range) -> String {
    fn absolute(address: Address) -> String {
        let name = address.to_string();
        let index = name
            .find(|ch: char| ch.is_ascii_digit())
            .expect("A1 address");
        format!("${}${}", &name[..index], &name[index..])
    }
    format!("{}:{}", absolute(range.start), absolute(range.end))
}

pub(super) fn read(
    worksheet: Node<'_, '_>,
    ns: &str,
    site: ImportSite<'_>,
) -> Result<Vec<ListRule>, String> {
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
            return Err("Unsupported XLSX data validation. Expected a list with a dropdown and Stop or Warning behavior".into());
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
        let (values, source) = if let Some(literal) = expression
            .strip_prefix('"')
            .and_then(|text| text.strip_suffix('"'))
        {
            if literal.encode_utf16().take(MAX_LIST_LENGTH + 1).count() > MAX_LIST_LENGTH {
                return Err("XLSX inline list validation exceeds 255 UTF-16 units".into());
            }
            (
                Some(literal.split(',').map(str::to_owned).collect::<Vec<_>>()),
                None,
            )
        } else {
            (None, Some(site.source(expression)?))
        };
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
                source: source.clone(),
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

pub(super) fn write(
    xml: &mut String,
    sheet: &Sheet,
    sources: &ExportSources<'_>,
) -> Result<(), String> {
    let rules = &sheet.list_validation;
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
            r#"<dataValidation type="list" errorStyle="{policy}" allowBlank="{}" showDropDown="0" showErrorMessage="1" sqref="{}"><formula1>"#,
            u8::from(rule.allow_blank),
            rule.range.canonical(),
        ).unwrap();
        if let Some(values) = &rule.values {
            xml.push('"');
            super::export::plain_xml(xml, &values.join(","));
            xml.push('"');
        } else if let Some(source) = &rule.source {
            let expression = if source.sheet == sheet.id {
                absolute_range(source.range)
            } else {
                sources.name(source)?
            };
            super::export::plain_xml(xml, &expression);
        }
        xml.push_str("</formula1></dataValidation>");
    }
    xml.push_str("</dataValidations>");
    Ok(())
}
