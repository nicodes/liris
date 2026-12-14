mod strict;

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Serialize;
use serde_json::{Map, Value, json};

use super::{
    ColorToken, Document, MAX_COLOR_MODE_VALUES, MAX_COLOR_MODES,
    export::{MAX_TOKEN_DEPTH, Srgb, validate_dtcg_key},
    modes::{BASE, MAX_MODE_KEY_BYTES},
    presentation,
};

pub const COLOR_IMPORT_MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_IMPORT_TOKENS: usize = 65_536;
const EXTENSION: &str = "ai.storyteller.figcraft";

struct Source {
    collection: String,
    modes: Vec<String>,
    tokens: Vec<SourceToken>,
}

struct SourceToken {
    name: String,
    base: String,
    extra: BTreeMap<usize, String>,
}

impl Source {
    fn parse(source: &str) -> Result<Self, String> {
        if source.len() > COLOR_IMPORT_MAX_BYTES {
            return Err("color import exceeds the 8 MiB input limit".into());
        }
        let root = strict::parse(source)?;
        let root = object(&root, "palette")?;
        if root.len() != 1 {
            return Err("color import requires exactly one collection".into());
        }
        let (collection, group) = root.iter().next().expect("one collection");
        validate_component(collection)?;
        let group = object(group, "collection")?;
        if group.contains_key("$value") {
            return Err("color import collection must contain tokens".into());
        }
        let modes = match modes_extension(group)? {
            None => Vec::new(),
            Some(value) => {
                let list = value
                    .as_array()
                    .ok_or("collection modes must be an array of names")?;
                if !(1..=MAX_COLOR_MODES + 1).contains(&list.len()) {
                    return Err(
                        "collection modes must contain a Base mode and at most 32 additional modes"
                            .into(),
                    );
                }
                let mut names = HashSet::new();
                let mut modes = Vec::new();
                for (index, value) in list.iter().enumerate() {
                    let name = value.as_str().ok_or("color mode name must be a string")?;
                    presentation::validate_name(name)?;
                    if name.trim().is_empty()
                        || (index > 0 && name == "Base")
                        || !names.insert(name)
                    {
                        return Err(format!(
                            "invalid, reserved or duplicate source color mode name {name:?}"
                        ));
                    }
                    modes.push(name.to_owned());
                }
                modes
            }
        };
        let mut palette = Self {
            collection: collection.clone(),
            modes,
            tokens: Vec::new(),
        };
        palette.walk(group, "", false, 0)?;
        if palette.tokens.is_empty() {
            return Err("color import requires at least one token".into());
        }
        Ok(palette)
    }

    fn walk(
        &mut self,
        group: &Map<String, Value>,
        prefix: &str,
        inherited: bool,
        depth: usize,
    ) -> Result<(), String> {
        let color = color_type(group, inherited)?;
        if depth != 0 && modes_extension(group)?.is_some() {
            return Err("color mode declarations belong on the collection".into());
        }
        for (key, node) in group {
            if key.starts_with('$') {
                check_metadata(key, group, false)?;
                continue;
            }
            validate_component(key)?;
            if depth == MAX_TOKEN_DEPTH {
                return Err("color import token path exceeds its nesting limit".into());
            }
            let name = if prefix.is_empty() {
                key.to_owned()
            } else {
                format!("{prefix}/{key}")
            };
            presentation::validate_name(&name)?;
            let node = object(node, &name)?;
            if let Some(value) = node.get("$value") {
                self.token(node, name, value, color)?;
            } else {
                self.walk(node, &name, color, depth + 1)?;
            }
        }
        Ok(())
    }

    fn token(
        &mut self,
        node: &Map<String, Value>,
        name: String,
        value: &Value,
        inherited: bool,
    ) -> Result<(), String> {
        if self.tokens.len() == MAX_IMPORT_TOKENS {
            return Err("color import exceeds its token limit".into());
        }
        if !color_type(node, inherited)? && !value.is_string() {
            return Err(format!("color token {name:?} requires a color type"));
        }
        for key in node.keys() {
            check_metadata(key, node, true)?;
        }
        let mut base = read_color(value)?;
        let mut extra = BTreeMap::new();
        if let Some(values) = modes_extension(node)? {
            if self.modes.is_empty() {
                return Err("token mode values require a collection mode declaration".into());
            }
            for (mode, value) in object(values, "token mode values")? {
                let index = self
                    .modes
                    .iter()
                    .position(|name| name == mode)
                    .ok_or_else(|| {
                        format!("unknown source color mode {mode:?} on token {name:?}")
                    })?;
                let value = read_color(value)?;
                if index == 0 {
                    base = value;
                } else {
                    extra.insert(index - 1, value);
                }
            }
        }
        self.tokens.push(SourceToken { name, base, extra });
        Ok(())
    }
}

