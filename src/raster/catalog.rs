use std::collections::HashSet;

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::{Value, json};

use crate::{Document, present, valid_layer_id};

use super::{
    MAX_RASTER_EDIT_PIXELS, Raster, digest, jpeg, normalized_png_checked, valid_digest,
    validate_dimensions,
};

mod collection_export;
pub use collection_export::{
    PHOTO_COLLECTION_MAX_BYTES, PHOTO_COLLECTION_MAX_EDGE, PHOTO_COLLECTION_MAX_OUTPUT_PIXELS,
    PHOTO_COLLECTION_MAX_PHOTOS, PHOTO_COLLECTION_MAX_SOURCE_PIXELS, PhotoCollectionReview,
    PhotoCollectionRow, PhotoCollectionSpec, PhotoCollectionStatus,
};
mod crop;
pub(crate) mod develop_variants;
pub use develop_variants::{PHOTO_MAX_DEVELOP_VARIANTS, PHOTO_MAX_LIBRARY_DEVELOP_VARIANTS};
mod development;
mod export_presets;
mod fields;
pub(crate) use export_presets::Edit as PhotoExportPresetEdit;
pub use export_presets::{PHOTO_EXPORT_MAX_PRESETS, PhotoExportDefaults};
pub use fields::{
    PHOTO_FIELD_CAPTION_LIMIT, PHOTO_FIELD_KEYWORD_LIMIT, PHOTO_FIELD_TEXT_LIMIT,
    PHOTO_FIELDS_MAX_KEYWORDS, PHOTO_FIELDS_MAX_TARGETS, PhotoCatalogFieldEdit,
};
pub(crate) mod import_choices;
mod local_masks;
mod mask_effects;
pub(crate) use mask_effects::Edit as PhotoMaskEffectEdit;
pub use mask_effects::{
    PHOTO_MASK_EFFECT_MAX_PRESETS, PHOTO_MASK_EFFECT_MAX_TARGETS, PhotoMaskEffectApply,
};

mod optics;
mod print_layout;
mod smart_album;
mod stacks;
mod trash;
pub use stacks::{PHOTO_MAX_STACKS, PHOTO_STACK_MAX_MEMBERS, PhotoStackEdit};
pub use trash::{PHOTO_MAX_TRASH, PhotoTrashEdit};
mod sync;
pub use smart_album::{
    PHOTO_MAX_SMART_ALBUMS, PHOTO_SMART_MAX_DEPTH, PHOTO_SMART_MAX_NODES, PHOTO_SMART_MAX_TEXT,
    PhotoSmartAlbumEdit,
};
mod tone_curve;
mod xmp;
use super::dng;
use crop::Crop;
pub use crop::PhotoCatalogCropEdit;
use development::Development;
pub use development::{PhotoDevelopmentEdit, PhotoExportFormat};
pub(crate) use local_masks::LocalExposure;
pub use local_masks::{
    PHOTO_MAX_LOCAL_COMPONENTS, PHOTO_MAX_LOCAL_MASKS, PHOTO_MAX_MASK_COMPONENTS,
    PHOTO_MAX_MASK_WORK, PhotoLocalMask,
};
use local_masks::{deserialize_masks, validate_masks};
use optics::Optics;
pub use optics::PhotoOpticsEdit;
pub use print_layout::{
    PHOTO_PRINT_MAX_CELLS, PHOTO_PRINT_MAX_PAGES, PHOTO_PRINT_MAX_TEMPLATES,
    PHOTO_PRINT_TEMPLATE_MAX_BYTES, PhotoPrintCell, PhotoPrintEdit, PhotoPrintFit,
    PhotoPrintLayout, PhotoPrintMargins, PhotoPrintPaper, PhotoPrintRect, PhotoPrintSettings,
    PhotoPrintStack, PhotoPrintTemplate,
};
pub use sync::{PHOTO_SYNC_MAX_TARGETS, PhotoCatalogSync};
pub(crate) use tone_curve::ToneLut;
pub use tone_curve::{PHOTO_MAX_TONE_POINTS, PhotoToneCurve};
pub use xmp::{PHOTO_XMP_MAX_BYTES, PHOTO_XMP_MAX_TARGETS, PhotoXmpEdit, PhotoXmpScope};

pub const PHOTO_MAX_PHOTOS: usize = 128;
pub const PHOTO_MAX_ALBUMS: usize = 64;
pub const PHOTO_MAX_FILTERS: usize = 64;
pub const PHOTO_MAX_NAME_CHARS: usize = 160;
pub const PHOTO_IMPORT_MAX_BATCH_BYTES: usize = 16 * 1024 * 1024;

const MAX_SEARCH_CHARS: usize = 512;

#[derive(Default)]
pub(crate) struct PhotoImportWork {
    source_bytes: usize,
    jpeg_scan_pixels: u64,
    pub(crate) mask_work: u64,
    xmp_packets: usize,
    xmp_bytes: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Flag {
    #[default]
    None,
    Pick,
    Reject,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Label {
    #[default]
    None,
    Red,
    Yellow,
    Green,
    Blue,
    Purple,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum RatingOp {
    #[default]
    AtLeast,
    Exactly,
    AtMost,
}

/// A strict conjunction of photo library predicates.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoQuery {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    search: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    album: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    rating: Option<u8>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    rating_op: Option<RatingOp>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    flag: Option<Flag>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    label: Option<Label>,
}

impl PhotoQuery {
    fn is_empty(&self) -> bool {
        self.search.is_none()
            && self.album.is_none()
            && self.rating.is_none()
            && self.rating_op.is_none()
            && self.flag.is_none()
            && self.label.is_none()
    }

    fn validate(&self) -> Result<(), String> {
        if let Some(search) = &self.search
            && (search.len() > MAX_SEARCH_CHARS * 4
                || search.chars().count() > MAX_SEARCH_CHARS
                || search.chars().any(char::is_control))
        {
            return Err(format!(
                "photo search must contain at most {MAX_SEARCH_CHARS} characters without controls"
            ));
        }
        if let Some(rating) = self.rating {
            check_rating(rating)?;
        }
        Ok(())
    }

    fn matches_metadata(&self, photo: &Photo) -> bool {
        self.flag.is_none_or(|flag| photo.flag == flag)
            && self.label.is_none_or(|label| photo.label == label)
            && match self.rating {
                None | Some(0) => true,
                Some(rating) => match self.rating_op.unwrap_or_default() {
                    RatingOp::AtLeast => photo.rating >= rating,
                    RatingOp::Exactly => photo.rating == rating,
                    RatingOp::AtMost => photo.rating <= rating,
                },
            }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Photo {
    pub(crate) id: String,
    pub(crate) name: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    copy_of: Option<String>,
    pub(crate) asset: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    source_asset: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    raw_asset: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    development: Option<Development>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    master_curve: Option<PhotoToneCurve>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    optics: Option<Optics>,
    #[serde(
        default,
        deserialize_with = "deserialize_masks",
        skip_serializing_if = "Vec::is_empty"
    )]
    local_masks: Vec<PhotoLocalMask>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    crop: Option<Crop>,
    #[serde(
        default,
        deserialize_with = "develop_variants::deserialize",
        skip_serializing_if = "Vec::is_empty"
    )]
    develop_variants: Vec<develop_variants::Variant>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    #[serde(default, skip_serializing_if = "fields::Editorial::is_empty")]
    editorial: fields::Editorial,
    rating: u8,
    flag: Flag,
    label: Label,
}

