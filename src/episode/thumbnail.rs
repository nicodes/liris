//! Editable thumbnail projects based on exact original recording pictures.
use std::sync::Arc;

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::{
    Document, PNG_MAX_PIXELS,
    raster::Placement,
    recordings::{
        RecordingPicture, RecordingRational, RecordingRoot, RecordingStatus, RecordingTime,
    },
};

const BASIS: u16 = 10_000;
pub const FRAME_LAYER_ID: &str = "thumbnail-frame";
const TITLE_LAYER_ID: &str = "thumbnail-title";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ThumbnailCrop {
    pub focus_x_bp: u16,
    pub focus_y_bp: u16,
    pub zoom_bp: u16,
}

impl Default for ThumbnailCrop {
    fn default() -> Self {
        Self {
            focus_x_bp: BASIS / 2,
            focus_y_bp: BASIS / 2,
            zoom_bp: BASIS,
        }
    }
}

impl ThumbnailCrop {
    fn validate(self) -> Result<(), String> {
        for (field, value, least, most) in [
            ("focus_x_bp", self.focus_x_bp, 0, BASIS),
            ("focus_y_bp", self.focus_y_bp, 0, BASIS),
            ("zoom_bp", self.zoom_bp, BASIS, 4 * BASIS),
        ] {
            if !(least..=most).contains(&value) {
                return Err(format!(
                    "{field} is {value}, the limits are {least} to {most} (hundredths of a percent)"
                ));
            }
        }
        Ok(())
    }

