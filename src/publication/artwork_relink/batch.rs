use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::{Path, PathBuf},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{ArtworkSlot, Frame, PUBLICATION_ARTWORK_SOURCE_MAX_BYTES};
use crate::{
    Document,
    raster::{Image, MAX_RASTER_EDIT_PIXELS, normalize_publication_artwork},
    recordings::RecordingRoot,
};

/// Maximum number of files in one explicit artwork selection.
pub const ARTWORK_BATCH_MAX_FILES: usize = 12;
/// Maximum selected input bytes shared across all files in a batch.
pub const ARTWORK_BATCH_MAX_BYTES: usize = 8 * 1024 * 1024;
/// Maximum number of placements edited by one batch.
pub const ARTWORK_BATCH_MAX_USES: usize = 32;
const MAX_FOLDER_LIST: usize = 256;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EncodedFile {
    name: String,
    data: String,
}

struct SelectedFile {
    name: String,
    bytes: Vec<u8>,
    digest: String,
}

#[derive(Clone, Serialize)]
struct Skipped {
    name: String,
    reason: &'static str,
}

/// A bounded explicit selection of local replacements with no imported paths.
pub struct ArtworkSelection {
    files: Vec<SelectedFile>,
    skipped: Vec<Skipped>,
    uses: Option<BTreeSet<String>>,
}

#[derive(Serialize)]
struct FileReview<'a> {
    name: &'a str,
    sha256: &'a str,
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    diagnostic: Option<String>,
}

#[derive(Serialize)]
struct UseReview<'a> {
    id: &'a str,
    name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    placement: Option<&'a Frame>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fit: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fit_provenance: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<usize>,
    status: &'static str,
    selectable: bool,
    selected: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    diagnostic: Option<String>,
}

/// A review and an optional fully validated edited document.
pub(crate) struct ReviewedArtwork {
    pub report: serde_json::Value,
    pub edited: Option<Document>,
}

pub(super) fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.ends_with([' ', '.'])
        && !name.chars().any(|ch| {
            ch.is_control() || matches!(ch, '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*')
        })
}

fn image_name(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["png", "jpeg", "jpg"]
                .iter()
                .any(|kind| ext.eq_ignore_ascii_case(kind))
        })
}

fn display_name(name: &str) -> String {
    name.chars()
        .filter(|ch| !ch.is_control())
        .take(120)
        .collect()
}

