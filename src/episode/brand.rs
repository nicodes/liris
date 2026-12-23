//! Versioned, self-contained channel styling for episode graphics and thumbnails.
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    sync::Arc,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{Document, FontPool};

const FORMAT: u8 = 1;
pub const BRAND_KIT_MAX_BYTES: usize = 4 * 1024 * 1024;
pub const BRAND_ASSET_MAX_BYTES: usize = 1024 * 1024;
const MAX_LAYOUTS: usize = 32;
const MAX_COLORS: usize = 32;
const MAX_LOGO_SIDE: u32 = 1024;
const BASIS: u16 = 10_000;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BrandLayoutRole {
    Intro,
    Transition,
    Title,
    LowerThird,
    Thumbnail,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BrandLayout {
    pub id: String,
    pub role: BrandLayoutRole,
    pub x_bp: u16,
    pub y_bp: u16,
    pub width_bp: u16,
    pub height_bp: u16,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BrandPalette {
    pub foreground: String,
    pub background: String,
    pub accent: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub colors: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BrandSpec {
    pub id: String,
    pub version: u32,
    pub palette: BrandPalette,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layouts: Vec<BrandLayout>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BrandAsset {
    sha256: String,
    #[serde(with = "asset_bytes")]
    bytes: Arc<Vec<u8>>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, bound(deserialize = "A: Deserialize<'de>"))]
struct Kit<A> {
    format: u8,
    style: BrandSpec,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    font: Option<A>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    logo: Option<A>,
}

type BrandKit = Kit<BrandAsset>;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ProjectBrandAsset {
    sha256: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "optional_asset_bytes"
    )]
    bytes: Option<Arc<Vec<u8>>>,
    #[serde(skip)]
    verified: bool,
}

/// A portable bundle whose assets and styles have been validated.
pub struct PreparedBrandKit {
    kit: BrandKit,
    fonts: FontPool,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct BrandOverrides {
    pub foreground: Option<String>,
    pub background: Option<String>,
    pub accent: Option<String>,
    pub colors: BTreeMap<String, String>,
    pub layouts: Vec<BrandLayout>,
    /// A font already embedded in this project.
    pub font_asset: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InstalledBrand {
    kit: Kit<ProjectBrandAsset>,
    overrides: BrandOverrides,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ResolvedBrandStyle {
    pub kit_id: String,
    pub version: u32,
    pub foreground: String,
    pub background: String,
    pub accent: String,
    pub colors: BTreeMap<String, String>,
    pub font_asset: Option<String>,
    pub logo_asset: Option<String>,
    pub layouts: Vec<BrandLayout>,
}

#[derive(Debug, Serialize)]
pub struct BrandKitPreview {
    pub current: Option<ResolvedBrandStyle>,
    pub resolved: ResolvedBrandStyle,
    pub changes: Vec<&'static str>,
    pub missing_assets: Vec<&'static str>,
    pub preserved_overrides: bool,
    pub can_apply: bool,
    pub reason: Option<&'static str>,
}

pub enum BrandEdit {
    Apply {
        kit: Box<PreparedBrandKit>,
        replace: bool,
    },
    Overrides(BrandOverrides),
    Clear,
}

impl PreparedBrandKit {
    /// Creates a versioned bundle using explicitly supplied media bytes.
    pub fn create(
        spec: BrandSpec,
        font: Option<Vec<u8>>,
        logo: Option<Vec<u8>>,
    ) -> Result<Self, String> {
        Self::prepare(BrandKit {
            format: FORMAT,
            style: spec,
            font: font.map(BrandAsset::new).transpose()?,
            logo: logo.map(BrandAsset::new).transpose()?,
        })
    }

    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > BRAND_KIT_MAX_BYTES {
            return Err("A portable brand kit can use up to 4 MiB".into());
        }
        let kit = serde_json::from_slice(bytes)
            .map_err(|error| format!("Invalid brand kit ({error})"))?;
        Self::prepare(kit)
    }

    pub fn encode(&self) -> Result<Vec<u8>, String> {
        self.kit.encode()
    }

    /// Writes the portable bundle without replacing an existing file.
    pub fn write(&self, path: &std::path::Path) -> Result<(), crate::ProjectError> {
        let bytes = self.encode().map_err(crate::ProjectError::InvalidEdit)?;
        crate::project::store(path, &bytes, false)
    }

    fn prepare(mut kit: BrandKit) -> Result<Self, String> {
        kit.validate()?;
        let mut fonts = FontPool::default();
        if let Some(font) = &mut kit.font {
            let digest = fonts.add_base64(&STANDARD.encode(font.bytes.as_slice()))?;
            if digest != font.sha256 {
                return Err("The embedded brand font digest changed".into());
            }
            font.bytes = fonts.shared_bytes(&digest)?;
        }
        Ok(Self { kit, fonts })
    }
}

impl BrandKit {
    fn encode(&self) -> Result<Vec<u8>, String> {
        let bytes = serde_json::to_vec(self).map_err(|error| error.to_string())?;
        if bytes.len() > BRAND_KIT_MAX_BYTES {
            return Err("A portable brand kit can use up to 4 MiB".into());
        }
        Ok(bytes)
    }

    fn validate(&self) -> Result<(), String> {
        self.validate_style()?;
        for asset in [&self.font, &self.logo].into_iter().flatten() {
            asset.validate()?;
        }
        if let Some(logo) = &self.logo {
            logo.validate_logo()?;
        }
        Ok(())
    }
}

impl<A> Kit<A> {
    fn validate_style(&self) -> Result<(), String> {
        if self.format != FORMAT {
            return Err(format!(
                "format is {}, this Liris reads {FORMAT}",
                self.format
            ));
        }
        if self.style.version == 0 {
            return Err("style.version is 0, the least is 1".into());
        }
        if !valid_id(&self.style.id) {
            return Err(format!("style.id {:?} is not a valid ID", self.style.id));
        }
        validate_colors(&self.style.palette.colors)?;
        for color in [
            &self.style.palette.foreground,
            &self.style.palette.background,
            &self.style.palette.accent,
        ] {
            validate_color(color)?;
        }
        validate_layouts(&self.style.layouts)
    }
}

impl BrandAsset {
    fn new(bytes: Vec<u8>) -> Result<Self, String> {
        if bytes.is_empty() || bytes.len() > BRAND_ASSET_MAX_BYTES {
            return Err("A brand asset can use up to 1 MiB".into());
        }
        Ok(Self {
            sha256: format!("{:x}", Sha256::digest(&bytes)),
            bytes: Arc::new(bytes),
        })
    }

    fn validate_logo(&self) -> Result<(), String> {
        let mut dimensions = self
            .bytes
            .get(16..24)
            .ok_or("A brand logo must be a PNG")?
            .chunks_exact(4)
            .map(|bytes| u32::from_be_bytes(bytes.try_into().expect("PNG dimension")));
        if self.bytes.get(..8) != Some(b"\x89PNG\r\n\x1a\n")
            || !dimensions.all(|dimension| (1..=MAX_LOGO_SIDE).contains(&dimension))
        {
            return Err("A brand logo must be a PNG up to 1024 × 1024 pixels".into());
        }
        let (width, height, _) = crate::raster::decode_rgba(&self.bytes, false)?;
        if width > MAX_LOGO_SIDE || height > MAX_LOGO_SIDE {
            return Err("A brand logo can be up to 1024 × 1024 pixels".into());
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), String> {
        if self.bytes.is_empty()
            || self.bytes.len() > BRAND_ASSET_MAX_BYTES
            || self.sha256 != format!("{:x}", Sha256::digest(self.bytes.as_slice()))
        {
            return Err("A brand asset is missing or its digest differs from the bundle".into());
        }
        Ok(())
    }
}

impl BrandOverrides {
    fn validate(&self, fonts: &FontPool) -> Result<(), String> {
        for color in [&self.foreground, &self.background, &self.accent]
            .into_iter()
            .flatten()
        {
            validate_color(color)?;
        }
        validate_colors(&self.colors)?;
        validate_layouts(&self.layouts)?;
        if let Some(font) = &self.font_asset {
            fonts.require_font(font)?;
        }
        Ok(())
    }
}

impl From<BrandAsset> for ProjectBrandAsset {
    fn from(asset: BrandAsset) -> Self {
        Self {
            sha256: asset.sha256,
            bytes: Some(asset.bytes),
            verified: true,
        }
    }
}

impl ProjectBrandAsset {
    fn view(&self, references: bool) -> BrandAssetView<'_> {
        BrandAssetView {
            sha256: &self.sha256,
            bytes: if references {
                None
            } else {
                self.bytes.as_ref()
            },
        }
    }

    fn portable(&self) -> Result<BrandAsset, String> {
        let bytes = self
            .bytes
            .as_ref()
            .ok_or("Missing installed brand asset bytes")?;
        Ok(BrandAsset {
            sha256: self.sha256.clone(),
            bytes: Arc::clone(bytes),
        })
    }
}

/// Validates each exact pooled logo once and shares its bytes across snapshots.
#[derive(Default)]
pub(crate) struct BrandAssetReader {
    logos: BTreeMap<String, BrandAsset>,
    used: BTreeSet<String>,
    references_left: usize,
}

impl BrandAssetReader {
    pub(crate) fn new(records: Vec<BrandAsset>, snapshots: usize) -> Result<Self, String> {
        if !brand_logo_limits(&records, snapshots) {
            return Err("Pooled brand logos exceed the project history limits".into());
        }
        let mut reader = Self {
            references_left: 2 * snapshots,
            ..Self::default()
        };
        for asset in records {
            asset.validate()?;
            asset.validate_logo()?;
            if reader.logos.insert(asset.sha256.clone(), asset).is_some() {
                return Err("Duplicate pooled brand logo digest".into());
            }
        }
        Ok(reader)
    }

    fn charge_reference(&mut self) -> Result<(), String> {
        self.references_left = self
            .references_left
            .checked_sub(1)
            .ok_or("Too many pooled brand asset references")?;
        Ok(())
    }

    pub(crate) fn check_used(&self) -> Result<(), String> {
        if self.used.len() != self.logos.len() {
            return Err("Project contains an unreferenced pooled brand logo".into());
        }
        Ok(())
    }
}

pub(crate) fn brand_logo_limits(records: &[BrandAsset], snapshots: usize) -> bool {
    records.len() <= snapshots
        && records.iter().map(|asset| asset.bytes.len()).sum::<usize>() <= 24 * 1024 * 1024
}

impl InstalledBrand {
    pub(crate) fn font_ids(&self) -> impl Iterator<Item = &str> {
        self.kit
            .font
            .iter()
            .map(|font| font.sha256.as_str())
            .chain(self.overrides.font_asset.as_deref())
    }

    pub(crate) fn validate(&self, fonts: &FontPool) -> Result<(), String> {
        self.kit.validate_style()?;
        if let Some(font) = &self.kit.font {
            fonts.require_font(&font.sha256)?;
        }
        if [&self.kit.font, &self.kit.logo]
            .into_iter()
            .flatten()
            .any(|asset| !asset.verified)
        {
            return Err("Unresolved installed brand asset".into());
        }
        self.overrides.validate(fonts)
    }

    pub(crate) fn hydrate(
        &mut self,
        fonts: &FontPool,
        reader: &mut BrandAssetReader,
    ) -> Result<(), String> {
        if let Some(font) = &mut self.kit.font {
            let shared = fonts.shared_bytes(&font.sha256)?;
            if shared.is_empty() || shared.len() > BRAND_ASSET_MAX_BYTES {
                return Err("A brand asset can use up to 1 MiB".into());
            }
            if let Some(inline) = &font.bytes {
                if inline.as_slice() != shared.as_slice() {
                    return Err("The inline brand font differs from the project font".into());
                }
            } else {
                reader.charge_reference()?;
            }
            font.bytes = Some(shared);
            font.verified = true;
        }
        if let Some(logo) = &mut self.kit.logo {
            if logo.bytes.is_some() {
                let inline = logo.portable()?;
                inline.validate()?;
                inline.validate_logo()?;
            } else {
                reader.charge_reference()?;
                let pooled = reader
                    .logos
                    .get(&logo.sha256)
                    .ok_or("Project references a missing pooled brand logo")?;
                logo.bytes = Some(Arc::clone(&pooled.bytes));
                reader.used.insert(logo.sha256.clone());
            }
            logo.verified = true;
        }
        Ok(())
    }

    pub(crate) fn asset_count(&self) -> usize {
        usize::from(self.kit.font.is_some()) + usize::from(self.kit.logo.is_some())
    }

    pub(crate) fn logo(&self) -> Option<BrandAsset> {
        self.kit
            .logo
            .as_ref()
            .map(|logo| logo.portable().expect("installed brand logo was hydrated"))
    }

    fn portable_kit(&self) -> Result<BrandKit, String> {
        Ok(Kit {
            format: self.kit.format,
            style: self.kit.style.clone(),
            font: self
                .kit
                .font
                .as_ref()
                .map(ProjectBrandAsset::portable)
                .transpose()?,
            logo: self
                .kit
                .logo
                .as_ref()
                .map(ProjectBrandAsset::portable)
                .transpose()?,
        })
    }

    fn resolve(&self) -> ResolvedBrandStyle {
        resolve(
            &self.kit.style,
            &self.overrides,
            self.kit.font.as_ref().map(|asset| asset.sha256.as_str()),
            self.kit.logo.as_ref().map(|asset| asset.sha256.as_str()),
        )
    }

    pub(crate) fn view(&self, references: bool) -> InstalledBrandView<'_> {
        InstalledBrandView {
            kit: BrandKitView {
                format: self.kit.format,
                style: &self.kit.style,
                font: self.kit.font.as_ref().map(|asset| asset.view(references)),
                logo: self.kit.logo.as_ref().map(|asset| asset.view(references)),
            },
            overrides: &self.overrides,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct InstalledBrandView<'a> {
    kit: BrandKitView<'a>,
    overrides: &'a BrandOverrides,
}

#[derive(Serialize)]
struct BrandKitView<'a> {
    format: u8,
    style: &'a BrandSpec,
    #[serde(skip_serializing_if = "Option::is_none")]
    font: Option<BrandAssetView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    logo: Option<BrandAssetView<'a>>,
}

#[derive(Serialize)]
struct BrandAssetView<'a> {
    sha256: &'a str,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "optional_asset_bytes::serialize_ref"
    )]
    bytes: Option<&'a Arc<Vec<u8>>>,
}

