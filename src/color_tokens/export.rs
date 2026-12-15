use std::{
    collections::{BTreeMap, HashMap, HashSet, btree_map::Entry},
    fmt,
    io::Write,
};

use serde::{Serialize, Serializer, ser::SerializeMap};

use super::{ColorMode, ColorToken, Document, presentation, valid_hex_paint};
use crate::bounded_output::LimitedOutput;

pub const COLOR_EXPORT_MAX_BYTES: usize = 8 * 1024 * 1024;
pub(super) const MAX_TOKEN_DEPTH: usize = 32;
const MAX_TREE_NODES: usize = 65_536;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ColorFormat {
    Dtcg,
    Css,
}

impl Document {
    /// Exports the palette and every mode, with Base first, independent of the active mode.
    pub fn export_colors(&self, format: ColorFormat, collection: &str) -> Result<Vec<u8>, String> {
        let collection = collection.trim();
        presentation::validate_name(collection)?;
        if collection.is_empty() || self.color_tokens.is_empty() {
            return Err("color export requires a collection name and at least one token".into());
        }
        let mut names = HashSet::from(["Base"]);
        for mode in &self.color_modes {
            if !names.insert(mode.name.as_str()) {
                return Err(format!("duplicate color mode display name {:?}", mode.name));
            }
        }

        let mut output = LimitedOutput::new(COLOR_EXPORT_MAX_BYTES as u64, "color export");
        match format {
            ColorFormat::Dtcg => export_dtcg(
                &mut output,
                collection,
                &self.color_tokens,
                &self.color_modes,
            )?,
            ColorFormat::Css => export_css(
                &mut output,
                collection,
                &self.color_tokens,
                &self.color_modes,
            )?,
        }
        Ok(output.bytes)
    }
}

#[derive(Serialize)]
struct Extension<T> {
    #[serde(rename = "ai.storyteller.figcraft")]
    figcraft: Modes<T>,
}

#[derive(Serialize)]
struct Modes<T> {
    modes: T,
}

fn extension<T>(modes: T) -> Extension<T> {
    Extension {
        figcraft: Modes { modes },
    }
}

enum Node<'a> {
    Group(Group<'a>),
    Token(&'a ColorToken),
}

#[derive(Default)]
struct Group<'a>(BTreeMap<&'a str, Node<'a>>);

impl<'a> Group<'a> {
    fn insert(&mut self, token: &'a ColorToken, nodes: &mut usize) -> Result<(), String> {
        let mut path = token.name.split('/').map(str::trim).peekable();
        let mut children = &mut self.0;
        for _ in 0..MAX_TOKEN_DEPTH {
            let key = path
                .next()
                .expect("a token path has at least one component");
            validate_dtcg_key(key)?;
            let node = match children.entry(key) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    *nodes += 1;
                    if *nodes > MAX_TREE_NODES {
                        return Err("DTCG token tree exceeds its node limit".into());
                    }
                    if path.peek().is_none() {
                        entry.insert(Node::Token(token));
                        return Ok(());
                    }
                    entry.insert(Node::Group(Group::default()))
                }
            };
            match node {
                Node::Group(group) if path.peek().is_some() => children = &mut group.0,
                _ => {
                    return Err(format!(
                        "colliding DTCG token path {:?} at {key:?}",
                        token.name
                    ));
                }
            }
        }
        Err(format!(
            "DTCG token {:?} exceeds {MAX_TOKEN_DEPTH} nested components",
            token.name
        ))
    }
}

pub(super) fn validate_dtcg_key(key: &str) -> Result<(), String> {
    if key.is_empty() || key.starts_with('$') || key.contains(['.', '{', '}']) {
        return Err(format!("unsupported DTCG path component {key:?}"));
    }
    Ok(())
}

#[derive(Serialize)]
pub(super) struct Srgb {
    #[serde(rename = "colorSpace")]
    color_space: &'static str,
    components: [f64; 3],
    pub(super) hex: String,
}