fn file_from_root(root: &RecordingRoot, name: &str, remaining: usize) -> Result<Vec<u8>, String> {
    let mut file = root.open_selected_file(name).map_err(|_| {
        format!(
            "Cannot open selected artwork {:?} as a regular file without symlinks",
            display_name(name)
        )
    })?;
    let before = file
        .metadata()
        .map_err(|_| "Cannot inspect selected artwork")?;
    if before.len() > remaining as u64 {
        return Err("The selected artwork exceeds the 8 MiB batch byte limit".into());
    }
    let mut bytes = Vec::new();
    (&mut file)
        .take(remaining as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Cannot read selected artwork")?;
    let after = file
        .metadata()
        .map_err(|_| "Cannot recheck selected artwork")?;
    if bytes.len() > remaining {
        return Err("The selected artwork exceeds the 8 MiB batch byte limit".into());
    }
    if bytes.len() as u64 != before.len()
        || !crate::recordings::same_recording_file(&before, &after)
    {
        return Err(
            "Selected artwork changed during reading. Choose the current files again.".into(),
        );
    }
    Ok(bytes)
}

impl ArtworkSelection {
    fn assemble(mut raw: Vec<(String, Vec<u8>)>, skipped: Vec<Skipped>) -> Result<Self, String> {
        if raw.len() > ARTWORK_BATCH_MAX_FILES {
            return Err(format!(
                "Choose at most {ARTWORK_BATCH_MAX_FILES} artwork files"
            ));
        }
        if raw.is_empty() && skipped.is_empty() {
            return Err("Choose at least one artwork file".into());
        }
        let mut used = 0_usize;
        let mut files = Vec::new();
        for (name, bytes) in raw.drain(..) {
            if !safe_name(&name) {
                return Err(
                    "Use plain artwork filenames without paths or control characters".into(),
                );
            }
            used = used.saturating_add(bytes.len());
            if used > ARTWORK_BATCH_MAX_BYTES {
                return Err("The selected artwork exceeds the 8 MiB batch byte limit".into());
            }
            let digest = format!("{:x}", Sha256::digest(&bytes));
            files.push(SelectedFile {
                name,
                bytes,
                digest,
            });
        }
        files.sort_by(|a, b| (&a.name, &a.digest).cmp(&(&b.name, &b.digest)));
        Ok(Self {
            files,
            skipped,
            uses: None,
        })
    }

    /// Restricts the batch to explicit reviewed slots. Matching rules remain the same.
    pub fn with_uses(mut self, uses: Vec<String>) -> Result<Self, String> {
        if uses.is_empty() || uses.len() > ARTWORK_BATCH_MAX_USES {
            return Err(format!(
                "Select 1–{ARTWORK_BATCH_MAX_USES} verified artwork placements"
            ));
        }
        let count = uses.len();
        let ids = uses.into_iter().collect::<BTreeSet<_>>();
        if ids.len() != count
            || ids
                .iter()
                .any(|id| id.len() > 96 || !crate::valid_layer_id(id))
        {
            return Err("Artwork placement IDs must be valid and distinct".into());
        }
        self.uses = Some(ids);
        Ok(self)
    }

    /// Loads explicitly supplied files. Paths are never inferred from a publication.
    pub fn read_files(paths: &[PathBuf]) -> Result<Self, String> {
        if paths.len() > ARTWORK_BATCH_MAX_FILES {
            return Err(format!(
                "Choose at most {ARTWORK_BATCH_MAX_FILES} artwork files"
            ));
        }
        let mut files = Vec::new();
        let mut remaining = ARTWORK_BATCH_MAX_BYTES;
        for path in paths {
            let name = path
                .file_name()
                .and_then(|part| part.to_str())
                .filter(|name| safe_name(name))
                .ok_or("Choose a local artwork file with a valid UTF-8 filename")?;
            let parent = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let root = RecordingRoot::new(parent)
                .map_err(|_| "Choose a local artwork directory without symlinks")?;
            let bytes = file_from_root(&root, name, remaining)?;
            remaining -= bytes.len();
            files.push((name.into(), bytes));
        }
        Self::assemble(files, vec![])
    }

    /// Reads a single operator-selected directory without recursion or symlinks.
    pub fn read_folder(path: &Path) -> Result<Self, String> {
        let root = RecordingRoot::new(path)
            .map_err(|_| "Choose a local artwork directory without symlinks")?;
        let mut entries = root
            .selected_entries()
            .map_err(|_| "Cannot list the selected artwork directory")?;
        if entries.len() > MAX_FOLDER_LIST {
            return Err(format!(
                "Choose an artwork folder with at most {MAX_FOLDER_LIST} entries"
            ));
        }
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        let mut files = Vec::new();
        let mut skipped = Vec::new();
        let mut remaining = ARTWORK_BATCH_MAX_BYTES;
        for (name, kind) in entries {
            let reason = match kind {
                Some(true) => Some("directory"),
                None => Some("not a regular file or a symlink"),
                Some(false) if !safe_name(&name) || !image_name(&name) => {
                    Some("unsupported filename or file type")
                }
                Some(false) => None,
            };
            if let Some(reason) = reason {
                skipped.push(Skipped {
                    name: display_name(&name),
                    reason,
                });
                continue;
            }
            if files.len() == ARTWORK_BATCH_MAX_FILES {
                return Err(format!(
                    "Choose a folder with at most {ARTWORK_BATCH_MAX_FILES} PNG or JPEG files"
                ));
            }
            let bytes = file_from_root(&root, &name, remaining)?;
            remaining -= bytes.len();
            files.push((name, bytes));
        }
        Self::assemble(files, skipped)
    }

    /// Decodes browser-selected files from a bounded JSON request.
    pub fn read_json(value: serde_json::Value) -> Result<Self, String> {
        let files: Vec<EncodedFile> = serde_json::from_value(value)
            .map_err(|_| "Expected selected files as {name,data} entries")?;
        if files.len() > ARTWORK_BATCH_MAX_FILES
            || files.iter().map(|f| f.data.len()).sum::<usize>()
                > ARTWORK_BATCH_MAX_BYTES.div_ceil(3) * 4 + 4 * ARTWORK_BATCH_MAX_FILES
        {
            return Err("Choose at most 12 artwork files totaling 8 MiB".into());
        }
        let parsed = files
            .into_iter()
            .map(|file| {
                let bytes = STANDARD
                    .decode(file.data)
                    .map_err(|_| "Invalid base64 in selected artwork file")?;
                Ok((file.name, bytes))
            })
            .collect::<Result<_, String>>()?;
        Self::assemble(parsed, vec![])
    }
}

fn exact_name(slot: &ArtworkSlot) -> Option<&str> {
    slot.match_name
        .as_deref()
        .or_else(|| {
            // Legacy recovery could truncate names at 120 characters.
            (slot.name.chars().count() < 120).then_some(slot.name.as_str())
        })
        .filter(|name| safe_name(name) && image_name(name))
}

fn matching_file(
    slot: &ArtworkSlot,
    peers: &[&ArtworkSlot],
    selected: &[usize],
) -> Result<Option<usize>, &'static str> {
    match selected {
        [] => Ok(None),
        [file] if peers.len() == 1 => Ok(Some(*file)),
        [file]
            if slot.source_group.is_some()
                && peers
                    .iter()
                    .all(|peer| peer.source_group == slot.source_group) =>
        {
            Ok(Some(*file))
        }
        [_] => Err("This name belongs to multiple unproved or different import sources"),
        _ => Err("Multiple selected files have this exact name"),
    }
}

