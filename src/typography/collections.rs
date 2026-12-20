use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::{Value, json};

use crate::{Document, present, valid_layer_id};

use super::pool::{FONT_MAX_PROJECT_BYTES, FONT_MAX_PROJECT_FACES};

/// Maximum number of font collections in a project.
pub const FONT_MAX_COLLECTIONS: usize = 32;
/// Maximum number of Unicode scalars in a collection name.
pub const FONT_COLLECTION_MAX_NAME_CHARS: usize = 80;
/// Default collection swatch.
pub const FONT_COLLECTION_DEFAULT_COLOR: &str = "#4776cf";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FontCollection {
    id: String,
    name: String,
    color: String,
    #[serde(deserialize_with = "deserialize_members")]
    pub(super) fonts: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddFontCollection {
    id: String,
    name: String,
    #[serde(default = "default_color")]
    color: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetFontCollection {
    id: String,
    #[serde(default, deserialize_with = "present")]
    name: Option<String>,
    #[serde(default, deserialize_with = "present")]
    color: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddFont {
    collection: String,
    #[serde(default, deserialize_with = "present")]
    font_data: Option<String>,
    #[serde(default, deserialize_with = "present")]
    font: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddFontFamily {
    collection: String,
    #[serde(deserialize_with = "deserialize_sources")]
    faces: Vec<FontSource>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FontSource {
    #[serde(default, deserialize_with = "present")]
    font_data: Option<String>,
    #[serde(default, deserialize_with = "present")]
    font: Option<String>,
}

fn deserialize_sources<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<FontSource>, D::Error> {
    bounded_list::<D, FontSource, FONT_MAX_PROJECT_FACES>(deserializer)
}

fn default_color() -> String {
    FONT_COLLECTION_DEFAULT_COLOR.to_owned()
}

pub(crate) fn deserialize_collections<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<FontCollection>, D::Error> {
    bounded_list::<D, FontCollection, FONT_MAX_COLLECTIONS>(deserializer)
}

fn deserialize_members<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<String>, D::Error> {
    bounded_list::<D, String, FONT_MAX_PROJECT_FACES>(deserializer)
}

fn bounded_list<'de, D: Deserializer<'de>, T: Deserialize<'de>, const MAX: usize>(
    deserializer: D,
) -> Result<Vec<T>, D::Error> {
    struct Bounded<T, const MAX: usize>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>, const MAX: usize> de::Visitor<'de> for Bounded<T, MAX> {
        type Value = Vec<T>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "a font collection list with at most {MAX} entries")
        }

        fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut list = Vec::new();
            while list.len() < MAX {
                match seq.next_element()? {
                    Some(item) => list.push(item),
                    None => return Ok(list),
                }
            }
            if seq.next_element::<de::IgnoredAny>()?.is_some() {
                return Err(de::Error::custom(format!(
                    "font collection list exceeds {MAX} entries"
                )));
            }
            Ok(list)
        }
    }
    deserializer.deserialize_seq(Bounded::<T, MAX>(std::marker::PhantomData))
}

fn check_id(id: &str) -> Result<(), String> {
    if !valid_layer_id(id) {
        return Err(format!("invalid font collection ID {id:?}"));
    }
    Ok(())
}

fn check_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty()
        || name.len() > FONT_COLLECTION_MAX_NAME_CHARS * 4
        || name.chars().count() > FONT_COLLECTION_MAX_NAME_CHARS
        || name
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}'))
    {
        return Err(format!(
            "font collection name must contain 1 to {FONT_COLLECTION_MAX_NAME_CHARS} printable characters"
        ));
    }
    Ok(())
}

fn check_color(color: &str) -> Result<(), String> {
    if color.len() != 7
        || !color.starts_with('#')
        || !color.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
    {
        return Err("font collection color must use #RRGGBB".into());
    }
    Ok(())
}

