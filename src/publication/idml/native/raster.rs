//! Opt-in exports of stored renditions of verified, page-placed graphics.

use std::path::Path;

use serde::Serialize;

use super::{DOCUMENT, Index, NativeResult, Profile, assets, read_pages};
use crate::raster::{depth::validate_cached_tiff, validate_cached_jpeg};

const IMAGE: u32 = 0x1702;
const RENDITION: u32 = 0x1708;
const BYTE_STREAM: u32 = 0x0129;
const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_SIDE: u32 = 2048;
const MAX_PIXELS: u64 = 2_000_000;
const UNSUPPORTED: &str =
    "No supported cached JPEG or TIFF rendition for this verified page graphic.";

#[derive(Clone, Debug, Serialize)]
pub struct NativeCachedRasterInfo {
    pub graphic_uid: u32,
    pub rendition_uid: u32,
    pub bytes: usize,
    pub media_type: &'static str,
    pub source_width: u32,
    pub source_height: u32,
    pub width: u32,
    pub height: u32,
    pub reduced_proxy: bool,
}

pub struct NativeCachedRaster {
    info: NativeCachedRasterInfo,
    bytes: Vec<u8>,
}

impl NativeCachedRaster {
    pub fn info(&self) -> &NativeCachedRasterInfo {
        &self.info
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    pub fn write_file(&self, path: &Path) -> Result<usize, String> {
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or("");
        let valid = if self.info.media_type == "image/jpeg" {
            extension.eq_ignore_ascii_case("jpg") || extension.eq_ignore_ascii_case("jpeg")
        } else {
            extension.eq_ignore_ascii_case("tif") || extension.eq_ignore_ascii_case("tiff")
        };
        if !valid {
            return Err(format!(
                "Cached rendition output requires a new .{} file or stdout",
                self.info.extension()
            ));
        }
        crate::project::store(path, &self.bytes, false).map_err(|error| error.to_string())?;
        Ok(self.bytes.len())
    }
}

impl NativeCachedRasterInfo {
    pub fn extension(&self) -> &'static str {
        if self.media_type == "image/jpeg" {
            "jpg"
        } else {
            "tiff"
        }
    }
}

pub fn extract_indesign_cached_raster(
    bytes: &[u8],
    graphic_uid: u32,
) -> Result<NativeCachedRaster, String> {
    extract(bytes, graphic_uid, None).map_err(str::to_owned)
}

pub(in crate::publication) fn verify_cached_artwork(
    bytes: &[u8],
    slot_index: usize,
    expected: &crate::publication::idml::NativeAssetPlacement,
) -> Result<NativeCachedRaster, String> {
    extract(bytes, expected.graphic_uid, Some((slot_index, expected))).map_err(str::to_owned)
}

pub(in crate::publication) fn verify_cached_artworks<'a>(
    bytes: &[u8],
    bindings: impl IntoIterator<Item = (usize, &'a crate::publication::idml::NativeAssetPlacement)>,
    mut cancelled: impl FnMut() -> bool,
) -> Result<Vec<Result<NativeCachedRaster, String>>, String> {
    let (index, links) = verified_links(bytes).map_err(str::to_owned)?;
    bindings
        .into_iter()
        .map(|(slot, expected)| {
            if cancelled() {
                return Err("Native artwork review was cancelled".into());
            }
            Ok(verified_binding(&index, &links, slot, expected).map_err(str::to_owned))
        })
        .collect()
}

fn verified_links(
    bytes: &[u8],
) -> NativeResult<(Index<'_>, Vec<crate::publication::idml::IdmlLinkedAsset>)> {
    let (index, _) = Index::open(bytes)?;
    let document = index.object(1, DOCUMENT)?;
    let profile = index.profile;
    let spreads = profile.list(profile.component(&document, 0x501)?, 64)?;
    let pages = read_pages(&index, &spreads)?;
    let (links, _) = assets::scan(&index, &document, &pages)?;
    Ok((index, links))
}