impl Document {
    pub(crate) fn review_artwork_batch(
        &self,
        selection: &ArtworkSelection,
    ) -> Result<ReviewedArtwork, String> {
        let layout = self.publication.as_ref().ok_or("No publication is open")?;
        let mut by_name: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        let mut uses_by_name: BTreeMap<&str, Vec<&ArtworkSlot>> = BTreeMap::new();
        for (index, file) in selection.files.iter().enumerate() {
            by_name.entry(&file.name).or_default().push(index);
        }
        // Already resolved placements still participate in proving a basename's origin.
        for slot in &layout.imported_artwork {
            if let Some(name) = exact_name(slot) {
                uses_by_name.entry(name).or_default().push(slot);
            }
        }
        let mut work = 0;
        let mut normalized: Vec<Option<Image>> = Vec::new();
        let mut files: Vec<_> = selection
            .files
            .iter()
            .map(|file| {
                let decoded = if !image_name(&file.name) {
                    Err("Choose a PNG or JPEG filename".into())
                } else if file.bytes.is_empty()
                    || file.bytes.len() > PUBLICATION_ARTWORK_SOURCE_MAX_BYTES
                {
                    Err("Choose a nonempty PNG or JPEG no larger than 8 MiB".into())
                } else {
                    normalize_publication_artwork(&file.bytes, &mut work)
                };
                let duplicate = by_name[file.name.as_str()].len() > 1;
                let diagnostic = decoded.as_ref().err().cloned().or_else(|| {
                    duplicate.then(|| "Multiple selected files have this exact name".into())
                });
                let status = if decoded.is_err() {
                    "invalid"
                } else if duplicate {
                    "ambiguous"
                } else {
                    "unused"
                };
                normalized.push(decoded.ok());
                FileReview {
                    name: &file.name,
                    sha256: &file.digest,
                    status,
                    diagnostic,
                }
            })
            .collect();

        let mut uses = Vec::new();
        let mut matches = Vec::new();
        let strict = selection.uses.is_none();
        let mut blocked = strict
            && files
                .iter()
                .any(|row| matches!(row.status, "invalid" | "ambiguous"));
        let mut rejected_uses = selection.uses.clone().unwrap_or_default();
        for slot in &layout.imported_artwork {
            let mut row = UseReview {
                id: &slot.id,
                name: &slot.name,
                placement: slot.placement.as_ref(),
                fit: slot.placement.as_ref().map(Frame::fit),
                fit_provenance: slot
                    .placement
                    .as_ref()
                    .and_then(Frame::saved_fit_provenance),
                file: None,
                status: "unmatched",
                selectable: false,
                selected: selection
                    .uses
                    .as_ref()
                    .is_some_and(|ids| ids.contains(slot.id.as_str())),
                diagnostic: None,
            };
            if slot.layer.is_some() {
                row.status = "resolved";
            } else if slot.placement.is_none() {
                row.status = "unverified";
            } else if let Some(error) = slot
                .placement
                .as_ref()
                .and_then(|frame| frame.check_supported_image().err())
            {
                row.status = "unsupported";
                row.diagnostic = Some(error);
            } else if let Some(name) = exact_name(slot) {
                let selected = by_name.get(name).map_or(&[][..], Vec::as_slice);
                match matching_file(slot, &uses_by_name[name], selected) {
                    Ok(Some(index)) => {
                        row.file = Some(index + 1);
                        if normalized[index].is_some() {
                            row.status = "matched";
                            row.selectable = true;
                            row.selected |= strict;
                            files[index].status = "matched";
                            if row.selected {
                                matches.push((uses.len(), index));
                                rejected_uses.remove(slot.id.as_str());
                            }
                        } else {
                            row.status = "invalid";
                            row.diagnostic.clone_from(&files[index].diagnostic);
                        }
                    }
                    Ok(None) => {}
                    Err(message) => {
                        blocked |= strict;
                        row.status = "ambiguous";
                        row.diagnostic = Some(message.into());
                        for &index in selected {
                            if files[index].status != "invalid" {
                                files[index].status = "ambiguous";
                                files[index].diagnostic = Some(message.into());
                            }
                        }
                    }
                }
            }
            uses.push(row);
        }

        let mut diagnostic = None;
        let edited = if !rejected_uses.is_empty() {
            blocked = true;
            diagnostic = Some("One or more selected placements could not be verified".to_owned());
            None
        } else if matches.len() > ARTWORK_BATCH_MAX_USES {
            blocked = true;
            diagnostic = Some(format!(
                "Select files for at most {ARTWORK_BATCH_MAX_USES} placements per batch"
            ));
            None
        } else if matches.is_empty() || blocked {
            None
        } else {
            let mut candidate = self.clone();
            for (at, index) in &matches {
                let image = normalized[*index]
                    .as_ref()
                    .expect("matched files were decoded");
                let result = candidate.install_publication_artwork(uses[*at].id, false, |frame| {
                    work = work.saturating_add(u64::from(image.width) * u64::from(image.height));
                    if work > MAX_RASTER_EDIT_PIXELS {
                        return Err(
                            "Batch artwork placement exceeds the total pixel work limit".into()
                        );
                    }
                    frame.fit_image(image, &mut work)
                });
                if let Err(error) = result {
                    uses[*at].status = "blocked";
                    uses[*at].selectable = false;
                    uses[*at].diagnostic = Some(error);
                    blocked = true;
                    // The candidate never escapes after a failure.
                    break;
                }
            }
            if blocked {
                None
            } else {
                candidate.reconcile_saved_tracks()?;
                candidate.reconcile_layer_comps();
                candidate.validate()?;
                Some(candidate)
            }
        };
        let ready = uses.iter().filter(|item| item.selectable).count();
        let missing = uses.iter().filter(|item| item.status != "resolved").count();
        let remaining = missing - if edited.is_some() { matches.len() } else { 0 };
        let report = serde_json::json!({
            "can_apply":edited.is_some(), "matched_uses":ready, "selected_uses":matches.len(),
            "remaining_missing":remaining, "blocked":blocked, "requested_uses":selection.uses,
            "rejected_uses":rejected_uses,
            "files":files, "uses":uses, "skipped":selection.skipped, "diagnostic":diagnostic,
        });
        Ok(ReviewedArtwork { report, edited })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn frame(page: &str, x: f64) -> Frame {
        Frame {
            page: page.into(),
            x_mm: x,
            y_mm: 14.0,
            width_mm: 20.0,
            height_mm: 14.0,
            rotation_degrees: Some(15.0),
            image_quarter_turns: Some(1),
            image_crop: None,
            native_image_geometry: None,
        }
    }

    fn document() -> Document {
        let mut doc = Document::new(60, 60).unwrap();
        doc.edit(&[
            json!({"op":"publication","edit":{"action":"start","width_mm":78,"height_mm":56}}),
            json!({"op":"publication","edit":{"action":"add_page","id":"page-2","name":"Second"}}),
        ])
        .unwrap();
        let slots = &mut doc.publication.as_mut().unwrap().imported_artwork;
        for (id, name, page, group) in [
            ("front", "map.png", "page-1", Some(1)),
            ("back", "map.png", "page-2", Some(1)),
            ("independent", "photo.jpg", "page-2", Some(2)),
        ] {
            slots.push(ArtworkSlot {
                id: id.into(),
                name: name.into(),
                format: "Graphic".into(),
                source_frame: Some(id.into()),
                match_name: Some(name.into()),
                source_group: group,
                native_cache: None,
                placement: Some(frame(page, 28.0)),
                visible_native_bounds_mm: None,
                layer: None,
            });
        }
        doc
    }

    fn chart() -> Vec<u8> {
        crate::png_render::encode_png(4, 6, [24, 92, 154, 255].repeat(24)).unwrap()
    }

    #[test]
    fn one_explicit_file_matches_proved_uses_on_two_pages() {
        let doc = document();
        let original = doc.inspect();
        let input = ArtworkSelection::assemble(
            vec![("map.png".into(), chart()), ("extra.png".into(), chart())],
            vec![],
        )
        .unwrap();
        let plan = doc.review_artwork_batch(&input).unwrap();
        assert_eq!(doc.inspect(), original);
        assert_eq!(plan.report["matched_uses"], 2);
        assert_eq!(plan.report["files"][0]["status"], "unused");
        assert_eq!(plan.report["uses"][0]["placement"]["page"], "page-1");
        assert_eq!(plan.report["uses"][1]["placement"]["page"], "page-2");
        assert_eq!(plan.report["uses"][2]["status"], "unmatched");
        let saved = plan.edited.unwrap();
        assert_eq!(saved.layers.len(), 2);
        assert!(saved.layers.iter().all(|layer| layer.transform.is_some()));
        for page in ["page-1", "page-2"] {
            assert_ne!(
                doc.render_png(Some(page), 1, None).unwrap(),
                saved.render_png(Some(page), 1, None).unwrap()
            );
        }
        assert_eq!(
            saved.publication_imported_artwork().unwrap()["artwork"][0]["status"],
            "resolved"
        );
        assert!(
            saved.publication_imported_artwork().unwrap()["artwork"][0]
                .get("source_group")
                .is_none()
        );
    }

    #[test]
    fn collisions_unproved_identity_and_invalid_bytes_block_the_whole_batch() {
        let mut doc = document();
        let duplicates = ArtworkSelection::assemble(
            vec![("map.png".into(), chart()), ("map.png".into(), chart())],
            vec![],
        )
        .unwrap();
        assert!(
            doc.review_artwork_batch(&duplicates)
                .unwrap()
                .edited
                .is_none()
        );
        let invalid = ArtworkSelection::assemble(
            vec![
                ("map.png".into(), chart()),
                ("photo.jpg".into(), b"broken".to_vec()),
            ],
            vec![],
        )
        .unwrap();
        let blocked = doc.review_artwork_batch(&invalid).unwrap();
        assert!(blocked.edited.is_none());
        assert_eq!(blocked.report["files"][1]["status"], "invalid");

        for group in [None, Some(2)] {
            doc.publication.as_mut().unwrap().imported_artwork[1].source_group = group;
            let names =
                ArtworkSelection::assemble(vec![("map.png".into(), chart())], vec![]).unwrap();
            let plan = doc.review_artwork_batch(&names).unwrap();
            assert!(plan.edited.is_none());
            assert_eq!(plan.report["uses"][0]["status"], "ambiguous");
            assert_eq!(plan.report["uses"][1]["status"], "ambiguous");
        }
        assert!(doc.layers.is_empty());
    }

    #[test]
    fn a_reviewed_subset_keeps_unselected_and_ambiguous_placements_unchanged() {
        use crate::{ProjectEdit, ProjectFile, project::tests::TestDirectory};
        let scratch = TestDirectory::new();
        let project = ProjectFile::new(scratch.0.join("book.json"));
        let doc = document();
        let page_one = doc.render_png(Some("page-1"), 1, None).unwrap();
        let page_two = doc.render_png(Some("page-2"), 1, None).unwrap();
        project.create(doc).unwrap();
        let selection = || {
            ArtworkSelection::assemble(
                vec![
                    ("map.png".into(), chart()),
                    ("photo.jpg".into(), chart()),
                    ("duplicate.png".into(), chart()),
                    ("duplicate.png".into(), chart()),
                    ("broken.png".into(), b"invalid picture".to_vec()),
                ],
                vec![],
            )
            .unwrap()
        };
        let strict = project
            .preview_publication_artwork_batch(0, &selection())
            .unwrap();
        assert_eq!(strict["can_apply"], false);
        assert_eq!(strict["matched_uses"], 3);
        let subset = selection()
            .with_uses(vec!["back".into(), "independent".into()])
            .unwrap();
        let (review, proof) = project
            .preview_publication_artwork_page(0, &subset, Some("page-2"))
            .unwrap();
        let proof = proof.unwrap();
        assert_eq!(review["selected_uses"], 2);
        assert_eq!(review["remaining_missing"], 1);
        assert_eq!(review["uses"][0]["selectable"], true);
        assert_eq!(review["uses"][0]["selected"], false);
        assert_eq!(review["uses"][1]["placement"]["rotation_degrees"], 15.0);
        assert_eq!(review["uses"][1]["placement"]["image_quarter_turns"], 1);
        assert_ne!(proof, page_two);
        assert!(
            project
                .preview_publication_artwork_page(0, &subset, Some("page-1"))
                .is_err()
        );
        let no_proof = project
            .preview_publication_artwork_batch(0, &subset)
            .unwrap();
        assert_eq!(review, no_proof);
        let original = std::fs::read(scratch.0.join("book.json")).unwrap();
        let token = review["plan"].as_str().unwrap();
        let swapped = selection()
            .with_uses(vec!["front".into(), "independent".into()])
            .unwrap();
        assert!(
            project
                .update(
                    Some(0),
                    ProjectEdit::RelinkPublicationBatch(swapped, token.into())
                )
                .is_err()
        );
        assert_eq!(
            std::fs::read(scratch.0.join("book.json")).unwrap(),
            original
        );
        assert!(
            selection()
                .with_uses(vec!["front".into(), "front".into()])
                .is_err()
        );

        let saved = project
            .update(
                Some(0),
                ProjectEdit::RelinkPublicationBatch(subset, token.into()),
            )
            .unwrap();
        assert_eq!(saved.revision, 1);
        assert_eq!(
            saved.document.render_png(Some("page-1"), 1, None).unwrap(),
            page_one
        );
        assert_eq!(
            saved.document.render_png(Some("page-2"), 1, None).unwrap(),
            proof
        );
        let report = saved.document.publication_imported_artwork().unwrap();
        assert_eq!(report["artwork"][0]["status"], "missing");
        assert_eq!(report["artwork"][1]["status"], "resolved");
        assert_eq!(report["artwork"][2]["status"], "resolved");
        let invalid = selection()
            .with_uses(vec!["back".into(), "front".into()])
            .unwrap();
        let review = project
            .preview_publication_artwork_batch(1, &invalid)
            .unwrap();
        assert_eq!(review["can_apply"], false);
        assert_eq!(review["rejected_uses"], json!(["back"]));
        let undone = project.update(Some(1), ProjectEdit::Undo).unwrap();
        assert_eq!(
            undone.document.render_png(Some("page-2"), 1, None).unwrap(),
            page_two
        );
    }

    #[test]
    fn an_explicit_slot_does_not_bypass_ambiguous_source_identity() {
        let mut doc = document();
        doc.publication.as_mut().unwrap().imported_artwork[1].source_group = Some(2);
        let input = ArtworkSelection::assemble(vec![("map.png".into(), chart())], vec![])
            .unwrap()
            .with_uses(vec!["back".into()])
            .unwrap();
        assert_eq!(
            doc.review_artwork_batch(&input).unwrap().report["rejected_uses"],
            json!(["back"])
        );
        doc.install_publication_artwork("front", false, |frame| {
            let mut work = 0;
            let image = normalize_publication_artwork(&chart(), &mut work)?;
            frame.fit_image(&image, &mut work)
        })
        .unwrap();
        let plan = doc.review_artwork_batch(&input).unwrap();
        assert!(plan.edited.is_none());
        assert_eq!(plan.report["uses"][1]["status"], "ambiguous");
    }

    #[cfg(unix)]
    #[test]
    fn batch_review_binds_folder_bytes_and_revision_and_applies_one_undo() {
        use crate::{ProjectEdit, ProjectError, ProjectFile};
        use std::{fs, os::unix::fs::symlink};

        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("liris-publication-batch-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        struct Remove(PathBuf);
        impl Drop for Remove {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _clean = Remove(root.clone());
        let folder = root.join("selected");
        fs::create_dir(&folder).unwrap();
        fs::create_dir(folder.join("nested")).unwrap();
        fs::write(folder.join("map.png"), chart()).unwrap();
        fs::write(folder.join("notes.txt"), b"ordinary note").unwrap();
        symlink("map.png", folder.join("alias.png")).unwrap();
        assert!(ArtworkSelection::read_files(&[folder.join("alias.png")]).is_err());
        let path = root.join("project.json");
        let project = ProjectFile::new(&path);
        project.create(document()).unwrap();
        let original = fs::read(&path).unwrap();
        let load = || ArtworkSelection::read_folder(&folder).unwrap();
        let plan = project
            .preview_publication_artwork_batch(0, &load())
            .unwrap();
        assert_eq!(plan["matched_uses"], 2);
        assert_eq!(plan["skipped"].as_array().unwrap().len(), 3);
        let token = plan["plan"].as_str().unwrap().to_owned();
        assert_eq!(fs::read(&path).unwrap(), original);
        fs::write(
            folder.join("map.png"),
            crate::png_render::encode_png(4, 6, [80, 32, 35, 255].repeat(24)).unwrap(),
        )
        .unwrap();
        assert!(
            project
                .update(
                    Some(0),
                    ProjectEdit::RelinkPublicationBatch(load(), token.clone())
                )
                .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), original);
        fs::write(folder.join("map.png"), chart()).unwrap();
        let saved = project
            .update(
                Some(0),
                ProjectEdit::RelinkPublicationBatch(load(), token.clone()),
            )
            .unwrap();
        assert_eq!(saved.revision, 1);
        assert_eq!(saved.document.layers.len(), 2);
        assert!(matches!(
            project.update(Some(0), ProjectEdit::RelinkPublicationBatch(load(), token)),
            Err(ProjectError::Conflict {
                current_revision: 1
            })
        ));
        let undone = project.update(Some(1), ProjectEdit::Undo).unwrap();
        assert_eq!(undone.revision, 2);
        assert!(undone.document.layers.is_empty());
    }
}