fn valid_digest(font: &str) -> bool {
    font.len() == 64
        && font
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

pub(super) fn validate(collections: &[FontCollection]) -> Result<(), String> {
    if collections.len() > FONT_MAX_COLLECTIONS {
        return Err("font collection count exceeds the project limit".into());
    }
    let mut ids = HashSet::new();
    for collection in collections {
        check_id(&collection.id)?;
        check_name(&collection.name)?;
        check_color(&collection.color)?;
        if !ids.insert(&collection.id) {
            return Err("duplicate font collection ID".into());
        }
        if collection.fonts.len() > FONT_MAX_PROJECT_FACES {
            return Err("font collection exceeds the embedded font limit".into());
        }
        let mut members = HashSet::new();
        for font in &collection.fonts {
            if !valid_digest(font) || !members.insert(font) {
                return Err("invalid or duplicate font collection member digest".into());
            }
        }
    }
    Ok(())
}

impl Document {
    /// Lists ordered font collections with face metadata but without font bytes.
    pub fn font_collections(&self) -> Value {
        Value::Array(self.font_collections.iter().map(|collection| {
            let fonts = collection.fonts.iter().map(|asset| {
                let font = self.font_assets.get(asset).expect("validated font collection reference");
                json!({"font":asset,"family":font.family,"style":font.style,"available_axes":font.axes.as_slice()})
            }).collect::<Vec<_>>();
            let mut families = BTreeMap::<(&str, &str), Vec<&Value>>::new();
            for face in &fonts {
                let name = face["family"].as_str().expect("family name");
                let identity = if name == "Embedded Font" { face["font"].as_str().expect("face identity") } else { "" };
                families.entry((name, identity)).or_default().push(face);
            }
            let families: Vec<_> = families.into_iter().map(|((family, identity), fonts)| {
                json!({"family":family,"identity":identity,"fonts":fonts})
            }).collect();
            json!({"id":collection.id,"name":collection.name,"color":collection.color,"fonts":fonts,"families":families})
        }).collect())
    }

    pub(crate) fn add_font_collection(&mut self, args: AddFontCollection) -> Result<(), String> {
        check_id(&args.id)?;
        check_name(&args.name)?;
        check_color(&args.color)?;
        if self.font_collections.len() >= FONT_MAX_COLLECTIONS {
            return Err("font collection count exceeds the project limit".into());
        }
        if self
            .font_collections
            .iter()
            .any(|collection| collection.id == args.id)
        {
            return Err(format!("duplicate font collection ID {:?}", args.id));
        }
        self.font_collections.push(FontCollection {
            id: args.id,
            name: args.name,
            color: args.color.to_ascii_lowercase(),
            fonts: Vec::new(),
        });
        Ok(())
    }

    pub(crate) fn set_font_collection(&mut self, args: SetFontCollection) -> Result<(), String> {
        let position = self.font_collection_position(&args.id)?;
        if args.name.is_none() && args.color.is_none() {
            return Err("set_font_collection requires a name or color".into());
        }
        let collection = &mut self.font_collections[position];
        if let Some(name) = args.name {
            check_name(&name)?;
            collection.name = name;
        }
        if let Some(color) = args.color {
            check_color(&color)?;
            collection.color = color.to_ascii_lowercase();
        }
        Ok(())
    }

    pub(crate) fn remove_font_collection(&mut self, id: &str) -> Result<(), String> {
        let position = self.font_collection_position(id)?;
        self.font_collections.remove(position);
        Ok(())
    }

    fn font_collection_position(&self, id: &str) -> Result<usize, String> {
        self.font_collections
            .iter()
            .position(|collection| collection.id == id)
            .ok_or_else(|| format!("unknown font collection {id:?}"))
    }

    pub(crate) fn add_collection_font(&mut self, args: AddFont) -> Result<(), String> {
        let position = self.font_collection_position(&args.collection)?;
        let font = self
            .typography_font(args.font_data, args.font)?
            .ok_or("add_font requires font_data or font")?;
        let collection = &mut self.font_collections[position];
        if collection.fonts.contains(&font) {
            return Err(format!(
                "font {font:?} already belongs to collection {:?}",
                collection.id
            ));
        }
        if collection.fonts.len() >= FONT_MAX_PROJECT_FACES {
            return Err("font collection exceeds the embedded font limit".into());
        }
        collection.fonts.push(font);
        Ok(())
    }

    pub(crate) fn add_collection_font_family(&mut self, args: AddFontFamily) -> Result<(), String> {
        let position = self.font_collection_position(&args.collection)?;
        if args.faces.is_empty() {
            return Err("Select at least one face of a font family".into());
        }
        let mut pool = self.font_assets.clone();
        let mut family: Option<String> = None;
        let mut added = Vec::new();
        let collection = &self.font_collections[position];
        let mut members: HashSet<_> = collection.fonts.iter().cloned().collect();
        let mut remaining = FONT_MAX_PROJECT_BYTES;
        for face in args.faces {
            let id = match (face.font_data, face.font) {
                (Some(data), None) => {
                    // Bound selected work even when many inputs reuse the same stored face.
                    let padding = data
                        .as_bytes()
                        .iter()
                        .rev()
                        .take(2)
                        .take_while(|&&byte| byte == b'=')
                        .count();
                    let decoded = (data.len() / 4 * 3).saturating_sub(padding);
                    remaining = remaining
                        .checked_sub(decoded)
                        .ok_or("Selected font files exceed 16 MiB")?;
                    pool.add_base64(&data)?
                }
                (None, Some(id)) => id,
                _ => {
                    return Err(
                        "Provide either font data or an embedded font ID for each face".into(),
                    );
                }
            };
            let name = &pool.get(&id)?.family;
            if name == "Embedded Font" {
                return Err(
                    "Each face must declare a family name. Add unnamed faces individually.".into(),
                );
            }
            if family.as_deref().is_some_and(|family| family != name) {
                return Err("Select styles from a single font family".into());
            }
            family.get_or_insert_with(|| name.clone());
            if members.insert(id.clone()) {
                added.push(id);
            }
            if !pool.within_limits() {
                return Err("Font family exceeds the embedded project font limit".into());
            }
        }
        if added.is_empty() {
            return Err("All selected family styles already belong to this collection".into());
        }
        self.font_assets = pool;
        self.font_collections[position].fonts.extend(added);
        Ok(())
    }

    pub(crate) fn remove_collection_font(&mut self, id: &str, font: &str) -> Result<(), String> {
        let position = self.font_collection_position(id)?;
        let fonts = &mut self.font_collections[position].fonts;
        let member = fonts
            .iter()
            .position(|asset| asset == font)
            .ok_or_else(|| format!("font {font:?} is not in collection {id:?}"))?;
        fonts.remove(member);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::typography::font_fixture::{
        synthetic_ttf, synthetic_ttf_with_permissions, synthetic_variable_ttf,
    };
    use crate::{EditBatch, ProjectEdit, ProjectFile};
    use base64::{Engine, engine::general_purpose::STANDARD};

    fn add(id: &str) -> Value {
        json!({"op":"add_font_collection","id":id,"name":"Posters"})
    }

    fn embed(id: &str, bytes: Vec<u8>) -> Value {
        json!({"op":"add_font","collection":id,"font_data":STANDARD.encode(bytes)})
    }

    fn remove(id: &str) -> Value {
        json!({"op":"remove_font_collection","id":id})
    }

    #[test]
    fn font_family_is_atomic_and_keeps_distinct_embedded_faces() {
        let mut doc = Document::new(200, 100).unwrap();
        doc.edit(&[add("saved"), add("other")]).unwrap();
        let plain = synthetic_ttf();
        let variable = synthetic_variable_ttf();
        let mut unrelated = plain.clone();
        let encode = |text: &str| {
            text.encode_utf16()
                .flat_map(u16::to_be_bytes)
                .collect::<Vec<_>>()
        };
        let old_name = encode("Liris Fixture");
        let new_name = encode("Other Fixture");
        let locate = unrelated
            .windows(old_name.len())
            .position(|range| range == old_name)
            .unwrap();
        unrelated[locate..locate + new_name.len()].copy_from_slice(&new_name);
        let data = |bytes: &[u8]| json!({"font_data":STANDARD.encode(bytes)});
        let family =
            |faces: Vec<Value>| json!({"op":"add_font_family","collection":"saved","faces":faces});

        let before = doc.inspect();
        assert!(
            doc.edit(&[family(vec![data(&plain), data(&unrelated)])])
                .unwrap_err()
                .contains("single font family")
        );
        assert_eq!(doc.inspect(), before);
        assert!(
            doc.edit(&[family(vec![
                data(&plain),
                data(&synthetic_ttf_with_permissions(Some(2)))
            ])])
            .is_err()
        );
        assert_eq!(doc.inspect(), before);

        doc.edit(&[family(vec![data(&plain), data(&variable), data(&plain)])])
            .unwrap();
        let groups = doc.font_collections();
        let collection = &groups[0];
        assert_eq!(collection["fonts"].as_array().unwrap().len(), 2);
        assert_eq!(collection["families"].as_array().unwrap().len(), 1);
        assert_eq!(collection["families"][0]["family"], "Liris Fixture");
        assert_eq!(collection["families"][0]["fonts"], collection["fonts"]);
        let regular = collection["fonts"][0]["font"].as_str().unwrap();
        let alternate = collection["fonts"][1]["font"].as_str().unwrap();
        assert_ne!(regular, alternate);
        let snapshot = doc.inspect();
        assert!(
            doc.edit(&[family(vec![data(&plain), json!({"font":alternate})])])
                .unwrap_err()
                .contains("already belong")
        );
        assert_eq!(doc.inspect(), snapshot);

        doc.edit(&[
            json!({"op":"add_text","id":"caption","text":"AB","x":0,"y":0,"font":regular}),
            json!({"op":"add_font_family","collection":"other","faces":[{"font":alternate}]}),
            json!({"op":"remove_font","collection":"saved","font":regular}),
            json!({"op":"remove_font","collection":"saved","font":alternate}),
        ])
        .unwrap();
        assert_eq!(doc.inspect()["layers"][0]["typography"]["font"], regular);
        assert_eq!(doc.font_collections()[1]["fonts"][0]["font"], alternate);
        assert_eq!(doc.font_collections()[0]["families"], json!([]));
        let reopened: Document =
            serde_json::from_value(serde_json::to_value(&doc).unwrap()).unwrap();
        assert!(reopened.font_assets.require_font(regular).is_ok());
        assert!(reopened.font_assets.require_font(alternate).is_ok());
    }

    #[test]
    fn ordered_collections_and_metadata_reuse_the_existing_font_pool() {
        let mut doc = Document::new(200, 100).unwrap();
        let blank = serde_json::to_value(&doc).unwrap();
        assert!(blank.get("font_collections").is_none());
        assert!(doc.inspect().get("font_collections").is_none());
        assert_eq!(doc.font_collections(), json!([]));
        doc.edit(&[
            add("print"),
            add("web"),
            embed("print", synthetic_ttf()),
            embed("print", synthetic_variable_ttf()),
        ])
        .unwrap();
        let collections = doc.font_collections();
        let body = &collections[0];
        let plain = body["fonts"][0]["font"].as_str().unwrap();
        let variable = body["fonts"][1]["font"].as_str().unwrap();
        assert_eq!(body["color"], FONT_COLLECTION_DEFAULT_COLOR);
        assert_eq!(body["fonts"][0]["available_axes"], json!([]));
        assert_eq!(body["fonts"][1]["available_axes"][0]["tag"], "wdth");
        assert_eq!(collections[1]["fonts"], json!([]));

        doc.edit(&[
            json!({"op":"set_font_collection","id":"web","name":"网页","color":"#AABBCC"}),
            json!({"op":"add_font","collection":"web","font":plain}),
            json!({"op":"add_text","id":"caption","text":"AB","x":0,"y":0,"font":variable,"axes":{"wdth":150}}),
            remove("print"),
        ]).unwrap();

        let state = doc.inspect();
        assert_eq!(state["font_collections"], doc.font_collections());
        assert_eq!(state["font_collections"][0]["color"], "#aabbcc");
        assert_eq!(
            state["font_collections"][0]["fonts"][0]["family"],
            "Liris Fixture"
        );
        assert_eq!(state["layers"][0]["typography"]["font"], variable);
        assert!(state.get("font_assets").is_none());
        let wire = serde_json::to_value(&doc).unwrap();
        assert_eq!(wire["font_collections"][0]["fonts"], json!([plain]));
        assert_eq!(wire["font_assets"].as_array().unwrap().len(), 2);
        let reopened: Document = serde_json::from_value(wire).unwrap();
        assert_eq!(reopened.inspect(), state);

        // A live layer-only face remains eligible for explicit collection membership.
        doc.edit(&[
            json!({"op":"add_font","collection":"web","font":variable}),
            json!({"op":"remove_font","collection":"web","font":plain}),
        ])
        .unwrap();
        assert_eq!(doc.font_collections()[0]["fonts"][0]["font"], variable);
        assert_eq!(
            serde_json::to_value(&doc).unwrap()["font_assets"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn refuses_invalid_collection_edits_and_tampered_saved_members() {
        let mut doc = Document::new(200, 100).unwrap();
        doc.edit(&[add("saved"), embed("saved", synthetic_ttf())])
            .unwrap();
        let clean = doc.inspect();
        let asset = clean["font_collections"][0]["fonts"][0]["font"]
            .as_str()
            .unwrap();
        for change in [
            add("saved"),
            add("@selection"),
            json!({"op":"set_font_collection","id":"saved"}),
            json!({"op":"set_font_collection","id":"saved","name":"\u{2028}"}),
            json!({"op":"set_font_collection","id":"saved","name":"é".repeat(81)}),
            json!({"op":"set_font_collection","id":"saved","color":"#123","name":"modified"}),
            json!({"op":"set_font_collection","id":"saved","color":null}),
            json!({"op":"add_font","collection":"saved","font":asset,"font_data":"eA=="}),
            json!({"op":"add_font","collection":"saved","font":asset}),
            embed("saved", synthetic_ttf_with_permissions(Some(2))),
            json!({"op":"remove_font","collection":"saved","font":"unknown"}),
        ] {
            assert!(doc.edit(&[change]).is_err());
            assert_eq!(doc.inspect(), clean);
        }
        let wire = serde_json::to_value(&doc).unwrap();
        let mut changed = wire.clone();
        changed["font_collections"][0]["fonts"] = json!([asset, asset]);
        assert!(serde_json::from_value::<Document>(changed).is_err());
        for invalid in [json!([]), json!(null)] {
            let mut changed = wire.clone();
            changed["font_assets"] = invalid;
            assert!(serde_json::from_value::<Document>(changed).is_err());
        }
        let mut changed = wire.clone();
        changed["font_collections"] = json!(vec![
            wire["font_collections"][0].clone();
            FONT_MAX_COLLECTIONS + 1
        ]);
        assert!(serde_json::from_value::<Document>(changed).is_err());
        let mut changed = wire;
        changed["font_collections"][0]["fonts"] = json!(vec![asset; FONT_MAX_PROJECT_FACES + 1]);
        assert!(serde_json::from_value::<Document>(changed).is_err());
    }

    #[test]
    fn project_history_restores_collection_only_fonts_without_leaking_them_into_current_pool() {
        let mut doc = Document::new(200, 100).unwrap();
        doc.edit(&[add("posters"), embed("posters", synthetic_ttf())])
            .unwrap();
        let initial = doc.inspect();
        let font = initial["font_collections"][0]["fonts"][0]["font"]
            .as_str()
            .unwrap();
        let use_font = json!({"op":"add_text","id":"test","text":"AB","x":0,"y":0,"font":font});
        let path = std::env::temp_dir().join(format!(
            "liris-font-collections-history-{}",
            std::process::id()
        ));
        std::fs::create_dir(&path).unwrap();
        let project_path = path.join("project.json");
        let file = ProjectFile::new(&project_path);
        file.create(doc).unwrap();
        let batch = |operation| ProjectEdit::Batch(EditBatch::try_from(vec![operation]).unwrap());
        file.update(Some(0), batch(remove("posters"))).unwrap();

        assert!(
            file.read()
                .unwrap()
                .document
                .font_collections()
                .as_array()
                .unwrap()
                .is_empty()
        );
        let saved: Value = serde_json::from_slice(&std::fs::read(&project_path).unwrap()).unwrap();
        assert_eq!(saved["font_assets"].as_array().unwrap().len(), 1);
        assert!(saved["document"].get("font_collections").is_none());
        assert_eq!(
            saved["past"][0]["font_collections"][0]["fonts"],
            json!([font])
        );
        assert!(file.update(Some(1), batch(use_font.clone())).is_err());

        let undone = file.update(Some(1), ProjectEdit::Undo).unwrap();
        assert_eq!(undone.document.inspect(), initial);
        let redone = file.update(Some(2), ProjectEdit::Redo).unwrap();
        assert!(redone.document.inspect().get("font_collections").is_none());
        assert!(file.update(Some(3), batch(use_font.clone())).is_err());
        file.update(Some(3), ProjectEdit::Undo).unwrap();
        file.update(Some(4), batch(use_font)).unwrap();
        let stored: Value = serde_json::from_slice(&std::fs::read(&project_path).unwrap()).unwrap();
        assert_eq!(stored["font_assets"].as_array().unwrap().len(), 1);
        std::fs::remove_dir_all(path).unwrap();
    }
}
