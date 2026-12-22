//! Review and place a verified native frame's own cached artwork.

mod batch;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{EditBatch, ProjectEdit, ProjectError, ProjectFile};

use super::{Engine, Frame, IdmlLinkedAsset, Publication, STANDARD, Value, json};
use crate::publication::idml::{IDML_MAX_BYTES, NativeAssetPlacement, verify_cached_artwork};

/// Options for reviewing a selected set of native artwork caches.
#[derive(Clone, Copy, Debug, Default)]
pub struct NativeArtworkBatchOptions<'a> {
    pub proof_page: Option<&'a str>,
    pub allow_partial_page: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Binding {
    source_digest: String,
    record: NativeAssetPlacement,
    pub(super) media_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) partial_page: Option<[f64; 2]>,
}

impl Binding {
    pub(super) fn from_import(
        layout: &Publication,
        frame: Option<&Frame>,
        asset: &IdmlLinkedAsset,
        source_digest: Option<&str>,
    ) -> Option<Self> {
        let frame = frame?;
        let record = asset.native_placement.as_ref()?;
        let info = asset.cached_rendition.as_ref()?;
        let source_digest = source_digest?;
        if info.graphic_uid != record.graphic_uid || !matches_record(layout, frame, record) {
            return None;
        }
        let partial_page = if frame.fully_on_page(layout) {
            None
        } else {
            frame.trim_native_to_page(layout)?;
            Some([layout.width_mm, layout.height_mm])
        };
        Some(Self {
            source_digest: source_digest.into(),
            record: record.clone(),
            media_type: info.media_type.into(),
            partial_page,
        })
    }

    pub(super) fn partial_frame(&self, layout: &Publication, frame: &Frame) -> Option<Frame> {
        if self.partial_page != Some([layout.width_mm, layout.height_mm])
            || !matches_record(layout, frame, &self.record)
            || frame.fully_on_page(layout)
        {
            return None;
        }
        frame.trim_native_to_page(layout)
    }
}

fn matches_frame(layout: &Publication, frame: &Frame, record: &NativeAssetPlacement) -> bool {
    matches_record(layout, frame, record) && frame.fully_on_page(layout)
}

fn matches_record(layout: &Publication, frame: &Frame, record: &NativeAssetPlacement) -> bool {
    frame.valid(layout)
        && frame.page == format!("page-{}", record.page)
        && frame.rotation_degrees.is_none()
        && frame.image_quarter_turns.is_none()
        && frame.image_crop.is_none()
        && [frame.x_mm, frame.y_mm, frame.width_mm, frame.height_mm]
            == [
                record.clip_x_mm,
                record.clip_y_mm,
                record.clip_width_mm,
                record.clip_height_mm,
            ]
}

pub(in crate::publication) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

