//! Verified source locations for graphics that editable text recovery omits.

use super::{
    BAD, FRAME, Index, Layout, NativePage, NativeResult, PT_PER_MM, Profile, frame_ancestors,
    rectangle,
};
use crate::publication::idml::{IdmlLinkedAsset, NativeAssetPlacement};
use std::collections::BTreeSet;

const IMAGE: u32 = 0x1702;
const PDF: u32 = 0x2501;
const RESOURCE: u32 = 0x8c41;
const LINK: u32 = 0x8c42;
const LEGACY_LINK: u32 = 0x8c01;
const MAX_ASSETS: usize = 128;

pub(super) fn inspect(
    index: &Index<'_>,
    document: &[u8],
    pages: &[NativePage],
    model: &mut Layout,
) {
    let Ok((mut assets, omitted)) = scan(index, document, pages) else {
        model.warnings.insert("Native graphic link metadata exceeds the verified recovery profile. Graphic assets are omitted.".into());
        return;
    };
    for asset in &mut assets {
        let Some(placement) = &asset.native_placement else {
            continue;
        };
        asset.native_image_geometry = native_image_geometry(index, placement);
        if let Ok(raster) = super::raster::read(index, placement.graphic_uid, false) {
            asset.cached_rendition = Some(raster.info().clone());
        }
    }
    if !assets.is_empty() {
        model.warnings.insert("Verified page graphic links retain their source frame bounds for explicit PNG or JPEG resolution. Graphic pixels are omitted until you provide a replacement. Asset locations are never opened.".into());
    }
    if assets.iter().any(|asset| {
        asset
            .native_image_geometry
            .as_ref()
            .and_then(crate::raster::NativeImageGeometry::viewport)
            .is_some()
    }) {
        model.warnings.insert("Verified native raster viewports retain scale and offset for explicit replacement or supported JPEG and TIFF caches. Supported legacy clipping contours preserve transparent holes and curves in restored pixels.".into());
    }
    if assets.iter().any(|asset| {
        matches!(
            asset.native_image_geometry,
            Some(crate::raster::NativeImageGeometry::UnsupportedClipping)
        )
    }) {
        model.warnings.insert(
            "Native clipping paths outside the verified recovery profile stay unresolved.".into(),
        );
    }
    if omitted != 0 {
        model.warnings.insert(format!(
            "Omitted {omitted} native graphic link records with unsupported metadata or placement."
        ));
    }
    model.linked_assets = assets;
}

pub(super) fn native_image_geometry(
    index: &Index<'_>,
    placement: &NativeAssetPlacement,
) -> Option<crate::raster::NativeImageGeometry> {
    if index.kind(placement.graphic_uid) != Some(IMAGE) {
        return None;
    }
    let graphic = index.object(placement.graphic_uid, IMAGE).ok()?;
    let frame = index.object(placement.frame_uid, FRAME).ok()?;
    super::crop::inspect(index.profile, &graphic, &frame)
}

pub(super) fn scan(
    index: &Index<'_>,
    document: &[u8],
    pages: &[NativePage],
) -> NativeResult<(Vec<IdmlLinkedAsset>, usize)> {
    match index.profile {
        Profile::Cs6 => cs6_links(index, document, pages),
        Profile::Legacy => legacy_links(index, document, pages),
    }
}

fn cs6_links(
    index: &Index<'_>,
    document: &[u8],
    pages: &[NativePage],
) -> NativeResult<(Vec<IdmlLinkedAsset>, usize)> {
    let profile = index.profile;
    let Some(manifest) = profile.find_component(document, 0x8c91)? else {
        return Ok((Vec::new(), 0));
    };
    let resources = profile.list(manifest, MAX_ASSETS)?;
    let link_list = manifest.get(4 + resources.len() * 4..).ok_or(BAD)?;
    let links = profile.list(link_list, MAX_ASSETS)?;
    Ok(collect_links(&links, |uid| {
        cs6_link(index, &resources, uid, pages)
    }))
}

