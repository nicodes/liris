mod smart;
pub use smart::{
    ASSET_VARIANT_MAX_BYTES, AssetLinkEdit, AssetLinkReview, AssetVariant, LinkedAsset,
    PreparedLinkedAsset, PreparedSmart, SMART_SOURCE_MAX_BYTES, SlotEdit, SlotFit, SmartStackMode,
    VariantPreview,
};
pub(crate) use smart::{MAX_SMART_SOURCE_EDITS, SmartInput, SmartPool, SmartRecord};
mod mask;
pub(crate) use mask::MaskOrigin;
use mask::RasterMask;
pub use mask::{
    MASK_FEATHER_MAX, MASK_REFINE_MAX_PIXELS, MASK_REFINE_MAX_RADIUS, MASK_REFINE_MAX_ROUND_RADIUS,
    MaskRefinement, MaskRefinementFootprint, MaskRefinementPreview, MaskRefinementReport,
};
mod repair;
pub(crate) mod sampler_points;
pub(crate) use repair::RepairStroke;
pub use repair::{
    MAX_PHOTO_REPAIR_PROTECTED_AREAS, PHOTO_REPAIR_CONTEXT_MAX, PHOTO_REPAIR_CONTEXT_MIN,
    PHOTO_REPAIR_METHODS, RepairAreaDetails, RepairProtection,
};

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fmt::Write,
    io::{BufReader, Cursor},
    sync::{Arc, Mutex, OnceLock},
};

use base64::{Engine, display::Base64Display, engine::general_purpose::STANDARD};
use png::{BitDepth, ColorType, Reader, Transformations};
use serde::{Deserialize, Serialize, Serializer, ser::SerializeSeq};
use sha2::{Digest, Sha256};

use super::{Document, FillRule, Layer, Shape, valid_layer_id};
use crate::{
    PNG_MAX_DIMENSION, PNG_MAX_PIXELS, png_render::encode_png, sculpt::validate_texture_dimensions,
};

mod adjust;
mod brush;
pub(crate) mod catalog;
mod color;
pub use catalog::{PHOTO_MAX_STACKS, PHOTO_STACK_MAX_MEMBERS, PhotoStackEdit};
pub use catalog::{PHOTO_MAX_TRASH, PhotoTrashEdit};
mod heal_solver;
pub(crate) use catalog::{
    AddPhoto, Photo, PhotoImportWork, PhotoLibrary, PlacePhoto, SavePhotoFilter, SetPhoto,
};
pub(crate) use catalog::{LocalExposure, PhotoExportPresetEdit, PhotoMaskEffectEdit, ToneLut};
pub use catalog::{
    PHOTO_COLLECTION_MAX_BYTES, PHOTO_COLLECTION_MAX_EDGE, PHOTO_COLLECTION_MAX_OUTPUT_PIXELS,
    PHOTO_COLLECTION_MAX_PHOTOS, PHOTO_COLLECTION_MAX_SOURCE_PIXELS, PhotoCollectionReview,
    PhotoCollectionRow, PhotoCollectionSpec, PhotoCollectionStatus,
};
pub use catalog::{PHOTO_EXPORT_MAX_PRESETS, PhotoExportDefaults};
pub use catalog::{
    PHOTO_FIELD_CAPTION_LIMIT, PHOTO_FIELD_KEYWORD_LIMIT, PHOTO_FIELD_TEXT_LIMIT,
    PHOTO_FIELDS_MAX_KEYWORDS, PHOTO_FIELDS_MAX_TARGETS, PhotoCatalogFieldEdit,
};
pub use catalog::{
    PHOTO_IMPORT_MAX_BATCH_BYTES, PHOTO_MAX_ALBUMS, PHOTO_MAX_FILTERS, PHOTO_MAX_NAME_CHARS,
    PHOTO_MAX_PHOTOS, PHOTO_PRINT_MAX_CELLS, PHOTO_PRINT_MAX_PAGES, PHOTO_PRINT_MAX_TEMPLATES,
    PHOTO_PRINT_TEMPLATE_MAX_BYTES, PhotoPrintCell, PhotoPrintEdit, PhotoPrintFit,
    PhotoPrintLayout, PhotoPrintMargins, PhotoPrintPaper, PhotoPrintRect, PhotoPrintSettings,
    PhotoPrintStack, PhotoPrintTemplate, PhotoQuery,
};
pub use catalog::{
    PHOTO_MASK_EFFECT_MAX_PRESETS, PHOTO_MASK_EFFECT_MAX_TARGETS, PhotoMaskEffectApply,
};
pub use catalog::{
    PHOTO_MAX_DEVELOP_VARIANTS, PHOTO_MAX_LIBRARY_DEVELOP_VARIANTS, PHOTO_MAX_LOCAL_COMPONENTS,
    PHOTO_MAX_LOCAL_MASKS, PHOTO_MAX_MASK_COMPONENTS, PHOTO_MAX_MASK_WORK, PhotoDevelopmentEdit,
    PhotoExportFormat, PhotoLocalMask,
};
pub use catalog::{
    PHOTO_MAX_SMART_ALBUMS, PHOTO_SMART_MAX_DEPTH, PHOTO_SMART_MAX_NODES, PHOTO_SMART_MAX_TEXT,
    PhotoSmartAlbumEdit,
};
pub use catalog::{PHOTO_MAX_TONE_POINTS, PhotoCatalogCropEdit, PhotoOpticsEdit, PhotoToneCurve};
pub use catalog::{PHOTO_SYNC_MAX_TARGETS, PhotoCatalogSync};
pub use catalog::{PHOTO_XMP_MAX_BYTES, PHOTO_XMP_MAX_TARGETS, PhotoXmpEdit, PhotoXmpScope};
pub(crate) mod batch_place;
mod clone_stamp;
pub(crate) use brush::{
    MaskDeposit, Stroke, TextureChannelStroke, TextureMaskStroke, TextureStroke,
};
pub(crate) use clone_stamp::{CloneStroke, SampleMode};
pub(crate) mod depth;
pub(super) mod dimensions;
mod dng;
mod raw_pool;
pub(crate) use raw_pool::{RawPool, RawRecord, deserialize_raw_records};
mod jpeg;
mod publication;
mod resample;
pub use publication::ImportedImageCrop;
pub(crate) use publication::{
    NativeImageClip, NativeImageGeometry, NativeImagePathPoint, NativeImageViewport,
    fit_native_publication_artwork, fit_publication_artwork, normalize_cached_clipped_jpeg,
    normalize_cached_tiff_placement, normalize_publication_artwork,
};
mod footage;
mod sequence;
pub(crate) use adjust::Adjustment;
pub use footage::FootagePlacement;
pub(crate) use footage::{Footage, layer_footage};
pub use jpeg::JPEG_IMPORT_MAX_BYTES;
pub(crate) use jpeg::normalize_cached_jpeg_placement;
pub(crate) use jpeg::validate_cached_jpeg;
pub(crate) use sequence::check_pixels as check_sequence_pixels;
pub(crate) use sequence::{DurationPolicy, Retime, Sequence, SequencePlacement};
pub use sequence::{
    SEQUENCE_MAX_BYTES, SEQUENCE_MAX_FRAMES, SEQUENCE_MAX_PIXELS, SEQUENCE_MIN_FRAMES,
};

/// Maximum compressed size for a PNG accepted by Photo.
pub const PNG_IMPORT_MAX_BYTES: usize = 16 * 1024 * 1024;
pub(crate) const MAX_RASTER_EDIT_PIXELS: u64 = 36_000_000;

#[test]
fn a_full_batch_names_its_pixels_and_the_way_on() {
    assert_eq!(
        batch_pixels("work", 35_999_999, 1),
        Ok(MAX_RASTER_EDIT_PIXELS)
    );
    let error = batch_pixels("work", 30_000_000, 6_000_001).unwrap_err();
    assert!(error.contains("6000001 pixels, and the operations before it count 30000000"));
    assert!(error.contains("in a second batch"));
    let error = batch_pixels("work", 5, MAX_RASTER_EDIT_PIXELS + 1).unwrap_err();
    assert!(error.ends_with("Use a smaller picture"));
}

