use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use crate::{Document, color_tokens::PaintField, valid_hex_paint};

use super::{PenpotReport, uid};

pub(super) type Bindings = BTreeMap<String, String>;

pub(super) fn import(
    doc: &mut Document,
    value: &Value,
    report: &mut PenpotReport,
) -> Result<Bindings, String> {
    let root = value.as_object().ok_or("Penpot tokens must be an object")?;
    let set_order = value["$metadata"]["tokenSetOrder"].as_array();
    let mut modes = set_order
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    modes.extend(
        root.keys()
            .map(String::as_str)
            .filter(|key| !key.starts_with('$')),
    );
    let mut seen = BTreeSet::new();
    modes.retain(|mode| seen.insert(*mode));
    if modes.len() > crate::MAX_COLOR_MODES + 1 {
        return Err("too many Penpot token sets".into());
    }
    let mut groups = BTreeSet::new();
    let mut table = Vec::new();
    for mode in modes {
        let (group, name) = mode.rsplit_once('/').unwrap_or(("", mode));
        groups.insert(group);
        let mut values = BTreeMap::new();
        if let Some(set) = root.get(mode) {
            flatten("", set, &mut values, report, 0)?;
        }
        table.push((mode, name, values));
    }
    if groups.len() > 1 {
        report.warn("Multiple Penpot token theme groups became one set of Canvas color modes");
    }
    if value["$metadata"]["activeSets"]
        .as_array()
        .is_some_and(|sets| sets.len() > 1)
    {
        report.warn("Only one active Penpot token set can be active in Canvas");
    }
    let Some((base, base_name, _)) = table.first() else {
        return Ok(Bindings::new());
    };
    if *base_name != "Base" && table.len() > 1 {
        report.warn(format!(
            "The first Penpot color mode {base_name:?} uses the Canvas Base mode name"
        ));
    }
    let mut names = BTreeMap::new();
    for (_, _, values) in &table {
        for (name, color) in values {
            names.entry(name.clone()).or_insert_with(|| color.clone());
        }
    }
    let mut bindings = Bindings::new();
    for (name, color) in names {
        let id = format!("token-{}", uid("token", &name));
        doc.add_color(id.clone(), Some(name.clone()), color)?;
        bindings.insert(name, id);
    }
    let mut active = None;
    let active_set = value["$metadata"]["activeSets"]
        .as_array()
        .and_then(|sets| sets.first())
        .and_then(Value::as_str);
    for (index, (set, name, values)) in table.iter().enumerate() {
        let id = if index == 0 {
            "base".to_owned()
        } else {
            let id = format!("mode-{}", uid("mode", set));
            doc.add_color_mode(id.clone(), Some((*name).into()), None)?;
            id
        };
        if active_set == Some(*set) && set != base {
            active = Some(id.clone());
        }
        for (name, color) in values {
            doc.set_color(&bindings[name], None, Some(color.clone()), Some(id.clone()))?;
        }
    }
    if let Some(id) = active {
        doc.use_color_mode(&id)?;
    }
    report.tokens = bindings.len();
    Ok(bindings)
}

fn flatten(
    parent: &str,
    tree: &Value,
    values: &mut BTreeMap<String, String>,
    report: &mut PenpotReport,
    depth: usize,
) -> Result<(), String> {
    if depth > 16 || values.len() > 512 {
        return Err("Penpot color token nesting or count limit exceeded".into());
    }
    let Some(children) = tree.as_object() else {
        return Err("invalid Penpot token group".into());
    };
    for (name, value) in children {
        if name.starts_with('$') {
            continue;
        }
        let path = if parent.is_empty() {
            name.clone()
        } else {
            format!("{parent}.{name}")
        };
        if let Some(literal) = value.get("$value") {
            if value["$type"] == "color" && literal.as_str().is_some_and(valid_hex_paint) {
                if values
                    .insert(path, literal.as_str().unwrap().to_owned())
                    .is_some()
                {
                    return Err("ambiguous Penpot token path".into());
                }
            } else {
                report.warn(
                    "Unsupported Penpot token types, aliases and color expressions were omitted",
                );
            }
        } else {
            flatten(&path, value, values, report, depth + 1)?;
        }
    }
    Ok(())
}

pub(super) fn bind(
    doc: &mut Document,
    id: &str,
    value: &Value,
    bindings: &Bindings,
    report: &mut PenpotReport,
) -> Result<(), String> {
    let Some(entries) = value.as_object() else {
        return Ok(());
    };
    for (field, token) in entries {
        let paint = match field.as_str() {
            "fill" => Some(PaintField::Fill),
            "stroke" => Some(PaintField::Stroke),
            _ => None,
        };
        let token = token.as_str().and_then(|value| bindings.get(value));
        if let (Some(paint), Some(token)) = (paint, token) {
            let layer = &doc.layers[doc.layer_index(id)?];
            let stored = match paint {
                PaintField::Fill => &layer.fill,
                PaintField::Stroke => &layer.stroke,
            };
            let base = doc
                .color_tokens
                .iter()
                .find(|entry| entry.id == *token)
                .ok_or("missing imported color token")?;
            let resolved = doc
                .color_modes
                .iter()
                .find(|mode| mode.id == doc.active_mode())
                .and_then(|mode| mode.values.get(token))
                .unwrap_or(&base.value);
            if full_hex(stored).eq_ignore_ascii_case(&full_hex(resolved)) {
                doc.bind_color(id, paint, token.clone())?;
                report.bindings += 1;
            } else {
                report.warn(
                    "Penpot paint that differed from its active token was kept as a literal color",
                );
            }
        } else {
            report.warn("Some Penpot token references could not be linked to Canvas paint");
        }
    }
    Ok(())
}