impl BrandAsset {
    pub(crate) fn digest(&self) -> &str {
        &self.sha256
    }
}

fn resolve(
    style: &BrandSpec,
    overrides: &BrandOverrides,
    font: Option<&str>,
    logo: Option<&str>,
) -> ResolvedBrandStyle {
    let palette = &style.palette;
    let mut colors = palette.colors.clone();
    colors.extend(overrides.colors.clone());
    let mut layouts = style.layouts.clone();
    for preset in &overrides.layouts {
        match layouts.iter_mut().find(|matched| matched.id == preset.id) {
            Some(existing) => *existing = preset.clone(),
            None => layouts.push(preset.clone()),
        }
    }
    ResolvedBrandStyle {
        kit_id: style.id.clone(),
        version: style.version,
        foreground: overrides
            .foreground
            .clone()
            .unwrap_or_else(|| palette.foreground.clone()),
        background: overrides
            .background
            .clone()
            .unwrap_or_else(|| palette.background.clone()),
        accent: overrides
            .accent
            .clone()
            .unwrap_or_else(|| palette.accent.clone()),
        colors,
        font_asset: overrides
            .font_asset
            .clone()
            .or_else(|| font.map(str::to_owned)),
        logo_asset: logo.map(str::to_owned),
        layouts,
    }
}