impl Photo {
    fn source_size(&self) -> [u32; 2] {
        self.crop
            .map_or([self.width, self.height], |crop| crop.source_size)
    }

    fn render_cost(&self, optics: Optics, crop: Option<Crop>) -> u64 {
        let [width, height] = self.source_size();
        u64::from(width) * u64::from(height) * (1 + optics.passes()) + crop.map_or(0, Crop::pixels)
    }

    fn source_digest(&self) -> &str {
        self.source_asset.as_deref().unwrap_or(&self.asset)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Album {
    id: String,
    name: String,
    #[serde(deserialize_with = "members")]
    photos: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SavedFilter {
    id: String,
    name: String,
    query: PhotoQuery,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PhotoLibrary {
    #[serde(deserialize_with = "photos")]
    photos: Vec<Photo>,
    #[serde(deserialize_with = "albums")]
    albums: Vec<Album>,
    #[serde(deserialize_with = "filters")]
    filters: Vec<SavedFilter>,
    #[serde(
        default,
        deserialize_with = "smart_album::deserialize",
        skip_serializing_if = "Vec::is_empty"
    )]
    smart_albums: Vec<smart_album::SmartAlbum>,
    #[serde(
        default,
        deserialize_with = "stacks::deserialize",
        skip_serializing_if = "Vec::is_empty"
    )]
    stacks: Vec<stacks::Stack>,
    #[serde(
        default,
        deserialize_with = "trash::deserialize",
        skip_serializing_if = "Vec::is_empty"
    )]
    trash: Vec<trash::TrashEntry>,
    #[serde(default, skip_serializing_if = "print_layout::PhotoPrints::is_empty")]
    print: print_layout::PhotoPrints,
    #[serde(
        default,
        deserialize_with = "mask_effects::deserialize",
        skip_serializing_if = "Vec::is_empty"
    )]
    mask_effects: Vec<mask_effects::Effect>,
    #[serde(
        default,
        deserialize_with = "export_presets::deserialize",
        skip_serializing_if = "Vec::is_empty"
    )]
    export_presets: Vec<export_presets::Preset>,
}

fn photos<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Photo>, D::Error> {
    bounded_list::<D, Photo, PHOTO_MAX_PHOTOS>(d)
}

fn albums<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Album>, D::Error> {
    bounded_list::<D, Album, PHOTO_MAX_ALBUMS>(d)
}

fn filters<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<SavedFilter>, D::Error> {
    bounded_list::<D, SavedFilter, PHOTO_MAX_FILTERS>(d)
}

fn members<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    bounded_list::<D, String, PHOTO_MAX_PHOTOS>(d)
}

fn bounded_list<'de, D: Deserializer<'de>, T: Deserialize<'de>, const MAX: usize>(
    d: D,
) -> Result<Vec<T>, D::Error> {
    struct Bounded<T, const MAX: usize>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>, const MAX: usize> de::Visitor<'de> for Bounded<T, MAX> {
        type Value = Vec<T>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "a photo library list with at most {MAX} entries")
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
                return Err(de::Error::custom("photo library list exceeds its limit"));
            }
            Ok(list)
        }
    }
    d.deserialize_seq(Bounded::<T, MAX>(std::marker::PhantomData))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddPhoto {
    id: String,
    name: String,
    image_data: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetPhoto {
    id: String,
    #[serde(default, deserialize_with = "present")]
    name: Option<String>,
    #[serde(default, deserialize_with = "present")]
    rating: Option<u8>,
    #[serde(default, deserialize_with = "present")]
    flag: Option<Flag>,
    #[serde(default, deserialize_with = "present")]
    label: Option<Label>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlacePhoto {
    id: String,
    layer: String,
    #[serde(default)]
    x: f64,
    #[serde(default)]
    y: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SavePhotoFilter {
    id: String,
    name: String,
    query: PhotoQuery,
}

fn check_id(id: &str) -> Result<(), String> {
    if id.len() > 255 || !valid_layer_id(id) {
        return Err(format!("invalid photo library ID {id:?}"));
    }
    Ok(())
}

fn check_name(name: &str, photo: bool) -> Result<(), String> {
    if name.trim().is_empty()
        || name.len() > PHOTO_MAX_NAME_CHARS * 4
        || name.chars().count() > PHOTO_MAX_NAME_CHARS
        || name
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}'))
    {
        return Err(format!(
            "photo library display names must contain 1 to {PHOTO_MAX_NAME_CHARS} printable characters"
        ));
    }
    if photo && name.contains(['/', '\\']) {
        return Err("photo display name cannot contain a path separator".into());
    }
    Ok(())
}

fn check_rating(rating: u8) -> Result<(), String> {
    if rating > 5 {
        return Err("photo rating must be between 0 and 5".into());
    }
    Ok(())
}

fn check_new<T>(
    list: &[T],
    kind: &str,
    id: &str,
    name: &str,
    limit: usize,
    identify: impl Fn(&T) -> &str,
) -> Result<(), String> {
    check_id(id)?;
    check_name(name, kind == "photo")?;
    if list.len() >= limit {
        return Err(format!("photo library exceeds the {limit} {kind} limit"));
    }
    if list.iter().any(|record| identify(record) == id) {
        return Err(format!("duplicate {kind} ID {id:?}"));
    }
    Ok(())
}

fn check_records<'a>(
    records: impl Iterator<Item = (&'a str, &'a str)>,
    kind: &str,
) -> Result<HashSet<&'a str>, String> {
    let mut ids = HashSet::new();
    for (id, name) in records {
        check_id(id)?;
        check_name(name, kind == "photo")?;
        if !ids.insert(id) {
            return Err(format!("duplicate {kind} ID {id:?}"));
        }
    }
    Ok(ids)
}