impl Srgb {
    pub(super) fn parse(literal: &str) -> Result<Self, String> {
        if !valid_hex_paint(literal) {
            return Err(format!("invalid color literal {literal:?}"));
        }
        let mut hex = String::from("#");
        for digit in literal[1..].bytes() {
            let digit = char::from(digit.to_ascii_lowercase());
            hex.push(digit);
            if literal.len() == 4 {
                hex.push(digit);
            }
        }
        let rgb = u32::from_str_radix(&hex[1..], 16).map_err(|error| error.to_string())?;
        let components = [16, 8, 0].map(|shift| f64::from((rgb >> shift) & 255) / 255.0);
        Ok(Self {
            color_space: "srgb",
            components,
            hex,
        })
    }
}

fn mode_literal<'a>(mode: &'a ColorMode, token: &ColorToken) -> Result<&'a str, String> {
    mode.values
        .get(&token.id)
        .map(String::as_str)
        .ok_or_else(|| format!("color mode {:?} is missing token {:?}", mode.id, token.id))
}

struct ModeColors<'a> {
    token: &'a ColorToken,
    modes: &'a [ColorMode],
}

impl Serialize for ModeColors<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.modes.len() + 1))?;
        map.serialize_entry(
            "Base",
            &Srgb::parse(&self.token.value).map_err(serde::ser::Error::custom)?,
        )?;
        for mode in self.modes {
            let literal = mode_literal(mode, self.token).map_err(serde::ser::Error::custom)?;
            map.serialize_entry(
                &mode.name,
                &Srgb::parse(literal).map_err(serde::ser::Error::custom)?,
            )?;
        }
        map.end()
    }
}

#[derive(Serialize)]
struct DtcgToken<'a> {
    #[serde(rename = "$type")]
    token_type: &'static str,
    #[serde(rename = "$value")]
    base: Srgb,
    #[serde(rename = "$extensions")]
    extensions: Extension<ModeColors<'a>>,
}

struct DtcgGroup<'a> {
    group: &'a Group<'a>,
    modes: &'a [ColorMode],
    root: bool,
}

impl Serialize for DtcgGroup<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map =
            serializer.serialize_map(Some(self.group.0.len() + usize::from(self.root)))?;
        if self.root {
            let names: Vec<_> = std::iter::once("Base")
                .chain(self.modes.iter().map(|mode| mode.name.as_str()))
                .collect();
            map.serialize_entry("$extensions", &extension(names))?;
        }
        for (&name, node) in &self.group.0 {
            match node {
                Node::Group(group) => map.serialize_entry(
                    name,
                    &DtcgGroup {
                        group,
                        modes: self.modes,
                        root: false,
                    },
                )?,
                Node::Token(token) => map.serialize_entry(
                    name,
                    &DtcgToken {
                        token_type: "color",
                        base: Srgb::parse(&token.value).map_err(serde::ser::Error::custom)?,
                        extensions: extension(ModeColors {
                            token,
                            modes: self.modes,
                        }),
                    },
                )?,
            }
        }
        map.end()
    }
}

fn export_dtcg(
    output: &mut LimitedOutput,
    collection: &str,
    tokens: &[ColorToken],
    modes: &[ColorMode],
) -> Result<(), String> {
    validate_dtcg_key(collection)?;
    let mut root = Group::default();
    let mut nodes = 0;
    for token in tokens {
        root.insert(token, &mut nodes)?;
    }
    let group = DtcgGroup {
        group: &root,
        modes,
        root: true,
    };
    serde_json::to_writer(&mut *output, &BTreeMap::from([(collection, group)]))
        .map_err(|error| error.to_string())?;
    output.write_all(b"\n").map_err(|error| error.to_string())
}