fn validate_component(name: &str) -> Result<(), String> {
    presentation::validate_name(name)?;
    validate_dtcg_key(name)?;
    if name.trim().is_empty() || name.contains('/') {
        return Err(format!("invalid color import path component {name:?}"));
    }
    Ok(())
}

fn object<'a>(value: &'a Value, label: &str) -> Result<&'a Map<String, Value>, String> {
    value
        .as_object()
        .ok_or_else(|| format!("{label} must be a JSON object"))
}

fn color_type(group: &Map<String, Value>, inherited: bool) -> Result<bool, String> {
    match group.get("$type") {
        None => Ok(inherited),
        Some(value) if value == "color" => Ok(true),
        _ => Err("only DTCG color tokens are supported".into()),
    }
}

fn check_metadata(key: &str, node: &Map<String, Value>, token: bool) -> Result<(), String> {
    let value = &node[key];
    let valid = match key {
        "$type" | "$extensions" => true,
        "$value" => token,
        "$description" => value.is_string(),
        "$deprecated" => value.is_boolean() || value.is_string(),
        _ => false,
    };
    if !valid {
        return Err(format!("unsupported or invalid DTCG member {key:?}"));
    }
    Ok(())
}

fn modes_extension(node: &Map<String, Value>) -> Result<Option<&Value>, String> {
    let Some(extensions) = node.get("$extensions") else {
        return Ok(None);
    };
    let Some(figcraft) = object(extensions, "$extensions")?.get(EXTENSION) else {
        return Ok(None);
    };
    Ok(object(figcraft, EXTENSION)?.get("modes"))
}

fn read_color(value: &Value) -> Result<String, String> {
    if let Some(literal) = value.as_str() {
        return Ok(Srgb::parse(literal)?.hex);
    }
    let color = object(value, "color value")?;
    if color.get("colorSpace").and_then(Value::as_str) != Some("srgb")
        || color
            .keys()
            .any(|key| !matches!(key.as_str(), "colorSpace" | "components" | "alpha" | "hex"))
        || color
            .get("alpha")
            .is_some_and(|alpha| alpha.as_f64() != Some(1.0))
    {
        return Err("color import supports only opaque sRGB colors".into());
    }
    let components = color
        .get("components")
        .and_then(Value::as_array)
        .filter(|components| components.len() == 3)
        .ok_or("sRGB color requires three components")?;
    let mut rgb = [0; 3];
    for (component, channel) in components.iter().zip(&mut rgb) {
        let value = component
            .as_f64()
            .filter(|value| (0.0..=1.0).contains(value))
            .ok_or("sRGB components must be numbers from 0 to 1")?;
        *channel = (value * 255.0).round() as u8;
    }
    let hex = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
    if let Some(literal) = color.get("hex") {
        let literal = literal
            .as_str()
            .ok_or("sRGB hex metadata must be a color string")?;
        if Srgb::parse(literal)?.hex != hex {
            return Err("sRGB hex metadata disagrees with its components".into());
        }
    }
    Ok(hex)
}

#[derive(Serialize)]
struct ImportedColor {
    id: String,
    name: String,
    value: String,
    update: bool,
    #[serde(skip)]
    existing: Option<usize>,
    #[serde(skip)]
    extra: BTreeMap<usize, String>,
}

#[derive(Serialize)]
struct ImportedMode {
    id: String,
    name: String,
    #[serde(skip)]
    existing: Option<usize>,
}

struct Plan {
    collection: String,
    colors: Vec<ImportedColor>,
    modes: Vec<ImportedMode>,
    updated: usize,
}