impl Document {
    pub fn resolved_brand_style(&self) -> Option<ResolvedBrandStyle> {
        self.episode
            .as_deref()?
            .brand
            .as_ref()
            .map(InstalledBrand::resolve)
    }

    pub fn brand_overrides(&self) -> Option<&BrandOverrides> {
        Some(&self.episode.as_deref()?.brand.as_ref()?.overrides)
    }

    pub fn brand_logo_bytes(&self, digest: &str) -> Option<&[u8]> {
        let logo = self.episode.as_deref()?.brand.as_ref()?.kit.logo.as_ref()?;
        (logo.sha256 == digest).then_some(logo.bytes.as_ref()?.as_slice())
    }

    pub fn export_brand_kit(&self) -> Result<Vec<u8>, String> {
        self.episode
            .as_deref()
            .and_then(|episode| episode.brand.as_ref())
            .ok_or_else(|| "Install a brand kit before exporting it".to_owned())
            .and_then(|brand| brand.portable_kit()?.encode())
    }

    pub(crate) fn copy_brand_style_to(&self, target: &mut Document) -> Result<(), String> {
        let Some(brand) = self
            .episode
            .as_deref()
            .and_then(|episode| episode.brand.as_ref())
        else {
            return Ok(());
        };
        target
            .font_assets
            .retain_required(&self.font_assets, brand.font_ids())?;
        let mut episode = target.episode.as_deref().cloned().unwrap_or_default();
        episode.brand = Some(brand.clone());
        target.episode = Some(Arc::new(episode));
        Ok(())
    }