fn cs6_link(
    index: &Index<'_>,
    resources: &[u32],
    link_uid: u32,
    pages: &[NativePage],
) -> NativeResult<IdmlLinkedAsset> {
    let profile = index.profile;
    let link = index.object(link_uid, LINK)?;
    let info = profile.component(&link, 0x8c9b)?;
    if profile.u32(info, 4)? != 0x0101 || profile.u32(info, 12)? != 1 {
        return Err(BAD);
    }
    let resource_uid = profile.u32(info, 8)?;
    let graphic_uid = profile.u32(info, 16)?;
    if !resources.contains(&resource_uid) {
        return Err(BAD);
    }
    let kind = match index.kind(graphic_uid) {
        Some(kind @ (IMAGE | PDF)) => kind,
        _ => return Err(BAD),
    };
    let graphic = index.object(graphic_uid, kind)?;
    let backlinks = profile.component(&graphic, 0x8cbc)?;
    if profile.u32(backlinks, 0)? != 0x0101
        || profile.list(backlinks.get(4..).ok_or(BAD)?, 16)? != [link_uid]
    {
        return Err(BAD);
    }
    let (format, name) = cs6_resource(index, resource_uid)?;
    if (kind == PDF) != (format == "Adobe Portable Document Format (PDF)") {
        return Err(BAD);
    }
    let placement = placement(index, &graphic, pages, graphic_uid, resource_uid, link_uid)?;
    Ok(asset(format, name, placement))
}

fn cs6_resource(index: &Index<'_>, uid: u32) -> NativeResult<(&'static str, String)> {
    let object = index.object(uid, RESOURCE)?;
    let info = index.profile.component(&object, 0x8c92)?;
    if info.first() != Some(&1) {
        return Err(BAD);
    }
    let length = index.profile.u32(info, 1)? as usize;
    if !(1..=4096).contains(&length) {
        return Err(BAD);
    }
    let uri = ascii(info.get(5..5 + length).ok_or(BAD)?)?;
    let name = uri
        .strip_prefix("file:")
        .and_then(|path| path.rsplit_once('/'))
        .map(|(_, name)| name)
        .ok_or(BAD)?;
    let fields = info.get(5 + length..).ok_or(BAD)?;
    let identity_length = index.profile.u32(fields, 16)? as usize;
    if identity_length > 512
        || index.profile.u16(fields, 20)? != (0x4000 | identity_length as u16)
        || fields.get(38 + identity_length..41 + identity_length) != Some(&[1, 2, 0])
    {
        return Err(BAD);
    }
    let kind = fields.get(41 + identity_length..).ok_or(BAD)?;
    let (format, checked_name) = (format_string(index.profile, kind)?, basename(name)?);
    Ok((format, checked_name))
}

fn format_string(profile: Profile, bytes: &[u8]) -> NativeResult<&'static str> {
    let length = usize::from(profile.u16(bytes, 0)?);
    if profile.u16(bytes, 2)? != (0x4000 | length as u16) || bytes.len() != 4 + length {
        return Err(BAD);
    }
    match bytes.get(4..) {
        Some(b"Adobe Portable Document Format (PDF)") => Ok("Adobe Portable Document Format (PDF)"),
        Some(b"Portable Network Graphics (PNG)") => Ok("Portable Network Graphics (PNG)"),
        Some(b"JPEG") => Ok("JPEG"),
        _ => Err(BAD),
    }
}

fn legacy_links(
    index: &Index<'_>,
    document: &[u8],
    pages: &[NativePage],
) -> NativeResult<(Vec<IdmlLinkedAsset>, usize)> {
    let profile = index.profile;
    let Some(manifest) = profile.find_component(document, 0x8c01)? else {
        return Ok((Vec::new(), 0));
    };
    let links = profile.list(manifest, MAX_ASSETS)?;
    Ok(collect_links(&links, |uid| legacy_link(index, uid, pages)))
}

fn collect_links(
    links: &[u32],
    mut read: impl FnMut(u32) -> NativeResult<IdmlLinkedAsset>,
) -> (Vec<IdmlLinkedAsset>, usize) {
    let mut assets = Vec::new();
    let mut seen = BTreeSet::new();
    for uid in links.iter().copied() {
        if let Ok(asset) = read(uid)
            && asset
                .native_placement
                .as_ref()
                .is_some_and(|p| seen.insert(p.graphic_uid))
        {
            assets.push(asset);
        }
    }
    let omitted = links.len() - assets.len();
    (assets, omitted)
}