fn export_css(
    output: &mut LimitedOutput,
    collection: &str,
    tokens: &[ColorToken],
    modes: &[ColorMode],
) -> Result<(), String> {
    let names = css_names(tokens)?;
    let attribute = slug(collection, "palette");
    writeln!(output, ":root {{").map_err(|error| error.to_string())?;
    write_css_values(output, &names, tokens, None)?;
    for mode in modes {
        writeln!(
            output,
            "\n[data-{attribute}=\"{}\"] {{",
            CssString(&mode.name)
        )
        .map_err(|error| error.to_string())?;
        write_css_values(output, &names, tokens, Some(mode))?;
    }
    Ok(())
}

fn write_css_values(
    output: &mut LimitedOutput,
    names: &[String],
    tokens: &[ColorToken],
    mode: Option<&ColorMode>,
) -> Result<(), String> {
    for (name, token) in names.iter().zip(tokens) {
        let literal = if let Some(mode) = mode {
            mode_literal(mode, token)?
        } else {
            &token.value
        };
        let color = Srgb::parse(literal)?;
        writeln!(output, "  --{name}: {};", color.hex).map_err(|error| error.to_string())?;
    }
    output.write_all(b"}\n").map_err(|error| error.to_string())
}

fn css_names(tokens: &[ColorToken]) -> Result<Vec<String>, String> {
    let mut names = HashSet::new();
    let mut next_numbers = HashMap::new();
    let mut bytes = 0;
    let mut result = Vec::new();
    for token in tokens {
        let base = slug(&token.name, "color");
        let mut name = base.clone();
        if names.contains(&name) {
            let next = next_numbers.entry(base.clone()).or_insert(2);
            loop {
                name = format!("{base}-{next}");
                *next += 1;
                if !names.contains(&name) {
                    break;
                }
            }
        }
        bytes += name.len() + 15; // Each property includes at least this much syntax and color.
        if bytes > COLOR_EXPORT_MAX_BYTES || names.len() == MAX_TREE_NODES {
            return Err("CSS color properties exceed the export size limit".into());
        }
        names.insert(name.clone());
        result.push(name);
    }
    Ok(result)
}

fn slug(value: &str, fallback: &str) -> String {
    let mut result = String::new();
    let mut separated = false;
    for character in value.chars().flat_map(char::to_lowercase) {
        if character.is_alphanumeric() {
            if separated {
                result.push('-');
                separated = false;
            }
            result.push(character);
        } else {
            separated = !result.is_empty();
        }
    }
    if result.is_empty() {
        fallback.to_owned()
    } else {
        result
    }
}

struct CssString<'a>(&'a str);