impl PhotoLibrary {
    pub(crate) fn is_empty(&self) -> bool {
        self.photos.is_empty()
            && self.albums.is_empty()
            && self.filters.is_empty()
            && self.smart_albums.is_empty()
            && self.stacks.is_empty()
            && self.trash.is_empty()
            && self.print.is_empty()
            && self.mask_effects.is_empty()
            && self.export_presets.is_empty()
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        let photo_ids = check_records(
            self.photos.iter().map(|p| (p.id.as_str(), p.name.as_str())),
            "photo",
        )?;
        let album_ids = check_records(
            self.albums.iter().map(|a| (a.id.as_str(), a.name.as_str())),
            "album",
        )?;
        self.validate_smart_albums(&album_ids)?;
        self.validate_stacks(&photo_ids)?;
        self.validate_trash(&photo_ids)?;
        mask_effects::validate(&self.mask_effects)?;
        export_presets::validate(&self.export_presets)?;
        check_records(
            self.filters
                .iter()
                .map(|f| (f.id.as_str(), f.name.as_str())),
            "filter",
        )?;
        if self
            .retained_photos()
            .map(|photo| photo.develop_variants.len())
            .sum::<usize>()
            > PHOTO_MAX_LIBRARY_DEVELOP_VARIANTS
        {
            return Err(format!(
                "A library can retain at most {PHOTO_MAX_LIBRARY_DEVELOP_VARIANTS} develop variants"
            ));
        }
        for photo in self.retained_photos() {
            develop_variants::validate(photo)?;
            if let Some(id) = &photo.copy_of {
                let origin = &self.photos[self.photo_index(id)?];
                if origin.copy_of.is_some()
                    || origin.source_digest() != photo.source_digest()
                    || origin.raw_asset != photo.raw_asset
                    || origin.source_size() != photo.source_size()
                {
                    return Err(format!("invalid origin for virtual copy {:?}", photo.id));
                }
            }
            validate_dimensions(photo.width, photo.height)?;
            if let Some(crop) = photo.crop {
                crop.validate()?;
                if crop.result_size() != [photo.width, photo.height] || photo.source_asset.is_none()
                {
                    return Err(
                        "Catalog crop dimensions or retained source are inconsistent".into(),
                    );
                }
            }
            check_rating(photo.rating)?;
            photo.editorial.validate()?;
            if !valid_digest(&photo.asset) {
                return Err("invalid photo asset digest".into());
            }
            if photo
                .raw_asset
                .as_deref()
                .is_some_and(|raw| !valid_digest(raw))
                || photo.source_asset.as_deref().is_some_and(|source| {
                    !valid_digest(source)
                        || source == photo.asset
                        || (photo.development.is_none()
                            && photo.master_curve.is_none()
                            && photo.optics.is_none()
                            && photo.local_masks.is_empty()
                            && photo.crop.is_none())
                })
            {
                return Err("invalid retained photo source metadata".into());
            }
            validate_masks(&photo.local_masks)?;
            if let Some(optics) = photo.optics {
                optics.validate()?;
                if optics == Optics::default() {
                    return Err("Neutral catalog optics must be omitted".into());
                }
            }
            if photo
                .master_curve
                .as_ref()
                .is_some_and(PhotoToneCurve::is_empty)
            {
                return Err("A neutral master tone curve must be omitted".into());
            }
            if let Some(development) = photo.development {
                development.validate()?;
                if development == Development::NEUTRAL {
                    return Err("neutral photo development must be omitted".into());
                }
            }
        }
        for album in &self.albums {
            let mut unique = HashSet::new();
            if album
                .photos
                .iter()
                .any(|id| !photo_ids.contains(id.as_str()) || !unique.insert(id))
            {
                return Err(format!(
                    "album {:?} has a missing or duplicate photo",
                    album.id
                ));
            }
        }
        for filter in &self.filters {
            filter.query.validate()?;
            if let Some(album) = &filter.query.album
                && !self.has_album(album)
            {
                return Err(format!(
                    "saved filter {:?} references missing album {album:?}",
                    filter.id
                ));
            }
        }
        self.print.validate(&photo_ids)?;
        Ok(())
    }

    pub(super) fn assets(&self) -> impl Iterator<Item = (&str, u32, u32)> {
        self.retained_photos().flat_map(|photo| {
            let [width, height] = photo.source_size();
            std::iter::once((photo.asset.as_str(), photo.width, photo.height)).chain(
                photo
                    .source_asset
                    .as_deref()
                    .map(|asset| (asset, width, height)),
            )
        })
    }

    pub(super) fn raw_assets(&self) -> impl Iterator<Item = (&str, u32, u32)> {
        self.retained_photos().filter_map(|photo| {
            let [width, height] = photo.source_size();
            Some((photo.raw_asset.as_deref()?, width, height))
        })
    }

    fn photo_index(&self, id: &str) -> Result<usize, String> {
        self.photos
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| format!("unknown photo {id:?}"))
    }

    fn album_index(&self, id: &str) -> Result<usize, String> {
        self.albums
            .iter()
            .position(|a| a.id == id)
            .ok_or_else(|| format!("unknown photo album {id:?}"))
    }
}

impl PhotoImportWork {
    fn decode(&mut self, image_data: &str) -> Result<Vec<u8>, String> {
        if image_data.len()
            > base64::encoded_len(PHOTO_IMPORT_MAX_BATCH_BYTES, true).expect("bounded photo input")
            || !image_data.len().is_multiple_of(4)
        {
            return Err("photo data must be padded base64 within the import byte limit".into());
        }
        let padding = image_data
            .bytes()
            .rev()
            .take(2)
            .take_while(|&b| b == b'=')
            .count();
        let bytes = (image_data.len() / 4 * 3)
            .checked_sub(padding)
            .ok_or("invalid photo input length")?;
        let total = self.source_bytes + bytes;
        if total > PHOTO_IMPORT_MAX_BATCH_BYTES {
            return Err("photo import batch exceeds 16 MiB of input images".into());
        }
        let data = STANDARD
            .decode(image_data)
            .map_err(|error| format!("invalid base64 photo input: {error}"))?;
        self.source_bytes = total;
        Ok(data)
    }
}

impl Document {
    /// Queries the current photo library with an ad hoc or saved predicate.
    pub fn photos(&self, query: &PhotoQuery, filter: Option<&str>) -> Result<Value, String> {
        let photos = self.selected_photos(query, filter)?;
        let library = &self.photo_library;
        let mut result = json!({"photos":photos,"albums":library.albums,"filters":library.filters});
        if !library.smart_albums.is_empty() {
            result["smart_albums"] = json!(library.smart_albums);
        }
        if !library.stacks.is_empty() {
            result["stacks"] = json!(library.stacks);
        }
        Ok(result)
    }

    pub(crate) fn photos_for_slides(
        &self,
        album: Option<&str>,
        filter: Option<&str>,
    ) -> Result<Vec<&Photo>, String> {
        self.selected_photos(
            &PhotoQuery {
                album: album.map(str::to_owned),
                ..PhotoQuery::default()
            },
            filter,
        )
    }

    pub(crate) fn photos_for_contact_sheet(
        &self,
        album: Option<&str>,
        filter: Option<&str>,
        ids: Option<&[String]>,
    ) -> Result<Vec<&Photo>, String> {
        if usize::from(album.is_some()) + usize::from(filter.is_some()) + usize::from(ids.is_some())
            > 1
        {
            return Err(
                "Choose one contact sheet source: an album, saved filter or list of photos".into(),
            );
        }
        let Some(ids) = ids else {
            return self.photos_for_slides(album, filter);
        };
        if ids.len() > PHOTO_MAX_PHOTOS {
            return Err(format!(
                "A contact sheet supports up to {PHOTO_MAX_PHOTOS} photos"
            ));
        }
        ids.iter()
            .map(|id| {
                let index = self.photo_library.photo_index(id)?;
                Ok(&self.photo_library.photos[index])
            })
            .collect()
    }

    fn selected_photos(
        &self,
        query: &PhotoQuery,
        filter: Option<&str>,
    ) -> Result<Vec<&Photo>, String> {
        let library = &self.photo_library;
        let query = if let Some(id) = filter {
            if !query.is_empty() {
                return Err("select a saved photo filter or an ad hoc query".into());
            }
            &library
                .filters
                .iter()
                .find(|filter| filter.id == id)
                .ok_or_else(|| format!("unknown saved photo filter {id:?}"))?
                .query
        } else {
            query
        };
        query.validate()?;
        let members = query
            .album
            .as_ref()
            .map(|id| library.selected_album_members(id))
            .transpose()?;
        let search = query.search.as_ref().map(|search| search.to_lowercase());
        Ok(library
            .photos
            .iter()
            .filter(|photo| {
                query.matches_metadata(photo)
                    && members
                        .as_ref()
                        .is_none_or(|ids| ids.contains(photo.id.as_str()))
                    && search
                        .as_ref()
                        .is_none_or(|search| photo.name.to_lowercase().contains(search))
            })
            .collect())
    }