impl Plan {
    fn new(doc: &Document, source: Source) -> Result<Self, String> {
        let mut mode_ids = Ids::new(
            doc.color_modes
                .iter()
                .map(|mode| mode.id.as_str())
                .chain([BASE]),
        );
        let by_mode = name_index(doc.color_modes.iter().map(|mode| mode.name.as_str()));
        let mut modes = Vec::new();
        for name in source.modes.into_iter().skip(1) {
            let existing = find_name(&by_mode, &name)?;
            let id = existing.map_or_else(
                || mode_ids.assign(&name, "mode"),
                |index| doc.color_modes[index].id.clone(),
            );
            modes.push(ImportedMode { id, name, existing });
        }
        let mode_count =
            doc.color_modes.len() + modes.iter().filter(|mode| mode.existing.is_none()).count();
        if mode_count > MAX_COLOR_MODES {
            return Err(format!(
                "color import would exceed {MAX_COLOR_MODES} extra modes"
            ));
        }
        let by_token = name_index(doc.color_tokens.iter().map(|token| token.name.as_str()));
        let mut token_ids = Ids::new(doc.color_tokens.iter().map(|token| token.id.as_str()));
        let mut key_bytes = doc
            .color_tokens
            .iter()
            .map(|token| token.id.len())
            .sum::<usize>();
        let mut updated = 0;
        let mut colors = Vec::with_capacity(source.tokens.len());
        for token in source.tokens {
            let existing = find_name(&by_token, &token.name)?;
            let id = if let Some(index) = existing {
                updated += 1;
                doc.color_tokens[index].id.clone()
            } else {
                let id = token_ids.assign(&token.name, "color");
                key_bytes += id.len();
                id
            };
            colors.push(ImportedColor {
                id,
                name: token.name,
                value: token.base,
                update: existing.is_some(),
                existing,
                extra: token.extra,
            });
        }
        let tokens = doc.color_tokens.len() + colors.len() - updated;
        if tokens.saturating_mul(mode_count) > MAX_COLOR_MODE_VALUES
            || key_bytes.saturating_mul(mode_count) > MAX_MODE_KEY_BYTES
        {
            return Err("color import would exceed the document color mode value budget".into());
        }
        Ok(Self {
            collection: source.collection,
            colors,
            modes,
            updated,
        })
    }

    fn apply(self, doc: &mut Document, update: bool) -> Result<(), String> {
        if self.updated != 0 && !update {
            return Err(format!(
                "{} imported color names already exist; enable update to replace their values",
                self.updated
            ));
        }
        let mut mode_indices = Vec::with_capacity(self.modes.len());
        for mode in self.modes {
            let index = if let Some(index) = mode.existing {
                index
            } else {
                let index = doc.color_modes.len();
                doc.add_color_mode(mode.id, Some(mode.name), None)?;
                index
            };
            mode_indices.push(index);
        }
        for color in self.colors {
            for (index, value) in color.extra {
                doc.color_modes[mode_indices[index]]
                    .values
                    .insert(color.id.clone(), value);
            }
            if let Some(index) = color.existing {
                doc.color_tokens[index].value = color.value;
            } else {
                for mode in &mut doc.color_modes {
                    mode.values
                        .entry(color.id.clone())
                        .or_insert_with(|| color.value.clone());
                }
                doc.color_tokens.push(ColorToken {
                    id: color.id,
                    name: color.name,
                    value: color.value,
                });
            }
        }
        let active = doc.active_mode().to_owned();
        doc.use_color_mode(&active)
    }
}

fn name_index<'a>(names: impl Iterator<Item = &'a str>) -> HashMap<&'a str, Option<usize>> {
    let mut index = HashMap::new();
    for (position, name) in names.enumerate() {
        index
            .entry(name)
            .and_modify(|found| *found = None)
            .or_insert(Some(position));
    }
    index
}

fn find_name(index: &HashMap<&str, Option<usize>>, name: &str) -> Result<Option<usize>, String> {
    match index.get(name) {
        Some(Some(position)) => Ok(Some(*position)),
        Some(None) => Err(format!("ambiguous existing display name {name:?}")),
        None => Ok(None),
    }
}

struct Ids {
    used: HashSet<String>,
    suffix: HashMap<String, usize>,
}

