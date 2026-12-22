//! Revision-locked batch recovery of verified native artwork.
use std::collections::{BTreeMap, BTreeSet};

use super::{
    NativeArtworkBatchOptions, digest, matches_frame, placement_media, record_index,
    verified_fit_provenance,
};
use crate::publication::idml::{IDML_MAX_BYTES, SOURCE_CLIPPING_REFUSAL, verify_cached_artworks};
use crate::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const MAX_SLOTS: usize = 8;
const MAX_CACHE_BYTES: usize = 8 * 1024 * 1024;
const MAX_CACHE_PIXELS: u64 = 8_000_000;
const MAX_PROOF_PIXELS: f64 = 2_000_000.0;

impl ProjectFile {
    /// Reviews one explicit selection from the original source, or restores it as one edit.
    pub fn publication_cached_artwork_batch(
        &self,
        revision: u64,
        ids: &[String],
        source: &[u8],
        plan: Option<&str>,
        proof_page: Option<&str>,
        cancelled: impl FnMut() -> bool,
    ) -> Result<(Value, Option<Vec<u8>>), ProjectError> {
        self.publication_cached_artwork_batch_with_options(
            revision,
            ids,
            source,
            plan,
            NativeArtworkBatchOptions {
                proof_page,
                allow_partial_page: false,
            },
            cancelled,
        )
    }

