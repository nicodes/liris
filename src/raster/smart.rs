use std::{collections::BTreeMap, sync::Arc};

use base64::{Engine, display::Base64Display, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize, Serializer, ser::SerializeSeq};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Document, Image, Layer, Raster, normalized_png, valid_digest, validate_dimensions};
use crate::{Blend, PhotoshopFormat, project};

/// Maximum size of an input or normalized, editable embedded Smart Object project.
pub const SMART_SOURCE_MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_SOURCES: usize = 24;
const MAX_SOURCE_TOTAL: usize = 16 * 1024 * 1024;
mod linked;
mod slot;

pub use slot::{SlotEdit, SlotFit};
mod stack;
use linked::LinkOrigin;
pub use linked::{
    ASSET_VARIANT_MAX_BYTES, AssetLinkEdit, AssetLinkReview, AssetVariant, LinkedAsset,
    PreparedLinkedAsset, VariantPreview,
};
pub use stack::SmartStackMode;

const MAX_SOURCE_LAYERS: usize = 128;
pub(crate) const MAX_SMART_SOURCE_EDITS: usize = 64;
const MAX_SMART_RENDER_PIXELS: u64 = 72_000_000;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SmartRef {
    pub(super) link: String,
    source: String,
    #[serde(
        default,
        deserialize_with = "crate::present",
        skip_serializing_if = "Option::is_none"
    )]
    origin: Option<LinkOrigin>,
    #[serde(
        default,
        deserialize_with = "crate::present",
        skip_serializing_if = "Option::is_none"
    )]
    slot: Option<slot::Slot>,
}

#[derive(Clone)]
struct SmartSource {
    bytes: Arc<Vec<u8>>,
    document: Arc<Document>,
    preview: String,
    stack_mode: Option<SmartStackMode>,
}

#[derive(Clone, Default)]
pub(crate) struct SmartPool(BTreeMap<String, SmartSource>);

impl Layer {
    /// Shows another picture in the slot of this layer.
    fn replace_smart_picture(
        &mut self,
        source: &PreparedSmart,
        size: [u32; 2],
        edit: SlotEdit,
    ) -> Result<(), String> {
        let raster = self.raster.as_ref().expect("a Smart Object is a picture");
        let instance = raster.smart.as_ref().expect("a Smart Object");
        let mut slot = slot::Slot::of(self, instance.slot, [raster.width, raster.height]);
        slot.edit(edit)?;
        // Keys hold the size of the layer, so an animated picture keeps its box.
        if self.keyframes.is_empty() {
            [self.x, self.y, self.width, self.height] = slot.place(size);
        }
        let raster = self.raster.as_mut().expect("a Smart Object is a picture");
        let instance = raster.smart.as_mut().expect("a Smart Object");
        instance.source.clone_from(&source.id);
        instance.slot = Some(slot);
        raster.asset.clone_from(&source.source.preview);
        [raster.width, raster.height] = size;
        Ok(())
    }
}

impl SmartRef {
    pub(super) fn validate(&self) -> Result<(), String> {
        if !super::valid_layer_id(&self.link) || !valid_digest(&self.source) {
            return Err("invalid Smart Object link or source digest".into());
        }
        if let Some(origin) = &self.origin {
            origin.validate()?;
        }
        if let Some(slot) = &self.slot {
            slot.validate()?;
        }
        Ok(())
    }
}

impl std::fmt::Debug for SmartPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SmartPool")
            .field("sources", &self.0.len())
            .finish()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SmartRecord {
    asset: String,
    project: String,
    preview: String,
    #[serde(default, deserialize_with = "crate::present")]
    stack_mode: Option<SmartStackMode>,
}

struct EncodedProject<'a>(&'a [u8]);

impl Serialize for EncodedProject<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&Base64Display::new(self.0, &STANDARD))
    }
}

impl Serialize for SmartPool {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Record<'a> {
            asset: &'a str,
            project: EncodedProject<'a>,
            preview: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            stack_mode: Option<SmartStackMode>,
        }
        let mut records = serializer.serialize_seq(Some(self.0.len()))?;
        for (asset, source) in &self.0 {
            records.serialize_element(&Record {
                asset,
                project: EncodedProject(&source.bytes),
                preview: &source.preview,
                stack_mode: source.stack_mode,
            })?;
        }
        records.end()
    }
}