fn verified_binding(
    index: &Index<'_>,
    links: &[crate::publication::idml::IdmlLinkedAsset],
    slot: usize,
    expected: &crate::publication::idml::NativeAssetPlacement,
) -> NativeResult<NativeCachedRaster> {
    if links
        .get(slot)
        .and_then(|link| link.native_placement.as_ref())
        != Some(expected)
        || links
            .iter()
            .filter(|link| {
                link.native_placement.as_ref().is_some_and(|place| {
                    place.graphic_uid == expected.graphic_uid
                        || place.frame_uid == expected.frame_uid
                })
            })
            .count()
            != 1
    {
        return Err("The native graphic record does not match this verified artwork slot");
    }
    read(index, expected.graphic_uid, true)
}

fn extract(
    bytes: &[u8],
    graphic_uid: u32,
    binding: Option<(usize, &crate::publication::idml::NativeAssetPlacement)>,
) -> NativeResult<NativeCachedRaster> {
    let (index, links) = verified_links(bytes)?;
    if let Some((slot, expected)) = binding {
        return verified_binding(&index, &links, slot, expected);
    }
    if !links.iter().any(|link| {
        link.native_placement
            .as_ref()
            .is_some_and(|place| place.graphic_uid == graphic_uid)
    }) {
        return Err(UNSUPPORTED);
    }
    read(&index, graphic_uid, true)
}

pub(super) fn read(
    index: &Index<'_>,
    graphic_uid: u32,
    decode: bool,
) -> NativeResult<NativeCachedRaster> {
    let profile = index.profile;
    let graphic = index.object(graphic_uid, IMAGE)?;
    let [source_width, source_height] =
        dimensions(profile, profile.component(&graphic, RENDITION)?)?;
    let rendition_uid = field(profile, profile.component(&graphic, 0x170d)?)?;
    let rendition = index.object(rendition_uid, RENDITION)?;
    let [width, height] = dimensions(profile, profile.component(&rendition, RENDITION)?)?;
    if width > MAX_SIDE
        || height > MAX_SIDE
        || width > source_width
        || height > source_height
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err(UNSUPPORTED);
    }
    let stream_uid = field(profile, profile.component(&rendition, 0x119)?)?;
    let bytes = index.object_limited(stream_uid, BYTE_STREAM, MAX_BYTES)?;
    let media_type = if bytes.starts_with(b"\xff\xd8\xff") {
        validate_cached_jpeg(&bytes, (width, height), decode).map_err(|_| UNSUPPORTED)?;
        "image/jpeg"
    } else if bytes.starts_with(b"II\x2a\0") || bytes.starts_with(b"MM\0\x2a") {
        validate_cached_tiff(&bytes, width, height, decode).map_err(|_| UNSUPPORTED)?;
        "image/tiff"
    } else {
        return Err(UNSUPPORTED);
    };
    Ok(NativeCachedRaster {
        info: NativeCachedRasterInfo {
            graphic_uid,
            rendition_uid,
            bytes: bytes.len(),
            media_type,
            source_width,
            source_height,
            width,
            height,
            reduced_proxy: width < source_width || height < source_height,
        },
        bytes,
    })
}

fn field(profile: Profile, bytes: &[u8]) -> NativeResult<u32> {
    if bytes.len() != 4 {
        return Err(UNSUPPORTED);
    }
    profile.u32(bytes, 0)
}

fn dimensions(profile: Profile, bytes: &[u8]) -> NativeResult<[u32; 2]> {
    let count = profile.u32(bytes, 0)?;
    if !(2..=64).contains(&count) {
        return Err(UNSUPPORTED);
    }
    let mut input = &bytes[4..];
    let mut dimensions = [0; 2];
    for _ in 0..count {
        let tag = profile.u32(input, 0)?;
        let len = profile.u32(input, 4)? as usize;
        let (value, rest) = input
            .get(9..)
            .and_then(|rest| rest.split_at_checked(len))
            .ok_or(UNSUPPORTED)?;
        if matches!(tag, 0x64 | 0x65) {
            let dimension = &mut dimensions[(tag - 0x64) as usize];
            if *dimension != 0 || input[8] != 0 {
                return Err(UNSUPPORTED);
            }
            *dimension = field(profile, value)?;
            if !(1..=65_535).contains(dimension) {
                return Err(UNSUPPORTED);
            }
        }
        input = rest;
    }
    if dimensions.contains(&0) || input != [0; 4] {
        return Err(UNSUPPORTED);
    }
    Ok(dimensions)
}