    /// Writes the installed portable kit, excluding this project's local overrides.
    pub fn write_brand_kit(&self, path: &std::path::Path) -> Result<(), crate::ProjectError> {
        let bytes = self
            .export_brand_kit()
            .map_err(crate::ProjectError::InvalidEdit)?;
        crate::project::store(path, &bytes, false)
    }

    pub fn preview_brand_kit(
        &self,
        candidate: &PreparedBrandKit,
        replace: bool,
    ) -> BrandKitPreview {
        let installed = self
            .episode
            .as_deref()
            .and_then(|episode| episode.brand.as_ref());
        let same = installed.filter(|brand| brand.kit.style.id == candidate.kit.style.id);
        let overrides = same.map(|brand| &brand.overrides);
        let default = BrandOverrides::default();
        let resolved = resolve(
            &candidate.kit.style,
            overrides.unwrap_or(&default),
            candidate.kit.font.as_ref().map(BrandAsset::digest),
            candidate.kit.logo.as_ref().map(BrandAsset::digest),
        );
        let current = installed.map(InstalledBrand::resolve);
        let reason = match installed {
            Some(_) if same.is_none() && !replace => {
                Some("Confirm replacing the current channel kit")
            }
            Some(existing)
                if same.is_some() && candidate.kit.style.version <= existing.kit.style.version =>
            {
                Some("An update requires a higher version of the same channel kit")
            }
            _ => None,
        };
        let mut changes = Vec::new();
        if current.as_ref().is_none_or(|style| {
            style.foreground != resolved.foreground
                || style.background != resolved.background
                || style.accent != resolved.accent
                || style.colors != resolved.colors
        }) {
            changes.push("colors");
        }
        if current
            .as_ref()
            .is_none_or(|style| style.layouts != resolved.layouts)
        {
            changes.push("layouts");
        }
        if current.as_ref().and_then(|style| style.font_asset.as_ref())
            != resolved.font_asset.as_ref()
        {
            changes.push("font");
        }
        if current.as_ref().and_then(|style| style.logo_asset.as_ref())
            != resolved.logo_asset.as_ref()
        {
            changes.push("logo");
        }
        let mut missing_assets = Vec::new();
        if resolved.font_asset.is_none() {
            missing_assets.push("font");
        }
        if resolved.logo_asset.is_none() {
            missing_assets.push("logo");
        }
        BrandKitPreview {
            current,
            resolved,
            changes,
            missing_assets,
            preserved_overrides: same.is_some(),
            can_apply: reason.is_none(),
            reason,
        }
    }