fn source_id(bytes: &[u8], preview: &str, stack_mode: Option<SmartStackMode>) -> String {
    let mut hash = Sha256::new();
    hash.update(b"liris-smart-source\0");
    if let Some(mode) = stack_mode {
        hash.update(b"stack-mode\0");
        hash.update(mode.name().as_bytes());
        hash.update(b"\0");
    }
    hash.update(preview.as_bytes());
    hash.update(bytes);
    format!("{:x}", hash.finalize())
}

fn canvas_size(document: &Document) -> Result<(u32, u32), String> {
    let boards = document.artboards();
    let board = &boards[0];
    if boards.len() != 1
        || board.x != 0.0
        || board.y != 0.0
        || board.width.fract() != 0.0
        || board.height.fract() != 0.0
    {
        return Err("Smart Object contents require one whole-pixel, origin-zero artboard".into());
    }
    let size = (board.width as u32, board.height as u32);
    validate_dimensions(size.0, size.1)?;
    Ok(size)
}

fn validate_source(document: &Document) -> Result<(), String> {
    canvas_size(document)?;
    if document.has_smart_objects() || !document.smart_assets.is_empty() {
        return Err("nested Smart Objects are unsupported".into());
    }
    if document.timeline.is_some()
        || document.audio.is_some()
        || document.docs.is_some()
        || document.sculpt.is_some()
        || document.material_graph.is_some()
        || document.sketch.is_some()
        || document.publication.is_some()
        || document.captions.is_some()
    {
        return Err(
            "Smart Object contents must be a still image or layered artwork project".into(),
        );
    }
    if document.layers.len() > MAX_SOURCE_LAYERS {
        return Err(format!(
            "Smart Object contents support up to {MAX_SOURCE_LAYERS} layers"
        ));
    }
    Ok(())
}

impl SmartPool {
    pub(crate) fn from_records(records: Vec<SmartRecord>) -> Result<Self, String> {
        if records.len() > MAX_SOURCES {
            return Err(format!(
                "project exceeds the {MAX_SOURCES} Smart Object source limit"
            ));
        }
        let max = base64::encoded_len(SMART_SOURCE_MAX_BYTES, true).expect("bounded source size");
        let mut result = Self::default();
        let mut bytes_total = 0;
        for SmartRecord {
            asset,
            project,
            preview,
            stack_mode,
        } in records
        {
            if !valid_digest(&asset)
                || !valid_digest(&preview)
                || project.len() > max
                || result.0.contains_key(&asset)
            {
                return Err("invalid, duplicate or oversized Smart Object source record".into());
            }
            let bytes = STANDARD
                .decode(project)
                .map_err(|error| format!("invalid embedded Smart Object encoding: {error}"))?;
            bytes_total += bytes.len();
            if bytes.len() > SMART_SOURCE_MAX_BYTES
                || bytes_total > MAX_SOURCE_TOTAL
                || stack_mode == Some(SmartStackMode::None)
                || source_id(&bytes, &preview, stack_mode) != asset
            {
                return Err("Smart Object source digest or size is invalid".into());
            }
            let document = project::read_embedded_photo(&bytes)?;
            validate_source(&document)?;
            stack::validate(&document, stack_mode.unwrap_or_default())?;
            result.0.insert(
                asset,
                SmartSource {
                    bytes: Arc::new(bytes),
                    document: Arc::new(document),
                    preview,
                    stack_mode,
                },
            );
        }
        Ok(result)
    }

    pub(crate) fn referenced_by(&self, layers: &[Layer]) -> Result<Self, String> {
        let mut result = Self::default();
        let mut links = BTreeMap::new();
        let mut origins = BTreeMap::new();
        for layer in layers {
            let Some(raster) = &layer.raster else {
                continue;
            };
            let Some(instance) = &raster.smart else {
                continue;
            };
            if links
                .insert(&instance.link, (&instance.source, &instance.origin))
                .is_some_and(|other| other != (&instance.source, &instance.origin))
            {
                return Err("linked Smart Object instances disagree on their source".into());
            }
            if let Some(origin) = &instance.origin
                && origins
                    .insert(origin.source_id(), &instance.link)
                    .is_some_and(|link| link != &instance.link)
            {
                return Err("portable asset source ID belongs to multiple links".into());
            }
            let source = self
                .0
                .get(&instance.source)
                .ok_or("missing embedded Smart Object source")?;
            if instance.origin.is_some() && source.stack_mode.is_some() {
                return Err("Smart Object stack modes require an embedded source".into());
            }
            if raster.asset != source.preview
                || (raster.width, raster.height) != canvas_size(&source.document)?
            {
                return Err("Smart Object preview does not match its embedded source".into());
            }
            result
                .0
                .entry(instance.source.clone())
                .or_insert_with(|| source.clone());
        }
        if !result.within_limits() {
            return Err("document exceeds the embedded Smart Object source limit".into());
        }
        Ok(result)
    }