    /// Reviews or restores native caches, with optional cropping of verified page intersections.
    pub fn publication_cached_artwork_batch_with_options(
        &self,
        revision: u64,
        ids: &[String],
        source: &[u8],
        plan: Option<&str>,
        options: NativeArtworkBatchOptions<'_>,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<(Value, Option<Vec<u8>>), ProjectError> {
        use ProjectError::InvalidEdit;
        let NativeArtworkBatchOptions {
            proof_page,
            allow_partial_page,
        } = options;
        let invalid = |message: &str| InvalidEdit(message.into());
        let selected: BTreeSet<_> = ids.iter().map(String::as_str).collect();
        if selected.is_empty()
            || selected.len() > MAX_SLOTS
            || selected.len() != ids.len()
            || selected.iter().any(|id| !crate::Artboard::is_valid_id(id))
        {
            return Err(invalid("Select 1 to 8 distinct artwork slot IDs"));
        }
        if source.is_empty() || source.len() > IDML_MAX_BYTES {
            return Err(invalid(
                "Supply the original native source of at most 16 MiB",
            ));
        }
        if proof_page.is_some() && plan.is_some() {
            return Err(invalid(
                "Review a combined proof before applying a cache plan",
            ));
        }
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
        let source_digest = digest(source);
        let mut rows = BTreeMap::new();
        let mut verified = Vec::new();
        for slot in &layout.imported_artwork {
            let id = slot.id.as_str();
            if !selected.contains(id) {
                rows.insert(
                    id,
                    status(
                        "skipped",
                        "This artwork slot was outside the reviewed selection",
                    ),
                );
                continue;
            }
            let row = if slot.layer.is_some() {
                status(
                    "already_resolved",
                    "Remove the current replacement before restoring a cached picture",
                )
            } else if let Some(binding) = &slot.native_cache {
                if binding.source_digest != source_digest {
                    status(
                        "wrong_source",
                        "Choose the exact original native source used to recover this placement",
                    )
                } else if !placement_media(&binding.media_type) {
                    status(
                        "unsupported",
                        "Placement requires a verified JPEG or TIFF cache",
                    )
                } else if let Some(error) = slot
                    .placement
                    .as_ref()
                    .and_then(|frame| frame.check_supported_image().err())
                {
                    status("unsupported", &error)
                } else if binding.partial_page.is_some() && !allow_partial_page {
                    status(
                        "no_verified_cache",
                        "This frame crosses a page edge. Review the selection with cropping at the original page edge enabled.",
                    )
                } else if let Some((index, frame)) = record_index(id).zip(slot.placement.as_ref()) {
                    let visible_bounds = binding
                        .partial_frame(layout, frame)
                        .map(|frame| frame.bounds_mm());
                    if visible_bounds.is_some()
                        || (binding.partial_page.is_none()
                            && matches_frame(layout, frame, &binding.record))
                    {
                        verified.push((id, index, frame, binding, visible_bounds));
                        continue;
                    }
                    status(
                        "unverifiable",
                        "The frame or page no longer matches the verified native graphic record",
                    )
                } else {
                    status(
                        "unverifiable",
                        "The frame no longer matches the verified native graphic record",
                    )
                }
            } else {
                status(
                    "no_verified_cache",
                    "No verified cached rendition was recovered for this slot",
                )
            };
            rows.insert(id, row);
        }
        for &id in &selected {
            if !rows.contains_key(id) && !verified.iter().any(|(known, _, _, _, _)| *known == id) {
                rows.insert(
                    id,
                    status(
                        "unknown_slot",
                        "This artwork slot does not exist in the publication",
                    ),
                );
            }
        }
        let mut changes = Vec::new();
        let mut pages = BTreeSet::new();
        let mut bytes = 0;
        let mut pixels = 0;
        let mut placement_bytes = 0;
        if !verified.is_empty() {
            let rasters = verify_cached_artworks(
                source,
                verified.iter().map(|(_, index, frame, binding, _)| {
                    (
                        *index,
                        &binding.record,
                        frame.native_image_geometry.as_ref(),
                    )
                }),
                &mut cancelled,
            );
            match rasters {
                Ok(rasters) => {
                    for ((id, _, frame, binding, visible_bounds), result) in
                        verified.into_iter().zip(rasters)
                    {
                        match result {
                            Ok(raster) if raster.info().media_type == binding.media_type => {
                                let info = raster.info().clone();
                                bytes += info.bytes;
                                pixels += u64::from(info.width) * u64::from(info.height);
                                if bytes > MAX_CACHE_BYTES || pixels > MAX_CACHE_PIXELS {
                                    rows.insert(id,status("over_budget","Combined caches exceed 8 MiB or eight million decoded pixels"));
                                    continue;
                                }
                                let reviewed =
                                    match frame.verify_cache_image(&info, raster.into_bytes()) {
                                        Ok(bytes) => bytes,
                                        Err(error) => {
                                            rows.insert(id, status("unsupported", &error));
                                            continue;
                                        }
                                    };
                                placement_bytes += reviewed.len();
                                if placement_bytes > MAX_CACHE_BYTES {
                                    rows.insert(
                                        id,
                                        status(
                                            "over_budget",
                                            "Normalized artwork placement bytes exceed 8 MiB",
                                        ),
                                    );
                                    continue;
                                }
                                let mut row = json!({"status":"ready","placement":frame,"cached_rendition":info,"fit":frame.fit(),"fit_provenance":verified_fit_provenance(frame)});
                                let mut change = json!({"op":"relink_publication_artwork","id":id,"image_data":STANDARD.encode(reviewed)});
                                if let Some(bounds) = visible_bounds {
                                    row["visible_native_bounds_mm"] = json!(bounds);
                                    change["trim_native_to_page"] = json!(true);
                                }
                                rows.insert(id, row);
                                pages.insert(frame.page.as_str());
                                changes.push(change);
                            }
                            Ok(_) => {
                                rows.insert(
                                    id,
                                    status(
                                        "unsupported",
                                        "The verified cache format differs from the original slot binding",
                                    ),
                                );
                            }
                            Err(error) => {
                                let kind = if error == SOURCE_CLIPPING_REFUSAL {
                                    "unsupported"
                                } else {
                                    "unverifiable"
                                };
                                rows.insert(id, status(kind, &error));
                            }
                        }
                    }
                }
                Err(error) => {
                    for (id, _, _, _, _) in verified {
                        rows.insert(id, status("unverifiable", &error));
                    }
                }
            }
        }
        if cancelled() {
            return Err(invalid("Native artwork review was cancelled"));
        }
        let ready = changes.len() == selected.len();
        let mut report = json!({
            "revision":revision,"selected":selected,"ready":ready,"placements":rows,"pages":pages,
            "warning":"Cached pictures may be reduced. Verified crops retain scale, offset and transparent padding. TIFF requires a verified crop and is normalized to PNG, with up to one row of proxy rounding. JPEG without a verified viewport uses centered cover. Source metadata and native effects are omitted."
        });
        if !ready {
            if plan.is_some() {
                return Err(invalid(
                    "The selection can no longer be restored as one edit. Review its placement diagnostics again",
                ));
            }
            if proof_page.is_some() {
                return Err(invalid(
                    "Combined proof requires all selected placements to be ready. Review the selection diagnostics",
                ));
            }
            return Ok((report, None));
        }
        let path = self
            .path()
            .canonicalize()
            .map_err(|_| ProjectError::InvalidPath("Artwork review project path is unavailable"))?;
        let mut review = Sha256::new();
        review.update(b"liris-native-artwork-batch-v2\0");
        review.update(path.as_os_str().as_encoded_bytes());
        review.update([0]);
        review.update(revision.to_le_bytes());
        review.update(source_digest.as_bytes());
        if allow_partial_page {
            review.update(b"\0allow-partial-page");
        }
        for id in selected {
            review.update([0]);
            review.update(id.as_bytes());
            review.update([0]);
            review.update(
                serde_json::to_vec(&rows[id]["placement"]["native_image_geometry"])
                    .expect("valid native crop"),
            );
        }
        let token = format!("{:x}", review.finalize());
        report["plan"] = json!(token);
        if let Some(plan) = plan {
            if plan != token {
                return Err(invalid(
                    "The reviewed cache plan does not match this selection. Preview again",
                ));
            }
            let batch = EditBatch::try_from(changes).map_err(|e| InvalidEdit(e.to_string()))?;
            let saved = self.update_cancellable(revision, ProjectEdit::Batch(batch), cancelled)?;
            report["revision"] = json!(saved.revision);
            report["placed"] = json!(true);
            return Ok((report, None));
        }

        let mut candidate = document.clone();
        candidate.edit(&changes).map_err(InvalidEdit)?;
        let png = if let Some(page) = proof_page {
            if !pages.contains(page) {
                return Err(invalid(
                    "Proof page must contain a selected ready placement",
                ));
            }
            let boards = candidate.artboards();
            let board = boards
                .iter()
                .find(|board| board.id == page)
                .ok_or_else(|| invalid("Artwork proof page is unavailable"))?;
            if board.width.ceil() * board.height.ceil() > MAX_PROOF_PIXELS {
                return Err(invalid("Artwork proof exceeds two million page pixels"));
            }
            Some(
                candidate
                    .render_png(Some(page), 1, None)
                    .map_err(InvalidEdit)?,
            )
        } else {
            None
        };
        Ok((report, png))
    }
}

fn status(kind: &str, detail: &str) -> Value {
    json!({"status":kind,"detail":detail})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_selection_is_rejected_before_opening_the_project_or_source() {
        let project = ProjectFile::new("not-opened-by-invalid-batch-selection.json");
        for selection in [
            Vec::new(),
            vec!["imported-graphic-1".into(); 2],
            vec!["invalid/selection".into()],
            (1..=9).map(|i| format!("imported-graphic-{i}")).collect(),
        ] {
            let error = project
                .publication_cached_artwork_batch(0, &selection, b"fixture", None, None, || false)
                .unwrap_err();
            assert!(error.to_string().contains("1 to 8 distinct"));
        }
        let error = project
            .publication_cached_artwork_batch(
                0,
                &["imported-graphic-1".into()],
                b"fixture",
                Some("unused"),
                Some("page-1"),
                || false,
            )
            .unwrap_err();
        assert!(error.to_string().contains("before applying"));
    }
}