    pub(crate) fn edit_brand(&mut self, edit: BrandEdit) -> Result<(), String> {
        let mut episode = self.episode.as_deref().cloned().unwrap_or_default();
        match edit {
            BrandEdit::Apply { kit, replace } => {
                let preview = self.preview_brand_kit(&kit, replace);
                if let Some(reason) = preview.reason {
                    return Err(reason.into());
                }
                let overrides = episode
                    .brand
                    .take()
                    .filter(|brand| brand.kit.style.id == kit.kit.style.id)
                    .map(|brand| brand.overrides)
                    .unwrap_or_default();
                self.font_assets.merge(&kit.fonts);
                episode.brand = Some(InstalledBrand {
                    kit: Kit {
                        format: kit.kit.format,
                        style: kit.kit.style,
                        font: kit.kit.font.map(ProjectBrandAsset::from),
                        logo: kit.kit.logo.map(ProjectBrandAsset::from),
                    },
                    overrides,
                });
            }
            BrandEdit::Overrides(overrides) => {
                overrides.validate(&self.font_assets)?;
                episode
                    .brand
                    .as_mut()
                    .ok_or("Install a brand kit before saving overrides")?
                    .overrides = overrides;
            }
            BrandEdit::Clear => episode.brand = None,
        }
        let mut fonts = self.font_assets.referenced_by(
            &self.layers,
            &self.font_collections,
            self.captions.as_deref(),
        )?;
        if let Some(layout) = &self.publication {
            fonts.retain_required(&self.font_assets, layout.story_fonts())?;
        }
        fonts.retain_required(&self.font_assets, episode.brand_fonts())?;
        fonts.retain_required(&self.font_assets, episode.graphic_fonts())?;
        self.font_assets = fonts;
        self.episode = (!episode.is_empty()).then(|| Arc::new(episode));
        Ok(())
    }
}

