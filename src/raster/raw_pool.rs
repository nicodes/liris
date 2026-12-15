use std::{collections::BTreeMap, sync::Arc};

use base64::{Engine, display::Base64Display, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize, Serializer, de, ser::SerializeSeq};

use super::{PHOTO_IMPORT_MAX_BATCH_BYTES, PHOTO_MAX_PHOTOS, digest, dng, valid_digest};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawRecord {
    asset: String,
    dng: Option<String>,
    depth: Option<String>,
}

#[derive(Clone)]
struct RawImage {
    bytes: Arc<Vec<u8>>,
    dimensions: (u32, u32),
    depth: bool,
}

#[derive(Clone, Default)]
pub(crate) struct RawPool(BTreeMap<String, RawImage>);

impl std::fmt::Debug for RawPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RawPool")
            .field("assets", &self.0.len())
            .finish()
    }
}

pub(crate) fn deserialize_raw_records<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<RawRecord>, D::Error> {
    struct Records;
    impl<'de> de::Visitor<'de> for Records {
        type Value = Vec<RawRecord>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "at most {PHOTO_MAX_PHOTOS} DNG source records")
        }

        fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut records = Vec::new();
            while records.len() < PHOTO_MAX_PHOTOS {
                match seq.next_element()? {
                    Some(record) => records.push(record),
                    None => return Ok(records),
                }
            }
            if seq.next_element::<de::IgnoredAny>()?.is_some() {
                return Err(de::Error::custom(
                    "DNG source record count exceeds its limit",
                ));
            }
            Ok(records)
        }
    }
    deserializer.deserialize_seq(Records)
}

impl RawPool {
    pub(crate) fn from_records(records: Vec<RawRecord>) -> Result<Self, String> {
        let mut result = Self::default();
        let mut total = 0;
        for RawRecord { asset, dng, depth } in records {
            let (encoded, is_depth) = match (dng, depth) {
                (Some(encoded), None) => (encoded, false),
                (None, Some(encoded)) => (encoded, true),
                _ => return Err("raw asset must have exactly one DNG or high-depth payload".into()),
            };
            let max =
                base64::encoded_len(PHOTO_IMPORT_MAX_BATCH_BYTES, true).expect("bounded DNG size");
            if encoded.len() > max || !valid_digest(&asset) || result.0.contains_key(&asset) {
                return Err("invalid, duplicate or oversized DNG source record".into());
            }
            let bytes = STANDARD
                .decode(encoded)
                .map_err(|error| format!("invalid base64 DNG source: {error}"))?;
            total += bytes.len();
            if bytes.len() > PHOTO_IMPORT_MAX_BATCH_BYTES
                || total > crate::MAX_FILE_BYTES as usize
                || digest(&bytes) != asset
            {
                return Err("DNG source digest or size is invalid".into());
            }
            let dimensions = if is_depth {
                super::depth::inspect_native(&bytes)?
            } else {
                dng::inspect(&bytes)?
            };
            result.insert_image(asset, bytes, dimensions, is_depth);
        }
        Ok(result)
    }

    pub(super) fn insert(&mut self, asset: String, bytes: Vec<u8>, dimensions: (u32, u32)) {
        self.insert_image(asset, bytes, dimensions, false);
    }

    pub(super) fn insert_depth(&mut self, asset: String, bytes: Vec<u8>, dimensions: (u32, u32)) {
        self.insert_image(asset, bytes, dimensions, true);
    }

    fn insert_image(&mut self, asset: String, bytes: Vec<u8>, dimensions: (u32, u32), depth: bool) {
        self.0.entry(asset).or_insert_with(|| RawImage {
            bytes: Arc::new(bytes),
            dimensions,
            depth,
        });
    }

    pub(super) fn bytes(&self, id: &str) -> Result<&[u8], String> {
        self.0
            .get(id)
            .filter(|image| !image.depth)
            .map(|image| image.bytes.as_slice())
            .ok_or_else(|| format!("missing DNG source {id:?}"))
    }

    pub(super) fn depth_bytes(&self, id: &str) -> Result<&[u8], String> {
        self.0
            .get(id)
            .filter(|image| image.depth)
            .map(|image| image.bytes.as_slice())
            .ok_or_else(|| format!("missing high-depth Photo source {id:?}"))
    }

    pub(crate) fn referenced_by(
        &self,
        photos: &super::PhotoLibrary,
        depth: Option<&str>,
    ) -> Result<Self, String> {
        let mut result = Self::default();
        for (asset, width, height) in photos.raw_assets() {
            let image = self
                .0
                .get(asset)
                .filter(|image| !image.depth)
                .ok_or_else(|| format!("missing DNG source {asset:?}"))?;
            if (width, height) != image.dimensions {
                return Err(format!(
                    "DNG dimensions do not match photo source {asset:?}"
                ));
            }
            result
                .0
                .entry(asset.to_owned())
                .or_insert_with(|| image.clone());
        }
        if let Some(asset) = depth {
            let image = self
                .0
                .get(asset)
                .filter(|image| image.depth)
                .ok_or("missing high-depth Photo source")?;
            result.0.insert(asset.to_owned(), image.clone());
        }
        if !result.within_limits() {
            return Err(
                "embedded RAW and high-depth sources exceed the project asset limit".into(),
            );
        }
        Ok(result)
    }

    pub(crate) fn merge(&mut self, other: &Self) {
        for (asset, image) in &other.0 {
            self.0.entry(asset.clone()).or_insert_with(|| image.clone());
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn within_limits(&self) -> bool {
        self.0.len() <= PHOTO_MAX_PHOTOS
            && self
                .0
                .values()
                .map(|image| image.bytes.len())
                .sum::<usize>()
                <= crate::MAX_FILE_BYTES as usize
    }

    pub(crate) fn field_bytes(&self) -> usize {
        if self.is_empty() {
            return 0;
        }
        b",\"raw_assets\":[]".len() + self.0.len() - 1
            + self
                .0
                .iter()
                .map(|(asset, image)| {
                    (if image.depth {
                        b"{\"asset\":\"\",\"depth\":\"\"}".len()
                    } else {
                        b"{\"asset\":\"\",\"dng\":\"\"}".len()
                    }) + asset.len()
                        + base64::encoded_len(image.bytes.len(), true).expect("bounded DNG size")
                })
                .sum::<usize>()
    }
}

struct EncodedRaw<'a>(&'a [u8]);

impl Serialize for EncodedRaw<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&Base64Display::new(self.0, &STANDARD))
    }
}

impl Serialize for RawPool {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Record<'a> {
            asset: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            dng: Option<EncodedRaw<'a>>,
            #[serde(skip_serializing_if = "Option::is_none")]
            depth: Option<EncodedRaw<'a>>,
        }
        let mut records = serializer.serialize_seq(Some(self.0.len()))?;
        for (asset, image) in &self.0 {
            records.serialize_element(&Record {
                asset,
                dng: (!image.depth).then_some(EncodedRaw(&image.bytes)),
                depth: image.depth.then_some(EncodedRaw(&image.bytes)),
            })?;
        }
        records.end()
    }
}
