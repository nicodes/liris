use std::{collections::BTreeMap, fmt, sync::Arc};

use base64::{Engine, display::Base64Display, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize, Serializer, ser::SerializeSeq};
use sha2::{Digest, Sha256};

use harfrust::{Font, font::Blob};
use skrifa::{FontRef, MetadataProvider, Tag, raw::TableProvider, string::StringId};

use super::{
    FONT_IMPORT_MAX_BYTES, Layer, glyf_limits,
    variations::{self, Axis},
};

/// Maximum distinct fonts in the shared project asset store.
pub const FONT_MAX_PROJECT_FACES: usize = 32;
/// Maximum decoded font bytes in the shared project asset store.
pub const FONT_MAX_PROJECT_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone)]
pub(super) struct EmbeddedFont {
    pub(super) bytes: Arc<Vec<u8>>,
    pub(super) shaper: Font,
    pub(super) axes: Arc<Vec<Axis>>,
    pub(super) glyph_work: Arc<Vec<usize>>,
    pub(super) family: String,
    pub(super) style: String,
}

impl fmt::Debug for EmbeddedFont {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EmbeddedFont")
            .field("bytes", &self.bytes.len())
            .field("family", &self.family)
            .field("style", &self.style)
            .finish()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FontRecord {
    asset: String,
    font: String,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct FontPool(BTreeMap<String, EmbeddedFont>);

pub(super) fn fingerprint(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn decode(encoded: &str) -> Result<Vec<u8>, String> {
    if encoded.len() > base64::encoded_len(FONT_IMPORT_MAX_BYTES, true).expect("font limit fits") {
        return Err("font exceeds the 4 MiB input limit".into());
    }
    let bytes = STANDARD
        .decode(encoded)
        .map_err(|error| format!("invalid base64 font: {error}"))?;
    if bytes.len() > FONT_IMPORT_MAX_BYTES {
        return Err("font exceeds the 4 MiB input limit".into());
    }
    Ok(bytes)
}

pub(super) fn font_label(face: &FontRef<'_>, ids: &[StringId]) -> Option<String> {
    for id in ids {
        if let Some(name) = face
            .localized_strings(*id)
            .map(|name| name.chars().take(257).collect::<String>())
            .map(|name| name.trim().to_owned())
            .find(|name| {
                !name.is_empty() && name.len() <= 256 && !name.chars().any(char::is_control)
            })
        {
            return Some(name);
        }
    }
    None
}

pub(super) fn open_face(bytes: &[u8]) -> Result<FontRef<'_>, String> {
    if bytes.len() > FONT_IMPORT_MAX_BYTES {
        return Err("font exceeds the 4 MiB input limit".into());
    }
    if !matches!(bytes.get(..4), Some(b"\0\x01\0\0" | b"OTTO" | b"true")) {
        return Err("font must be a single TrueType or OpenType font".into());
    }
    validate_directory(bytes)?;
    FontRef::new(bytes).map_err(|_| "invalid TrueType or OpenType font".into())
}

pub(super) fn check_editable(face: &FontRef<'_>) -> Result<(), String> {
    let variable = face.table_data(Tag::new(b"fvar")).is_some();
    if [b"VARC", b"gvaX"]
        .into_iter()
        .any(|tag| face.table_data(Tag::new(tag)).is_some())
        || (variable
            && [b"COLR", b"CBDT", b"sbix", b"SVG "]
                .into_iter()
                .any(|tag| face.table_data(Tag::new(tag)).is_some()))
    {
        return Err(
            "VARC, extended glyph variations and variable color fonts are unsupported".into(),
        );
    }
    if face.table_data(Tag::new(b"OS/2")).is_some() {
        let os2 = face
            .os2()
            .map_err(|_| "font has invalid embedding permissions")?;
        let flags = os2.fs_type();
        let kind = flags & 0x0f;
        let editable = kind == 0 || kind == 8 || (os2.version() <= 2 && kind & 8 != 0);
        if !editable || flags & 0x200 != 0 {
            return Err("font does not permit editable outline embedding".into());
        }
    }
    if face.glyf().is_err()
        || [b"CFF ", b"CFF2", b"GLYF", b"LOCA"]
            .into_iter()
            .any(|tag| face.table_data(Tag::new(tag)).is_some())
    {
        return Err("font must contain TrueType outlines; CFF outlines are unsupported".into());
    }
    if variable != face.table_data(Tag::new(b"gvar")).is_some() {
        return Err(
            "editable variable TrueType fonts require matching fvar and gvar tables".into(),
        );
    }
    Ok(())
}

pub(super) fn family_and_style(face: &FontRef<'_>) -> (String, String) {
    let family = font_label(
        face,
        &[StringId::TYPOGRAPHIC_FAMILY_NAME, StringId::FAMILY_NAME],
    )
    .unwrap_or_else(|| "Embedded Font".to_owned());
    let style = font_label(
        face,
        &[
            StringId::TYPOGRAPHIC_SUBFAMILY_NAME,
            StringId::SUBFAMILY_NAME,
        ],
    )
    .unwrap_or_else(|| "Regular".to_owned());
    (family, style)
}

impl EmbeddedFont {
    pub(super) fn new(bytes: Vec<u8>) -> Result<Self, String> {
        let face = open_face(&bytes)?;
        check_editable(&face)?;
        let axes = Arc::new(variations::axes(&face)?);
        let mut glyph_work = glyf_limits::validate(&face)?;
        if !axes.is_empty() {
            variations::check_gvar(&face, axes.len(), &mut glyph_work)?;
        }
        let glyph_work = Arc::new(glyph_work);
        let (family, style) = family_and_style(&face);
        let bytes = Arc::new(bytes);
        let source: Arc<dyn AsRef<[u8]> + Send + Sync> = bytes.clone();
        let shaper =
            Font::new(Blob::from(source), 0).ok_or("cannot initialize embedded OpenType font")?;
        Ok(Self {
            bytes,
            shaper,
            glyph_work,
            axes,
            family,
            style,
        })
    }
}

fn validate_directory(bytes: &[u8]) -> Result<(), String> {
    let malformed = || "font contains a malformed table directory".to_owned();
    let count = usize::from(u16::from_be_bytes(
        bytes
            .get(4..6)
            .ok_or_else(malformed)?
            .try_into()
            .expect("two bytes"),
    ));
    let end = 12 + count * 16;
    let records = bytes.get(12..end).ok_or_else(malformed)?;
    let mut previous = None;
    for record in records.chunks_exact(16) {
        let tag = &record[..4];
        let offset = u32::from_be_bytes(record[8..12].try_into().expect("four bytes")) as usize;
        let length = u32::from_be_bytes(record[12..16].try_into().expect("four bytes")) as usize;
        if previous.is_some_and(|previous| previous >= tag)
            || offset < end
            || offset
                .checked_add(length)
                .is_none_or(|end| end > bytes.len())
        {
            return Err(malformed());
        }
        previous = Some(tag);
    }
    Ok(())
}

impl FontPool {
    pub(crate) fn add_base64(&mut self, encoded: &str) -> Result<String, String> {
        let bytes = decode(encoded)?;
        let asset = fingerprint(&bytes);
        if !self.0.contains_key(&asset) {
            self.0.insert(asset.clone(), EmbeddedFont::new(bytes)?);
        }
        Ok(asset)
    }

    pub(crate) fn shared_bytes(&self, id: &str) -> Result<Arc<Vec<u8>>, String> {
        self.get(id).map(|font| Arc::clone(&font.bytes))
    }

    pub(crate) fn require_font(&self, id: &str) -> Result<(), String> {
        self.get(id).map(|_| ())
    }

    pub(crate) fn retain_required<'a>(
        &mut self,
        source: &Self,
        ids: impl Iterator<Item = &'a str>,
    ) -> Result<(), String> {
        for id in ids {
            if !self.0.contains_key(id) {
                self.0.insert(id.to_owned(), source.get(id)?.clone());
            }
        }
        if !self.within_limits() {
            return Err("embedded story fonts exceed the project limit".into());
        }
        Ok(())
    }

    pub(crate) fn from_records(records: Vec<FontRecord>) -> Result<Self, String> {
        if records.len() > FONT_MAX_PROJECT_FACES {
            return Err("embedded font count exceeds the project limit".into());
        }
        let mut pool = Self::default();
        let mut total = 0;
        for FontRecord { asset, font } in records {
            let bytes = decode(&font)?;
            total += bytes.len();
            if total > FONT_MAX_PROJECT_BYTES
                || asset != fingerprint(&bytes)
                || pool.0.contains_key(&asset)
            {
                return Err("invalid, duplicate or excessive embedded font asset".into());
            }
            pool.0.insert(asset, EmbeddedFont::new(bytes)?);
        }
        Ok(pool)
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&str, &EmbeddedFont)> {
        self.0.iter().map(|(digest, font)| (digest.as_str(), font))
    }

    pub(super) fn get(&self, asset: &str) -> Result<&EmbeddedFont, String> {
        self.0
            .get(asset)
            .ok_or_else(|| format!("unknown embedded font {asset:?}"))
    }

    pub(crate) fn referenced_by(
        &self,
        layers: &[Layer],
        collections: &[super::FontCollection],
        captions: Option<&crate::timeline::captions::CaptionTracks>,
    ) -> Result<Self, String> {
        super::collections::validate(collections)?;
        let mut pool = Self::default();
        for typography in layers.iter().filter_map(|layer| layer.typography.as_ref()) {
            let font = self.get(&typography.font)?;
            if typography.family != font.family || typography.style != font.style {
                return Err("typography metadata does not match its embedded font".into());
            }
            if !pool.0.contains_key(&typography.font) {
                pool.0.insert(typography.font.clone(), font.clone());
            }
        }
        for asset in collections.iter().flat_map(|collection| &collection.fonts) {
            if !pool.0.contains_key(asset) {
                pool.0.insert(asset.clone(), self.get(asset)?.clone());
            }
        }
        for asset in captions.into_iter().flat_map(|tracks| tracks.font_ids()) {
            if !pool.0.contains_key(asset) {
                pool.0.insert(asset.to_owned(), self.get(asset)?.clone());
            }
        }
        if !pool.within_limits() {
            return Err("embedded fonts exceed the project limit".into());
        }
        Ok(pool)
    }

    pub(crate) fn merge(&mut self, other: &Self) {
        for (asset, font) in &other.0 {
            self.0.entry(asset.clone()).or_insert_with(|| font.clone());
        }
    }

    pub(crate) fn within_limits(&self) -> bool {
        self.0.len() <= FONT_MAX_PROJECT_FACES
            && self.0.values().map(|font| font.bytes.len()).sum::<usize>() <= FONT_MAX_PROJECT_BYTES
    }

    pub(crate) fn publication_package_fonts(&self) -> Vec<serde_json::Value> {
        self.0
            .iter()
            .map(|(asset, font)| {
                let editable_embedding = open_face(&font.bytes).is_ok_and(|face| {
                    face.table_data(Tag::new(b"OS/2")).is_some() && check_editable(&face).is_ok()
                });
                serde_json::json!({"sha256":asset,"family":font.family,"style":font.style,
                "bytes":font.bytes.len(),"editable_embedding":editable_embedding})
            })
            .collect()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn field_bytes(&self) -> usize {
        if self.is_empty() {
            return 0;
        }
        b",\"font_assets\":[]".len() + self.0.len() - 1
            + self
                .0
                .iter()
                .map(|(asset, font)| {
                    b"{\"asset\":\"\",\"font\":\"\"}".len()
                        + asset.len()
                        + base64::encoded_len(font.bytes.len(), true).expect("bounded font size")
                })
                .sum::<usize>()
    }
}

struct EncodedFont<'a>(&'a [u8]);

impl Serialize for EncodedFont<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&Base64Display::new(self.0, &STANDARD))
    }
}

impl Serialize for FontPool {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Record<'a> {
            asset: &'a str,
            font: EncodedFont<'a>,
        }
        let mut records = serializer.serialize_seq(Some(self.0.len()))?;
        for (asset, font) in &self.0 {
            records.serialize_element(&Record {
                asset,
                font: EncodedFont(&font.bytes),
            })?;
        }
        records.end()
    }
}