    fn placement(self, canvas: [u32; 2], picture: [u32; 2]) -> (f64, f64, f64, f64) {
        let [width, height] = canvas.map(f64::from);
        let [original_width, original_height] = picture.map(f64::from);
        let scale = (width / original_width).max(height / original_height)
            * f64::from(self.zoom_bp)
            / f64::from(BASIS);
        let scaled_width = original_width * scale;
        let scaled_height = original_height * scale;
        let focal_x = scaled_width * f64::from(self.focus_x_bp) / f64::from(BASIS);
        let focal_y = scaled_height * f64::from(self.focus_y_bp) / f64::from(BASIS);
        let x = (width / 2.0 - focal_x).clamp((width - scaled_width).min(0.0), 0.0);
        let y = (height / 2.0 - focal_y).clamp((height - scaled_height).min(0.0), 0.0);
        (x, y, scaled_width, scaled_height)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ThumbnailSpec {
    pub variant: String,
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub crop: ThumbnailCrop,
}

impl Default for ThumbnailSpec {
    fn default() -> Self {
        Self {
            variant: "thumbnail".into(),
            title: String::new(),
            width: 1280,
            height: 720,
            crop: ThumbnailCrop::default(),
        }
    }
}

impl ThumbnailSpec {
    fn validate(&self) -> Result<(), String> {
        if self.variant.len() > 128 || !crate::valid_layer_id(&self.variant) {
            return Err("Use a valid thumbnail variant ID".into());
        }
        if self.title.len() > 512
            || self.title.chars().count() > 128
            || self.title.chars().any(|c| c.is_control() && c != '\n')
        {
            return Err("Thumbnail titles can contain up to 128 characters".into());
        }
        if !(16..=4096).contains(&self.width)
            || !(16..=4096).contains(&self.height)
            || u64::from(self.width) * u64::from(self.height) > PNG_MAX_PIXELS
        {
            return Err(
                "Thumbnail dimensions must fit 16–4096 pixels per axis and the Photo pixel limit"
                    .into(),
            );
        }
        self.crop.validate()
    }
}

/// Both the requested source-relative cue and the actual presentation clock are retained.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ThumbnailFrameSource {
    pub episode_revision: u64,
    pub program_frame: u32,
    pub recording: String,
    pub source_sha256: String,
    pub requested_source_time: String,
    pub presentation_timestamp: i64,
    pub time_base: RecordingRational,
    pub container_origin_us: i64,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ThumbnailProvenance {
    pub variant: String,
    pub frame: ThumbnailFrameSource,
    pub frame_asset: String,
    pub crop: ThumbnailCrop,
    pub width: u32,
    pub height: u32,
}

pub struct CapturedThumbnailFrame {
    pub source: ThumbnailFrameSource,
    pub picture: RecordingPicture,
}

#[derive(Debug, Serialize)]
pub struct ThumbnailReview {
    pub provenance: ThumbnailProvenance,
    pub frame_asset_current: bool,
    pub episode_revision_current: Option<bool>,
    pub original: Option<RecordingStatus>,
}

pub fn capture_thumbnail_frame(
    source: &Document,
    root: &RecordingRoot,
    episode_revision: u64,
    program_frame: u32,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<CapturedThumbnailFrame, String> {
    let program = source
        .resolve_episode_program()?
        .ok_or("Apply an approved episode before choosing a thumbnail frame")?;
    if program.dissolve_at(program_frame).is_some() {
        return Err(
            "Choose a frame outside the dissolve for a thumbnail backed by one original picture"
                .into(),
        );
    }
    let clip = program
        .clip_at_frame(program_frame)
        .ok_or("Choose a frame inside the approved episode")?;
    let info = source.recording(&clip.clip.source.recording)?;
    let speed = clip.clip.speed.unwrap_or(RecordingRational {
        numerator: 1,
        denominator: 1,
    });
    let offset = u128::from(clip.picture_frame(program_frame) - clip.start_frame);
    let numer = offset * u128::from(program.clock.denominator) * u128::from(speed.numerator);
    let denom = u128::from(program.clock.numerator) * u128::from(speed.denominator);
    let microseconds = 1_000_000u128;
    let source_start = u128::from(clip.clip.source.start_us);
    let source_end = u128::from(clip.clip.source.end_us);
    let time = if numer * microseconds >= (source_end - source_start) * denom {
        (source_end - 1, microseconds)
    } else {
        (
            source_start * denom + numer * microseconds,
            denom * microseconds,
        )
    };
    let divisor = gcd(time.0, time.1);
    let numer = u64::try_from(time.0 / divisor)
        .map_err(|_| "Thumbnail cue exceeds the exact source clock range")?;
    let denom = u32::try_from(time.1 / divisor)
        .map_err(|_| "Thumbnail cue exceeds the exact source clock range")?;
    let (picture, origin) =
        root.native_picture_at(info, RecordingTime::new(numer, denom)?, cancelled)?;
    let metadata = ThumbnailFrameSource {
        episode_revision,
        program_frame,
        recording: info.id.clone(),
        source_sha256: info.sha256.clone(),
        requested_source_time: format!("{numer}/{denom}"),
        presentation_timestamp: picture.timestamp,
        time_base: picture.time_base,
        container_origin_us: origin,
        width: picture.width,
        height: picture.height,
    };
    Ok(CapturedThumbnailFrame {
        source: metadata,
        picture,
    })
}

impl CapturedThumbnailFrame {
    pub fn write_png(&self, output: &std::path::Path) -> Result<(), crate::ProjectError> {
        crate::project::store(output, &self.picture.png, false)
    }

    /// Renders the editable thumbnail at a small side length for visual comparison.
    pub fn variant_proof(
        self,
        episode: &Document,
        spec: &ThumbnailSpec,
    ) -> Result<Vec<u8>, String> {
        let scale = (320.0 / f64::from(spec.width.max(spec.height))).min(1.0);
        self.create_document(episode, spec)?
            .render_artwork_view_png("main", scale)
    }

    /// Makes a separate editable Photo project with a native-size raster asset, editable
    /// framing, and channel colors, type and logo pinned from the chosen source revision.
    pub fn create_document(
        self,
        episode: &Document,
        spec: &ThumbnailSpec,
    ) -> Result<Document, String> {
        spec.validate()?;
        let mut document = Document::new(spec.width, spec.height)?;
        episode.copy_brand_style_to(&mut document)?;
        document.apply_raster(Placement::new(&self.picture.png, FRAME_LAYER_ID, 0.0, 0.0)?)?;
        let frame_asset = document
            .layers
            .iter()
            .find(|layer| layer.id == FRAME_LAYER_ID)
            .and_then(|layer| layer.raster.as_ref())
            .expect("placed native frame")
            .asset
            .clone();
        let provenance = ThumbnailProvenance {
            variant: spec.variant.clone(),
            frame: self.source,
            frame_asset,
            crop: spec.crop,
            width: spec.width,
            height: spec.height,
        };
        document.apply_thumbnail_placement(&provenance, spec.crop)?;
        if !spec.title.trim().is_empty() {
            document.add_thumbnail_title(spec)?;
        }
        document.add_thumbnail_logo(spec)?;
        let mut state = document.episode.as_deref().cloned().unwrap_or_default();
        state.thumbnail = Some(provenance);
        document.episode = Some(Arc::new(state));
        document.validate()?;
        Ok(document)
    }
}

impl Document {
    pub fn thumbnail_provenance(&self) -> Option<&ThumbnailProvenance> {
        self.episode.as_deref()?.thumbnail.as_ref()
    }

    pub(crate) fn package_thumbnail(
        &self,
        episode: &Document,
        revision: u64,
        root: &RecordingRoot,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        let provenance = self
            .thumbnail_provenance()
            .ok_or("Choose a saved episode thumbnail")?;
        let review = self.review_thumbnail(Some((episode, revision)), None)?;
        if review.episode_revision_current != Some(true) || !review.frame_asset_current {
            return Err(
                "The selected thumbnail must retain the original frame from this render revision"
                    .into(),
            );
        }
        let captured = capture_thumbnail_frame(
            episode,
            root,
            revision,
            provenance.frame.program_frame,
            cancelled,
        )?;
        let image = crate::raster::normalized_png(&captured.picture.png)?;
        if captured.source != provenance.frame
            || format!("{:x}", Sha256::digest(image.png.as_slice())) != provenance.frame_asset
        {
            return Err(
                "The selected thumbnail does not match the approved frame and original bytes"
                    .into(),
            );
        }
        self.render_artwork_view_png("main", 1.0)
    }

    pub fn review_thumbnail(
        &self,
        episode: Option<(&Document, u64)>,
        root: Option<&RecordingRoot>,
    ) -> Result<ThumbnailReview, String> {
        let provenance = self
            .thumbnail_provenance()
            .ok_or("This project has no thumbnail provenance")?;
        let frame_asset_current = self.layers.iter().any(|layer| {
            layer.id == FRAME_LAYER_ID
                && layer
                    .raster
                    .as_ref()
                    .is_some_and(|raster| raster.asset == provenance.frame_asset)
        });
        let original = match (episode, root) {
            (Some((episode, _)), Some(root)) => {
                Some(match episode.recording(&provenance.frame.recording) {
                    Ok(record) if record.sha256 == provenance.frame.source_sha256 => {
                        root.status(record)
                    }
                    Ok(_) => RecordingStatus::Changed,
                    Err(_) => RecordingStatus::Missing,
                })
            }
            _ => None,
        };
        Ok(ThumbnailReview {
            provenance: provenance.clone(),
            frame_asset_current,
            episode_revision_current: episode
                .map(|(_, revision)| revision == provenance.frame.episode_revision),
            original,
        })
    }

    pub(crate) fn edit_thumbnail_crop(&mut self, crop: ThumbnailCrop) -> Result<(), String> {
        crop.validate()?;
        let provenance = self
            .thumbnail_provenance()
            .cloned()
            .ok_or("This project has no thumbnail provenance")?;
        let raster = self
            .layers
            .iter()
            .find(|layer| layer.id == FRAME_LAYER_ID)
            .and_then(|layer| layer.raster.as_ref())
            .ok_or("The original thumbnail frame layer is missing")?;
        if raster.asset != provenance.frame_asset {
            return Err("The thumbnail frame asset changed. Restore the captured frame before adjusting its focal crop".into());
        }
        self.apply_thumbnail_placement(&provenance, crop)?;
        let mut state = self.episode.as_deref().cloned().expect("thumbnail episode");
        state.thumbnail.as_mut().expect("thumbnail provenance").crop = crop;
        self.episode = Some(Arc::new(state));
        Ok(())
    }

    fn apply_thumbnail_placement(
        &mut self,
        provenance: &ThumbnailProvenance,
        crop: ThumbnailCrop,
    ) -> Result<(), String> {
        let (x, y, w, h) = crop.placement(
            [provenance.width, provenance.height],
            [provenance.frame.width, provenance.frame.height],
        );
        self.edit(&[
            json!({"op":"move","id":FRAME_LAYER_ID,"x":x,"y":y}),
            json!({"op":"set","id":FRAME_LAYER_ID,"name":"Original recording frame","width":w,"height":h}),
        ])
    }

    fn add_thumbnail_title(&mut self, spec: &ThumbnailSpec) -> Result<(), String> {
        let style = self.resolved_brand_style();
        let layout = style.as_ref().and_then(|style| {
            style
                .layouts
                .iter()
                .find(|layout| layout.role == super::brand::BrandLayoutRole::Thumbnail)
        });
        let layout = layout.map_or([650, 6200, 8700, 3050], |layout| {
            [layout.x_bp, layout.y_bp, layout.width_bp, layout.height_bp]
        });
        let normalize = |value| f64::from(value) / f64::from(BASIS);
        let [x, y, width, height] = [
            normalize(layout[0]) * f64::from(spec.width),
            normalize(layout[1]) * f64::from(spec.height),
            normalize(layout[2]) * f64::from(spec.width),
            normalize(layout[3]) * f64::from(spec.height),
        ];
        let foreground = style
            .as_ref()
            .map_or("#ffffff", |style| style.foreground.as_str());
        let background = style
            .as_ref()
            .map_or("#191e28", |style| style.background.as_str());
        let accent = style
            .as_ref()
            .map_or("#ffb550", |style| style.accent.as_str());
        let margin = (height * 0.14).min(width * 0.13);
        self.edit(&[
            json!({"op":"create","kind":"rectangle","id":"thumbnail-title-plate","x":x,"y":y,"width":width,"height":height,"fill":background}),
            json!({"op":"create","kind":"rectangle","id":"thumbnail-title-accent","x":x,"y":y,"width":(margin * 0.35).max(0.1),"height":height,"fill":accent}),
        ])?;
        let size = (height * 0.46).clamp(1.0, 500.0);
        let mut text = json!({"op":"add_text","id":TITLE_LAYER_ID,"text":spec.title,"x":x+margin,"y":y+margin,"size":size,"fill":foreground});
        if let Some(font) = style.as_ref().and_then(|style| style.font_asset.as_deref()) {
            text["font"] = json!(font);
        } else {
            text["font_data"] =
                json!(STANDARD.encode(include_bytes!("../docs/slides/fonts/DejaVuSans.ttf")));
        }
        self.edit(&[text])?;
        let title = self
            .layers
            .iter()
            .find(|layer| layer.id == TITLE_LAYER_ID)
            .expect("editable text");
        let scale =
            ((width - 2.0 * margin) / title.width).min((height - 2.0 * margin) / title.height);
        if scale < 1.0 {
            self.edit(&[
                json!({"op":"set_text","id":TITLE_LAYER_ID,"size":(size*scale).max(1.0)}),
            ])?;
        }
        // Shaping can change line height when the text is fitted to the
        // available width. Centre the final measured block inside the plate.
        let title = self
            .layers
            .iter()
            .find(|layer| layer.id == TITLE_LAYER_ID)
            .expect("fitted text");
        let top = y + (height - title.height).max(0.0) / 2.0;
        self.edit(&[json!({"op":"move","id":TITLE_LAYER_ID,"x":x+margin,"y":top})])?;
        Ok(())
    }

    fn add_thumbnail_logo(&mut self, spec: &ThumbnailSpec) -> Result<(), String> {
        let style = self.resolved_brand_style();
        if let Some(logo) = style.as_ref().and_then(|style| style.logo_asset.as_deref()) {
            let bytes = self
                .brand_logo_bytes(logo)
                .ok_or("The approved brand logo is unavailable")?;
            let side = f64::from(spec.height.min(spec.width)) * 0.16;
            let placement = Placement::new(
                bytes,
                "thumbnail-logo",
                f64::from(spec.width) * 0.94 - side,
                f64::from(spec.height) * 0.06,
            )?;
            self.apply_raster(placement)?;
            let layer = self
                .layers
                .iter()
                .find(|layer| layer.id == "thumbnail-logo")
                .expect("brand logo layer");
            let scale = side / layer.width.max(layer.height);
            self.edit(&[
                json!({"op":"set","id":"thumbnail-logo","name":"Channel logo",
                "width":layer.width*scale,"height":layer.height*scale}),
            ])?;
        }
        Ok(())
    }
}

impl ThumbnailProvenance {
    pub(crate) fn validate(&self) -> Result<(), String> {
        ThumbnailSpec {
            variant: self.variant.clone(),
            title: String::new(),
            width: self.width,
            height: self.height,
            crop: self.crop,
        }
        .validate()?;
        self.frame.requested_source_time.parse::<RecordingTime>()?;
        let digest = |value: &str| {
            value.len() == 64
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        };
        if !crate::valid_layer_id(&self.frame.recording)
            || !digest(&self.frame.source_sha256)
            || !digest(&self.frame_asset)
            || self.frame.time_base.numerator == 0
            || self.frame.time_base.denominator == 0
            || self.frame.width == 0
            || self.frame.height == 0
            || u64::from(self.frame.width) * u64::from(self.frame.height) > PNG_MAX_PIXELS
        {
            return Err("Invalid original picture metadata for the thumbnail".into());
        }
        Ok(())
    }
}

fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ProjectEdit, ProjectError, ProjectFile};

    fn captured_frame() -> CapturedThumbnailFrame {
        let mut image = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut image, 64, 48);
            encoder.set_color(png::ColorType::Rgba);
            let mut writer = encoder.write_header().unwrap();
            writer
                .write_image_data(&[35, 123, 176, 255].repeat(64 * 48))
                .unwrap();
        }
        let clock = RecordingRational {
            numerator: 1,
            denominator: 12_000,
        };
        CapturedThumbnailFrame {
            source: ThumbnailFrameSource {
                episode_revision: 9,
                program_frame: 12,
                recording: "interview".into(),
                source_sha256: "a".repeat(64),
                requested_source_time: "1001/3000".into(),
                presentation_timestamp: 29_218,
                time_base: clock,
                container_origin_us: 2_103_000,
                width: 64,
                height: 48,
            },
            picture: RecordingPicture {
                png: image,
                timestamp: 29_218,
                time_base: clock,
                width: 64,
                height: 48,
            },
        }
    }

    #[test]
    fn title_is_vertically_centred_after_fitting_the_actual_glyphs() {
        let episode = Document::new(64, 48).unwrap();
        for title in [
            "Night",
            "Draw a night ferry in five colors",
            "Light\non water",
        ] {
            let cover = captured_frame()
                .create_document(
                    &episode,
                    &ThumbnailSpec {
                        title: title.into(),
                        width: 480,
                        height: 270,
                        ..ThumbnailSpec::default()
                    },
                )
                .unwrap();
            let layer = |id: &str| cover.layers.iter().find(|item| item.id == id).unwrap();
            let plate = layer("thumbnail-title-plate");
            let text = layer(TITLE_LAYER_ID);
            let above = text.y - plate.y;
            let below = plate.y + plate.height - (text.y + text.height);
            assert!(above > 0.0 && (above - below).abs() < 1e-6, "{title}");
            assert!(text.x > plate.x && text.x + text.width <= plate.x + plate.width);
        }
    }

    #[test]
    fn brand_logo_is_an_editable_layer_outside_the_frame_crop() {
        use crate::episode::brand::{BrandEdit, PreparedBrandKit};

        let mut episode = Document::new(64, 48).unwrap();
        let spec = serde_json::from_value(json!({
            "id":"coast","version":1,
            "palette":{"foreground":"#ffffff","background":"#234555","accent":"#fda030"}
        }))
        .unwrap();
        let logo = captured_frame().picture.png;
        let kit = PreparedBrandKit::create(spec, None, Some(logo)).unwrap();
        episode
            .edit_brand(BrandEdit::Apply {
                kit: Box::new(kit),
                replace: false,
            })
            .unwrap();
        let mut cover = captured_frame()
            .create_document(
                &episode,
                &ThumbnailSpec {
                    width: 400,
                    height: 200,
                    ..ThumbnailSpec::default()
                },
            )
            .unwrap();
        let positions = |doc: &Document, id: &str| {
            let layer = doc.layers.iter().find(|layer| layer.id == id).unwrap();
            [layer.x, layer.y, layer.width, layer.height]
        };
        let before = positions(&cover, FRAME_LAYER_ID);
        cover
            .edit_thumbnail_crop(ThumbnailCrop {
                focus_x_bp: 8_500,
                focus_y_bp: 4_000,
                zoom_bp: 20_000,
            })
            .unwrap();
        assert_ne!(positions(&cover, FRAME_LAYER_ID), before);
        assert_eq!(
            positions(&cover, "thumbnail-logo"),
            [344.0, 12.0, 32.0, 24.0]
        );
    }

    #[test]
    fn preserves_native_asset_and_exact_clock_when_reframing_and_reopening() {
        let directory =
            std::env::temp_dir().join(format!("liris-thumbnail-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let project = ProjectFile::new(directory.join("portrait.json"));
        let episode = Document::new(32, 32).unwrap();
        let thumbnail = captured_frame()
            .create_document(
                &episode,
                &ThumbnailSpec {
                    variant: "portrait".into(),
                    title: "Editable title".into(),
                    width: 48,
                    height: 32,
                    ..ThumbnailSpec::default()
                },
            )
            .unwrap();
        let initial = project.create(thumbnail).unwrap();
        let saved = project.read().unwrap();
        let original = saved.document.thumbnail_provenance().unwrap().clone();
        let declared = saved.document.inspect();
        assert!(
            declared["layers"]
                .as_array()
                .unwrap()
                .iter()
                .any(|layer| layer["id"] == TITLE_LAYER_ID)
        );
        assert_eq!(original.frame.time_base.denominator, 12_000);
        assert_eq!(original.frame.presentation_timestamp, 29_218);
        assert_eq!(original.frame.container_origin_us, 2_103_000);
        let original_pixels = saved
            .document
            .asset_png(&original.frame_asset)
            .unwrap()
            .to_vec();
        let crop = ThumbnailCrop {
            focus_x_bp: 9_000,
            focus_y_bp: 8_000,
            zoom_bp: 16_000,
        };
        assert!(matches!(
            project.update(Some(initial.revision + 1), ProjectEdit::ThumbnailCrop(crop)),
            Err(ProjectError::Conflict { .. })
        ));
        let reframed = project
            .update(Some(initial.revision), ProjectEdit::ThumbnailCrop(crop))
            .unwrap();
        let proof = reframed
            .document
            .render_artwork_view_png("main", 1.0)
            .unwrap();
        assert_eq!(&proof[16..24], &[0, 0, 0, 48, 0, 0, 0, 32]);
        let review = reframed
            .document
            .review_thumbnail(Some((&episode, 10)), None)
            .unwrap();
        assert_eq!(review.provenance.crop, crop);
        assert_eq!(review.provenance.frame, original.frame);
        assert!(review.frame_asset_current);
        assert_eq!(review.episode_revision_current, Some(false));
        assert_eq!(
            reframed.document.asset_png(&original.frame_asset),
            Some(original_pixels.as_slice())
        );
        let undone = project
            .update(Some(reframed.revision), ProjectEdit::Undo)
            .unwrap();
        assert_eq!(undone.document.thumbnail_provenance(), Some(&original));
        let mut removed = undone.document;
        removed
            .edit(&[json!({"op":"delete","id":FRAME_LAYER_ID})])
            .unwrap();
        assert!(
            !removed
                .review_thumbnail(None, None)
                .unwrap()
                .frame_asset_current
        );
        assert!(removed.edit_thumbnail_crop(crop).is_err());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn focal_point_is_clamped_at_edges_without_exposing_empty_canvas() {
        let crop = ThumbnailCrop {
            focus_x_bp: 10_000,
            focus_y_bp: 0,
            zoom_bp: 20_000,
        };
        assert_eq!(
            crop.placement([1280, 720], [1920, 1080]),
            (-1280.0, 0.0, 2560.0, 1440.0)
        );
    }
}