    pub(crate) fn merge(&mut self, other: &Self) {
        for (id, source) in &other.0 {
            self.0.entry(id.clone()).or_insert_with(|| source.clone());
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    /// Revision copies exclude all unrelated project history, including inside
    /// retained Smart Objects. Exact canonical bytes preserve source digests and
    /// linked instances. An older accepted record may contain private history or
    /// unrelated asset records, so decline instead of silently copying it.
    pub(crate) fn require_standalone_revision_sources(&self) -> Result<(), String> {
        const REFUSAL: &str = "This saved revision contains a Smart Object whose embedded project is not a standalone snapshot. Open its contents and re-embed a clean copy before copying this revision.";
        for source in self.0.values() {
            let canonical =
                project::write_embedded_photo(&source.document).map_err(|_| REFUSAL.to_owned())?;
            if canonical.as_slice() != source.bytes.as_slice() {
                return Err(REFUSAL.into());
            }
        }
        Ok(())
    }

    pub(crate) fn contains_local_sync_data(&self) -> bool {
        #[derive(Deserialize)]
        struct LocalState {
            sync: Option<serde::de::IgnoredAny>,
            handoff: Option<serde::de::IgnoredAny>,
            review: Option<LocalReview>,
            #[serde(default)]
            versions: Vec<serde::de::IgnoredAny>,
        }

        #[derive(Deserialize)]
        struct LocalReview {
            #[serde(default)]
            comments: Vec<serde::de::IgnoredAny>,
        }

        self.0.values().any(
            |source| match serde_json::from_slice::<LocalState>(&source.bytes) {
                Ok(state) => {
                    state.sync.is_some()
                        || state.handoff.is_some()
                        || !state.versions.is_empty()
                        || state
                            .review
                            .is_some_and(|review| !review.comments.is_empty())
                }
                Err(_) => true,
            },
        )
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn within_limits(&self) -> bool {
        self.0.len() <= MAX_SOURCES
            && self
                .0
                .values()
                .map(|source| source.bytes.len())
                .sum::<usize>()
                <= MAX_SOURCE_TOTAL
    }

    pub(crate) fn field_bytes(&self) -> usize {
        if self.is_empty() {
            return 0;
        }
        b",\"smart_assets\":[]".len() + self.0.len() - 1
            + self
                .0
                .iter()
                .map(|(id, source)| {
                    b"{\"asset\":\"\",\"project\":\"\",\"preview\":\"\"}".len()
                        + id.len()
                        + source.preview.len()
                        + source
                            .stack_mode
                            .map_or(0, |mode| b",\"stack_mode\":\"\"".len() + mode.name().len())
                        + base64::encoded_len(source.bytes.len(), true)
                            .expect("bounded source size")
                })
                .sum::<usize>()
    }
}

/// Supported input container for an embedded Photo Smart Object.
#[derive(Clone, Copy, Debug)]
pub(crate) enum SmartInput {
    /// Still PNG image.
    Png,
    /// Still JPEG image.
    Jpeg,
    /// OpenRaster layers.
    Ora,
    /// Photoshop PSD layers.
    Psd,
    /// Photoshop PSB layers.
    Psb,
    /// Native Liris project.
    Project,
}

impl SmartInput {
    /// Identifies a source from its leading container signature.
    pub(crate) fn detect(bytes: &[u8]) -> Result<Self, String> {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            Ok(Self::Png)
        } else if bytes.starts_with(b"\xff\xd8") {
            Ok(Self::Jpeg)
        } else if bytes.starts_with(b"PK\x03\x04") {
            Ok(Self::Ora)
        } else if bytes.starts_with(b"8BPS\0\x01") {
            Ok(Self::Psd)
        } else if bytes.starts_with(b"8BPS\0\x02") {
            Ok(Self::Psb)
        } else if bytes
            .iter()
            .copied()
            .find(|byte| !byte.is_ascii_whitespace())
            == Some(b'{')
        {
            Ok(Self::Project)
        } else {
            Err(
                "choose a PNG, JPEG, ORA, PSD, PSB or native Liris project for the Smart Object"
                    .into(),
            )
        }
    }

    fn document(self, bytes: &[u8]) -> Result<Document, String> {
        if bytes.len() > SMART_SOURCE_MAX_BYTES {
            return Err("Smart Object input exceeds 8 MiB".into());
        }
        match self {
            Self::Png => Document::from_png(bytes, "source"),
            Self::Jpeg => Document::from_jpeg(bytes, "source"),
            Self::Ora => Document::from_ora(bytes),
            Self::Psd => Document::from_photoshop(bytes, PhotoshopFormat::Psd),
            Self::Psb => Document::from_photoshop(bytes, PhotoshopFormat::Psb),
            Self::Project => project::read_embedded_photo(bytes),
        }
    }
}

/// A validated, rendered source ready for an atomic Smart Object edit.
pub struct PreparedSmart {
    id: String,
    image: Image,
    source: SmartSource,
}

impl PreparedSmart {
    pub(crate) fn read(bytes: &[u8], input: SmartInput) -> Result<Self, String> {
        Self::prepare(input.document(bytes)?, SmartStackMode::None)
    }

    pub(crate) fn stack(exposures: &[&[u8]], mode: SmartStackMode) -> Result<Self, String> {
        if !(2..=stack::MAX_EXPOSURES).contains(&exposures.len())
            || exposures.iter().any(|bytes| bytes.is_empty())
            || exposures.iter().map(|bytes| bytes.len()).sum::<usize>() > SMART_SOURCE_MAX_BYTES
        {
            return Err("choose 2 to 12 PNG or JPEG exposures totaling at most 8 MiB".into());
        }
        let (mut width, mut height) = (0, 0);
        let mut document = Document::new(1, 1)?;
        let mut pixels = 0;
        // Layers at the end render on top, so keep the first supplied exposure on top.
        for (index, bytes) in exposures.iter().enumerate().rev() {
            let id = format!("exposure-{}", index + 1);
            let mut exposure = match SmartInput::detect(bytes)? {
                SmartInput::Png => Document::from_png(bytes, &id)?,
                SmartInput::Jpeg => Document::from_jpeg(bytes, &id)?,
                _ => return Err("Smart Object stack inputs must be PNG or JPEG".into()),
            };
            let (w, h) = canvas_size(&exposure)?;
            width = width.max(w);
            height = height.max(h);
            pixels += u64::from(w) * u64::from(h);
            if pixels > stack::MAX_STACK_PIXELS {
                return Err("Smart Object stack exceeds its source pixel budget".into());
            }
            document.assets.merge(&exposure.assets);
            document.append(exposure.layers.pop().expect("image import has one layer"))?;
        }
        validate_dimensions(width, height)?;
        document.width = f64::from(width);
        document.height = f64::from(height);
        document.selection = Some("exposure-1".into());
        Self::prepare(document, mode)
    }

    fn prepare(document: Document, mode: SmartStackMode) -> Result<Self, String> {
        validate_source(&document)?;
        let bytes = project::write_embedded_photo(&document)?;
        let image = Self::render(&document, mode)?;
        let stack_mode = (mode != SmartStackMode::None).then_some(mode);
        let preview = super::digest(&image.png);
        let id = source_id(&bytes, &preview, stack_mode);
        Ok(Self {
            id,
            image,
            source: SmartSource {
                bytes: Arc::new(bytes),
                document: Arc::new(document),
                preview,
                stack_mode,
            },
        })
    }

    fn render_work(document: &Document, mode: SmartStackMode) -> Result<u64, String> {
        if mode != SmartStackMode::None {
            return stack::validate(document, mode);
        }
        let plan = crate::png_render::PngPlan::new(document, None, 1, None)?;
        Ok(plan.pixels + plan.source_pixels)
    }

    fn render(document: &Document, mode: SmartStackMode) -> Result<Image, String> {
        let (width, height) = canvas_size(document)?;
        let image = if mode == SmartStackMode::None {
            match document.layers.as_slice() {
                [layer]
                    if document.groups.is_empty()
                        && layer.visible
                        && layer.opacity == 1.0
                        && layer.blend == Blend::Normal
                        && layer.x == 0.0
                        && layer.y == 0.0
                        && layer.width == f64::from(width)
                        && layer.height == f64::from(height)
                        && layer.transform.is_none()
                        && layer.raster.as_ref().is_some_and(|raster| {
                            raster.mask.is_none()
                                && (raster.width, raster.height) == (width, height)
                        }) =>
                {
                    document
                        .assets
                        .0
                        .get(&layer.raster.as_ref().expect("checked raster").asset)
                        .ok_or("missing raster preview")?
                        .clone()
                }
                _ => normalized_png(&document.render_png(None, 1, None)?)?,
            }
        } else {
            stack::render(document, mode)?
        };
        Ok(image)
    }

    fn install(self, document: &mut Document) {
        document
            .assets
            .0
            .entry(self.source.preview.clone())
            .or_insert(self.image);
        document
            .smart_assets
            .0
            .entry(self.id)
            .or_insert(self.source);
    }
}

impl Document {
    pub(crate) fn place_smart_object(
        &mut self,
        source: PreparedSmart,
        id: String,
        x: f64,
        y: f64,
    ) -> Result<(), String> {
        if !x.is_finite() || !y.is_finite() {
            return Err("Smart Object placement requires a finite origin".into());
        }
        let link = (1..)
            .map(|index| format!("smart-{index}"))
            .find(|link| {
                !self
                    .layers
                    .iter()
                    .filter_map(|layer| layer.raster.as_ref()?.smart.as_ref())
                    .any(|item| item.link == *link)
            })
            .expect("finite number of layers");
        let raster = Raster {
            asset: source.source.preview.clone(),
            original: None,
            width: source.image.width,
            height: source.image.height,
            sequence: None,
            footage: None,
            mask: None,
            sampled_frame: None,
            smart: Some(SmartRef {
                link,
                source: source.id.clone(),
                origin: None,
                slot: None,
            }),
        };
        self.append(raster.into_layer(id.clone(), x, y))?;
        source.install(self);
        self.selection = Some(id);
        Ok(())
    }

    pub(crate) fn replace_smart_object(
        &mut self,
        id: &str,
        source: PreparedSmart,
    ) -> Result<(), String> {
        if self.smart_layer(id)?.origin.is_some() {
            return Err("this source is linked; compare and refresh it, or embed it before editing its contents".into());
        }
        self.replace_smart_source(id, source, SlotEdit::default())
    }

    fn replace_smart_source(
        &mut self,
        id: &str,
        source: PreparedSmart,
        edit: SlotEdit,
    ) -> Result<(), String> {
        let link = self.smart_layer(id)?.link.clone();
        self.require_unlocked_instances(&link)?;
        for layer in &self.layers {
            let Some(raster) = layer.raster.as_ref().filter(|item| {
                item.smart
                    .as_ref()
                    .is_some_and(|instance| instance.link == link)
            }) else {
                continue;
            };
            if raster.mask.is_some()
                && (raster.width, raster.height) != (source.image.width, source.image.height)
            {
                return Err("replacement must keep the native dimensions while a linked instance has a mask".into());
            }
        }
        let size = [source.image.width, source.image.height];
        for layer in &mut self.layers {
            if layer
                .raster
                .as_ref()
                .and_then(|raster| raster.smart.as_ref())
                .is_some_and(|instance| instance.link == link)
            {
                layer.replace_smart_picture(&source, size, edit)?;
            }
        }
        source.install(self);
        self.smart_assets = self.smart_assets.referenced_by(&self.layers)?;
        self.refresh_raster_assets()?;
        Ok(())
    }

    fn require_unlocked_instances(&self, link: &str) -> Result<(), String> {
        for layer in &self.layers {
            if layer
                .raster
                .as_ref()
                .and_then(|raster| raster.smart.as_ref())
                .is_some_and(|instance| instance.link == link)
            {
                layer.require_unlocked()?;
            }
        }
        Ok(())
    }

    fn smart_layer(&self, id: &str) -> Result<&SmartRef, String> {
        let index = self.layer_index(self.resolve_selection(id)?)?;
        self.layers[index]
            .raster
            .as_ref()
            .and_then(|raster| raster.smart.as_ref())
            .ok_or_else(|| format!("layer {id:?} is not an embedded Smart Object"))
    }

    fn smart_source(&self, id: &str) -> Result<&SmartSource, String> {
        let instance = self.smart_layer(id)?;
        self.smart_assets
            .0
            .get(&instance.source)
            .ok_or_else(|| "missing Smart Object contents".into())
    }

    /// Returns the editable contained artwork without exposing its asset bytes.
    pub fn inspect_smart_object(&self, id: &str) -> Result<Value, String> {
        let instance = self.smart_layer(id)?;
        let source = self.smart_source(id)?;
        let count = self
            .layers
            .iter()
            .filter_map(|layer| layer.raster.as_ref()?.smart.as_ref())
            .filter(|other| other.link == instance.link)
            .count();
        let (width, height) = canvas_size(&source.document)?;
        Ok(json!({
            "layer":self.resolve_selection(id)?, "link":instance.link, "instances":count,
            "width":width, "height":height, "preview":source.preview, "document":source.document.inspect(),
            "stack_mode":source.stack_mode.unwrap_or_default(),
            "supports_stack_modes":instance.origin.is_none() && stack::validate(&source.document, SmartStackMode::Mean).is_ok()
        }))
    }

    /// Returns a portable native project containing only this Smart Object's artwork.
    pub fn smart_object_project(&self, id: &str) -> Result<&[u8], String> {
        Ok(self.smart_source(id)?.bytes.as_slice())
    }

    pub(crate) fn edit_smart_object(
        &mut self,
        id: &str,
        changes: &[Value],
        work: &mut u64,
    ) -> Result<(), String> {
        if changes.is_empty() || changes.len() > MAX_SMART_SOURCE_EDITS {
            return Err(format!(
                "Smart Object edit requires between 1 and {MAX_SMART_SOURCE_EDITS} operations"
            ));
        }
        if changes.iter().any(|change| {
            matches!(
                change["op"].as_str(),
                Some("edit_smart" | "rasterize_smart" | "set_smart_stack_mode")
            )
        }) {
            return Err("nested Smart Object operations are unsupported".into());
        }
        let instance = self.smart_layer(id)?;
        if instance.origin.is_some() {
            return Err("embed the linked asset before editing its fallback contents".into());
        }
        self.require_unlocked_instances(&instance.link)?;
        let source = self.smart_source(id)?;
        let mode = source.stack_mode.unwrap_or_default();
        let mut document = (*source.document).clone();
        document.edit(changes)?;
        *work += PreparedSmart::render_work(&document, mode)?;
        if *work > MAX_SMART_RENDER_PIXELS {
            return Err("batch exceeds the Smart Object preview pixel budget".into());
        }
        self.replace_smart_object(id, PreparedSmart::prepare(document, mode)?)
    }

    /// Renders a proposed source stack mode without editing the document.
    pub fn smart_stack_preview(&self, id: &str, mode: SmartStackMode) -> Result<Vec<u8>, String> {
        self.require_embedded_stack(id)?;
        let source = self.smart_source(id)?;
        if source.stack_mode.unwrap_or_default() == mode {
            return self
                .asset_png(&source.preview)
                .map(<[u8]>::to_vec)
                .ok_or("missing Smart Object preview".into());
        }
        Ok((*PreparedSmart::render(&source.document, mode)?.png).clone())
    }

    fn require_embedded_stack(&self, id: &str) -> Result<(), String> {
        if self.smart_layer(id)?.origin.is_some() {
            return Err("embed the linked asset before changing its stack mode".into());
        }
        Ok(())
    }

    pub(crate) fn set_smart_stack_mode(
        &mut self,
        id: &str,
        mode: SmartStackMode,
        work: &mut u64,
    ) -> Result<(), String> {
        self.require_embedded_stack(id)?;
        self.require_unlocked_instances(&self.smart_layer(id)?.link)?;
        let source = self.smart_source(id)?;
        if source.stack_mode.unwrap_or_default() == mode {
            return Ok(());
        }
        let document = &source.document;
        *work += PreparedSmart::render_work(document, mode)?;
        if *work > MAX_SMART_RENDER_PIXELS {
            return Err("batch exceeds the Smart Object preview pixel budget".into());
        }
        self.replace_smart_object(id, PreparedSmart::prepare((**document).clone(), mode)?)
    }

    pub(crate) fn rasterize_smart_object(&mut self, id: &str) -> Result<(), String> {
        let index = self.unlocked_index(self.resolve_selection(id)?)?;
        let raster = self.layers[index]
            .raster
            .as_mut()
            .ok_or("layer is not a Smart Object")?;
        raster.smart.take().ok_or("layer is not a Smart Object")?;
        self.smart_assets = self.smart_assets.referenced_by(&self.layers)?;
        Ok(())
    }

    /// Returns whether native editability depends on embedded Smart Object contents.
    pub(crate) fn is_smart_layer(&self, id: &str) -> bool {
        self.smart_layer(id).is_ok()
    }

    pub fn has_smart_objects(&self) -> bool {
        self.layers.iter().any(|layer| {
            layer
                .raster
                .as_ref()
                .is_some_and(|raster| raster.smart.is_some())
        })
    }

    pub(crate) fn require_flattenable_export(&self) -> Result<(), String> {
        if self.has_smart_objects() {
            return Err("this editable export cannot preserve Smart Objects; rasterize them explicitly or render PNG/JPEG".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod revision_copy_tests {
    use std::fs;

    use crate::{
        EditBatch, ProjectEdit, ProjectFile, RevisionLayer, project::tests::TestDirectory,
    };
    use serde_json::json;

    use super::*;

    #[test]
    fn copied_revision_refuses_nested_history_without_touching_clean_smart_sources() {
        let lab = TestDirectory::new();
        let nested_path = lab.0.join("nested.json");
        let nested = ProjectFile::new(&nested_path);
        let mut child = Document::new(8, 8).unwrap();
        child
            .edit(&[
                json!({"op":"create","id":"shape","kind":"rectangle","x":1,"y":1,
            "width":3,"height":3,"fill":"#245365"}),
            ])
            .unwrap();
        nested.create(child).unwrap();
        let moved =
            EditBatch::try_from(vec![json!({"op":"move","id":"shape","x":2,"y":1})]).unwrap();
        nested.update(Some(0), ProjectEdit::Batch(moved)).unwrap();
        nested
            .update(
                Some(1),
                ProjectEdit::CommentRevision(
                    RevisionLayer {
                        from: 0,
                        to: 1,
                        layer: "shape".into(),
                    },
                    "Private embedded revision comment".into(),
                ),
            )
            .unwrap();
        let nested_bytes = fs::read(&nested_path).unwrap();
        let embedded: serde_json::Value = serde_json::from_slice(&nested_bytes).unwrap();
        assert!(
            !embedded["review"]["comments"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(!embedded["past"].as_array().unwrap().is_empty());

        let clean = nested.read().unwrap().document;
        let mut parent = Document::new(18, 8).unwrap();
        let canonical = PreparedSmart::prepare(clean.clone(), SmartStackMode::None).unwrap();
        let embedded_clean = canonical.source.bytes.clone();
        parent
            .place_smart_object(canonical, "clean".into(), 0.0, 0.0)
            .unwrap();
        let mut legacy = PreparedSmart::prepare(clean, SmartStackMode::None).unwrap();
        legacy.id = source_id(&nested_bytes, &legacy.source.preview, None);
        legacy.source.bytes = Arc::new(nested_bytes.clone());
        parent
            .place_smart_object(legacy, "legacy".into(), 9.0, 0.0)
            .unwrap();

        let path = lab.0.join("parent.json");
        let source = ProjectFile::new(&path);
        source.create(parent).unwrap();
        let opened = source.read().unwrap();
        assert_eq!(
            opened.document.smart_object_project("legacy").unwrap(),
            nested_bytes
        );
        let batch = EditBatch::try_from(vec![json!({"op":"delete","id":"legacy"})]).unwrap();
        let safe = source.update(Some(0), ProjectEdit::Batch(batch)).unwrap();
        let original = fs::read(&path).unwrap();
        let output = lab.0.join("copy.json");
        let refusal = source
            .write_revision_copy(0, 1, &output)
            .unwrap_err()
            .to_string();
        assert!(refusal.contains("not a standalone snapshot"), "{refusal}");
        assert!(!output.exists());
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::read(&nested_path).unwrap(), nested_bytes);

        source.write_revision_copy(1, 1, &output).unwrap();
        let reopened = ProjectFile::new(&output).read().unwrap();
        assert_eq!(reopened.revision, 0);
        assert_eq!(
            reopened.document.smart_object_project("clean").unwrap(),
            embedded_clean.as_slice()
        );
        assert_eq!(
            reopened.document.render_png(None, 1, None).unwrap(),
            safe.document.render_png(None, 1, None).unwrap()
        );
        assert!(reopened.document.smart_object_project("legacy").is_err());
        assert_eq!(fs::read(path).unwrap(), original);
    }
}