impl ProjectFile {
    /// Reviews a cached native picture or places it using the reviewed token and revision.
    /// Source bytes are read only from the caller, and only the placed pixels enter the edit.
    pub fn publication_cached_artwork(
        &self,
        revision: u64,
        id: &str,
        source: &[u8],
        plan: Option<&str>,
        proof: bool,
        cancelled: impl FnMut() -> bool,
    ) -> Result<(Value, Option<Vec<u8>>), ProjectError> {
        use ProjectError::InvalidEdit;
        let invalid = |message: &str| InvalidEdit(message.into());
        let snapshot = self.read()?;
        if snapshot.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        let document = &snapshot.document;
        let layout = document
            .publication
            .as_ref()
            .ok_or_else(|| invalid("No publication is open"))?;
        let slot = document.imported_artwork_slot(id).map_err(InvalidEdit)?;
        if slot.layer.is_some() {
            return Err(invalid(
                "This artwork is already resolved. Remove its replacement before placing the cached picture",
            ));
        }
        let binding = slot.native_cache.as_ref().filter(|binding| binding.partial_page.is_none()).ok_or_else(||
            invalid("No verified cache binding. Recover the original native stories with this version to review supported cached artwork"))?;
        let frame = slot
            .placement
            .as_ref()
            .filter(|frame| matches_frame(layout, frame, &binding.record))
            .ok_or_else(|| {
                invalid("The page-local frame no longer matches the verified native artwork record")
            })?;
        frame.check_supported_image().map_err(InvalidEdit)?;
        let index = record_index(id)
            .ok_or_else(|| invalid("This slot has no original native graphic record"))?;
        if source.is_empty() || source.len() > IDML_MAX_BYTES {
            return Err(invalid(
                "Supply the original native source of at most 16 MiB",
            ));
        }
        let source_digest = digest(source);
        if source_digest != binding.source_digest {
            return Err(invalid(
                "Choose the exact original native source used to recover these stories",
            ));
        }
        let raster = verify_cached_artwork(
            source,
            index,
            &binding.record,
            frame.native_image_geometry.as_ref(),
        )
        .map_err(InvalidEdit)?;
        let info = raster.info().clone();
        if !placement_media(info.media_type) || info.media_type != binding.media_type {
            return Err(invalid(
                "Placement requires a matching verified JPEG or TIFF cache",
            ));
        }

        let path = self
            .path()
            .canonicalize()
            .map_err(|_| ProjectError::InvalidPath("Artwork review project path is unavailable"))?;
        let mut review = Sha256::new();
        review.update(b"liris-native-artwork-review-v2\0");
        review.update(path.as_os_str().as_encoded_bytes());
        review.update([0]);
        review.update(revision.to_le_bytes());
        review.update(id.as_bytes());
        review.update([0]);
        review.update(source_digest.as_bytes());
        review.update([0]);
        review.update(serde_json::to_vec(&frame.native_image_geometry).expect("valid native crop"));
        let token = format!("{:x}", review.finalize());
        let bytes = frame
            .verify_cache_image(&info, raster.into_bytes())
            .map_err(InvalidEdit)?;
        let change =
            json!({"op":"relink_publication_artwork","id":id,"image_data":STANDARD.encode(bytes)});
        let mut report = json!({
            "revision":revision, "slot":id, "plan":token, "placement":frame, "cached_rendition":info,
            "fit":frame.fit(),
            "fit_provenance":verified_fit_provenance(frame),
            "warning":match frame.fit() {
                "verified-native-clipping" => "Cached artwork may be reduced. The verified clipping path, holes, scale and offset are applied to the raster. Proxy rounding may adjust one row.",
                "verified-native-crop" => "Cached artwork may be reduced. Verified native scale and offset are preserved, including transparent padding. TIFF is normalized to PNG and proxy rounding may adjust one row. Source metadata and native effects are omitted.",
                _ => "Cached artwork may be reduced. Centered cover may crop pixels when no verified native viewport is carried by this project.",
            }
        });
        if let Some(plan) = plan {
            if plan != token || proof {
                return Err(invalid(
                    "The reviewed cache plan does not match. Preview this slot and source again",
                ));
            }
            let batch = EditBatch::try_from(vec![change])
                .map_err(|error| InvalidEdit(error.to_string()))?;
            let saved = self.update_cancellable(revision, ProjectEdit::Batch(batch), cancelled)?;
            report["revision"] = json!(saved.revision);
            report["placed"] = json!(true);
            return Ok((report, None));
        }
        let mut candidate = document.clone();
        candidate
            .edit(&[change])
            .map_err(|error| InvalidEdit(error.to_string()))?;
        let png = if proof {
            let boards = candidate.artboards();
            let board = boards
                .iter()
                .find(|board| board.id == frame.page)
                .ok_or_else(|| invalid("Artwork proof page is unavailable"))?;
            if board.width.ceil() * board.height.ceil() > 2_000_000.0 {
                return Err(invalid("Artwork proof exceeds two million page pixels"));
            }
            Some(
                candidate
                    .render_png(Some(&frame.page), 1, None)
                    .map_err(InvalidEdit)?,
            )
        } else {
            None
        };
        Ok((report, png))
    }
}

fn verified_fit_provenance(frame: &Frame) -> &'static str {
    match frame.fit() {
        "verified-native-clipping" => "source-reverified-native-clipping",
        "verified-native-crop" => "source-reverified-native-viewport",
        _ => "centered-cover",
    }
}

fn placement_media(media_type: &str) -> bool {
    matches!(media_type, "image/jpeg" | "image/tiff")
}

fn record_index(id: &str) -> Option<usize> {
    id.strip_prefix("imported-graphic-")
        .and_then(|value| value.parse::<usize>().ok())
        .and_then(|value| value.checked_sub(1))
}