impl fmt::Display for CssString<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for character in self.0.chars() {
            match character {
                '"' | '\\' => write!(formatter, "\\{character}")?,
                '\0' => write!(formatter, "\\fffd ")?,
                character if character.is_control() || matches!(character, '<' | '>') => {
                    write!(formatter, "\\{:x} ", u32::from(character))?
                }
                _ => write!(formatter, "{character}")?,
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn palette() -> Document {
        let mut doc = Document::new(20, 20).unwrap();
        doc.edit(&[
            json!({"op":"add_color","id":"ink","name":"Text / Ink","value":"#aBc"}),
            json!({"op":"add_color","id":"paint","name":"Paint/Surface","value":"#112233"}),
            json!({"op":"add_color_mode","id":"dark","name":"Dark"}),
            json!({"op":"set_color","id":"ink","mode":"dark","value":"#eF0"}),
            json!({"op":"use_color_mode","id":"dark"}),
        ])
        .unwrap();
        doc
    }

    #[test]
    fn dtcg_exports_nested_srgb_and_all_modes_from_base() {
        let doc = palette();
        let export = doc.export_colors(ColorFormat::Dtcg, "Project").unwrap();
        assert_eq!(
            export,
            doc.export_colors(ColorFormat::Dtcg, "Project").unwrap()
        );
        let tree: Value = serde_json::from_slice(&export).unwrap();
        let group = &tree["Project"];
        assert_eq!(
            group["$extensions"]["ai.storyteller.figcraft"]["modes"],
            json!(["Base", "Dark"])
        );
        let ink = &group["Text"]["Ink"];
        assert_eq!(ink["$type"], "color");
        assert_eq!(
            ink["$value"],
            json!({"colorSpace":"srgb","components":[170.0/255.0,187.0/255.0,204.0/255.0],"hex":"#aabbcc"})
        );
        let values = &ink["$extensions"]["ai.storyteller.figcraft"]["modes"];
        assert_eq!(values["Base"], ink["$value"]);
        assert_eq!(values["Dark"]["hex"], "#eeff00");
        assert_eq!(group["Paint"]["Surface"]["$value"]["hex"], "#112233");
    }

    #[test]
    fn dtcg_rejects_collisions_in_both_orders_and_unsupported_paths() {
        for (first, second) in [
            ("Tone/Ink", "Tone"),
            ("Tone", "Tone/Ink"),
            ("Tone/Ink", "Tone / Ink "),
            ("Tone", "Tone/"),
            ("Tone", "$value"),
            ("Tone", "a.b"),
        ] {
            let mut doc = Document::new(20, 20).unwrap();
            doc.edit(&[
                json!({"op":"add_color","id":"one","name":first,"value":"#000"}),
                json!({"op":"add_color","id":"two","name":second,"value":"#fff"}),
            ])
            .unwrap();
            assert!(doc.export_colors(ColorFormat::Dtcg, "Project").is_err());
        }
        let mut doc = palette();
        doc.edit(&[
            json!({"op":"add_color","id":"deep","name":"a/".repeat(32)+"a","value":"#000"}),
        ])
        .unwrap();
        assert!(
            doc.export_colors(ColorFormat::Dtcg, "Project")
                .unwrap_err()
                .contains("nested")
        );
    }

    #[test]
    fn css_normalizes_names_escapes_modes_and_deduplicates_properties() {
        let mut doc = palette();
        doc.edit(&[
            json!({"op":"add_color","id":"second","name":"TEXT—INK","value":"#fff"}),
            json!({"op":"add_color","id":"third","name":"Café / 雪","value":"#123"}),
            json!({"op":"rename_color_mode","id":"dark","name":"Night\"\\]{}"}),
        ])
        .unwrap();
        let css = String::from_utf8(doc.export_colors(ColorFormat::Css, "Lake Project").unwrap())
            .unwrap();
        assert!(css.starts_with(":root {\n  --text-ink: #aabbcc;"));
        assert_eq!(css.matches("  --text-ink-2: #ffffff;").count(), 2);
        assert!(css.contains("  --café-雪: #112233;"));
        assert!(css.contains("[data-lake-project=\"Night\\\"\\\\]{}\"] {\n  --text-ink: #eeff00;"));
    }

    #[test]
    fn hexadecimal_css_escaping_prevents_inline_style_termination() {
        assert_eq!(CssString("</StYlE>").to_string(), r"\3c /StYlE\3e ");
    }

    #[test]
    fn rejects_ambiguous_mode_names_empty_palettes_and_bounded_output() {
        let mut doc = palette();
        doc.edit(&[json!({"op":"rename_color_mode","id":"dark","name":"Base"})])
            .unwrap();
        for format in [ColorFormat::Dtcg, ColorFormat::Css] {
            assert!(
                doc.export_colors(format, "Project")
                    .unwrap_err()
                    .contains("duplicate")
            );
            assert!(
                Document::new(1, 1)
                    .unwrap()
                    .export_colors(format, "Empty")
                    .is_err()
            );
        }
        let doc = palette();
        let export = [
            export_dtcg
                as fn(&mut LimitedOutput, &str, &[ColorToken], &[ColorMode]) -> Result<(), String>,
            export_css,
        ];
        for encode in export {
            let mut output = LimitedOutput::new(42, "color export");
            let error =
                encode(&mut output, "Project", &doc.color_tokens, &doc.color_modes).unwrap_err();
            assert!(error.contains("exceeds 42 bytes"));
            assert!(output.bytes.len() <= 42);
        }
    }
}