/// Adds the pixels of one operation to those of its batch. The error says how to go on.
pub(crate) fn batch_pixels(what: &str, used: u64, pixels: u64) -> Result<u64, String> {
    let total = used.saturating_add(pixels);
    if total <= MAX_RASTER_EDIT_PIXELS {
        return Ok(total);
    }
    let limit = format!("{what} exceeds the {MAX_RASTER_EDIT_PIXELS} pixel batch limit");
    Err(if pixels > MAX_RASTER_EDIT_PIXELS {
        format!("{limit}: it counts {pixels} pixels alone. Use a smaller picture")
    } else {
        format!(
            "{limit}: it counts {pixels} pixels, and the operations before it count {used}. Put it and the operations after it in a second batch"
        )
    })
}
pub const PNG_MAX_STATIC_ASSETS: usize = 128;
pub const PNG_MAX_FOOTAGE_ASSETS: usize = SEQUENCE_MAX_FRAMES;
const MAX_ASSETS: usize = PNG_MAX_STATIC_ASSETS + PNG_MAX_FOOTAGE_ASSETS;
const MAX_ASSET_PIXELS: u64 = SEQUENCE_MAX_PIXELS + 72_000_000;
pub(super) const RENDER_ASSET_PREFIX: &str = "liris-raster:";
#[derive(Default)]
pub(super) struct RasterIds {
    images: BTreeMap<String, String>,
    masks: BTreeMap<String, String>,
    layer_images: BTreeMap<String, String>,
}

/// PNGs composed in source space for a single native render plan.
#[derive(Default)]
pub(super) struct NativeRasterAssets {
    images: BTreeMap<String, Image>,
    grades: BTreeMap<String, Image>,
    /// Pictures of linked footage, for one frame.
    footage: BTreeMap<String, footage::Decoded>,
    pub(super) graded_bytes: u64,
    pub(super) encoded_bytes: u64,
}

impl NativeRasterAssets {
    fn masked_asset(
        &mut self,
        document: &Document,
        raster: &Raster,
        mask: &RasterMask,
    ) -> Result<String, String> {
        // Private resolver key only. Include every input to the composed image.
        let key = format!(
            "masked-{}-{}-{:016x}-{:016x}",
            raster.display_asset(),
            mask.asset,
            mask.feather.to_bits(),
            mask.density.to_bits()
        );
        if !self.images.contains_key(&key) {
            let bytes_per_pixel = if mask.feather > 0.0 { 12 } else { 8 };
            if self.encoded_bytes + raster.pixels() * bytes_per_pixel > super::PNG_MAX_SURFACE_BYTES
            {
                return Err("PNG composition exceeds the native mask scratch limit".into());
            }
            let (image, newly_encoded) = document.masked_render_image(raster, mask)?;
            if newly_encoded {
                let total = self.encoded_bytes + image.png.len() as u64;
                if total > super::MAX_FILE_BYTES {
                    return Err("PNG composition exceeds the 32 MiB source PNG cache limit".into());
                }
                self.encoded_bytes = total;
            }
            self.images.insert(key.clone(), image);
        }
        Ok(key)
    }

    pub(super) fn start_grade_frame(&mut self) {
        self.grades.clear();
        self.footage.clear();
        self.graded_bytes = 0;
    }

    fn footage_asset(
        &mut self,
        document: &Document,
        layer: &Layer,
        grade: Option<crate::timeline::multicam::Grade>,
    ) -> Result<String, String> {
        let raster = layer.raster.as_ref().expect("footage raster");
        let mut key = raster.footage_key().expect("footage clock");
        if let Some(grade) = grade {
            key.push('-');
            key.push_str(&grade_digest(grade));
        }
        if !self.footage.contains_key(&key) {
            let decoded = document
                .footage_picture(raster, grade)
                .and_then(|pixels| footage::Decoded::new(raster, pixels))
                .map_err(|error| format!("footage layer {:?}: {error}", layer.id))?;
            self.footage.insert(key.clone(), decoded);
        }
        Ok(key)
    }

    fn graded_asset(
        &mut self,
        document: &Document,
        raster: &Raster,
        grade: crate::timeline::multicam::Grade,
    ) -> Result<String, String> {
        let key = grade_asset_key(raster, grade);
        if !self.grades.contains_key(&key) {
            if self.encoded_bytes + self.graded_bytes + raster.pixels() * 8
                > super::PNG_MAX_SURFACE_BYTES
            {
                return Err("Clip grade exceeds the native raster scratch limit".into());
            }
            let image = graded_image(document, raster, grade)?;
            let bytes = self.graded_bytes + image.png.len() as u64;
            if bytes > super::MAX_FILE_BYTES {
                return Err("Clip grade exceeds the 32 MiB transient PNG limit".into());
            }
            self.graded_bytes = bytes;
            self.grades.insert(key.clone(), image);
        }
        Ok(key)
    }

    pub(super) fn has_footage(&self) -> bool {
        !self.footage.is_empty()
    }

    /// The decoded pixels behind an image that stands for footage.
    pub(super) fn footage_frame(
        &self,
        image: &resvg::usvg::ImageKind,
    ) -> Option<super::png_render::FootageFrame<'_>> {
        let resvg::usvg::ImageKind::PNG(data) = image else {
            return None;
        };
        self.footage
            .values()
            .find(|decoded| Arc::ptr_eq(&decoded.header.png, data))
            .map(footage::Decoded::frame)
    }

    /// `encode_footage` gives real PNG files for footage, not only their headers.
    pub(super) fn png(&self, key: &str, encode_footage: bool) -> Option<Arc<Vec<u8>>> {
        self.images
            .get(key)
            .or_else(|| self.grades.get(key))
            .map(|image| Arc::clone(&image.png))
            .or_else(|| {
                let decoded = self.footage.get(key)?;
                if encode_footage {
                    decoded.png()
                } else {
                    Some(Arc::clone(&decoded.header.png))
                }
            })
    }
}

fn grade_asset_key(raster: &Raster, grade: crate::timeline::multicam::Grade) -> String {
    format!("grade-{}-{}", raster.display_asset(), grade_digest(grade))
}

fn grade_digest(grade: crate::timeline::multicam::Grade) -> String {
    let fields = serde_json::to_string(&grade).expect("finite saved grade");
    digest(fields.as_bytes())
}

fn graded_image(
    document: &Document,
    raster: &Raster,
    grade: crate::timeline::multicam::Grade,
) -> Result<Image, String> {
    let png = document
        .asset_png(raster.display_asset())
        .ok_or("Missing clip grade source frame")?;
    let (width, height, mut rgba) = decode_rgba(png, true)?;
    grade.apply(&mut rgba);
    encode_image(width, height, rgba)
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Raster {
    pub(super) asset: String,
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) original: Option<String>,
    pub(super) width: u32,
    pub(super) height: u32,
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) sequence: Option<Sequence>,
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) footage: Option<Footage>,
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) mask: Option<RasterMask>,
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    smart: Option<smart::SmartRef>,
    #[serde(skip)]
    pub(super) sampled_frame: Option<usize>,
}

#[derive(Clone, Debug)]
pub(super) struct Image {
    pub(super) png: Arc<Vec<u8>>,
    white_rgb: bool,
    pub(super) width: u32,
    pub(super) height: u32,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Assets(BTreeMap<String, Image>, BTreeSet<String>);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AssetRecord {
    asset: String,
    png: String,
}

struct EncodedPng<'a>(&'a [u8]);

impl Serialize for EncodedPng<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&Base64Display::new(self.0, &STANDARD))
    }
}

impl Serialize for Assets {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Record<'a> {
            asset: &'a str,
            png: EncodedPng<'a>,
        }
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        for (asset, image) in &self.0 {
            seq.serialize_element(&Record {
                asset,
                png: EncodedPng(&image.png),
            })?;
        }
        seq.end()
    }
}

const TOO_MANY_PIXELS: &str = "project exceeds the embedded PNG pixel limit";

/// The width and height of a stored picture, and whether its color is white.
type CheckedPicture = (u32, u32, bool);

/// The stored pictures that this process has decoded without an error, by
/// digest. A command reads its project twice, and Studio does it all the time.
fn checked_pictures() -> &'static Mutex<HashMap<String, CheckedPicture>> {
    static CHECKED: OnceLock<Mutex<HashMap<String, CheckedPicture>>> = OnceLock::new();
    CHECKED.get_or_init(Mutex::default)
}