fn legacy_link(index: &Index<'_>, uid: u32, pages: &[NativePage]) -> NativeResult<IdmlLinkedAsset> {
    let profile = index.profile;
    let link = index.object(uid, LEGACY_LINK)?;
    let graphic_uid = profile.u32(profile.component(&link, 0x8c2a)?, 0)?;
    let graphic = index.object(graphic_uid, IMAGE)?;
    if profile.u32(profile.component(&graphic, 0x8c1b)?, 0)? != uid {
        return Err(BAD);
    }
    let info = profile.component(&link, 0x8c04)?;
    if info.get(20..25) != Some(b"TIFF\x02") {
        return Err(BAD);
    }
    let length = profile.u32(info, 25)? as usize;
    if !(1..=120).contains(&length) || profile.u16(info, 29)? != (0x4000 | length as u16) {
        return Err(BAD);
    }
    let name = basename(ascii(info.get(31..31 + length).ok_or(BAD)?)?)?;
    let place = placement(index, &graphic, pages, graphic_uid, uid, uid)?;
    Ok(asset("TIFF", name, place))
}

fn asset(format: &str, name: String, placement: NativeAssetPlacement) -> IdmlLinkedAsset {
    IdmlLinkedAsset {
        match_name: Some(name.clone()),
        source_group: (placement.resource_uid != 0).then_some(placement.resource_uid),
        name,
        format: format.into(),
        embedded: false,
        native_placement: Some(placement),
        idml_placement: None,
        cached_rendition: None,
        native_image_geometry: None,
    }
}

fn placement(
    index: &Index<'_>,
    graphic: &[u8],
    pages: &[NativePage],
    graphic_uid: u32,
    resource_uid: u32,
    link_uid: u32,
) -> NativeResult<NativeAssetPlacement> {
    let profile = index.profile;
    let tree = profile.component(graphic, 0x15b)?;
    let spread = profile.u32(tree, 0)?;
    let frame_uid = profile.u32(tree, 4)?;
    let frame = index.object(frame_uid, FRAME)?;
    let parent = profile.component(&frame, 0x15b)?;
    if profile.u32(parent, 0)? != spread
        || profile.list(parent.get(8..).ok_or(BAD)?, 16)? != [graphic_uid]
    {
        return Err(BAD);
    }
    let [dx, dy] = profile.translation(profile.component(&frame, 0x151)?)?;
    let [gx, gy] = frame_ancestors(index, spread, frame_uid, profile.u32(parent, 4)?, true)?;
    let rect = rectangle(profile, &frame)?;
    let (x, y) = (rect.x + dx + gx, rect.y + dy + gy);
    let mut matches = pages.iter().filter(|page| {
        let bounds = &page.bounds;
        page.spread == spread
            && x < bounds.x + bounds.w
            && x + rect.w > bounds.x
            && y < bounds.y + bounds.h
            && y + rect.h > bounds.y
    });
    let page = matches.next().ok_or(BAD)?;
    if matches.next().is_some() {
        return Err(BAD);
    }
    Ok(NativeAssetPlacement {
        page: page.number,
        graphic_uid,
        frame_uid,
        resource_uid,
        link_uid,
        clip_x_mm: (x - page.bounds.x) / PT_PER_MM,
        clip_y_mm: (y - page.bounds.y) / PT_PER_MM,
        clip_width_mm: rect.w / PT_PER_MM,
        clip_height_mm: rect.h / PT_PER_MM,
    })
}

fn ascii(bytes: &[u8]) -> NativeResult<&str> {
    if bytes.is_empty() || bytes.iter().any(|byte| !(0x20..=0x7e).contains(byte)) {
        return Err(BAD);
    }
    std::str::from_utf8(bytes).map_err(|_| BAD)
}

fn basename(value: &str) -> NativeResult<String> {
    if value.is_empty()
        || value.len() > 120
        || matches!(value, "." | "..")
        || value.contains(['/', '\\', ':', '?', '#', '%'])
    {
        return Err(BAD);
    }
    Ok(value.into())
}