    pub(crate) fn add_photo(
        &mut self,
        args: AddPhoto,
        work: &mut PhotoImportWork,
        processed_pixels: &mut u64,
    ) -> Result<(), String> {
        self.photo_library.check_trashed_id(&args.id)?;
        check_new(
            &self.photo_library.photos,
            "photo",
            &args.id,
            &args.name,
            PHOTO_MAX_PHOTOS,
            |photo| &photo.id,
        )?;
        let photo = self.prepare_photo(args, work, processed_pixels)?;
        self.photo_library.photos.push(photo);
        Ok(())
    }

    fn prepare_photo(
        &mut self,
        args: AddPhoto,
        work: &mut PhotoImportWork,
        processed_pixels: &mut u64,
    ) -> Result<Photo, String> {
        let bytes = work.decode(&args.image_data)?;
        let mut account = |width, height| {
            let total = processed_pixels.saturating_add(u64::from(width) * u64::from(height));
            if total > MAX_RASTER_EDIT_PIXELS {
                return Err(format!(
                    "photo import exceeds the {MAX_RASTER_EDIT_PIXELS} pixel batch limit"
                ));
            }
            *processed_pixels = total;
            Ok(())
        };
        let mut raw_asset = None;
        let image = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            normalized_png_checked(&bytes, account)?
        } else if bytes.starts_with(b"\xff\xd8") {
            jpeg::normalized_jpeg_checked(&bytes, |width, height, scan_pixels| {
                let total = work.jpeg_scan_pixels + scan_pixels;
                if total > jpeg::MAX_SCAN_PIXELS {
                    return Err("photo import batch exceeds the JPEG scan work limit".into());
                }
                work.jpeg_scan_pixels = total;
                account(width, height)
            })?
        } else if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
            let (width, height) = dng::inspect(&bytes)?;
            account(width, height)?;
            let controls = Development::NEUTRAL;
            let rgba = dng::develop(
                &bytes,
                controls.exposure,
                controls.temperature,
                controls.tint,
            )?;
            let image = super::encode_image(width, height, rgba)?;
            let raw = digest(&bytes);
            self.raw_assets.insert(raw.clone(), bytes, (width, height));
            raw_asset = Some(raw);
            image
        } else {
            return Err(
                "photo library imports require PNG, JPEG or supported DNG image bytes".into(),
            );
        };
        let asset = digest(&image.png);
        let photo = Photo {
            id: args.id,
            name: args.name,
            copy_of: None,
            asset: asset.clone(),
            source_asset: None,
            raw_asset,
            development: None,
            local_masks: Vec::new(),
            master_curve: None,
            optics: None,
            crop: None,
            develop_variants: Vec::new(),
            width: image.width,
            height: image.height,
            editorial: fields::Editorial::default(),
            rating: 0,
            flag: Flag::None,
            label: Label::None,
        };
        self.assets.insert(asset, image);
        Ok(photo)
    }

    pub(crate) fn create_virtual_copy(
        &mut self,
        source: &str,
        id: String,
        name: String,
    ) -> Result<(), String> {
        let library = &mut self.photo_library;
        library.check_trashed_id(&id)?;
        check_new(
            &library.photos,
            "photo",
            &id,
            &name,
            PHOTO_MAX_PHOTOS,
            |photo| &photo.id,
        )?;
        let mut copy = library.photos[library.photo_index(source)?].clone();
        if copy.copy_of.is_none() {
            copy.copy_of = Some(copy.id);
        }
        copy.id = id;
        copy.name = name;
        copy.develop_variants.clear();
        library.photos.push(copy);
        Ok(())
    }

    pub(crate) fn detach_virtual_copy(&mut self, id: &str) -> Result<(), String> {
        let library = &mut self.photo_library;
        let index = library.photo_index(id)?;
        if library.photos[index].copy_of.take().is_none() {
            return Err(format!("photo {id:?} is not a virtual copy"));
        }
        Ok(())
    }

    pub(crate) fn set_photo(&mut self, args: SetPhoto) -> Result<(), String> {
        let library = &mut self.photo_library;
        let index = library.photo_index(&args.id)?;
        if args.name.is_none()
            && args.rating.is_none()
            && args.flag.is_none()
            && args.label.is_none()
        {
            return Err("set_photo requires a name, rating, flag or label".into());
        }
        if let Some(name) = &args.name {
            check_name(name, true)?;
        }
        if let Some(rating) = args.rating {
            check_rating(rating)?;
        }
        let photo = &mut library.photos[index];
        if let Some(name) = args.name {
            photo.name = name;
        }
        if let Some(rating) = args.rating {
            photo.rating = rating;
        }
        if let Some(flag) = args.flag {
            photo.flag = flag;
        }
        if let Some(label) = args.label {
            photo.label = label;
        }
        Ok(())
    }

    pub(crate) fn remove_photo(&mut self, id: &str) -> Result<(), String> {
        let library = &mut self.photo_library;
        let index = library.photo_index(id)?;
        if library
            .photos
            .iter()
            .any(|photo| photo.copy_of.as_deref() == Some(id))
        {
            return Err(format!(
                "Photo {id:?} has virtual copies. Detach or remove its copies before removing the original."
            ));
        }
        if let Some(stack) = library.photo_stack_id(id) {
            return Err(format!(
                "Photo {id:?} belongs to stack {stack:?}. Update or unstack it before deleting the photo."
            ));
        }
        library.forget_photo_slot(index);
        library.photos.remove(index);
        library.print.unassign_photo(id);
        for album in 0..library.albums.len() {
            if let Some(position) = library.albums[album]
                .photos
                .iter()
                .position(|member| member == id)
            {
                let album_id = library.albums[album].id.clone();
                library.forget_album_slot(&album_id, position);
                library.albums[album].photos.remove(position);
            }
        }
        Ok(())
    }

    pub(crate) fn place_photo(&mut self, args: PlacePhoto) -> Result<(), String> {
        let photo = &self.photo_library.photos[self.photo_library.photo_index(&args.id)?];
        let raster = Raster {
            asset: photo.asset.clone(),
            width: photo.width,
            height: photo.height,
            original: None,
            mask: None,
            sequence: None,
            footage: None,
            sampled_frame: None,
            smart: None,
        };
        if !args.x.is_finite()
            || !args.y.is_finite()
            || args.x + f64::from(photo.width) <= args.x
            || args.y + f64::from(photo.height) <= args.y
        {
            return Err("photo placement origin exceeds the coordinate limits".into());
        }
        self.append(raster.into_layer(args.layer.clone(), args.x, args.y))?;
        self.selection = Some(args.layer);
        Ok(())
    }

    pub(crate) fn add_photo_album(&mut self, id: String, name: String) -> Result<(), String> {
        if self.photo_library.smart_album_index(&id).is_ok() {
            return Err(format!("Photo album {id:?} already exists."));
        }
        let albums = &mut self.photo_library.albums;
        check_new(albums, "album", &id, &name, PHOTO_MAX_ALBUMS, |album| {
            &album.id
        })?;
        albums.push(Album {
            id,
            name,
            photos: Vec::new(),
        });
        Ok(())
    }

    pub(crate) fn set_photo_album(&mut self, id: &str, name: String) -> Result<(), String> {
        check_name(&name, false)?;
        let index = self.photo_library.album_index(id)?;
        self.photo_library.albums[index].name = name;
        Ok(())
    }

    pub(crate) fn remove_photo_album(&mut self, id: &str) -> Result<(), String> {
        let library = &mut self.photo_library;
        let index = library.album_index(id)?;
        if let Some(filter) = library
            .filters
            .iter()
            .find(|filter| filter.query.album.as_deref() == Some(id))
        {
            return Err(format!(
                "album {id:?} is used by saved filter {:?}; remove the filter first",
                filter.id
            ));
        }
        library.forget_album(id);
        library.albums.remove(index);
        Ok(())
    }

    pub(crate) fn set_photo_membership(
        &mut self,
        album: &str,
        id: &str,
        include: bool,
    ) -> Result<(), String> {
        let library = &mut self.photo_library;
        library.photo_index(id)?;
        let album_index = library.album_index(album)?;
        let existing = library.albums[album_index]
            .photos
            .iter()
            .position(|member| member == id);
        match (include, existing) {
            (true, None) => library.albums[album_index].photos.push(id.to_owned()),
            (false, Some(index)) => {
                library.forget_album_slot(album, index);
                library.albums[album_index].photos.remove(index);
            }
            (true, Some(_)) => {
                return Err(format!("photo {id:?} already belongs to album {album:?}"));
            }
            (false, None) => return Err(format!("photo {id:?} is not in album {album:?}")),
        }
        Ok(())
    }

    pub(crate) fn save_photo_filter(&mut self, args: SavePhotoFilter) -> Result<(), String> {
        let library = &mut self.photo_library;
        check_new(
            &library.filters,
            "filter",
            &args.id,
            &args.name,
            PHOTO_MAX_FILTERS,
            |filter| &filter.id,
        )?;
        args.query.validate()?;
        if let Some(album) = &args.query.album
            && !library.has_album(album)
        {
            return Err(format!("unknown photo album {album:?}"));
        }
        library.filters.push(SavedFilter {
            id: args.id,
            name: args.name,
            query: args.query,
        });
        Ok(())
    }

    pub(crate) fn remove_photo_filter(&mut self, id: &str) -> Result<(), String> {
        let filters = &mut self.photo_library.filters;
        let index = filters
            .iter()
            .position(|filter| filter.id == id)
            .ok_or_else(|| format!("unknown saved photo filter {id:?}"))?;
        filters.remove(index);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EditBatch, ProjectEdit, ProjectFile, png_render::encode_png};

    fn png() -> Vec<u8> {
        encode_png(12, 7, [100, 55, 17, 255].repeat(84)).unwrap()
    }

    fn add(id: &str, name: &str, bytes: &[u8]) -> Value {
        json!({"op":"add_photo","id":id,"name":name,"image_data":STANDARD.encode(bytes)})
    }

    fn query(value: Value) -> PhotoQuery {
        serde_json::from_value(value).unwrap()
    }

    fn ids(view: &Value) -> Vec<&str> {
        view["photos"]
            .as_array()
            .unwrap()
            .iter()
            .map(|photo| photo["id"].as_str().unwrap())
            .collect()
    }

    #[test]
    fn virtual_copies_fork_saved_pixels_and_pin_the_original() {
        let mut doc = Document::new(20, 16).unwrap();
        doc.edit(&[
            add("original", "Field.png", &png()),
            json!({"op":"develop_photo","id":"original","exposure":0.5}),
            json!({"op":"set_photo","id":"original","rating":3,"flag":"pick"}),
            json!({"op":"create_virtual_copy","source":"original","id":"alternate","name":"Alt"}),
        ])
        .unwrap();
        let exported = |document: &Document, id| {
            document
                .export_photo(id, PhotoExportFormat::Png, None)
                .unwrap()
        };
        let saved = exported(&doc, "original");
        let view = doc.photos(&PhotoQuery::default(), None).unwrap();
        let first = &view["photos"][0];
        let second = &view["photos"][1];
        assert_eq!(second["copy_of"], "original");
        for field in ["asset", "source_asset", "development", "rating", "flag"] {
            assert_eq!(second[field], first[field], "{field}");
        }
        assert_eq!(exported(&doc, "alternate"), saved);

        doc.edit(&[
            json!({"op":"develop_photo","id":"alternate","exposure":1.25}),
            json!({"op":"create_virtual_copy","source":"alternate","id":"variant","name":"Copy of alt"}),
            json!({"op":"place_photo","id":"variant","layer":"placed"}),
        ]).unwrap();
        assert_eq!(exported(&doc, "original"), saved);
        let alternate = exported(&doc, "alternate");
        assert_ne!(alternate, saved);
        assert_eq!(exported(&doc, "variant"), alternate);
        assert_eq!(
            doc.inspect()["photo_library"]["photos"][2]["copy_of"],
            "original"
        );
        let unchanged = doc.inspect();
        assert!(
            doc.edit(&[
                json!({"op":"set_photo","id":"variant","rating":5}),
                json!({"op":"remove_photo","id":"original"}),
            ])
            .unwrap_err()
            .contains("Detach or remove")
        );
        assert_eq!(doc.inspect(), unchanged);

        let serialized = serde_json::to_value(&doc).unwrap();
        for bad_origin in ["missing", "alternate", "variant"] {
            let mut invalid = serialized.clone();
            invalid["photo_library"]["photos"][2]["copy_of"] = json!(bad_origin);
            assert!(serde_json::from_value::<Document>(invalid).is_err());
        }
        let mut doc: Document = serde_json::from_value(serialized).unwrap();
        doc.edit(&[
            json!({"op":"detach_virtual_copy","id":"variant"}),
            json!({"op":"remove_photo","id":"alternate"}),
            json!({"op":"remove_photo","id":"original"}),
        ])
        .unwrap();
        assert_eq!(doc.inspect()["photo_library"]["photos"][0]["id"], "variant");
        assert!(
            doc.inspect()["photo_library"]["photos"][0]
                .get("copy_of")
                .is_none()
        );
        assert_eq!(exported(&doc, "variant"), alternate);
        assert_eq!(
            doc.inspect()["layers"][0]["raster"]["asset"],
            unchanged["layers"][0]["raster"]["asset"]
        );
    }

    #[test]
    fn catalog_pins_normalized_png_and_jpeg_and_placed_pixels_edit_independently() {
        let mut doc = Document::new(20, 16).unwrap();
        let png = png();
        let jpeg = Document::from_png(&png, "shot")
            .unwrap()
            .render_jpeg(None, 1, None, 85)
            .unwrap();
        doc.edit(&[
            add("original", "Cliffs.png", &png),
            add("second", "Cliffs copy.png", &png),
            add("jpeg", "Evening.jpeg", &jpeg),
        ])
        .unwrap();
        let state = doc.inspect();
        assert!(state["layers"].as_array().unwrap().is_empty());
        assert!(state.get("assets").is_none());
        let original = state["photo_library"]["photos"][0]["asset"]
            .as_str()
            .unwrap();
        let jpeg_asset = state["photo_library"]["photos"][2]["asset"]
            .as_str()
            .unwrap();
        assert_eq!(state["photo_library"]["photos"][1]["asset"], original);
        assert_eq!(state["photo_library"]["photos"][0]["width"], 12);
        assert_eq!(state["photo_library"]["photos"][0]["height"], 7);
        assert_eq!(state["photo_library"]["photos"][0]["flag"], "none");
        let reopened_jpeg = Document::from_jpeg(&jpeg, "standalone").unwrap();
        assert_eq!(
            reopened_jpeg.inspect()["layers"][0]["raster"]["asset"],
            jpeg_asset
        );
        assert_eq!(
            serde_json::to_value(&doc).unwrap()["assets"]
                .as_array()
                .unwrap()
                .len(),
            2
        );

        doc.edit(&[json!({"op":"place_photo","id":"original","layer":"instance","x":2.25})])
            .unwrap();
        let placed = doc.inspect();
        assert_eq!(placed["selection"], "instance");
        assert_eq!(placed["layers"][0]["raster"]["asset"], original);
        assert_eq!(placed["layers"][0]["x"], 2.25);
        assert_eq!(placed["layers"][0]["y"], 0.0);
        let before = doc.asset_png(original).unwrap().to_vec();
        doc.edit(&[
            json!({"op":"paint","id":"instance","points":[[4,4]],"size":5,"color":"#ff0000"}),
        ])
        .unwrap();
        let modified = doc.inspect();
        assert_ne!(modified["layers"][0]["raster"]["asset"], original);
        assert_eq!(doc.asset_png(original).unwrap(), before);
        assert_eq!(modified["photo_library"], state["photo_library"]);
        doc.edit(&[
            json!({"op":"remove_photo","id":"original"}),
            json!({"op":"remove_photo","id":"second"}),
        ])
        .unwrap();
        assert!(
            doc.asset_png(original).is_some(),
            "the raster layer retains its original for reset"
        );
    }

    #[test]
    fn photo_trash_preserves_order_through_multiple_deletions_and_album_id_reuse() {
        let mut doc = Document::new(16, 12).unwrap();
        let png = png();
        doc.edit(&[
            add("cedar", "Cedar.png", &png),
            add("dune", "Dune.png", &png),
            add("harbor", "Harbor.png", &png),
            add("pond", "Pond.png", &png),
            json!({"op":"add_album","id":"keep","name":"Keep"}),
            json!({"op":"add_album","id":"reuse","name":"Removed album"}),
            json!({"op":"include_photo","id":"harbor","album":"keep"}),
            json!({"op":"include_photo","id":"dune","album":"keep"}),
            json!({"op":"include_photo","id":"cedar","album":"keep"}),
            json!({"op":"include_photo","id":"cedar","album":"reuse"}),
            json!({"op":"set_photo","id":"cedar","rating":4}),
        ])
        .unwrap();
        let change = |action, id| json!({"op":"edit_photo_trash","edit":{"action":action,"id":id}});
        let before = doc.inspect();
        assert_eq!(
            doc.preview_edit(change("trash", "cedar")).unwrap()["photo"]["rating"],
            4
        );
        assert_eq!(doc.inspect(), before);
        doc.edit(&[change("trash", "dune"), change("trash", "cedar")])
            .unwrap();
        assert_eq!(
            ids(&doc.photos(&PhotoQuery::default(), None).unwrap()),
            ["harbor", "pond"]
        );
        assert!(
            doc.edit(&[add("cedar", "Conflict.png", &png)])
                .unwrap_err()
                .contains("Recently deleted")
        );
        doc.edit(&[
            json!({"op":"remove_photo","id":"harbor"}),
            json!({"op":"include_photo","id":"pond","album":"keep"}),
            json!({"op":"remove_album","id":"reuse"}),
            json!({"op":"add_album","id":"reuse","name":"Replacement album"}),
            json!({"op":"set_photo","id":"pond","rating":2}),
            change("restore", "cedar"),
            change("restore", "dune"),
        ])
        .unwrap();
        let view = doc.photos(&PhotoQuery::default(), None).unwrap();
        assert_eq!(ids(&view), ["cedar", "dune", "pond"]);
        assert_eq!(
            view["albums"][0]["photos"],
            json!(["dune", "cedar", "pond"])
        );
        assert_eq!(view["albums"][1]["photos"], json!([]));
        assert_eq!(view["photos"][0]["rating"], 4);
        assert_eq!(view["photos"][2]["rating"], 2);
    }

    #[test]
    fn photo_trash_guards_linked_dependencies_and_retains_assets() {
        let mut doc = Document::new(16, 12).unwrap();
        let png = png();
        doc.edit(&[
            add("source", "Source.png", &png),
            add("other", "Other.png", &png),
        ])
        .unwrap();
        let action = |action, id| json!({"op":"edit_photo_trash","edit":{"action":action,"id":id}});
        doc.edit(&[
            json!({"op":"create_virtual_copy","source":"source","id":"variant","name":"Copy"}),
        ])
        .unwrap();
        for id in ["source", "variant"] {
            assert!(
                doc.preview_edit(action("trash", id))
                    .unwrap_err()
                    .contains("virtual copies")
            );
        }
        doc.edit(&[
            json!({"op":"remove_photo","id":"variant"}),
            json!({"op":"edit_photo_stack","edit":{"action":"create","id":"stack","name":"Stack","members":["source","other"]}}),
        ]).unwrap();
        assert!(
            doc.preview_edit(action("trash", "source"))
                .unwrap_err()
                .contains("belongs to stack")
        );
        doc.edit(&[
            json!({"op":"edit_photo_stack","edit":{"action":"unstack","id":"stack"}}),
            json!({"op":"develop_photo","id":"source","exposure":0.75}),
        ])
        .unwrap();
        let view = doc.photos(&PhotoQuery::default(), None).unwrap();
        let source = &view["photos"][0];
        let processed = source["asset"].as_str().unwrap();
        let original = source["source_asset"].as_str().unwrap();
        assert_ne!(original, processed);
        doc.edit(&[
            action("trash", "source"),
            json!({"op":"remove_photo","id":"other"}),
        ])
        .unwrap();
        assert!(doc.asset_png(original).is_some());
        assert!(doc.asset_png(processed).is_some());
        assert_eq!(
            doc.read_photo_trash(Some("source")).unwrap()["trash"][0]["photo"],
            *source
        );
        doc.edit(&[action("restore", "source")]).unwrap();
        assert_eq!(
            doc.photos(&PhotoQuery::default(), None).unwrap()["photos"][0],
            *source
        );
    }

    #[test]
    fn photo_stacks_preserve_order_full_query_and_independent_metadata() {
        let mut doc = Document::new(16, 12).unwrap();
        let png = png();
        doc.edit(&[
            add("cedar", "Cedar.png", &png),
            add("dune", "Dune.png", &png),
            add("harbor", "Harbor.png", &png),
            json!({"op":"set_photo","id":"dune","rating":4,"flag":"pick"}),
            json!({"op":"add_album","id":"shoot","name":"Shoot"}),
            json!({"op":"include_photo","id":"dune","album":"shoot"}),
            json!({"op":"edit_photo_smart_album","edit":{"action":"create","id":"picks","name":"Picks",
                "rule":{"kind":"flag","value":"pick"}}}),
        ]).unwrap();
        let change = |edit| json!({"op":"edit_photo_stack","edit":edit});
        let create = change(
            json!({"action":"create","id":"series","name":"Exposure series",
            "members":["dune","cedar","harbor"],"collapsed":true}),
        );
        let before = doc.inspect();
        assert_eq!(
            doc.preview_edit(create.clone()).unwrap()["after"]["members"],
            json!(["dune", "cedar", "harbor"])
        );
        assert_eq!(doc.inspect(), before);
        doc.edit(&[create]).unwrap();
        assert_eq!(
            ids(&doc.photos(&PhotoQuery::default(), None).unwrap()),
            ["cedar", "dune", "harbor"]
        );
        for id in ["shoot", "picks"] {
            assert_eq!(
                ids(&doc.photos(&query(json!({"album":id})), None).unwrap()),
                ["dune"]
            );
        }
        let conflict = change(
            json!({"action":"create","id":"again","name":"Second","members":["cedar","harbor"]}),
        );
        assert!(
            doc.preview_edit(conflict)
                .unwrap_err()
                .contains("already belongs")
        );
        assert!(
            doc.edit(&[json!({"op":"remove_photo","id":"dune"})])
                .unwrap_err()
                .contains("belongs to stack")
        );
        doc.edit(&[change(
            json!({"action":"set_cover","id":"series","photo":"harbor"}),
        )])
        .unwrap();
        let stack = doc.read_photo_stacks(Some("series")).unwrap();
        assert_eq!(
            stack["stack"]["members"],
            json!(["harbor", "dune", "cedar"])
        );
        assert_eq!(stack["stack"]["collapsed"], true);
        doc.edit(&[change(
            json!({"action":"set_collapsed","id":"series","collapsed":false}),
        )])
        .unwrap();
        assert_eq!(
            doc.read_photo_stacks(Some("series")).unwrap()["stack"]["collapsed"],
            false
        );
        doc.edit(&[change(
            json!({"action":"update","id":"series","name":"Edited","members":["cedar","harbor"]}),
        )])
        .unwrap();
        assert_eq!(
            doc.read_photo_stacks(Some("series")).unwrap()["stack"]["name"],
            "Edited"
        );
        doc.edit(&[change(json!({"action":"unstack","id":"series"}))])
            .unwrap();
        assert_eq!(doc.read_photo_stacks(None).unwrap()["stacks"], json!([]));
        assert_eq!(
            ids(&doc.photos(&PhotoQuery::default(), None).unwrap()),
            ["cedar", "dune", "harbor"]
        );
        assert_eq!(
            doc.photos(&query(json!({"album":"picks"})), None).unwrap()["photos"][0]["rating"],
            4
        );
    }

    #[test]
    fn photo_stacks_reject_bad_size_duplicates_and_missing_members() {
        let mut doc = Document::new(16, 12).unwrap();
        let png = png();
        doc.edit(&[add("one", "Park.png", &png), add("two", "Ridge.png", &png)])
            .unwrap();
        let before = doc.inspect();
        for members in [
            vec!["one"],
            vec!["one", "one"],
            vec!["one", "missing"],
            vec!["one"; 33],
        ] {
            let change = json!({"op":"edit_photo_stack","edit":{"action":"create","id":"series","name":"Series","members":members}});
            assert!(doc.preview_edit(change.clone()).is_err());
            assert!(doc.edit(&[change]).is_err());
        }
        assert_eq!(doc.inspect(), before);
    }

    #[test]
    fn smart_album_membership_follows_metadata_and_saved_filters() {
        let mut doc = Document::new(16, 12).unwrap();
        let png = png();
        let edit = json!({"action":"create","id":"review","name":"Reviewed keepers","rule":{
            "kind":"all","rules":[{"kind":"any","rules":[
                {"kind":"rating","op":"at-least","value":4},{"kind":"flag","value":"pick"}]},
                {"kind":"not","rule":{"kind":"flag","value":"reject"}}
            ]
        }});
        let change = json!({"op":"edit_photo_smart_album","edit":edit});
        doc.edit(&[
            add("cedar", "Cedar.png", &png),
            add("dune", "Dune.png", &png),
            add("harbor", "Harbor.png", &png),
            add("pond", "Pond.png", &png),
            json!({"op":"set_photo","id":"cedar","rating":5}),
            json!({"op":"set_photo","id":"dune","flag":"pick"}),
            json!({"op":"set_photo","id":"harbor","rating":4,"flag":"reject"}),
        ])
        .unwrap();
        let before = doc.inspect();
        assert_eq!(
            doc.preview_edit(change.clone()).unwrap()["photo_ids"],
            json!(["cedar", "dune"])
        );
        assert_eq!(doc.inspect(), before);
        doc.edit(&[change]).unwrap();
        let selected = query(json!({"album":"review"}));
        assert_eq!(
            ids(&doc.photos(&selected, None).unwrap()),
            ["cedar", "dune"]
        );
        assert!(
            doc.edit(&[json!({"op":"add_album","id":"review","name":"Duplicate"})])
                .is_err()
        );
        doc.edit(&[
            json!({"op":"set_photo","id":"cedar","rating":1}),
            json!({"op":"save_filter","id":"picked","name":"Picked keepers","query":{"album":"review","flag":"pick"}}),
        ]).unwrap();
        assert_eq!(
            doc.read_photo_smart_albums(Some("review")).unwrap()["album"]["photo_ids"],
            json!(["dune"])
        );
        assert_eq!(
            ids(&doc.photos(&PhotoQuery::default(), Some("picked")).unwrap()),
            ["dune"]
        );
        let remove =
            json!({"op":"edit_photo_smart_album","edit":{"action":"remove","id":"review"}});
        assert!(
            doc.preview_edit(remove.clone())
                .unwrap_err()
                .contains("used by saved filter")
        );
        assert!(doc.edit(std::slice::from_ref(&remove)).is_err());
        doc.edit(&[json!({"op":"remove_filter","id":"picked"}), remove])
            .unwrap();
        assert!(doc.read_photo_smart_albums(Some("review")).is_err());
    }

    #[test]
    fn smart_album_validates_zero_rating_text_and_tree_limits() {
        let mut doc = Document::new(16, 12).unwrap();
        let png = png();
        doc.edit(&[add("dune", "Été.png", &png)]).unwrap();
        let change = |rule| {
            json!({"op":"edit_photo_smart_album","edit":{
                "action":"create","id":"album","name":"Album","rule":rule
            }})
        };
        let rule = json!({"kind":"all","rules":[{"kind":"text","field":"name","value":"ÉTÉ"},
            {"kind":"rating","op":"exactly","value":0}]});
        assert_eq!(
            doc.preview_edit(change(rule)).unwrap()["photo_ids"],
            json!(["dune"])
        );
        let leaf = json!({"kind":"flag","value":"pick"});
        let too_deep = (0..6).fold(leaf.clone(), |rule, _| json!({"kind":"not","rule":rule}));
        let too_many = json!({"kind":"any","rules":vec![leaf;32]});
        for rule in [
            too_deep,
            too_many,
            json!({"kind":"all","rules":[]}),
            json!({"kind":"text","field":"name","value":" "}),
            json!({"kind":"rating","op":"at-least","value":6}),
        ] {
            assert!(doc.preview_edit(change(rule)).is_err());
        }
    }

    #[test]
    fn filters_intersect_metadata_and_update_saved_results() {
        let mut doc = Document::new(16, 12).unwrap();
        let png = png();
        let query_value =
            json!({"search":"ÉTÉ","album":"shoot","rating":3,"flag":"pick","label":"green"});
        doc.edit(&[
            add("day", "Été Day.png", &png),
            add("night", "Été Night.png", &png),
            add("other", "Winter.png", &png),
            add("spare", "Été Spare.png", &png),
            json!({"op":"add_album","id":"shoot","name":"Shoot"}),
            json!({"op":"include_photo","id":"day","album":"shoot"}),
            json!({"op":"include_photo","id":"night","album":"shoot"}),
            json!({"op":"include_photo","id":"other","album":"shoot"}),
            json!({"op":"set_photo","id":"day","rating":4,"flag":"pick","label":"green"}),
            json!({"op":"set_photo","id":"night","rating":2,"flag":"pick","label":"green"}),
            json!({"op":"set_photo","id":"other","rating":5,"flag":"pick","label":"green"}),
            json!({"op":"save_filter","id":"usable","name":"Usable","query":query_value}),
        ])
        .unwrap();
        let adhoc = query(query_value.clone());
        let saved = doc.photos(&PhotoQuery::default(), Some("usable")).unwrap();
        assert_eq!(ids(&saved), ["day"]);
        assert_eq!(saved, doc.photos(&adhoc, None).unwrap());
        assert_eq!(saved["filters"][0]["query"], query_value);
        assert_eq!(
            ids(&doc
                .photos(&query(json!({"rating":0,"rating_op":"exactly"})), None)
                .unwrap()),
            ["day", "night", "other", "spare"]
        );
        assert_eq!(
            ids(&doc
                .photos(
                    &query(json!({"rating":2,"rating_op":"at-most","flag":"pick"})),
                    None
                )
                .unwrap()),
            ["night"]
        );
        assert_eq!(
            ids(&doc
                .photos(&query(json!({"rating":4,"rating_op":"exactly"})), None)
                .unwrap()),
            ["day"]
        );

        doc.edit(&[json!({"op":"set_photo","id":"night","rating":3})])
            .unwrap();
        assert_eq!(
            ids(&doc.photos(&PhotoQuery::default(), Some("usable")).unwrap()),
            ["day", "night"]
        );
        assert!(doc.photos(&adhoc, Some("usable")).is_err());
        assert!(
            doc.edit(&[json!({"op":"remove_album","id":"shoot"})])
                .unwrap_err()
                .contains("remove the filter first")
        );
        doc.edit(&[json!({"op":"remove_photo","id":"day"})])
            .unwrap();
        assert_eq!(
            doc.inspect()["photo_library"]["albums"][0]["photos"],
            json!(["night", "other"])
        );
        doc.edit(&[
            json!({"op":"remove_filter","id":"usable"}),
            json!({"op":"remove_album","id":"shoot"}),
        ])
        .unwrap();
        assert!(doc.photos(&PhotoQuery::default(), Some("usable")).is_err());
        assert_eq!(
            doc.photos(&PhotoQuery::default(), None).unwrap()["albums"],
            json!([])
        );
    }

    #[test]
    fn malformed_library_and_edits_do_not_change_or_reopen_a_project() {
        let mut doc = Document::new(12, 7).unwrap();
        assert!(
            serde_json::to_value(&doc)
                .unwrap()
                .get("photo_library")
                .is_none()
        );
        let png = png();
        doc.edit(&[
            add("shot", "Shot.png", &png),
            json!({"op":"add_album","id":"gallery","name":"Gallery"}),
            json!({"op":"include_photo","album":"gallery","id":"shot"}),
        ])
        .unwrap();
        let before = doc.inspect();
        for bad in [
            add("other", "../secret.png", &png),
            add("other", "directory\\name.png", &png),
            add("other", "Broken.png", b"not an image"),
            add("shot", "duplicate", &png),
            json!({"op":"set_photo","id":"shot","rating":6}),
            json!({"op":"set_photo","id":"shot","rating":null}),
            json!({"op":"place_photo","id":"shot","layer":"copy","x":1e200}),
            json!({"op":"include_photo","album":"gallery","id":"shot"}),
            json!({"op":"save_filter","id":"bad","name":"bad","query":{"album":"absent"}}),
            json!({"op":"save_filter","id":"bad","name":"bad","query":{"rating_op":"anything"}}),
        ] {
            assert!(
                doc.edit(&[json!({"op":"set_photo","id":"shot","label":"yellow"}), bad])
                    .is_err()
            );
            assert_eq!(doc.inspect(), before);
        }
        let wire = serde_json::to_value(&doc).unwrap();
        let reopened: Document = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(reopened.inspect(), before);
        for (pointer, bad) in [
            ("/photo_library/photos/0/width", json!(1)),
            ("/photo_library/photos/0/rating", json!(6)),
            ("/photo_library/photos/0/asset", json!("0".repeat(64))),
            ("/photo_library/albums/0/photos", json!(["shot", "shot"])),
            (
                "/photo_library/filters",
                json!([{"id":"f","name":"F","query":{"album":"gone"}}]),
            ),
            ("/assets", json!([])),
        ] {
            let mut invalid = wire.clone();
            *invalid.pointer_mut(pointer).unwrap() = bad;
            assert!(
                serde_json::from_value::<Document>(invalid).is_err(),
                "{pointer}"
            );
        }
    }

    #[test]
    fn input_and_decode_budget_apply_before_normalization() {
        let mut work = PhotoImportWork {
            source_bytes: PHOTO_IMPORT_MAX_BATCH_BYTES - 1,
            ..Default::default()
        };
        assert!(work.decode("AAE=").unwrap_err().contains("batch"));
        assert_eq!(work.decode("AA==").unwrap(), vec![0]);
        assert!(work.decode("AQ").is_err());

        let mut doc = Document::new(16, 12).unwrap();
        let mut work = PhotoImportWork::default();
        let mut pixels = MAX_RASTER_EDIT_PIXELS - 50;
        let operation = AddPhoto {
            id: "shot".into(),
            name: "Shot.png".into(),
            image_data: STANDARD.encode(png()),
        };
        assert!(
            doc.add_photo(operation, &mut work, &mut pixels)
                .unwrap_err()
                .contains("pixel batch limit")
        );
        assert!(doc.inspect().get("photo_library").is_none());
    }

    #[test]
    fn photo_only_assets_survive_history_without_leaking_into_current_snapshot() {
        let mut doc = Document::new(16, 12).unwrap();
        doc.edit(&[add("shot", "Shot.png", &png())]).unwrap();
        let asset = doc.inspect()["photo_library"]["photos"][0]["asset"]
            .as_str()
            .unwrap()
            .to_owned();

        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "liris-photo-history-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("photo.json");
        let file = ProjectFile::new(&path);
        file.create(doc).unwrap();
        let batch = |value| ProjectEdit::Batch(EditBatch::try_from(vec![value]).unwrap());
        let removed = file
            .update(Some(0), batch(json!({"op":"remove_photo","id":"shot"})))
            .unwrap();
        assert!(removed.document.asset_png(&asset).is_none());
        assert!(removed.document.inspect().get("photo_library").is_none());
        let undone = file.update(Some(1), ProjectEdit::Undo).unwrap();
        assert!(undone.document.asset_png(&asset).is_some());
        assert_eq!(
            ids(&undone
                .document
                .photos(&PhotoQuery::default(), None)
                .unwrap()),
            ["shot"]
        );
        assert!(file.update(Some(1), ProjectEdit::Redo).is_err());
        let redone = file.update(Some(2), ProjectEdit::Redo).unwrap();
        assert!(redone.document.asset_png(&asset).is_none());
        let raw: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw["assets"].as_array().unwrap().len(), 1);
        assert_eq!(raw["past"][0]["photo_library"]["photos"][0]["asset"], asset);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