fn valid_id(id: &str) -> bool {
    id.len() <= 128 && crate::valid_layer_id(id)
}

fn validate_color(color: &str) -> Result<(), String> {
    if color.len() != 7 || !crate::valid_hex_paint(color) {
        return Err("Brand colors must use #RRGGBB sRGB values".into());
    }
    Ok(())
}

fn validate_colors(colors: &BTreeMap<String, String>) -> Result<(), String> {
    if colors.len() > MAX_COLORS || colors.keys().any(|id| !valid_id(id)) {
        return Err("A brand palette can use up to 32 named colors with valid IDs".into());
    }
    colors.values().try_for_each(|color| validate_color(color))
}

fn validate_layouts(layouts: &[BrandLayout]) -> Result<(), String> {
    if layouts.len() > MAX_LAYOUTS {
        return Err("A brand kit can use up to 32 layout presets".into());
    }
    let mut ids = HashSet::new();
    for layout in layouts {
        if !valid_id(&layout.id)
            || !ids.insert(&layout.id)
            || layout.width_bp == 0
            || layout.height_bp == 0
            || u32::from(layout.x_bp) + u32::from(layout.width_bp) > u32::from(BASIS)
            || u32::from(layout.y_bp) + u32::from(layout.height_bp) > u32::from(BASIS)
        {
            return Err(
                "Layout presets need unique IDs and positive bounds within 0–10,000 basis points"
                    .into(),
            );
        }
    }
    Ok(())
}

mod asset_bytes {
    use base64::{Engine, display::Base64Display};
    use serde::{Deserialize, Deserializer, Serializer, de};

    use super::{Arc, BRAND_ASSET_MAX_BYTES, STANDARD};

    pub(super) fn serialize<S: Serializer>(
        bytes: &Arc<Vec<u8>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&Base64Display::new(bytes, &STANDARD))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Arc<Vec<u8>>, D::Error> {
        let data = String::deserialize(deserializer)?;
        if data.len() > base64::encoded_len(BRAND_ASSET_MAX_BYTES, true).expect("bounded asset") {
            return Err(de::Error::custom("Brand asset exceeds 1 MiB"));
        }
        let bytes = STANDARD.decode(data).map_err(de::Error::custom)?;
        if bytes.is_empty() || bytes.len() > BRAND_ASSET_MAX_BYTES {
            return Err(de::Error::custom("Brand asset size is invalid"));
        }
        Ok(Arc::new(bytes))
    }
}

mod optional_asset_bytes {
    use serde::{Deserialize, Deserializer, Serializer};

    use super::{Arc, asset_bytes};

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Arc<Vec<u8>>>, D::Error> {
        #[derive(Deserialize)]
        struct Bytes(#[serde(deserialize_with = "asset_bytes::deserialize")] Arc<Vec<u8>>);
        Bytes::deserialize(deserializer).map(|bytes| Some(bytes.0))
    }

    pub(super) fn serialize<S: Serializer>(
        bytes: &Option<Arc<Vec<u8>>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serialize_ref(&bytes.as_ref(), serializer)
    }

    pub(super) fn serialize_ref<S: Serializer>(
        bytes: &Option<&Arc<Vec<u8>>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match bytes {
            Some(bytes) => asset_bytes::serialize(bytes, serializer),
            None => serializer.serialize_none(),
        }
    }
}

#[cfg(test)]
mod tests;