impl Ids {
    fn new<'a>(ids: impl Iterator<Item = &'a str>) -> Self {
        Self {
            used: ids.map(str::to_owned).collect(),
            suffix: HashMap::new(),
        }
    }

    fn assign(&mut self, name: &str, fallback: &str) -> String {
        let mut stem = String::new();
        let mut separator = false;
        for byte in name.bytes() {
            if byte.is_ascii_alphanumeric() {
                if stem.is_empty() && byte.is_ascii_digit() {
                    stem.push_str(fallback);
                    stem.push('-');
                }
                if separator {
                    stem.push('-');
                    separator = false;
                }
                stem.push(char::from(byte.to_ascii_lowercase()));
                if stem.len() >= 52 {
                    break;
                }
            } else {
                separator = !stem.is_empty();
            }
        }
        if stem.is_empty() {
            stem.push_str(fallback);
        }
        if self.used.insert(stem.clone()) {
            return stem;
        }
        let suffix = self.suffix.entry(stem.clone()).or_insert(2);
        loop {
            let id = format!("{stem}-{suffix}");
            *suffix += 1;
            if self.used.insert(id.clone()) {
                return id;
            }
        }
    }
}

impl Document {
    /// Validates and plans a DTCG palette import without altering the document.
    pub fn preview_color_import(&self, json: &str) -> Result<Value, String> {
        let plan = Plan::new(self, Source::parse(json)?)?;
        Ok(json!({
            "collection":plan.collection,
            "added":plan.colors.len() - plan.updated,
            "updated":plan.updated,
            "colors":plan.colors,
            "modes":plan.modes,
        }))
    }