/// Verifies the entire compressed stream of a stored picture.
fn check_picture(png: &[u8], pixels_left: u64) -> Result<CheckedPicture, String> {
    let mut reader = open_png(png, true)?;
    let (width, height) = (reader.info().width, reader.info().height);
    if pixel_count(width, height) > pixels_left {
        return Err(TOO_MANY_PIXELS.into());
    }
    // Native stored PNGs are non-interlaced. Read one row at a time to
    // verify the stream without a decoded canvas.
    let mut rows = 0;
    let mut white_rgb = true;
    while let Some(row) = reader.next_row().map_err(decode_error)? {
        rows += 1;
        white_rgb &= is_white_rgb(row.data());
    }
    if rows != height {
        return Err("embedded PNG did not contain all rows".into());
    }
    reader.finish().map_err(decode_error)?;
    Ok((width, height, white_rgb))
}

impl Assets {
    pub(super) fn from_records(records: Vec<AssetRecord>) -> Result<Self, String> {
        if records.len() > MAX_ASSETS {
            return Err("project exceeds the embedded PNG asset count limit".into());
        }
        let mut assets = Self::default();
        let mut pixels = 0;
        for AssetRecord { asset, png } in records {
            if !valid_digest(&asset) || assets.0.contains_key(&asset) {
                return Err(format!("invalid or duplicate PNG asset {asset:?}"));
            }
            if png.len() > base64::encoded_len(PNG_IMPORT_MAX_BYTES, true).unwrap() {
                return Err("embedded PNG exceeds the asset byte limit".into());
            }
            let png = STANDARD
                .decode(png)
                .map_err(|error| format!("invalid embedded PNG encoding: {error}"))?;
            if digest(&png) != asset {
                return Err(format!("PNG asset {asset:?} does not match its digest"));
            }
            // The digest names these exact bytes, so one full check is enough.
            let known = checked_pictures()
                .lock()
                .ok()
                .and_then(|checked| checked.get(&asset).copied());
            let (width, height, white_rgb) = match known {
                Some(known) => known,
                None => {
                    let found = check_picture(&png, MAX_ASSET_PIXELS - pixels)?;
                    if let Ok(mut checked) = checked_pictures().lock() {
                        if checked.len() >= MAX_ASSETS {
                            checked.clear();
                        }
                        checked.insert(asset.clone(), found);
                    }
                    found
                }
            };
            pixels += pixel_count(width, height);
            if pixels > MAX_ASSET_PIXELS {
                return Err(TOO_MANY_PIXELS.into());
            }
            assets.0.insert(
                asset,
                Image {
                    png: Arc::new(png),
                    white_rgb,
                    width,
                    height,
                },
            );
        }
        Ok(assets)
    }

    pub(super) fn referenced_by<'a>(
        &self,
        layers: impl IntoIterator<Item = &'a Layer>,
        sculpt: impl IntoIterator<Item = (&'a str, u32, u32)>,
        photos: &PhotoLibrary,
    ) -> Result<Self, String> {
        let mut referenced = BTreeMap::new();
        let mut static_assets = BTreeSet::new();
        let (mut feather_masks, mut feather_pixels) = (0, 0);
        for raster in layers.into_iter().filter_map(|layer| layer.raster.as_ref()) {
            if raster.mask.as_ref().is_some_and(|mask| mask.feather > 0.0) {
                feather_masks += 1;
                feather_pixels += raster.pixels();
                if feather_masks > PNG_MAX_STATIC_ASSETS || feather_pixels > MAX_RASTER_EDIT_PIXELS
                {
                    return Err("document exceeds the feathered mask pixel or count budget".into());
                }
            }
            let mut sequence_bytes = 0;
            let mut sequence_assets = HashSet::new();
            for asset in raster.references() {
                let image = self
                    .0
                    .get(asset)
                    .ok_or_else(|| format!("missing raster asset {asset:?}"))?;
                if (raster.width, raster.height) != (image.width, image.height) {
                    return Err(format!("raster dimensions do not match asset {asset:?}"));
                }
                if raster.mask.as_ref().is_some_and(|mask| mask.asset == asset) && !image.white_rgb
                {
                    return Err(format!(
                        "raster mask asset {asset:?} must have white RGB samples"
                    ));
                }
                if !referenced.contains_key(asset) {
                    referenced.insert(asset.to_owned(), image.clone());
                }
                if raster.sequence.is_none() {
                    if !static_assets.contains(asset) {
                        static_assets.insert(asset.to_owned());
                    }
                } else if sequence_assets.insert(asset) {
                    sequence_bytes += image.png.len();
                    if sequence_bytes > SEQUENCE_MAX_BYTES {
                        return Err(
                            "normalized PNG sequence exceeds 16 MiB of unique assets".into()
                        );
                    }
                }
            }
        }
        for (asset, width, height) in sculpt {
            let image = self
                .0
                .get(asset)
                .ok_or_else(|| format!("missing Sculpt texture asset {asset:?}"))?;
            if (width, height) != (image.width, image.height) {
                return Err(format!(
                    "Sculpt texture dimensions do not match asset {asset:?}"
                ));
            }
            referenced
                .entry(asset.to_owned())
                .or_insert_with(|| image.clone());
            static_assets.insert(asset.to_owned());
        }
        photos.validate()?;
        for (asset, width, height) in photos.assets() {
            let image = self
                .0
                .get(asset)
                .ok_or_else(|| format!("missing photo library asset {asset:?}"))?;
            if (width, height) != (image.width, image.height) {
                return Err(format!("photo dimensions do not match asset {asset:?}"));
            }
            referenced
                .entry(asset.to_owned())
                .or_insert_with(|| image.clone());
            static_assets.insert(asset.to_owned());
        }
        let assets = Self(referenced, static_assets);
        if !assets.within_limits() {
            return Err("document exceeds the static or footage PNG asset budget".into());
        }
        Ok(assets)
    }

    pub(super) fn add_ora_png(&mut self, bytes: &[u8]) -> Result<Raster, String> {
        let image = normalized_png(bytes)?;
        let raster = Raster {
            asset: digest(&image.png),
            original: None,
            mask: None,
            sequence: None,
            footage: None,
            sampled_frame: None,
            smart: None,
            width: image.width,
            height: image.height,
        };
        self.insert(raster.asset.clone(), image);
        if !self.within_limits() || self.field_bytes() > super::MAX_FILE_BYTES as usize {
            return Err("OpenRaster exceeds the embedded PNG asset budget".into());
        }
        Ok(raster)
    }

    pub(super) fn add_layer_pixels(
        &mut self,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
        mask: Option<(Vec<u8>, bool)>,
    ) -> Result<Raster, String> {
        validate_dimensions(width, height)?;
        let image = encode_image(width, height, rgba)?;
        let asset = digest(&image.png);
        self.insert(asset.clone(), image);
        let mask = if let Some((alpha, enabled)) = mask {
            let pixels = alpha
                .into_iter()
                .flat_map(|value| [255, 255, 255, value])
                .collect();
            let image = encode_image(width, height, pixels)?;
            let asset = digest(&image.png);
            self.insert(asset.clone(), image);
            Some(RasterMask::from_asset(asset, enabled))
        } else {
            None
        };
        if !self.within_limits() || self.field_bytes() > super::MAX_FILE_BYTES as usize {
            return Err("Photoshop image exceeds the embedded PNG asset budget".into());
        }
        Ok(Raster {
            asset,
            original: None,
            mask,
            sequence: None,
            footage: None,
            sampled_frame: None,
            smart: None,
            width,
            height,
        })
    }

    pub(super) fn image(&self, asset: &str) -> Option<&Image> {
        self.0.get(asset)
    }

    pub(super) fn retain_episode_images<'a>(
        &mut self,
        source: &Self,
        images: impl Iterator<Item = (&'a str, u32, u32)>,
    ) -> Result<(), String> {
        for (id, width, height) in images {
            let image = source
                .image(id)
                .ok_or("Missing approved product insert PNG")?;
            if (image.width, image.height) != (width, height) {
                return Err("Product insert dimensions disagree with its PNG asset".into());
            }
            self.insert(id.to_owned(), image.clone());
        }
        if !self.within_limits() {
            return Err("Product graphics exceed the embedded PNG asset budget".into());
        }
        Ok(())
    }

    pub(super) fn insert(&mut self, id: String, image: Image) {
        self.1.insert(id.clone());
        self.insert_footage(id, image);
    }

    pub(super) fn insert_footage(&mut self, id: String, image: Image) {
        self.0.entry(id).or_insert(image);
    }

    pub(super) fn merge(&mut self, other: &Self) {
        self.1.extend(other.1.iter().cloned());
        for (id, image) in &other.0 {
            if !self.0.contains_key(id) {
                self.0.insert(id.clone(), image.clone());
            }
        }
    }