pub(super) fn export(
    doc: &Document,
    report: &mut PenpotReport,
) -> Result<(Value, Bindings), String> {
    let mut bindings = Bindings::new();
    let mut names = BTreeSet::new();
    for token in &doc.color_tokens {
        let normal = token.name.replace('/', ".");
        if normal != token.name {
            report
                .warn("Canvas token names containing slashes use dot-separated Penpot token paths");
        }
        let path = if normal
            .split('.')
            .all(|part| !part.is_empty() && !part.starts_with('$'))
            && names.insert(normal.clone())
        {
            normal
        } else {
            report.warn("Ambiguous color token names were assigned unique Penpot token paths");
            format!("token-{}", uid("token-path", &token.id))
        };
        bindings.insert(token.id.clone(), path);
    }
    let mut root = Map::new();
    let mut sets = Vec::new();
    let mut themes = Vec::new();
    let mut active = String::new();
    let mut used = BTreeSet::new();
    for (id, name, values) in std::iter::once(("base", "Base", None)).chain(
        doc.color_modes
            .iter()
            .map(|mode| (mode.id.as_str(), mode.name.as_str(), Some(&mode.values))),
    ) {
        let mut chosen = name.to_owned();
        if name.contains('/') || !used.insert(chosen.clone()) {
            chosen = format!("Mode {}", sets.len() + 1);
            if !used.insert(chosen.clone()) {
                chosen = format!("Mode-{}", uid("mode-name", id));
            }
            report.warn("Ambiguous Canvas mode names were made unique for Penpot themes");
        }
        let set = format!("Canvas/{chosen}");
        let mut colors = Map::new();
        for token in &doc.color_tokens {
            let value = values
                .and_then(|map| map.get(&token.id))
                .unwrap_or(&token.value);
            colors.insert(
                bindings[&token.id].clone(),
                json!({"$type":"color","$value":full_hex(value)}),
            );
        }
        if id == doc.active_mode() {
            active = set.clone();
        }
        let theme = uid("theme", id);
        themes.push(json!({
            "id":theme,"name":chosen,"group":"Canvas","isSource":false,"description":"",
            "selectedTokenSets":{set.clone():"enabled"}
        }));
        sets.push(set.clone());
        root.insert(set, Value::Object(colors));
    }
    root.insert(
        "$metadata".into(),
        json!({
            "tokenSetOrder":sets,"activeSets":[active.clone()],"activeThemes":[active]
        }),
    );
    root.insert("$themes".into(), json!(themes));
    report.tokens = bindings.len();
    Ok((Value::Object(root), bindings))
}

pub(super) fn full_hex(hex: &str) -> String {
    if hex.len() == 4 && hex.starts_with('#') {
        let mut value = String::from("#");
        for chr in hex[1..].chars() {
            value.push(chr);
            value.push(chr);
        }
        value
    } else {
        hex.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn penpot_token_binding_preserves_conflicting_rendered_paint() {
        let mut doc = Document::from_svg(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="80"><rect x="12" y="12" width="22" height="14" fill="#117ecc"/></svg>"##,
        ).unwrap();
        let id = doc.layers[0].id.clone();
        let mut report = PenpotReport::default();
        let colors = import(&mut doc, &json!({
            "$metadata":{"tokenSetOrder":["Design/Base","Design/Night"],"activeSets":["Design/Base"]},
            "Design/Base":{"Accent":{"$type":"color","$value":"#286372"}},
            "Design/Night":{"Accent":{"$type":"color","$value":"#5c6389"}}
        }), &mut report).unwrap();
        bind(
            &mut doc,
            &id,
            &json!({"fill":"Accent"}),
            &colors,
            &mut report,
        )
        .unwrap();
        assert_eq!(doc.layers[0].fill, "#117ecc");
        assert!(doc.layers[0].fill_token.is_none());
        assert_eq!(report.bindings, 0);
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| warning.contains("literal color"))
        );

        doc.layers[0].fill = "#286372".into();
        bind(
            &mut doc,
            &id,
            &json!({"fill":"Accent"}),
            &colors,
            &mut report,
        )
        .unwrap();
        assert_eq!(report.bindings, 1);
        let night = doc.color_modes[0].id.clone();
        doc.use_color_mode(&night).unwrap();
        assert_eq!(doc.layers[0].fill, "#5c6389");
    }
}