    pub(crate) fn import_colors(&mut self, json: &str, update: bool) -> Result<(), String> {
        Plan::new(self, Source::parse(json)?)?.apply(self, update)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ColorFormat;

    fn destination() -> Document {
        let mut doc = Document::new(24, 24).unwrap();
        doc.edit(&[
            json!({"op":"create","kind":"rectangle","id":"ink","x":0,"y":0,"width":16,"height":12}),
            json!({"op":"add_color","id":"legacy-id","name":"Text/Ink","value":"#456"}),
            json!({"op":"add_color_mode","id":"d","name":"Dark"}),
            json!({"op":"add_color_mode","id":"h","name":"High contrast"}),
            json!({"op":"set_color","id":"legacy-id","mode":"h","value":"#789"}),
            json!({"op":"use_color_mode","id":"d"}),
            json!({"op":"bind_color","id":"ink","field":"fill","token":"legacy-id"}),
            json!({"op":"set","id":"ink","locked":true}),
        ])
        .unwrap();
        doc
    }

    #[test]
    fn plans_existing_names_and_propagates_updates_without_changing_active_mode() {
        let mut doc = destination();
        let source = json!({"Project":{
            "$type":"color",
            "$extensions":{EXTENSION:{"modes":["Light","Dark","Muted"]}},
            "Text":{"Ink":{"$value":"#abc","$extensions":{EXTENSION:{"modes":{"Dark":"#e00","Muted":"#050"}}}}},
            "Paper":{"$value":{"colorSpace":"srgb","components":[0.5,1.0,0.0],"alpha":1}},
        }}).to_string();
        let before = doc.inspect();
        let plan = doc.preview_color_import(&source).unwrap();
        assert_eq!(doc.inspect(), before);
        assert_eq!(
            plan,
            json!({
                "collection":"Project","added":1,"updated":1,
                "colors":[
                    {"id":"paper","name":"Paper","value":"#80ff00","update":false},
                    {"id":"legacy-id","name":"Text/Ink","value":"#aabbcc","update":true},
                ],
                "modes":[{"id":"d","name":"Dark"},{"id":"muted","name":"Muted"}],
            })
        );
        assert!(
            doc.edit(&[json!({"op":"import_colors","json":source})])
                .is_err()
        );
        assert_eq!(doc.inspect(), before);
        doc.edit(&[json!({"op":"import_colors","json":source,"update":true})])
            .unwrap();
        let imported = doc.inspect();
        assert_eq!(imported["active_color_mode"], "d");
        assert_eq!(imported["layers"][0]["fill_token"], "legacy-id");
        assert_eq!(imported["layers"][0]["fill"], "#ee0000");
        assert_eq!(imported["color_tokens"][0]["value"], "#aabbcc");
        assert_eq!(
            imported["color_modes"][1]["values"],
            json!({"legacy-id":"#789","paper":"#80ff00"})
        );
        assert_eq!(
            imported["color_modes"][2]["values"],
            json!({"legacy-id":"#005500","paper":"#80ff00"})
        );
    }

    #[test]
    fn imports_own_exports_and_maps_first_mode_to_base() {
        let doc = destination();
        let export = doc.export_colors(ColorFormat::Dtcg, "Project").unwrap();
        let mut fresh = Document::new(20, 20).unwrap();
        fresh
            .edit(&[
                json!({"op":"import_colors","json":String::from_utf8(export.clone()).unwrap()}),
            ])
            .unwrap();
        assert_eq!(
            fresh.export_colors(ColorFormat::Dtcg, "Project").unwrap(),
            export
        );
        let imported = fresh.inspect();
        assert!(imported.get("active_color_mode").is_none());
        assert_eq!(imported["color_tokens"][0]["id"], "text-ink");
        let source = json!({"Project":{
            "$extensions":{EXTENSION:{"modes":["Day"]}},
            "Paper":{"$value":"#abc","$extensions":{EXTENSION:{"modes":{"Day":"#123"}}}},
        }});
        let plan = fresh.preview_color_import(&source.to_string()).unwrap();
        assert_eq!(plan["colors"][0]["value"], "#112233");
        assert_eq!(plan["modes"], json!([]));
    }

    #[test]
    fn rejects_malformed_and_ambiguous_palettes_before_mutation() {
        let mut doc = destination();
        let before = doc.inspect();
        let invalid = [
            r##"{"Project":{"Ink":{"$value":"#000","$value":"#fff"}}}"##,
            r##"{"Project":{"Ink":{"$value":"{Palette.Ref}"}}}"##,
            r##"{"Project":{"Path/A":{"$value":"#000"}}}"##,
            r##"{"Project":{"Ink":{"$type":"color","$value":{"colorSpace":"srgb","alpha":0.5,"components":[0,0,0]}}}}"##,
            r##"{"Project":{"Ink":{"$type":"color","$value":{"colorSpace":"srgb","hex":"#000","components":[0,0,1]}}}}"##,
            r##"{"Project":{"$extensions":{"ai.storyteller.figcraft":{"modes":["Base","Base"]}},"Ink":{"$value":"#000"}}}"##,
            r##"{"Project":{"Ink":{"$value":"#000","$extensions":{"ai.storyteller.figcraft":{"modes":{"Dark":"#abc"}}}}}}"##,
            r##"{"Project":{},"Other":{}}"##,
        ];
        for source in invalid {
            assert!(doc.preview_color_import(source).is_err(), "{source}");
            assert!(
                doc.edit(&[json!({"op":"import_colors","json":source,"update":true})])
                    .is_err()
            );
            assert_eq!(doc.inspect(), before);
        }
        doc.edit(&[json!({"op":"add_color","id":"ambiguous","name":"Text/Ink","value":"#888"})])
            .unwrap();
        let source = r##"{"Project":{"Text":{"Ink":{"$value":"#000"}}}}"##;
        assert!(
            doc.preview_color_import(source)
                .unwrap_err()
                .contains("ambiguous")
        );
    }

    #[test]
    fn imports_deterministic_distinct_ids_and_limits_depth_and_size() {
        let doc = destination();
        let source = r##"{"Project":{"Café":{"$value":"#123"},"Caf-2":{"$value":"#fff"},"Caf":{"$value":"#eee"},"123":{"$value":"#fff"},"雪":{"$value":"#fff"}}}"##;
        let plan = doc.preview_color_import(source).unwrap();
        let ids: Vec<_> = plan["colors"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["color-123", "caf", "caf-2", "caf-3", "color"]);
        let deep = format!(
            "{}{{\"$value\":\"#000\"}}{}",
            "{\"group\":".repeat(50),
            "}".repeat(50)
        );
        assert!(
            doc.preview_color_import(&deep)
                .unwrap_err()
                .contains("nesting")
        );
        let oversized = " ".repeat(COLOR_IMPORT_MAX_BYTES + 1);
        assert!(
            doc.preview_color_import(&oversized)
                .unwrap_err()
                .contains("8 MiB")
        );
    }
}
