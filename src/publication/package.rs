use std::{
    collections::BTreeMap,
    io::{Cursor, Write},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use crate::{Snapshot, project::write_publication_package_project};

use super::{PublicationProofOptions, scene::PublicationScene};

pub const PUBLICATION_PACKAGE_MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_ART_FILES: usize = 128;
const MAX_USES: usize = 4096;

fn proof_default() -> bool {
    true
}

/// Options for one edition of a portable native publication package.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PublicationPackageOptions {
    #[serde(default = "proof_default")]
    pub proof: bool,
    #[serde(default)]
    pub acknowledge_fonts: bool,
}

struct Entry<'a> {
    name: &'a str,
    bytes: &'a [u8],
    compress: bool,
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn info(entry: &Entry<'_>) -> Value {
    json!({"name":entry.name,"bytes":entry.bytes.len(),"sha256":digest(entry.bytes)})
}

struct Artwork {
    name: String,
    png: Arc<Vec<u8>>,
    uses: Vec<Value>,
    width: u32,
    height: u32,
}

struct Prepared {
    report: Value,
    project: Vec<u8>,
    proof: Vec<u8>,
    artwork: Vec<Artwork>,
}

impl Snapshot {
    fn prepare_publication_package(
        &self,
        options: PublicationPackageOptions,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Prepared, String> {
        let doc = &self.document;
        let layout = doc
            .publication
            .as_ref()
            .ok_or("project has no publication")?;
        let mut blockers = Vec::new();
        let mut warnings = vec![
            "The editable layout carries authored content including hidden layers, off-page artwork, master pages, and text outside its visible frame.".to_owned(),
            "The separate artwork files are normalized PNGs already in the project, not the original linked files.".to_owned(),
        ];
        if options.proof {
            warnings.push("The proof is a size-accurate raster RGB PDF for review. It is not a vector, CMYK, or PDF/X press export.".to_owned());
        }
        let missing: Vec<_> = layout
            .imported_artwork_report()
            .into_iter()
            .filter(|slot| slot["status"] != "resolved")
            .map(|slot| json!({"id":slot["id"],"status":slot["status"]}))
            .collect();
        if layout.has_unsafe_package_artwork_names() {
            blockers.push("Imported artwork contains a source name that is unsafe for a portable publication.".to_owned());
        }
        if !missing.is_empty() {
            blockers.push(
                "Resolve all missing or unverified imported artwork slots before packaging."
                    .to_owned(),
            );
        }
        if !doc.smart_assets.is_empty()
            || doc.layers.iter().any(|layer| {
                layer
                    .raster
                    .as_ref()
                    .is_some_and(|raster| raster.is_smart())
            })
        {
            blockers.push("Smart Objects and externally linked sources cannot be packaged as editable publication artwork.".to_owned());
        }
        let non_publication = doc.timeline.is_some()
            || doc.symbols.is_some()
            || doc.draw_scenes.is_some()
            || doc.tracks.is_some()
            || doc.captions.is_some()
            || !doc.recordings.is_empty()
            || doc.episode.is_some()
            || doc.multicam.is_some()
            || doc.motion_scene.is_some()
            || !doc.expressions.is_empty()
            || doc.has_group_keys()
            || !doc.level_controls.is_empty()
            || doc.audio.is_some()
            || doc.docs.is_some()
            || doc.pdf.is_some()
            || doc.sculpt.is_some()
            || doc.sculpt_scene.is_some()
            || doc.sculpt_animation.is_some()
            || doc.sculpt_physics.is_some()
            || doc.sculpt_physics_bake.is_some()
            || doc.sculpt_lighting.is_some()
            || !doc.sculpt_cameras.is_empty()
            || doc.sketch.is_some()
            || doc.stencil.is_some()
            || doc.material_graph.is_some()
            || doc.depth_photo.is_some()
            || !doc.photo_library.is_empty()
            || doc.inspection.is_some()
            || !doc.photo_actions.is_empty()
            || !doc.layer_comps.is_empty()
            || !doc.penpot_libraries.is_empty()
            || !doc.interactions.is_empty()
            || doc.layers.iter().any(|layer| {
                !layer.keyframes.is_empty()
                    || layer.span.is_some()
                    || layer.adjustment.is_some()
                    || layer
                        .raster
                        .as_ref()
                        .is_some_and(|raster| raster.sequence.is_some())
            });
        if non_publication {
            blockers.push("This project contains active non-publication data or references. Package a publication-only project.".to_owned());
        }

        let mut artwork = BTreeMap::new();
        let mut uses = 0;
        for layer in &doc.layers {
            if cancelled() {
                return Err("Publication package cancelled".into());
            }
            let Some(raster) = &layer.raster else {
                continue;
            };
            for (asset, role) in [
                (Some(raster.asset.as_str()), "image"),
                (raster.original.as_deref(), "original"),
                (raster.mask.as_ref().map(|mask| mask.asset.as_str()), "mask"),
            ] {
                let Some(asset) = asset else { continue };
                uses += 1;
                if uses > MAX_USES
                    || (!artwork.contains_key(asset) && artwork.len() >= MAX_ART_FILES)
                {
                    return Err("Publication artwork exceeds the package inventory limit".into());
                }
                let image = doc
                    .assets
                    .image(asset)
                    .ok_or("A saved artwork image is missing")?;
                let item = artwork.entry(asset).or_insert_with(|| Artwork {
                    name: format!("artwork/{}.png", digest(&image.png)),
                    png: Arc::clone(&image.png),
                    uses: Vec::new(),
                    width: image.width,
                    height: image.height,
                });
                item.uses.push(json!({"layer":layer.id,"role":role,"hidden":!layer.visible || layer.opacity==0.0}));
            }
        }
        let artwork: Vec<_> = artwork.into_values().collect();
        let inventory: Vec<_> = artwork.iter().map(|item| json!({
            "name":item.name,"sha256":item.name.trim_start_matches("artwork/").trim_end_matches(".png"),
            "bytes":item.png.len(),"width":item.width,"height":item.height,"uses":item.uses,
        })).collect();
        let artwork_bytes: usize = artwork.iter().map(|item| item.png.len()).sum();
        let mut editable = doc.clone();
        let omitted_collections = editable.font_collections.len();
        editable.font_collections.clear();
        editable.font_labels = Default::default();
        editable.font_assets = editable
            .font_assets
            .referenced_by(&editable.layers, &[], None)?;
        editable
            .font_assets
            .retain_required(&doc.font_assets, layout.story_fonts())?;
        let fonts = editable.font_assets.publication_package_fonts();
        if fonts.iter().any(|font| font["editable_embedding"] != true) {
            blockers.push("One or more embedded fonts have missing or unsupported editable embedding permissions.".to_owned());
        } else if !fonts.is_empty() && !options.acknowledge_fonts {
            blockers.push("Acknowledge the embedded custom fonts before packaging.".to_owned());
        }
        if !fonts.is_empty() {
            warnings.push("Custom fonts used by editable artwork or publication styles remain inside the project. Confirm that you can share them with the recipients.".to_owned());
        }
        if omitted_collections > 0 {
            warnings.push("Font library collections are omitted. The editable document retains the fonts needed for its current content and styles.".to_owned());
        }
        let mut report = json!({
            "format":"liris-publication-package-v1","revision":self.revision,"options":options,
            "pages":layout.pages.len(),"artwork":inventory,"artwork_uses":uses,"fonts":fonts,
            "omitted_font_collections":omitted_collections,"missing_artwork":missing,
            "hidden_layers":doc.layers.iter().filter(|layer| !layer.visible || layer.opacity==0.0).count(),
            "hidden_groups":doc.groups.iter().filter(|group| !group.visible || group.opacity==0.0).count(),
            "omits":["undo/redo","saved versions","review history","handoff and sync state","unused asset blobs","host-local data"],
            "limits":{"maximum_payload_bytes":PUBLICATION_PACKAGE_MAX_BYTES,"maximum_artwork_files":MAX_ART_FILES,"maximum_artwork_uses":MAX_USES},
            "files":[],"ready":false
        });
        let mut prepared = Prepared {
            report: Value::Null,
            project: Vec::new(),
            proof: Vec::new(),
            artwork,
        };
        if blockers.is_empty() {
            let overset = PublicationScene::new(doc, layout)
                .and_then(|scene| scene.story_flow(layout))
                .map(|flow| flow.overset())?;
            if overset.any() {
                let note = format!(
                    "Publication has {} overset characters, {} unplaced table rows, and {} overset table cells in {} stories.",
                    overset.characters, overset.table_rows, overset.table_cells, overset.stories
                );
                if options.proof {
                    blockers.push(format!(
                        "{note} Fit the content or choose an editable-only package."
                    ));
                } else {
                    warnings.push(note);
                }
            }
        }
        if blockers.is_empty() {
            if artwork_bytes > PUBLICATION_PACKAGE_MAX_BYTES {
                blockers.push("Package artwork exceeds the byte limit.".to_owned());
            } else {
                match write_publication_package_project(
                    editable,
                    PUBLICATION_PACKAGE_MAX_BYTES - artwork_bytes,
                ) {
                    Ok(project) => prepared.project = project,
                    Err(_) => blockers.push(
                        "The editable publication and artwork do not fit the package byte limit."
                            .to_owned(),
                    ),
                }
            }
        }
        if blockers.is_empty() && options.proof {
            match doc.publication_proof(PublicationProofOptions::default(), &mut cancelled) {
                Ok((proof, summary)) => {
                    report["proof"] = json!(summary);
                    prepared.proof = proof;
                }
                Err(error) if cancelled() => return Err(error),
                Err(_) => blockers.push("The PDF proof could not be rendered within the proof limits. Review the standard publication proof or choose an editable-only package.".to_owned()),
            }
        }
        if cancelled() {
            return Err("Publication package cancelled".into());
        }
        let bytes = prepared.project.len() + prepared.proof.len() + artwork_bytes;
        // Reserve room for the manifest and deterministic ZIP directory/headers.
        let overhead = 256 * 1024;
        if bytes > PUBLICATION_PACKAGE_MAX_BYTES - overhead && blockers.is_empty() {
            blockers.push("The package exceeds the total byte limit.".to_owned());
        }
        if blockers.is_empty() {
            let files: Vec<_> = prepared.entries().iter().map(info).collect();
            report["files"] = json!(files);
            report["uncompressed_payload_bytes"] = json!(bytes);
            report["ready"] = json!(true);
        }
        report["blockers"] = json!(blockers);
        report["warnings"] = json!(warnings);
        if report["ready"] == true {
            let encoded = serde_json::to_vec(&report).map_err(|error| error.to_string())?;
            if encoded.len() > overhead / 2 {
                return Err("Publication package manifest exceeds the byte limit".into());
            }
            report["plan"] = json!(digest(&encoded));
        }
        prepared.report = report;
        Ok(prepared)
    }

    /// Reviews package contents and validates the optional printable proof.
    pub fn preview_publication_package(
        &self,
        options: PublicationPackageOptions,
        cancelled: impl FnMut() -> bool,
    ) -> Result<Value, String> {
        self.prepare_publication_package(options, cancelled)
            .map(|package| package.report)
    }

    /// Generates the checked package from this immutable snapshot.
    pub fn export_publication_package(
        &self,
        options: PublicationPackageOptions,
        plan: &str,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<(Vec<u8>, Value), String> {
        if plan.len() != 64
            || !plan
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err("Supply the plan from a current publication package review".into());
        }
        let prepared = self.prepare_publication_package(options, &mut cancelled)?;
        if prepared.report["plan"] != plan {
            return Err(
                "Publication package changed or is blocked. Review the current package again."
                    .into(),
            );
        }
        let manifest =
            serde_json::to_vec_pretty(&prepared.report).map_err(|error| error.to_string())?;
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for entry in std::iter::once(Entry {
            name: "manifest.json",
            bytes: &manifest,
            compress: true,
        })
        .chain(prepared.entries())
        {
            if cancelled() {
                return Err("Publication package cancelled".into());
            }
            let options = SimpleFileOptions::default().compression_method(if entry.compress {
                CompressionMethod::Deflated
            } else {
                CompressionMethod::Stored
            });
            zip.start_file(entry.name, options)
                .map_err(|error| error.to_string())?;
            zip.write_all(entry.bytes)
                .map_err(|error| error.to_string())?;
        }
        let bytes = zip
            .finish()
            .map_err(|error| error.to_string())?
            .into_inner();
        if bytes.len() > PUBLICATION_PACKAGE_MAX_BYTES {
            return Err("Encoded publication package exceeds the byte limit".into());
        }
        Ok((bytes, prepared.report))
    }
}

impl Prepared {
    fn entries(&self) -> Vec<Entry<'_>> {
        let mut entries = vec![Entry {
            name: "publication.json",
            bytes: &self.project,
            compress: true,
        }];
        if !self.proof.is_empty() {
            entries.push(Entry {
                name: "proof.pdf",
                bytes: &self.proof,
                compress: true,
            });
        }
        entries.extend(self.artwork.iter().map(|item| Entry {
            name: &item.name,
            bytes: &item.png,
            compress: false,
        }));
        entries
    }
}