    pub(super) fn within_limits(&self) -> bool {
        self.1.len() <= PNG_MAX_STATIC_ASSETS
            && self.0.len() - self.1.len() <= PNG_MAX_FOOTAGE_ASSETS
            && self
                .0
                .values()
                .map(|image| pixel_count(image.width, image.height))
                .sum::<u64>()
                <= MAX_ASSET_PIXELS
    }

    pub(super) fn check_loaded_budget(&self, referenced: &Self) -> Result<(), String> {
        // Legacy files can contain unused records. Those records do not qualify
        // for the larger allowance for actively referenced footage.
        let ordinary = referenced.1.len() + self.0.len() - referenced.0.len();
        if ordinary > PNG_MAX_STATIC_ASSETS
            || referenced.0.len() - referenced.1.len() > PNG_MAX_FOOTAGE_ASSETS
        {
            return Err("project exceeds the static or footage PNG asset count limit".into());
        }
        Ok(())
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn field_bytes(&self) -> usize {
        if self.is_empty() {
            return 0;
        }
        b",\"assets\":[]".len() + self.0.len() - 1
            + self
                .0
                .iter()
                .map(|(id, image)| {
                    b"{\"asset\":\"\",\"png\":\"\"}".len()
                        + id.len()
                        + base64::encoded_len(image.png.len(), true).expect("bounded PNG length")
                })
                .sum::<usize>()
    }
}

pub(super) fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

pub(super) fn valid_digest(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(super) fn pixel_count(width: u32, height: u32) -> u64 {
    u64::from(width) * u64::from(height)
}

fn validate_dimensions(width: u32, height: u32) -> Result<(), String> {
    if !(1..=PNG_MAX_DIMENSION).contains(&width)
        || !(1..=PNG_MAX_DIMENSION).contains(&height)
        || pixel_count(width, height) > PNG_MAX_PIXELS
    {
        return Err(format!(
            "PNG dimensions must fit {PNG_MAX_DIMENSION} pixels per axis and {PNG_MAX_PIXELS} pixels total"
        ));
    }
    Ok(())
}

impl Raster {
    pub(super) fn validate(&self) -> Result<(), String> {
        validate_dimensions(self.width, self.height)?;
        if self.references().any(|asset| !valid_digest(asset)) {
            return Err("invalid raster asset digest".into());
        }
        if let Some(mask) = &self.mask {
            mask.validate()?;
        }
        if let Some(instance) = &self.smart {
            instance.validate()?;
            if self.original.is_some() || self.sequence.is_some() {
                return Err("invalid Smart Object raster metadata".into());
            }
        }
        if let Some(footage) = &self.footage {
            footage.validate()?;
            if self.sequence.is_some()
                || self.original.is_some()
                || self.mask.is_some()
                || self.smart.is_some()
            {
                return Err("linked footage cannot hold painted pixels, a painted mask or a sequence. Use a clip group as its mask".into());
            }
        }
        if let Some(sequence) = &self.sequence {
            sequence.validate_map()?;
            if sequence.frames.first() != Some(&self.asset)
                || self.original.is_some()
                || self.mask.is_some()
                || !sequence.within_pixel_limit(self.pixels())
            {
                return Err("invalid PNG sequence raster metadata".into());
            }
            sequence.bounds()?;
        }
        Ok(())
    }

    pub(super) fn into_layer(self, id: String, x: f64, y: f64) -> Layer {
        Layer {
            kind: Shape::Raster,
            id,
            name: None,
            blend: super::Blend::Normal,
            x,
            y,
            width: f64::from(self.width),
            height: f64::from(self.height),
            fill: "none".into(),
            fill_token: None,
            stroke_token: None,
            gradient: None,
            pattern: None,
            effects: Vec::new(),
            fill_rule: FillRule::Nonzero,
            stroke: "none".into(),
            stroke_width: 1.0,
            stroke_style: super::StrokeStyle::default(),
            adjustment: None,
            clip_grade: None,
            d: None,
            points: None,
            view_width: None,
            view_height: None,
            raster: Some(self),
            typography: None,
            envelope: None,
            shape_cache: Default::default(),
            instance: None,
            keyframes: Vec::new(),
            span: None,
            transform: None,
            opacity: 1.0,
            visible: true,
            onion: true,
            keep_area: false,
            guide: false,
            locked: false,
            track_locked: false,
            editorial_label: None,
        }
    }

    fn references(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.asset.as_str())
            .chain(self.original.as_deref())
            .chain(self.mask.as_ref().map(|mask| mask.asset.as_str()))
            .chain(self.sequence.iter().flat_map(Sequence::references))
    }

    pub(crate) fn is_smart(&self) -> bool {
        self.smart.is_some()
    }

    pub(super) fn display_asset(&self) -> &str {
        self.sampled_frame
            .and_then(|index| {
                let sequence = self.sequence.as_ref()?;
                sequence
                    .frames
                    .get(sequence.picture_ordinal_at_output(index))
            })
            .map_or(self.asset.as_str(), String::as_str)
    }

    pub(crate) fn require_editable_pixels(&self) -> Result<(), String> {
        self.require_static_pixels()?;
        if self.smart.is_some() {
            return Err("edit the Smart Object contents or rasterize the layer first".into());
        }
        Ok(())
    }

    /// Shows different pictures at different frames.
    pub(crate) fn is_timed(&self) -> bool {
        self.sequence.is_some() || self.footage.is_some()
    }

    fn require_static_pixels(&self) -> Result<(), String> {
        if self.footage.is_some() {
            return Err("linked footage has no pixels in the project to edit. Draw on a layer above it, or use a clip group, a blend mode or a clip grade".into());
        }
        if self.sequence.is_some() {
            return Err("PNG sequence frames cannot be edited as individual raster pixels".into());
        }
        Ok(())
    }

    pub(super) fn pixels(&self) -> u64 {
        pixel_count(self.width, self.height)
    }
}

fn decode_error(error: png::DecodingError) -> String {
    format!("invalid PNG: {error}")
}

pub(crate) fn check_chunks(bytes: &[u8], stored: bool) -> Result<(), String> {
    if bytes.len() > PNG_IMPORT_MAX_BYTES {
        return Err("PNG exceeds the 16 MiB asset byte limit".into());
    }
    let mut chunks = bytes
        .strip_prefix(b"\x89PNG\r\n\x1a\n")
        .ok_or("invalid PNG signature")?;
    while chunks.len() >= 12 {
        let len = u32::from_be_bytes(chunks[..4].try_into().unwrap()) as usize;
        let kind = &chunks[4..8];
        if len > chunks.len() - 12 {
            return Err("invalid PNG chunk length".into());
        }
        chunks = &chunks[len + 12..];
        match kind {
            b"IEND" if len == 0 && chunks.is_empty() => return Ok(()),
            b"IEND" => return Err("invalid PNG end or trailing data".into()),
            b"acTL" | b"fcTL" | b"fdAT" => return Err("animated PNG is unsupported".into()),
            b"IHDR" | b"sRGB" | b"IDAT" => {}
            _ if stored => return Err("embedded PNG contains unexpected chunks".into()),
            _ => {}
        }
    }
    Err("PNG has no complete IEND chunk".into())
}

fn open_png(bytes: &[u8], stored: bool) -> Result<Reader<BufReader<Cursor<&[u8]>>>, String> {
    open_png_limited(bytes, stored, |width, height| {
        if stored && validate_texture_dimensions(width, height).is_ok() {
            Ok(())
        } else {
            validate_dimensions(width, height)
        }
    })
}

fn open_png_limited(
    bytes: &[u8],
    stored: bool,
    dimensions: impl FnOnce(u32, u32) -> Result<(), String>,
) -> Result<Reader<BufReader<Cursor<&[u8]>>>, String> {
    check_chunks(bytes, stored)?;
    let mut decoder = png::Decoder::new_with_limits(
        BufReader::new(Cursor::new(bytes)),
        png::Limits {
            bytes: 16 * 1024 * 1024,
        },
    );
    decoder.set_ignore_text_chunk(true);
    decoder.set_transformations(Transformations::normalize_to_color8());
    let info = decoder.read_header_info().map_err(decode_error)?;
    dimensions(info.width, info.height)?;
    let reader = decoder.read_info().map_err(decode_error)?;
    let info = reader.info();
    if stored
        && (info.bit_depth != BitDepth::Eight
            || info.color_type != ColorType::Rgba
            || info.interlaced
            || info.srgb.is_none())
    {
        return Err("embedded PNG must be normalized sRGBA".into());
    }
    Ok(reader)
}

pub(crate) fn png_is_opaque(bytes: &[u8]) -> Result<bool, String> {
    let mut reader = open_png(bytes, true)?;
    while let Some(row) = reader.next_row().map_err(decode_error)? {
        if row.data().chunks_exact(4).any(|pixel| pixel[3] != 255) {
            return Ok(false);
        }
    }
    reader.finish().map_err(decode_error)?;
    Ok(true)
}

pub(super) fn decode_rgba(bytes: &[u8], stored: bool) -> Result<(u32, u32, Vec<u8>), String> {
    decode_pixels(open_png(bytes, stored)?)
}

/// Decodes any PNG as 8-bit RGBA in sRGB.
fn decode_pixels(reader: Reader<BufReader<Cursor<&[u8]>>>) -> Result<(u32, u32, Vec<u8>), String> {
    let profile = color::png_profile(reader.info())?;
    let (width, height, mut rgba) = decode_samples(reader)?;
    if let Some(profile) = profile {
        color::to_srgb(&profile, &mut rgba)?;
    }
    Ok((width, height, rgba))
}

fn decode_samples(
    mut reader: Reader<BufReader<Cursor<&[u8]>>>,
) -> Result<(u32, u32, Vec<u8>), String> {
    let (width, height) = (reader.info().width, reader.info().height);
    let pixels = pixel_count(width, height) as usize;
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(4 * pixels)
        .map_err(|error| format!("cannot allocate PNG pixels: {error}"))?;
    rgba.resize(4 * pixels, 0);
    let decoded = reader.next_frame(&mut rgba).map_err(decode_error)?;
    reader.finish().map_err(decode_error)?;
    let channels = decoded.color_type.samples();
    if channels != 4 {
        for index in (0..pixels).rev() {
            let sample = &rgba[channels * index..channels * (index + 1)];
            let pixel = match *sample {
                [gray] => [gray, gray, gray, 255],
                [gray, alpha] => [gray, gray, gray, alpha],
                [red, green, blue] => [red, green, blue, 255],
                _ => return Err("PNG has an unknown pixel format".into()),
            };
            rgba[4 * index..4 * index + 4].copy_from_slice(&pixel);
        }
    }
    Ok((width, height, rgba))
}

pub(super) fn normalize_texture_png(bytes: &[u8]) -> Result<Image, String> {
    normalize_texture_png_checked(bytes, |_, _| Ok(()))
}

pub(super) fn normalize_texture_png_checked(
    bytes: &[u8],
    dimensions: impl FnOnce(u32, u32) -> Result<(), String>,
) -> Result<Image, String> {
    let reader = open_png_limited(bytes, false, |width, height| {
        validate_texture_dimensions(width, height)?;
        dimensions(width, height)
    })?;
    let (width, height, rgba) = decode_pixels(reader)?;
    encode_image(width, height, rgba)
}

pub(super) fn texture_pixel(
    bytes: &[u8],
    size: [u32; 2],
    pixel: [u32; 2],
) -> Result<[u8; 4], String> {
    let mut reader = open_png_limited(bytes, true, validate_texture_dimensions)?;
    if [reader.info().width, reader.info().height] != size
        || pixel[0] >= size[0]
        || pixel[1] >= size[1]
    {
        return Err("Stored texture pixel is outside the declared tile.".into());
    }
    let offset = pixel[0] as usize * 4;
    for y in 0..=pixel[1] {
        let row = reader
            .next_row()
            .map_err(decode_error)?
            .ok_or("Stored texture is missing pixel rows.")?;
        if y == pixel[1] {
            return row
                .data()
                .get(offset..offset + 4)
                .and_then(|sample| sample.try_into().ok())
                .ok_or_else(|| "Stored texture pixel is incomplete.".into());
        }
    }
    unreachable!("valid texture row index")
}

pub(super) fn decode_texture_png(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let reader = open_png_limited(bytes, true, validate_texture_dimensions)?;
    decode_pixels(reader).map(|(_, _, rgba)| rgba)
}

pub(super) fn normalized_png(bytes: &[u8]) -> Result<Image, String> {
    normalized_png_checked(bytes, |_, _| Ok(()))
}

fn normalized_png_checked(
    bytes: &[u8],
    check: impl FnOnce(u32, u32) -> Result<(), String>,
) -> Result<Image, String> {
    let reader = open_png_limited(bytes, false, |width, height| {
        validate_dimensions(width, height)?;
        check(width, height)
    })?;
    let (width, height, rgba) = decode_pixels(reader)?;
    encode_image(width, height, rgba)
}

fn is_white_rgb(rgba: &[u8]) -> bool {
    rgba.chunks_exact(4).all(|pixel| pixel[..3] == [255; 3])
}

pub(super) fn encode_image(width: u32, height: u32, rgba: Vec<u8>) -> Result<Image, String> {
    let white_rgb = is_white_rgb(&rgba);
    let png = encode_png(width, height, rgba)?;
    if png.len() > PNG_IMPORT_MAX_BYTES {
        return Err("normalized PNG exceeds the 16 MiB asset byte limit".into());
    }
    Ok(Image {
        png: Arc::new(png),
        white_rgb,
        width,
        height,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BlankRaster {
    id: String,
    #[serde(default, deserialize_with = "super::present")]
    background: Option<String>,
    #[serde(default, deserialize_with = "super::present")]
    board: Option<String>,
    #[serde(default, deserialize_with = "super::present")]
    width: Option<u32>,
    #[serde(default, deserialize_with = "super::present")]
    height: Option<u32>,
    #[serde(default, deserialize_with = "super::present")]
    x: Option<f64>,
    #[serde(default, deserialize_with = "super::present")]
    y: Option<f64>,
}

pub(super) fn blank_fill(background: &str) -> Result<[u8; 4], String> {
    if background == "transparent" {
        return Ok([0; 4]);
    }
    let hex = background
        .strip_prefix('#')
        .filter(|hex| hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or("raster background must be transparent or #RRGGBB")?;
    let rgb = u32::from_str_radix(hex, 16)
        .map_err(|_| "raster background must be transparent or #RRGGBB")?;
    let [_, r, g, b] = rgb.to_be_bytes();
    Ok([r, g, b, 255])
}

/// Prepared PNG or JPEG raster placement.
pub struct Placement {
    id: String,
    x: f64,
    y: f64,
    raster: Raster,
    image: Image,
}

impl Placement {
    pub(super) fn new(bytes: &[u8], id: &str, x: f64, y: f64) -> Result<Self, String> {
        Self::from_encoded(bytes, id, x, y, "PNG", normalized_png)
    }

    pub(super) fn jpeg(bytes: &[u8], id: &str, x: f64, y: f64) -> Result<Self, String> {
        Self::from_encoded(bytes, id, x, y, "JPEG", jpeg::normalized_jpeg)
    }

    fn from_encoded(
        bytes: &[u8],
        id: &str,
        x: f64,
        y: f64,
        format: &str,
        normalize: impl FnOnce(&[u8]) -> Result<Image, String>,
    ) -> Result<Self, String> {
        let image = normalize(bytes)?;
        Self::from_image(image, id, x, y).map_err(|error| format!("{format} {error}"))
    }

    fn from_image(image: Image, id: &str, x: f64, y: f64) -> Result<Self, String> {
        if !valid_layer_id(id) || !x.is_finite() || !y.is_finite() {
            return Err("placement requires a valid layer ID and finite origin".into());
        }
        if x + f64::from(image.width) <= x || y + f64::from(image.height) <= y {
            return Err("placement exceeds the coordinate precision".into());
        }
        let raster = Raster {
            asset: digest(&image.png),
            original: None,
            mask: None,
            sequence: None,
            footage: None,
            sampled_frame: None,
            smart: None,
            width: image.width,
            height: image.height,
        };
        Ok(Self {
            id: id.into(),
            x,
            y,
            raster,
            image,
        })
    }
}

impl Document {
    /// Creates a Photo project with one selected, native-size blank raster layer.
    pub fn new_photo(width: f64, height: f64, background: &str, id: &str) -> Result<Self, String> {
        let mut document = Self::new_sized(width, height)?;
        document.add_blank_raster(
            BlankRaster {
                id: id.into(),
                background: Some(background.into()),
                board: None,
                width: None,
                height: None,
                x: None,
                y: None,
            },
            &mut 0,
        )?;
        Ok(document)
    }

    pub(super) fn add_blank_raster(
        &mut self,
        options: BlankRaster,
        processed_pixels: &mut u64,
    ) -> Result<(), String> {
        let (width, height, x, y) = {
            let boards = self.artboards();
            let board = match options.board.as_deref() {
                None => &boards[0],
                Some(id) => boards
                    .iter()
                    .find(|board| board.id == id)
                    .ok_or_else(|| format!("unknown artboard {id:?}"))?,
            };
            (
                options.width.unwrap_or_else(|| board.width.round() as u32),
                options
                    .height
                    .unwrap_or_else(|| board.height.round() as u32),
                options.x.unwrap_or(board.x),
                options.y.unwrap_or(board.y),
            )
        };
        validate_dimensions(width, height)?;
        let fill = blank_fill(options.background.as_deref().unwrap_or("transparent"))?;
        let pixels = pixel_count(width, height);
        let next = batch_pixels("raster creation", *processed_pixels, pixels)?;
        let placement = Placement::from_encoded(&[], &options.id, x, y, "raster", |_| {
            encode_image(width, height, fill.repeat(pixels as usize))
        })?;
        self.apply_raster(placement)?;
        *processed_pixels = next;
        Ok(())
    }

    /// Creates a native-size document containing one selected raster layer.
    pub fn from_png(bytes: &[u8], id: &str) -> Result<Self, String> {
        let mut density = None;
        let placement = Placement::from_encoded(bytes, id, 0.0, 0.0, "PNG", |bytes| {
            let reader = open_png(bytes, false)?;
            density = reader
                .info()
                .pixel_dims
                .and_then(dimensions::PrintDensity::from_png);
            let (width, height, pixels) = decode_pixels(reader)?;
            encode_image(width, height, pixels)
        })?;
        let mut document = Self::from_raster(placement)?;
        document.print_density = density;
        Ok(document)
    }

    /// Imports a native-size JPEG as one selected raster layer with normalized orientation.
    pub fn from_jpeg(bytes: &[u8], id: &str) -> Result<Self, String> {
        Self::from_raster(Placement::jpeg(bytes, id, 0.0, 0.0)?)
    }

    fn from_raster(placement: Placement) -> Result<Self, String> {
        let mut document = Self::new(placement.image.width, placement.image.height)?;
        document.apply_raster(placement)?;
        Ok(document)
    }

    /// Returns normalized PNG bytes only for an asset referenced in this document.
    pub fn asset_png(&self, asset: &str) -> Option<&[u8]> {
        self.raster_image(asset).map(|image| image.png.as_slice())
    }

    pub(super) fn raster_png(&self, asset: &str) -> Option<Arc<Vec<u8>>> {
        self.assets
            .0
            .get(asset)
            .or_else(|| self.multicam_frame_image(asset))
            .map(|image| Arc::clone(&image.png))
    }

    fn raster_image(&self, asset: &str) -> Option<&Image> {
        self.assets
            .0
            .get(asset)
            .or_else(|| self.multicam_frame_image(asset))
            .or_else(|| {
                if !valid_digest(asset) {
                    return None;
                }
                self.layers
                    .iter()
                    .filter_map(|layer| layer.raster.as_ref()?.mask.as_ref())
                    .find_map(|mask| {
                        let source = self.assets.0.get(&mask.asset)?;
                        let feathered = mask.feathered(source).ok()??;
                        (feathered.asset == asset).then_some(&feathered.image)
                    })
            })
    }

    pub(super) fn inspected_feather_asset<'a>(&'a self, mask: &'a RasterMask) -> Option<&'a str> {
        let source = self.assets.0.get(&mask.asset)?;
        Some(mask.feathered(source).ok()??.asset.as_str())
    }

    pub(super) fn apply_raster(&mut self, placement: Placement) -> Result<(), String> {
        let Placement {
            id,
            x,
            y,
            raster,
            image,
        } = placement;
        let key = raster.asset.clone();
        self.append(raster.into_layer(id.clone(), x, y))?;
        self.assets.insert(key, image);
        if !self.assets.within_limits() {
            return Err("document exceeds the embedded PNG asset limit".into());
        }
        self.selection = Some(id);
        Ok(())
    }

    fn install_raster_image(&mut self, index: usize, image: Image) -> String {
        let raster = self.layers[index]
            .raster
            .as_mut()
            .expect("checked raster layer");
        let asset = digest(&image.png);
        self.assets.insert(asset.clone(), image);
        let previous = std::mem::replace(&mut raster.asset, asset);
        raster.original.get_or_insert_with(|| previous.clone());
        previous
    }

    pub(crate) fn refresh_raster_assets(&mut self) -> Result<(), String> {
        let mut referenced = self.assets.referenced_by(
            self.picture_layers(),
            self.sculpt_raster_references(),
            &self.photo_library,
        )?;
        if let Some(episode) = &self.episode {
            referenced.retain_episode_images(&self.assets, episode.product_images())?;
        }
        self.assets = referenced;
        Ok(())
    }

    fn prune_raster_asset(&mut self, previous: &str) {
        // Drop a superseded intermediate before running the next batch step.
        if !self
            .picture_layers()
            .filter_map(|layer| layer.raster.as_ref())
            .any(|raster| raster.references().any(|asset| asset == previous))
            && !self
                .photo_library
                .assets()
                .any(|(asset, _, _)| asset == previous)
            && !self
                .sculpt_raster_references()
                .any(|(asset, _, _)| asset == previous)
            && !self.episode.as_ref().is_some_and(|episode| {
                episode
                    .product_images()
                    .any(|(asset, _, _)| asset == previous)
            })
        {
            self.assets.0.remove(previous);
            self.assets.1.remove(previous);
        }
    }

    pub(super) fn write_raster_defs(
        &self,
        output: &mut String,
        visible: &HashSet<&str>,
        mut native_assets: Option<&mut NativeRasterAssets>,
    ) -> Result<RasterIds, String> {
        let embedded = native_assets.is_none();
        let ids: HashSet<_> = self
            .layers
            .iter()
            .map(|layer| layer.id.as_str())
            .chain(self.groups.iter().map(|group| group.id.as_str()))
            .collect();
        let mut bindings = RasterIds::default();
        let mut masks = Vec::new();
        let mut derivatives = BTreeMap::new();
        let mut graded_images = BTreeMap::new();
        let mut grade_pixels = 0;
        let mut embedded_grade_bytes = 0;

        for (index, (layer, raster)) in self
            .layers
            .iter()
            .filter(|layer| visible.contains(layer.id.as_str()))
            .filter_map(|layer| Some((layer, layer.raster.as_ref()?)))
            .enumerate()
        {
            let bind_image =
                |images: &mut BTreeMap<String, String>, asset: &str, mut id: String| {
                    while ids.contains(id.as_str()) {
                        id.push('_');
                    }
                    images.entry(asset.to_owned()).or_insert(id);
                };
            if let Some(asset) = self.multicam_display_asset(&layer.id) {
                bind_image(
                    &mut bindings.images,
                    asset,
                    format!("_liris_raster_{index}"),
                );
                bindings
                    .layer_images
                    .insert(layer.id.clone(), asset.to_owned());
                continue;
            }
            let grade = layer
                .clip_grade
                .filter(|grade| self.symbol_frame.is_some() && !grade.is_neutral());
            if grade.is_some() {
                grade_pixels += raster.pixels();
                if grade_pixels > crate::timeline::clip_grade::MAX_FRAME_GRADE_PIXELS {
                    return Err(
                        "Frame exceeds the eight-million-pixel clip grade work limit".into(),
                    );
                }
            }
            if raster.footage.is_some() {
                let key = if let Some(native) = native_assets.as_deref_mut() {
                    native.footage_asset(self, layer, grade)?
                } else {
                    // An editor must still open a project whose recording is absent.
                    let key = raster.footage_key().expect("footage clock");
                    if let Ok(image) = self.footage_image(raster, grade) {
                        embedded_grade_bytes += image.png.len() as u64;
                        if embedded_grade_bytes > super::MAX_FILE_BYTES {
                            return Err("Footage pictures exceed the 32 MiB SVG limit".into());
                        }
                        graded_images.insert(key.clone(), image);
                        key
                    } else {
                        raster.asset.clone()
                    }
                };
                bind_image(&mut bindings.images, &key, format!("_liris_raster_{index}"));
                bindings.layer_images.insert(layer.id.clone(), key);
                continue;
            }
            if let Some(grade) = grade {
                let key = if let Some(native) = native_assets.as_deref_mut() {
                    native.graded_asset(self, raster, grade)?
                } else {
                    let key = grade_asset_key(raster, grade);
                    if !graded_images.contains_key(&key) {
                        let image = graded_image(self, raster, grade)?;
                        embedded_grade_bytes += image.png.len() as u64;
                        if embedded_grade_bytes > super::MAX_FILE_BYTES {
                            return Err("Clip grade exceeds the 32 MiB transient PNG limit".into());
                        }
                        graded_images.insert(key.clone(), image);
                    }
                    key
                };
                bind_image(&mut bindings.images, &key, format!("_liris_raster_{index}"));
                bindings.layer_images.insert(layer.id.clone(), key);
            } else if let Some(native) = native_assets.as_deref_mut()
                && let Some(mask) = raster.mask.as_ref().filter(|mask| mask.active())
            {
                let key = native.masked_asset(self, raster, mask)?;
                bind_image(&mut bindings.images, &key, format!("_liris_raster_{index}"));
                bindings.layer_images.insert(layer.id.clone(), key);
                continue;
            }
            if grade.is_none() {
                bind_image(
                    &mut bindings.images,
                    raster.display_asset(),
                    format!("_liris_raster_{index}"),
                );
            }
            if let Some(mask) = raster.mask.as_ref().filter(|mask| mask.active()) {
                let source = self
                    .assets
                    .0
                    .get(&mask.asset)
                    .ok_or("missing raster mask asset")?;
                let asset = if let Some(feathered) = mask.feathered(source)? {
                    derivatives.insert(feathered.asset.as_str(), &feathered.image);
                    feathered.asset.as_str()
                } else {
                    &mask.asset
                };
                bind_image(
                    &mut bindings.images,
                    asset,
                    format!("_liris_mask_image_{index}"),
                );
                let mut id = format!("_liris_alpha_mask_{index}");
                while ids.contains(id.as_str()) {
                    id.push('_');
                }
                bindings.masks.insert(layer.id.clone(), id);
                masks.push((layer.id.as_str(), raster, mask, asset));
            }
        }
        if bindings.images.is_empty() {
            return Ok(bindings);
        }
        output.push_str("  <defs>\n");
        for (digest, id) in &bindings.images {
            let image = native_assets
                .as_deref()
                .and_then(|native| {
                    native
                        .images
                        .get(digest)
                        .or_else(|| native.grades.get(digest))
                        .or_else(|| native.footage.get(digest).map(|decoded| &decoded.header))
                })
                .or_else(|| graded_images.get(digest))
                .or_else(|| derivatives.get(digest.as_str()).copied())
                .or_else(|| self.assets.0.get(digest))
                .or_else(|| self.multicam_frame_image(digest))
                .ok_or("missing raster SVG asset")?;
            write!(
                output,
                "  <image id=\"{id}\" width=\"{}\" height=\"{}\"",
                image.width, image.height
            )
            .expect("writing to a String is infallible");
            // The renderer can use a reduced copy, which must fill the same area.
            output.push_str(if embedded {
                " href=\""
            } else {
                " preserveAspectRatio=\"none\" href=\""
            });
            if embedded {
                write!(
                    output,
                    "data:image/png;base64,{}",
                    Base64Display::new(&image.png, &STANDARD)
                )
                .expect("writing to a String is infallible");
            } else {
                write!(output, "{RENDER_ASSET_PREFIX}{digest}")
                    .expect("writing to a String is infallible");
            }
            output.push_str("\"/>\n");
        }
        for (layer, raster, mask, asset) in masks {
            mask.write_svg(
                output,
                &bindings.masks[layer],
                &bindings.images[asset],
                raster.width,
                raster.height,
            );
        }
        output.push_str("  </defs>\n");
        Ok(bindings)
    }
}

impl Layer {
    pub(super) fn write_raster_svg(&self, output: &mut String, ids: &RasterIds) {
        let raster = self.raster.as_ref().expect("validated raster layer");
        let asset = ids
            .layer_images
            .get(&self.id)
            .map_or(raster.display_asset(), String::as_str);
        let image_id = &ids.images[asset];
        write!(
            output,
            "  <use id=\"{}\" href=\"#{image_id}\" opacity=\"{}\" transform=\"",
            self.id, self.opacity
        )
        .expect("writing to a String is infallible");
        if let Some(matrix) = self.transform {
            matrix.write_svg(output);
            output.push(' ');
        }
        let (sx, sy) = (
            self.width / f64::from(raster.width),
            self.height / f64::from(raster.height),
        );
        write!(
            output,
            "translate({} {}) scale({sx} {sy})\"",
            self.x, self.y
        )
        .expect("writing to a String is infallible");
        if let Some(mask_id) = ids.masks.get(&self.id) {
            write!(output, " mask=\"url(#{mask_id})\"").expect("writing to a String is infallible");
        }
        super::presentation::write_name(self.name.as_deref(), output);
        self.blend.write_layer(output);
        output.push_str("/>\n");
    }
}

#[cfg(test)]
mod tests {
    use resvg::tiny_skia::Pixmap;
    use serde_json::json;

    use super::*;

    fn png(color: ColorType, width: u32, height: u32, data: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, width, height);
        encoder.set_color(color);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(data).unwrap();
        writer.finish().unwrap();
        bytes
    }

    fn asset_id(document: &Document) -> String {
        document.inspect()["layers"][0]["raster"]["asset"]
            .as_str()
            .unwrap()
            .into()
    }

    #[test]
    fn normalizes_rgb_and_straight_rgba_and_exposes_only_metadata_in_inspection() {
        let rgb = png(ColorType::Rgb, 2, 1, &[0x23, 0x52, 0xab, 32, 17, 81]);
        let rgba = png(
            ColorType::Rgba,
            2,
            1,
            &[0x23, 0x52, 0xab, 255, 32, 17, 81, 255],
        );
        let mut doc = Document::from_png(&rgb, "tile").unwrap();
        let asset = asset_id(&doc);
        assert_eq!(
            asset,
            asset_id(&Document::from_png(&rgba, "another").unwrap())
        );
        let state = doc.inspect();
        assert!(state.get("assets").is_none());
        assert_eq!(state["layers"][0]["kind"], "raster");
        assert_eq!(
            state["layers"][0]["raster"],
            json!({"asset":asset,"width":2,"height":1})
        );
        assert_eq!(state["selection"], "tile");
        assert_eq!(state["width"], 2);
        let bytes = doc.asset_png(&asset).unwrap();
        let mut reader = open_png(bytes, true).unwrap();
        let mut decoded = [0; 8];
        reader.next_frame(&mut decoded).unwrap();
        assert_eq!(decoded, [0x23, 0x52, 0xab, 255, 32, 17, 81, 255]);

        let stored = serde_json::to_value(&doc).unwrap();
        assert_eq!(stored["assets"].as_array().unwrap().len(), 1);
        let reopened: Document = serde_json::from_value(stored).unwrap();
        assert_eq!(reopened.inspect(), doc.inspect());
        assert_eq!(reopened.asset_png(&asset), doc.asset_png(&asset));

        doc.edit(&[
            json!({"op":"duplicate","id":"tile","new_id":"copy"}),
            json!({"op":"delete","id":"tile"}),
        ])
        .unwrap();
        assert!(doc.asset_png(&asset).is_some());
        doc.edit(&[json!({"op":"delete","id":"copy"})]).unwrap();
        assert!(doc.asset_png(&asset).is_none());
        assert!(serde_json::to_value(&doc).unwrap().get("assets").is_none());
    }

    #[test]
    fn composites_raster_layers_with_vector_artwork_and_retains_transforms() {
        let mut doc = Document::new(8, 6).unwrap();
        doc.edit(&[json!({"op":"create","id":"background","kind":"rectangle","x":0,"y":0,"width":8,"height":6,"fill":"#ffffff"})])
            .unwrap();
        let image = png(ColorType::Rgba, 2, 1, &[220, 20, 40, 255, 10, 190, 80, 0]);
        doc.apply_raster(Placement::new(&image, "tile", 1.0, 0.0).unwrap())
            .unwrap();
        doc.edit(&[
            json!({"op":"set","id":"tile","width":4,"height":2,"opacity":0.5}),
            json!({"op":"transform","id":"tile","matrix":[1,0,0,1,1,1]}),
            json!({"op":"duplicate","id":"tile","new_id":"copy"}),
            json!({"op":"move","id":"copy","x":1,"y":3}),
        ])
        .unwrap();
        let svg = doc.svg().unwrap();
        assert_eq!(svg.matches("data:image/png;base64,").count(), 1);
        assert!(svg.contains("id=\"tile\""));
        assert!(svg.contains("matrix(1 0 0 1 1 1) translate(1 0) scale(2 2)"));
        assert_eq!(doc.bounds("tile").unwrap().width, 4.0);
        let image = Pixmap::decode_png(&doc.render_png(None, 1, None).unwrap()).unwrap();
        let pixel = |x, y| {
            let color = image.pixel(x, y).unwrap();
            [color.red(), color.green(), color.blue(), color.alpha()]
        };
        assert_eq!(pixel(0, 0), [255, 255, 255, 255]);
        for actual in [pixel(2, 1), pixel(2, 4)] {
            for (value, nominal) in actual.into_iter().zip([237_u8, 137, 147, 255]) {
                assert!(value.abs_diff(nominal) <= 5, "{actual:?}");
            }
        }
        assert_eq!(pixel(5, 1), [255, 255, 255, 255]);

        doc.edit(&[
            json!({"op":"set","id":"tile","locked":true}),
            json!({"op":"set","id":"copy","visible":false}),
        ])
        .unwrap();
        let before = doc.inspect();
        for edit in [
            json!({"op":"move","id":"tile","x":2,"y":4}),
            json!({"op":"set","id":"copy","fill":"#aaa"}),
            json!({"op":"set","id":"copy","stroke_width":1}),
            json!({"op":"set","id":"copy","fill_rule":"evenodd"}),
            json!({"op":"create","id":"raw","kind":"raster","x":0,"y":0,"width":8,"height":6}),
            json!({"op":"boolean","id":"merged","mode":"union","members":["background","copy"]}),
        ] {
            assert!(doc.edit(&[edit]).is_err());
            assert_eq!(doc.inspect(), before);
        }
    }

    #[test]
    fn raster_content_can_be_clipped_by_vector_geometry() {
        let image = png(ColorType::Rgb, 4, 3, &[255, 0, 0].repeat(12));
        let mut doc = Document::from_png(&image, "pixels").unwrap();
        doc.edit(&[
            json!({"op":"create","id":"clip","kind":"rectangle","x":1,"y":0,"width":2,"height":3}),
            json!({"op":"group","id":"group","members":["clip","pixels"]}),
        ])
        .unwrap();
        assert!(
            doc.edit(&[json!({"op":"clip","id":"group","mask":"pixels"})])
                .unwrap_err()
                .contains("raster layers")
        );
        doc.edit(&[json!({"op":"clip","id":"group","mask":"clip"})])
            .unwrap();
        let pixmap = Pixmap::decode_png(&doc.render_png(None, 1, None).unwrap()).unwrap();
        assert_eq!(pixmap.pixel(0, 1).unwrap().alpha(), 0);
        assert_eq!(pixmap.pixel(1, 1).unwrap().red(), 255);
        assert_eq!(pixmap.pixel(2, 1).unwrap().red(), 255);
        assert_eq!(pixmap.pixel(3, 1).unwrap().alpha(), 0);
    }

    #[test]
    fn expands_truecolor_transparency_to_straight_rgba() {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 2, 1);
        encoder.set_color(ColorType::Rgb);
        encoder.set_trns(vec![0, 1, 0, 2, 0, 3]);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[1, 2, 3, 9, 8, 7]).unwrap();
        writer.finish().unwrap();
        let doc = Document::from_png(&bytes, "alpha").unwrap();
        let mut reader = open_png(doc.asset_png(&asset_id(&doc)).unwrap(), true).unwrap();
        let mut decoded = [0; 8];
        reader.next_frame(&mut decoded).unwrap();
        assert_eq!(decoded, [1, 2, 3, 0, 9, 8, 7, 255]);
    }

    #[test]
    fn rejects_invalid_pngs_and_corrupted_asset_metadata() {
        let rgba = png(ColorType::Rgba, 1, 1, &[70, 12, 245, 128]);
        let grayscale = png(ColorType::Grayscale, 1, 1, &[12]);
        let gray = Document::from_png(&grayscale, "gray").unwrap();
        let (_, _, pixel) = decode_rgba(gray.asset_png(&asset_id(&gray)).unwrap(), true).unwrap();
        assert_eq!(pixel, [12, 12, 12, 255]);
        assert!(Document::from_png(&rgba[..rgba.len() - 1], "cut").is_err());
        assert!(Document::from_png(&[0; 12], "bad").is_err());
        assert!(Document::from_png(&rgba, "@selection").is_err());
        let mut extra = rgba.clone();
        extra.push(0);
        assert!(Document::from_png(&extra, "extra").is_err());
        let doc = Document::from_png(&rgba, "ok").unwrap();
        let asset = asset_id(&doc);
        let bytes = doc.asset_png(&asset).unwrap();
        let mut reader = open_png(bytes, true).unwrap();
        let mut decoded = [0; 4];
        reader.next_frame(&mut decoded).unwrap();
        assert_eq!(decoded, [70, 12, 245, 128]);

        let stored = serde_json::to_value(doc).unwrap();
        let mut invalid = stored.clone();
        invalid["layers"][0]["raster"]["width"] = json!(2);
        assert!(
            serde_json::from_value::<Document>(invalid)
                .unwrap_err()
                .to_string()
                .contains("dimensions")
        );
        let mut invalid = stored.clone();
        invalid["assets"][0]["png"] = json!("YWJj");
        assert!(
            serde_json::from_value::<Document>(invalid)
                .unwrap_err()
                .to_string()
                .contains("digest")
        );
        let mut invalid = stored;
        let assets = invalid["assets"].as_array_mut().unwrap();
        assets.push(assets[0].clone());
        assert!(
            serde_json::from_value::<Document>(invalid)
                .unwrap_err()
                .to_string()
                .contains("duplicate")
        );
    }
    #[test]
    fn blank_rasters_follow_board_origin_rounding_and_overrides() {
        let mut doc = Document::new_photo(12.5, 8.49, "#345678", "photo").unwrap();
        assert_eq!(doc.artboards()[0].width, 12.5);
        let first = &doc.inspect()["layers"][0];
        assert_eq!(
            (
                first["raster"]["width"].as_u64(),
                first["raster"]["height"].as_u64()
            ),
            (Some(13), Some(8))
        );
        assert_eq!(
            decode_rgba(
                doc.asset_png(first["raster"]["asset"].as_str().unwrap())
                    .unwrap(),
                true
            )
            .unwrap()
            .2,
            [52, 86, 120, 255].repeat(104)
        );
        doc.edit(&[
            serde_json::json!({"op":"add_board","id":"small","name":"Small","x":-2.25,"y":5.5,"width":7.5,"height":8.75}),
            serde_json::json!({"op":"add_raster","id":"paper","board":"small","x":9.75,"height":2}),
            serde_json::json!({"op":"add_raster","id":"same","board":"small","height":2}),
        ]).unwrap();
        let state = doc.inspect();
        let paper = &state["layers"][1];
        let same = &state["layers"][2];
        assert_eq!(paper["raster"], same["raster"]);
        assert_eq!(paper["raster"]["width"], 8);
        assert_eq!(paper["raster"]["height"], 2);
        assert_eq!(paper["x"], 9.75);
        assert_eq!(same["x"], -2.25);
        assert_eq!(same["y"], 5.5);
        assert_eq!(state["selection"], "same");
        let asset = same["raster"]["asset"].as_str().unwrap();
        assert_eq!(
            decode_rgba(doc.asset_png(asset).unwrap(), true).unwrap().2,
            vec![0; 64]
        );
        assert!(
            doc.edit(&[serde_json::json!({"op":"add_raster","id":"invalid","width":2.5})])
                .is_err()
        );
        assert!(
            doc.edit(&[serde_json::json!({"op":"add_raster","id":"invalid","board":"missing"})])
                .is_err()
        );
        assert!(
            doc.edit(&[serde_json::json!({"op":"add_raster","id":"invalid","width":0})])
                .is_err()
        );
        assert_eq!(doc.inspect(), state);
        let loaded: Document = serde_json::from_value(serde_json::to_value(&doc).unwrap()).unwrap();
        assert_eq!(loaded.inspect(), state);
    }
}
