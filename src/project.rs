//! File-backed projects with optimistic revisions and atomic commits.

mod paste_attributes;
use std::{
    collections::{BTreeMap, VecDeque},
    fmt,
    fs::{self, File, Metadata},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

use crate::OnionOptions;
use crate::recordings::transcript::{
    MAX_POOL_INFLATED, MAX_POOL_RECORDS, StoredTranscript, Transcript,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::episode::brand::{BrandAsset, BrandAssetReader, brand_logo_limits};
use crate::{
    AnimationExport, AnimationOptions, AssetStores, Change, ContactSheet, ContactSheetOptions,
    Delimiter, Document, DocumentData, DocumentView, LottieMode, MIDI_MAX_BYTES, MergeFormat,
    MidiImport, MidiOptions, MidiSplitMode, SPRITE_SHEET_MAX_ZIP_BYTES, STEMS_MAX_BYTES,
    SpriteSheetExport, SpriteSheetOptions, StemsOptions,
    animation_export::{
        AnimationPlan,
        draw::{Scene, draw_frames, stepped},
    },
    audio::{WavDepth, WavPlacement, WavePool, WaveRecord, WaveRecords},
    docs::SheetImport,
    mov_import::MovPlacement,
    raster::{
        AssetRecord, Assets, Placement, PreparedSmart, SMART_SOURCE_MAX_BYTES, SequencePlacement,
        SmartInput, SmartPool, SmartRecord,
    },
    sculpt::{
        GlbPlacement, MeshPool, MeshRecord, ObjPlacement, SculptRenderOptions, TexturePlacement,
    },
    typography::{FontPool, FontRecord, LayoutValidation, MAX_LAYOUT_WORK},
};

mod handoff;
mod photo_collection;
mod png_cache;
pub use handoff::{PROJECT_HANDOFF_MAX_BYTES, ProjectHandoff};
pub use png_cache::ProjectPngCache;
mod revision;
mod sync;
mod versions;
use revision::RevisionReview;
pub use revision::{RevisionComparison, RevisionHistory, RevisionJump, RevisionLayer};
use sync::SyncMark;
pub use sync::{
    SharedSnapshotInfo, SyncComparison, SyncError, SyncFolder, SyncGuard, SyncHead, SyncResolution,
    SyncResult, SyncState, inspect_shared_snapshot,
};
pub use versions::{MAX_PROJECT_VERSIONS, ProjectVersion, ProjectVersionEdit, ProjectVersions};
use versions::{SavedVersion, SavedVersionData, SavedVersionView, check_version_metadata};

/// Maximum input or persisted project size, including undo and redo history.
pub const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
const HISTORY: usize = 50;
const BRAND_SNAPSHOT_LIMIT: usize = 1 + 2 * HISTORY + versions::MAX_PROJECT_VERSIONS;
const FORMAT: u32 = 1;

/// A project path. Creating a handle does not access the filesystem.
pub struct ProjectFile {
    path: PathBuf,
}

/// The current document and its persisted revision.
#[derive(Debug)]
pub struct Snapshot {
    pub revision: u64,
    pub document: Document,
}

/// Writes a complete export to a new path, or replaces the file there if
/// `set_export_command` allowed it.
pub fn write_export(path: &Path, bytes: &[u8]) -> Result<(), ProjectError> {
    store(path, bytes, false)
}

impl Snapshot {
    /// Writes a rendered monitor diagnostic once, without changing project state.
    pub fn write_monitor_png(&self, path: &Path, png: &[u8]) -> Result<(), ProjectError> {
        if !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
        {
            return Err(ProjectError::InvalidEdit(
                "Monitor output requires a new .png file or stdout".into(),
            ));
        }
        store(path, png, false)
    }

    /// Writes a reviewed publication package atomically without replacing an existing file.
    pub fn write_publication_package(
        &self,
        path: &Path,
        options: crate::PublicationPackageOptions,
        plan: &str,
    ) -> Result<(usize, serde_json::Value), ProjectError> {
        if !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
        {
            return Err(ProjectError::InvalidEdit(
                "Publication package output requires a new .zip file".into(),
            ));
        }
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let (bytes, report) = self
            .export_publication_package(options, plan, || false)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false).map_err(|_| {
            ProjectError::InvalidEdit(
                "Cannot write a new publication package at the selected destination".into(),
            )
        })?;
        Ok((bytes.len(), report))
    }

    /// Writes an explicitly requested publication artwork preview without replacing existing files.
    pub fn write_publication_relink_preview(
        &self,
        path: &Path,
        png: &[u8],
    ) -> Result<usize, ProjectError> {
        if !path
            .extension()
            .and_then(|value| value.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
        {
            return Err(ProjectError::InvalidEdit(
                "Publication artwork preview output requires a new .png file or stdout".into(),
            ));
        }
        store(path, png, false)?;
        Ok(png.len())
    }

    pub fn write_gradient_presets(&self, path: &Path) -> Result<usize, ProjectError> {
        let bytes = self
            .document
            .export_gradient_presets()
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Saves the revision's task packet as a new ZIP file.
    pub fn write_inspection(&self, path: &Path) -> Result<usize, ProjectError> {
        let evidence = self.document.inspection().ok_or_else(|| {
            ProjectError::InvalidDocument("no inspection evidence is saved".into())
        })?;
        let bytes = evidence
            .handoff(self.revision)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a stereo external-processing request ZIP without replacing an existing file.
    pub fn write_plugin_bounce(
        &self,
        path: &Path,
        track: &str,
        start: u32,
        end: u32,
    ) -> Result<usize, ProjectError> {
        let bytes = self
            .document
            .export_plugin_bounce(self.revision, track, start, end)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a CMYK press PDF without replacing an existing file.
    pub fn write_publication_press(
        &self,
        path: &Path,
        options: &crate::PublicationPressOptions,
        profile: &[u8],
    ) -> Result<(usize, crate::PublicationPressReport), ProjectError> {
        let (data, report) = self
            .document
            .export_publication_press(options, profile, || false)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &data, false)?;
        Ok((data.len(), report))
    }

    /// Writes a publication edition without replacing an existing file.
    pub fn write_publication_edition(
        &self,
        path: &Path,
        options: &crate::PublicationEditionOptions,
    ) -> Result<(usize, crate::PublicationEditionReport), ProjectError> {
        let (data, report) = self
            .document
            .export_publication(options, || false)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &data, false)?;
        Ok((data.len(), report))
    }

    /// Writes an IDML publication package without replacing an existing file.
    pub fn write_idml(
        &self,
        path: &Path,
        allow_loss: bool,
    ) -> Result<(usize, crate::IdmlReport), ProjectError> {
        let (data, report) = self
            .document
            .export_idml(allow_loss)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &data, false)?;
        Ok((data.len(), report))
    }

    /// Atomically writes a high-depth Photo export to a new file.
    pub fn write_depth_photo(&self, path: &Path, bytes: &[u8]) -> Result<usize, ProjectError> {
        store(path, bytes, false)?;
        Ok(bytes.len())
    }

    /// Renders and atomically writes a proposed Layer Comp to a new PNG file.
    pub fn write_layer_comp_png(
        &self,
        path: &Path,
        id: Option<&str>,
    ) -> Result<usize, ProjectError> {
        let png = self
            .document
            .preview_layer_comp_png(id)
            .map_err(ProjectError::InvalidEdit)?;
        store(path, &png, false)?;
        Ok(png.len())
    }

    /// Writes individual Layer Comp images to a new directory, rolling back
    /// owned outputs if a render or write fails.
    pub fn write_layer_comp_directory(
        &self,
        path: &Path,
        options: &crate::LayerCompExportOptions,
        project_stem: &str,
    ) -> Result<Vec<crate::LayerCompExportEntry>, ProjectError> {
        let plan = self
            .document
            .plan_layer_comp_export(options, project_stem)
            .map_err(ProjectError::InvalidEdit)?;
        for entry in &plan {
            if !entry.report.locked.is_empty() {
                return Err(ProjectError::InvalidEdit(format!(
                    "Layer Comp {:?} would change locked layers or groups: {}",
                    entry.id,
                    entry.report.locked.join(", ")
                )));
            }
        }
        let mut directory = SequenceDirectory::create(path)?;
        let mut total = 0;
        for entry in &plan {
            let bytes = self
                .document
                .render_planned_layer_comp(entry, options)
                .map_err(ProjectError::InvalidDocument)?;
            total += bytes.len() as u64;
            if total > crate::LAYER_COMP_EXPORT_MAX_BYTES {
                return Err(ProjectError::OutputTooLarge);
            }
            directory.write_output_limit(
                &entry.filename,
                &bytes,
                crate::LAYER_COMP_EXPORT_MAX_BYTES,
            )?;
        }
        if !directory.is_current()
            || directory
                .files
                .iter()
                .any(|(path, identity)| !output_matches(path, identity))
        {
            return Err(ProjectError::InvalidPath(
                "Layer Comp outputs changed during export",
            ));
        }
        directory.completed = true;
        Ok(plan)
    }

    /// Writes the flattened Layer Comp ZIP to a new file.
    pub fn write_layer_comp_zip(
        &self,
        path: &Path,
        options: &crate::LayerCompExportOptions,
        project_stem: &str,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .export_layer_comp_zip(options, project_stem, || false)
            .map_err(ProjectError::InvalidDocument)?;
        store_tracked_limit(path, &bytes, false, crate::LAYER_COMP_EXPORT_MAX_BYTES)?;
        Ok(bytes.len())
    }

    /// Writes a rendered Smart Object stack preview to a new file.
    pub fn write_smart_stack_preview(&self, path: &Path, png: &[u8]) -> Result<(), ProjectError> {
        store(path, png, false)
    }

    /// Writes a rectified Photo preview without replacing an existing file.
    pub fn write_photo_perspective_preview(
        &self,
        path: &Path,
        crop: crate::PhotoPerspectiveCrop,
    ) -> Result<usize, ProjectError> {
        let png = self
            .document
            .preview_photo_perspective_png(crop)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &png, false)?;
        Ok(png.len())
    }

    /// Atomically writes a marked Photo repair area to a new PNG file.
    pub fn write_photo_repair_areas(&self, path: &Path, png: &[u8]) -> Result<(), ProjectError> {
        store(path, png, false)
    }

    /// Writes a radial lens preview to a new PNG file.
    pub fn write_photo_radial_preview(
        &self,
        path: &Path,
        lens: crate::PhotoRadialLens,
    ) -> Result<usize, ProjectError> {
        let png = self
            .document
            .preview_photo_radial_png(lens)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &png, false)?;
        Ok(png.len())
    }

    /// Writes an editable Penpot package without replacing an existing file.
    pub fn write_penpot(
        &self,
        path: &Path,
        allow_loss: bool,
    ) -> Result<(usize, crate::PenpotReport), ProjectError> {
        let (data, report) = self
            .document
            .export_penpot(allow_loss)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &data, false)?;
        Ok((data.len(), report))
    }

    /// Writes an editable Sketch design without replacing an existing file.
    pub fn write_sketch_design(
        &self,
        path: &Path,
        allow_loss: bool,
    ) -> Result<(usize, crate::SketchDesignReport), ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let (bytes, report) = self
            .document
            .export_sketch_design(allow_loss)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok((bytes.len(), report))
    }

    /// Writes this Smart Object's editable contents to a new native project file.
    pub fn write_smart_object(&self, id: &str, path: &Path) -> Result<usize, ProjectError> {
        let bytes = self
            .document
            .smart_object_project(id)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes an editable Photoshop document without replacing an existing file.
    pub fn write_photoshop(
        &self,
        path: &Path,
        format: crate::PhotoshopFormat,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .export_photoshop(format)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes an editable Sketch DXF without replacing an existing file.
    pub fn write_sketch_dxf(&self, path: &Path, allow_loss: bool) -> Result<usize, ProjectError> {
        let bytes = self
            .document
            .export_sketch_dxf(allow_loss)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes an editable Sketch DWG without replacing an existing file.
    pub fn write_sketch_dwg(&self, path: &Path, allow_loss: bool) -> Result<usize, ProjectError> {
        let bytes = self
            .document
            .export_sketch_dwg(allow_loss)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes one saved Sketch plot without replacing an existing file.
    pub fn write_sketch_plot(&self, path: &Path, pdf: bool) -> Result<usize, ProjectError> {
        let bytes = if pdf {
            self.document.export_sketch_plot_pdf()
        } else {
            self.document
                .export_sketch_plot_svg()
                .map(String::into_bytes)
        }
        .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a 300 DPI Sketch plot without replacing an existing file.
    pub fn write_sketch_plot_png(&self, path: &Path) -> Result<usize, ProjectError> {
        let bytes = self
            .document
            .export_sketch_plot_png()
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a physical-size Sketch SVG without replacing an existing file.
    pub fn write_sketch_svg(&self, path: &Path) -> Result<usize, ProjectError> {
        let svg = self
            .document
            .export_sketch_svg()
            .map_err(ProjectError::InvalidDocument)?;
        store(path, svg.as_bytes(), false)?;
        Ok(svg.len())
    }

    /// Writes the saved stencil as a physical-size SVG without replacing an existing file.
    pub fn write_stencil_svg(&self, path: &Path) -> Result<usize, ProjectError> {
        let svg = self
            .document
            .stencil_svg()
            .map_err(ProjectError::InvalidDocument)?;
        store(path, svg.as_bytes(), false)?;
        Ok(svg.len())
    }

    /// Writes a physical manual stencil registration sheet without replacing an existing file.
    pub fn write_stencil_registration(&self, path: &Path) -> Result<usize, ProjectError> {
        let svg = self
            .document
            .export_stencil_registration()
            .map_err(ProjectError::InvalidDocument)?;
        store(path, svg.as_bytes(), false)?;
        Ok(svg.len())
    }

    /// Writes a saved stencil production sheet to a new SVG or DXF file.
    pub fn write_stencil_sheet(
        &self,
        path: &Path,
        sheet: usize,
        dxf: bool,
    ) -> Result<usize, ProjectError> {
        let exchange = self
            .document
            .export_stencil_sheet(sheet, dxf)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, exchange.as_bytes(), false)?;
        Ok(exchange.len())
    }

    /// Writes a physical-scale stencil sheet map without replacing an existing file.
    pub fn write_stencil_sheet_map(
        &self,
        path: &Path,
        columns: usize,
    ) -> Result<usize, ProjectError> {
        let svg = self
            .document
            .export_stencil_sheet_map(columns)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, svg.as_bytes(), false)?;
        Ok(svg.len())
    }

    /// Writes the cropped and rotated source preview, before review overlays.
    pub fn write_pdf_preview(&self, path: &Path, page: &str) -> Result<usize, ProjectError> {
        let svg = self
            .document
            .preview_pdf(page)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, svg.as_bytes(), false)?;
        Ok(svg.len())
    }

    /// Writes the saved page organization and annotations as a portable PDF.
    pub fn write_pdf_document(&self, path: &Path) -> Result<usize, ProjectError> {
        self.write_editable_pdf(path, false)
    }

    /// Writes a new editable PDF with explicit handling of pending redactions.
    pub fn write_editable_pdf(
        &self,
        path: &Path,
        allow_unredacted: bool,
    ) -> Result<usize, ProjectError> {
        let bytes = self
            .document
            .export_editable_pdf(allow_unredacted)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes an ordered selection into a new PDF without overwriting any file.
    pub fn write_extracted_pdf_pages(
        &self,
        path: &Path,
        pages: &[String],
    ) -> Result<usize, ProjectError> {
        let bytes = self
            .document
            .extract_pdf_pages(pages)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a new local PDF protected by an open password.
    pub fn write_protected_pdf(
        &self,
        path: &Path,
        password: &crate::PdfPassword,
    ) -> Result<usize, ProjectError> {
        let bytes = self
            .document
            .export_protected_pdf(password, || false)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a new PDF carrying an approval signature from a local identity.
    pub fn write_signed_pdf(
        &self,
        path: &Path,
        identity: &[u8],
        password: &crate::PdfPassword,
    ) -> Result<usize, ProjectError> {
        let bytes = self
            .document
            .export_signed_pdf(identity, password, || false)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a paginated report PDF without replacing an existing file.
    pub fn write_report_pdf(&self, path: &Path) -> Result<usize, ProjectError> {
        let data = self
            .document
            .export_report_pdf()
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &data, false)?;
        Ok(data.len())
    }

    /// Writes the specified one-based report page as a new SVG file.
    pub fn write_report_page(&self, path: &Path, page: usize) -> Result<usize, ProjectError> {
        let data = self
            .document
            .render_report_page(page)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, data.as_bytes(), false)?;
        Ok(data.len())
    }

    /// Writes a flattened redacted PDF to a new file.
    pub fn write_redacted_pdf(&self, path: &Path, dpi: u32) -> Result<usize, ProjectError> {
        let data = self
            .document
            .export_redacted_pdf(dpi)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &data, false)?;
        Ok(data.len())
    }

    /// Writes an OpenRaster export without replacing an existing file.
    pub fn write_ora(&self, path: &Path) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .export_ora()
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes the normalized Sculpt material texture without replacing an existing file.
    pub fn write_texture_png(
        &self,
        path: &Path,
        material: &str,
        tile: u32,
    ) -> Result<usize, ProjectError> {
        let bytes = self
            .document
            .texture_png(material, tile)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes an editable procedural material package without replacing a file.
    pub fn write_material_sbs(&self, path: &Path, bytes: &[u8]) -> Result<usize, ProjectError> {
        store(path, bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a material map or preview PNG to a new file.
    pub fn write_material_png(&self, path: &Path, bytes: &[u8]) -> Result<usize, ProjectError> {
        store(path, bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a previewed Sculpt decal PNG without replacing an existing file.
    pub fn write_sculpt_decal_preview(
        &self,
        path: &Path,
        bytes: &[u8],
    ) -> Result<(), ProjectError> {
        store(path, bytes, false)
    }

    /// Writes a byte-verified Draw symbol detach preview to a new PNG file.
    pub fn write_symbol_detach_preview(&self, path: &Path, png: &[u8]) -> Result<(), ProjectError> {
        store(path, png, false)
    }

    /// Writes a byte-verified composition unpack preview to a new PNG file.
    pub fn write_composition_unpack_preview(
        &self,
        path: &Path,
        png: &[u8],
    ) -> Result<(), ProjectError> {
        store(path, png, false)
    }

    /// Writes a Sculpt PNG without replacing an existing file.
    pub fn write_mesh_png(
        &self,
        path: &Path,
        options: &SculptRenderOptions,
    ) -> Result<usize, ProjectError> {
        self.write_mesh_png_with_projection(path, options)
            .map(|(size, _)| size)
    }

    /// Writes a new Sculpt PNG and returns its byte length and effective camera projection.
    pub fn write_mesh_png_with_projection(
        &self,
        path: &Path,
        options: &SculptRenderOptions,
    ) -> Result<(usize, &'static str), ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let (bytes, projection) = self
            .document
            .render_mesh_png_with_projection(options)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok((bytes.len(), projection))
    }

    /// Writes one PNG for each frame of the timeline from `from` to `to`, into a new directory.
    pub fn write_sculpt_frames(
        &self,
        path: &Path,
        from: u32,
        to: u32,
        options: &SculptRenderOptions,
    ) -> Result<u64, ProjectError> {
        let _textures = self
            .document
            .hold_sculpt_textures()
            .map_err(ProjectError::InvalidDocument)?;
        let mut directory = SequenceDirectory::create(path)?;
        let mut size = 0;
        let mut failure = None;
        let drawn = crate::animation_export::draw::in_order(
            to - from + 1,
            crate::default_render_jobs(),
            &|| Ok(()),
            &|(), index| {
                let pixels = self.sculpt_frame(from + index, options)?;
                crate::png_render::encode_png(options.width, options.height, pixels)
            },
            &|| Ok(()),
            &mut |index, bytes| {
                size += bytes.len() as u64;
                directory
                    .write_frame(from + index, &bytes)
                    .map_err(|error| {
                        let message = error.to_string();
                        failure = Some(error);
                        message
                    })
            },
        );
        if let Some(error) = failure {
            return Err(error);
        }
        drawn.map_err(ProjectError::InvalidDocument)?;
        directory.completed = true;
        Ok(size)
    }

    /// Writes the same frames as one ProRes 4444 movie with alpha, of any length.
    pub fn write_sculpt_movie(
        &self,
        path: &Path,
        from: u32,
        to: u32,
        options: &SculptRenderOptions,
    ) -> Result<u64, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let clock = self
            .document
            .timeline_clock()
            .ok_or_else(|| ProjectError::InvalidDocument("The project has no timeline".into()))?;
        let mut summary = crate::AnimationExport {
            width: options.width,
            height: options.height,
            from,
            to,
            frames: to - from + 1,
            fps: f64::from(clock.numerator) / f64::from(clock.denominator),
            bytes: 0,
        };
        let _textures = self
            .document
            .hold_sculpt_textures()
            .map_err(ProjectError::InvalidDocument)?;
        crate::CodecTools::discover()
            .and_then(|tools| {
                tools.write_transparent_prores(path, &mut summary, &|frame| {
                    self.sculpt_frame(frame, options)
                })
            })
            .map_err(ProjectError::InvalidDocument)?;
        Ok(summary.bytes)
    }

    fn sculpt_frame(&self, frame: u32, options: &SculptRenderOptions) -> Result<Vec<u8>, String> {
        let settings = SculptRenderOptions {
            frame: Some(frame),
            ..options.clone()
        };
        self.document
            .render_sculpt_rgba(&settings)
            .map(|(pixels, _)| pixels)
            .map_err(|error| format!("Frame {frame}: {error}"))
    }

    /// Writes one baked Sculpt UV map without replacing an existing file.
    pub fn write_mesh_bake_png(
        &self,
        path: &Path,
        options: &crate::SculptBakeOptions,
    ) -> Result<usize, ProjectError> {
        self.write_mesh_bake_with_coverage(path, options)
            .map(|(size, _)| size)
    }

    /// Writes a baked map and returns the projection coverage when available.
    pub fn write_mesh_bake_with_coverage(
        &self,
        path: &Path,
        options: &crate::SculptBakeOptions,
    ) -> Result<(usize, Option<crate::SculptBakeCoverage>), ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let (png, coverage) = self
            .document
            .bake_mesh_with_coverage(options, || false)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &png, false)?;
        Ok((png.len(), coverage))
    }

    /// Writes the assigned linear mesh map PNG without replacing an existing file.
    pub fn write_mesh_map_png(
        &self,
        path: &Path,
        material: &str,
        tile: u32,
        map: crate::SculptMeshMap,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let png = self
            .document
            .mesh_map_png(material, tile, map)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &png, false)?;
        Ok(png.len())
    }

    /// Writes a 16-bit Sculpt scalar channel without replacing an existing file.
    pub fn write_texture_channel_png(
        &self,
        path: &Path,
        material: &str,
        tile: u32,
        channel: &str,
        layer: Option<&str>,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let png = self
            .document
            .texture_channel_png(material, tile, channel, layer)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &png, false)?;
        Ok(png.len())
    }

    /// Writes the evaluated 16-bit texture mask without replacing an existing file.
    pub fn write_texture_mask_png(
        &self,
        path: &Path,
        material: &str,
        tile: u32,
        layer: &str,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let png = self
            .document
            .texture_mask_png(material, tile, layer)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &png, false)?;
        Ok(png.len())
    }

    /// Writes an embedded binary glTF export without replacing an existing file.
    pub fn write_glb(&self, path: &Path) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .export_glb()
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes an evaluated Sculpt scene as portable glTF without replacing an existing file.
    pub fn write_scene_glb(
        &self,
        path: &Path,
        frame: Option<u32>,
    ) -> Result<(usize, crate::SceneGlbSummary), ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let export = self
            .document
            .export_scene_glb(frame)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &export.bytes, false)?;
        Ok((export.bytes.len(), export.summary))
    }

    /// Writes one portable animation clip without replacing an existing file.
    pub fn write_animated_scene_glb(
        &self,
        path: &Path,
        range: crate::AnimatedGlbRange,
    ) -> Result<(usize, crate::AnimatedSceneGlbSummary), ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let export = self
            .document
            .export_animated_scene_glb(range)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &export.bytes, false)?;
        Ok((export.bytes.len(), export.summary))
    }

    /// Writes an embedded USDZ export without replacing an existing file.
    pub fn write_usdz(&self, path: &Path) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .export_usdz()
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a standalone USD layer and its relative textures without replacing files.
    pub fn write_usd(&self, path: &Path) -> Result<(usize, Vec<String>), ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let filename = path
            .file_name()
            .ok_or(ProjectError::InvalidPath("Expected a USD filename"))?;
        let directory = crate::sculpt::usd_texture_directory(filename);
        let scene = self
            .document
            .build_usd(&directory, true)
            .map_err(ProjectError::InvalidDocument)?;
        let mut assets = Vec::new();
        let size = scene.layer.len();
        if scene.assets.is_empty() {
            store(path, &scene.layer, false)?;
            return Ok((size, assets));
        }
        let directory_path = path.with_file_name(&directory);
        let mut output = SequenceDirectory::create(&directory_path)?;
        for (name, bytes) in &scene.assets {
            output.write_output(name, bytes)?;
            assets.push(format!("{directory}/{name}"));
        }
        let identity = store_tracked(path, &scene.layer, false)?;
        if !output_matches(path, &identity)
            || !output.is_current()
            || !output
                .files
                .iter()
                .all(|(file, identity)| output_matches(file, identity))
        {
            remove_tracked_output(path, &identity);
            return Err(ProjectError::InvalidPath(
                "USD texture files changed during export",
            ));
        }
        output.completed = true;
        Ok((size, assets))
    }

    /// Writes a Sculpt OBJ export without replacing an existing file.
    pub fn write_obj(&self, path: &Path) -> Result<usize, ProjectError> {
        let obj = self
            .document
            .export_obj()
            .map_err(ProjectError::InvalidDocument)?;
        store(path, obj.as_bytes(), false)?;
        Ok(obj.len())
    }

    /// Writes a size-accurate PDF proof without replacing an existing file.
    pub fn write_publication_proof(
        &self,
        path: &Path,
        options: crate::PublicationProofOptions,
    ) -> Result<(usize, crate::PublicationProof), ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let (bytes, proof) = self
            .document
            .publication_proof(options, || false)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok((bytes.len(), proof))
    }

    /// Writes imposed printer spreads without replacing an existing file.
    pub fn write_publication_booklet(
        &self,
        path: &Path,
        options: crate::PublicationBookletOptions,
    ) -> Result<(usize, crate::PublicationBooklet), ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let (bytes, report) = self
            .document
            .export_publication_booklet(options, || false)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok((bytes.len(), report))
    }

    /// Writes a vector PDF of the selected slides without replacing an existing file.
    pub fn write_slides_pdf(
        &self,
        path: &Path,
        options: crate::SlidePdfOptions<'_>,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .export_slides_pdf(options)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes an animated slide GIF without replacing an existing file.
    pub fn write_slides_gif(
        &self,
        path: &Path,
        options: crate::SlideGifOptions<'_>,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .export_slides_gif(options)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a ZIP of selected slide images without replacing an existing file.
    pub fn write_slides_images(
        &self,
        path: &Path,
        options: crate::SlideImagesOptions<'_>,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .export_slides_images(options)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a single slide image without replacing an existing file.
    pub fn write_slide(
        &self,
        path: &Path,
        id: &str,
        scale: u32,
        format: crate::SlideImageFormat,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let image = self
            .document
            .render_slide(id, scale, format)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &image, false)?;
        Ok(image.len())
    }

    /// Writes an editable PowerPoint presentation without replacing an existing file.
    pub fn write_pptx(&self, path: &Path, visible: bool) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        self.write_powerpoint(path, visible, crate::PowerPointFormat::Presentation)
    }

    /// Writes an editable PowerPoint presentation, template or slideshow.
    pub fn write_powerpoint(
        &self,
        path: &Path,
        visible: bool,
        format: crate::PowerPointFormat,
    ) -> Result<usize, ProjectError> {
        self.write_powerpoint_selection(path, visible, format, None)
            .map(|(bytes, _)| bytes)
    }

    /// Writes a selected PowerPoint deck and reports omitted slide jumps.
    pub fn write_powerpoint_selection(
        &self,
        path: &Path,
        visible: bool,
        format: crate::PowerPointFormat,
        selection: Option<&str>,
    ) -> Result<(usize, usize), ProjectError> {
        let (bytes, omitted) = self
            .document
            .export_powerpoint_selection(visible, format, selection)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok((bytes.len(), omitted))
    }

    /// Writes a DOCX export without replacing an existing file.
    pub fn write_docx(&self, path: &Path) -> Result<usize, ProjectError> {
        let bytes = self
            .document
            .export_docx()
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes an explicitly requested index DOCX to a new file.
    pub fn write_indexed_docx(&self, path: &Path) -> Result<usize, ProjectError> {
        let bytes = self
            .document
            .export_indexed_docx()
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes an ODT export without replacing an existing file.
    pub fn write_odt(&self, path: &Path) -> Result<usize, ProjectError> {
        let bytes = self
            .document
            .export_odt()
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes an RTF export without replacing an existing file.
    pub fn write_rtf(&self, path: &Path) -> Result<usize, ProjectError> {
        let bytes = self
            .document
            .export_rtf()
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a plain text export without replacing an existing file.
    pub fn write_txt(&self, path: &Path) -> Result<usize, ProjectError> {
        let text = self
            .document
            .export_txt()
            .map_err(ProjectError::InvalidDocument)?;
        store(path, text.as_bytes(), false)?;
        Ok(text.len())
    }

    /// Writes one sheet's calculated values as CSV or TSV without replacing a file.
    pub fn write_delimited(
        &self,
        path: &Path,
        format: Delimiter,
        sheet: Option<&str>,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .export_delimited(format, sheet)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a calculated spreadsheet chart without replacing an existing file.
    pub fn write_sheet_chart(
        &self,
        path: &Path,
        sheet: &str,
        id: &str,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .export_sheet_chart(sheet, id)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes an editable workbook without replacing an existing file.
    pub fn write_xlsx(&self, path: &Path) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .export_xlsx()
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a new XLSM workbook, with explicit permission to retain any VBA payload.
    pub fn write_xlsm(&self, path: &Path, preserve_vba: bool) -> Result<usize, ProjectError> {
        let bytes = self
            .document
            .export_xlsm(preserve_vba)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes merged letters without replacing an existing file.
    pub fn write_merge(
        &self,
        path: &Path,
        sheet: &str,
        from: Option<usize>,
        to: Option<usize>,
        format: MergeFormat,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .export_merge(sheet, from, to, format)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a Markdown export without replacing an existing file.
    pub fn write_md(&self, path: &Path) -> Result<usize, ProjectError> {
        let text = self
            .document
            .export_md()
            .map_err(ProjectError::InvalidDocument)?;
        store(path, text.as_bytes(), false)?;
        Ok(text.len())
    }

    /// Writes an SVG export without replacing an existing file.
    pub fn write_svg(&self, path: &Path) -> Result<usize, ProjectError> {
        let svg = self.document.svg().map_err(ProjectError::InvalidDocument)?;
        store(path, svg.as_bytes(), false)?;
        Ok(svg.len())
    }

    /// Writes a single artboard as SVG without replacing an existing file.
    /// Atomically creates a drawing PDF file from prepared bytes.
    pub fn write_vector_pdf_data(&self, path: &Path, bytes: &[u8]) -> Result<usize, ProjectError> {
        store(path, bytes, false)?;
        Ok(bytes.len())
    }

    pub fn write_svg_for_board(&self, path: &Path, id: &str) -> Result<usize, ProjectError> {
        let svg = self
            .document
            .svg_for_board(id)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, svg.as_bytes(), false)?;
        Ok(svg.len())
    }
    /// Writes a palette export without replacing an existing file.
    pub fn write_colors(
        &self,
        path: &Path,
        format: crate::ColorFormat,
        collection: &str,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .export_colors(format, collection)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a portable prototype player without replacing an existing file.
    pub fn write_prototype_html(
        &self,
        path: &Path,
        start: Option<&str>,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let html = self
            .document
            .export_prototype_html(start)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &html, false)?;
        Ok(html.len())
    }

    /// Exports a saved view from this snapshot without overwriting an existing file.
    pub fn write_artwork_view(&self, path: &Path, name: &str) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .render_artwork_view(name)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a raster export without replacing an existing file.
    pub fn write_png(
        &self,
        path: &Path,
        board: Option<&str>,
        scale: impl Into<f64>,
        background: Option<&str>,
    ) -> Result<usize, ProjectError> {
        let png = self
            .document
            .render_png(board, scale, background)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &png, false)?;
        Ok(png.len())
    }

    /// Writes an opaque JPEG artboard export without replacing an existing file.
    pub fn write_jpeg(
        &self,
        path: &Path,
        board: Option<&str>,
        scale: impl Into<f64>,
        background: Option<&str>,
        quality: u8,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .render_jpeg(board, scale, background, quality)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Exports the committed library photo without replacing an existing file.
    pub fn write_photo(
        &self,
        path: &Path,
        id: &str,
        format: crate::PhotoExportFormat,
        quality: Option<u8>,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .export_photo(id, format, quality)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a separate Photo presentation without replacing an existing file.
    pub fn write_photo_slides(
        &self,
        path: &Path,
        options: &crate::PhotoSlidesOptions,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .export_photo_slides(options)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a Photo contact sheet PDF or one PNG page to a new file.
    pub fn write_photo_contact_sheet(
        &self,
        path: &Path,
        options: &crate::PhotoContactSheetOptions,
        page: Option<usize>,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = match page {
            Some(page) => self.document.render_photo_contact_sheet(options, page),
            None => self.document.export_photo_contact_sheet(options),
        }
        .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a Photo print PDF or one PNG page to a new file.
    pub fn write_photo_print_layout(
        &self,
        path: &Path,
        page: Option<u16>,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = match page {
            Some(page) => self.document.render_photo_print_page(page),
            None => self.document.export_photo_print_cancellable(|| false),
        }
        .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a portable geometry-only print template to a new file.
    pub fn write_photo_print_template(&self, path: &Path, id: &str) -> Result<usize, ProjectError> {
        let template = self
            .document
            .photo_print_template(id)
            .map_err(ProjectError::InvalidDocument)?;
        let bytes = serde_json::to_vec_pretty(template)
            .map_err(|error| ProjectError::InvalidDocument(error.to_string()))?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a sampled composition as SVG without replacing a file.
    pub fn write_composition_svg(
        &self,
        path: &Path,
        id: &str,
        frame: u32,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let svg = self
            .document
            .composition_svg(id, frame)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, svg.as_bytes(), false)?;
        Ok(svg.len())
    }

    /// Writes an isolated sampled symbol as SVG without replacing an existing file.
    pub fn write_symbol_svg(
        &self,
        path: &Path,
        id: &str,
        frame: u32,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let svg = self
            .document
            .symbol_svg(id, frame)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, svg.as_bytes(), false)?;
        Ok(svg.len())
    }

    /// Writes an SRT or WebVTT sidecar without replacing an existing file.
    pub fn write_captions(
        &self,
        path: &Path,
        track: &str,
        format: crate::CaptionFormat,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let text = self
            .document
            .export_captions(track, format)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, text.as_bytes(), false)?;
        Ok(text.len())
    }

    /// Writes a photo XMP sidecar without replacing an existing file.
    pub fn write_xmp(&self, path: &Path, id: &str) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .export_xmp(id)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a preview of photo development without editing the project or replacing an existing file.
    pub fn write_photo_development(
        &self,
        path: &Path,
        edit: crate::PhotoDevelopmentEdit,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .preview_development(edit)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes an APNG without replacing an existing file. Zero plays loops indefinitely.
    pub fn write_apng(
        &self,
        path: &Path,
        options: AnimationOptions<'_>,
        loops: u32,
    ) -> Result<AnimationExport, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let (png, summary) = self
            .document
            .apng_export(options, loops)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &png, false)?;
        Ok(summary)
    }

    /// Writes lossless timed WebP without replacing an existing file.
    pub fn write_webp(
        &self,
        path: &Path,
        options: AnimationOptions<'_>,
        loops: u32,
        direction: crate::WebpDirection,
    ) -> Result<crate::WebpExport, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let (bytes, summary) = self
            .document
            .webp_export(options, loops, direction, || false)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(summary)
    }

    /// Writes a GIF without replacing an existing file. Zero plays loops indefinitely.
    pub fn write_gif(
        &self,
        path: &Path,
        options: AnimationOptions<'_>,
        loops: u32,
    ) -> Result<AnimationExport, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let (bytes, summary) = self
            .document
            .gif_export(options, loops)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(summary)
    }

    /// Writes a QuickTime MOV without replacing an existing file.
    pub fn write_mov(
        &self,
        path: &Path,
        options: AnimationOptions<'_>,
        quality: u8,
        include_audio: bool,
    ) -> Result<AnimationExport, ProjectError> {
        self.write_mov_with_captions(path, options, quality, include_audio, None)
    }

    /// Writes a QuickTime MOV with an optional caption track, without replacing a file.
    pub fn write_mov_with_captions(
        &self,
        path: &Path,
        options: AnimationOptions<'_>,
        quality: u8,
        include_audio: bool,
        track: Option<&str>,
    ) -> Result<AnimationExport, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let (bytes, summary) = self
            .document
            .mov_export_with_captions(options, quality, include_audio, track)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(summary)
    }

    /// Writes a compressed MP4 without replacing an existing file.
    pub fn write_mp4(
        &self,
        path: &Path,
        options: AnimationOptions<'_>,
        quality: u8,
        include_audio: bool,
        track: Option<&str>,
    ) -> Result<AnimationExport, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let export = crate::Mp4Options {
            quality,
            include_audio,
            captions: track,
        };
        crate::CodecTools::discover()
            .and_then(|tools| tools.write_mp4(path, &self.document, options, export, || false))
            .map_err(ProjectError::InvalidDocument)
    }

    /// Writes a ProRes QuickTime movie without replacing an existing file.
    pub fn write_prores(
        &self,
        path: &Path,
        options: AnimationOptions<'_>,
        export: crate::ProResOptions,
        track: Option<&str>,
    ) -> Result<AnimationExport, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        crate::CodecTools::discover()
            .and_then(|tools| {
                tools.write_prores(path, &self.document, options, export, track, || false)
            })
            .map_err(ProjectError::InvalidDocument)
    }

    /// Writes finished bytes without replacing an existing file.
    pub fn write_export(&self, path: &Path, bytes: &[u8]) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        store_tracked_limit(path, bytes, false, crate::AUDIO_EXPORT_MAX_BYTES)?;
        Ok(bytes.len())
    }

    /// Writes an AAC mix in an M4A without replacing an existing file.
    pub fn write_aac(
        &self,
        path: &Path,
        start: Option<u32>,
        end: Option<u32>,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = crate::CodecTools::discover()
            .and_then(|tools| tools.render_aac(&self.document, start, end, || false))
            .map_err(ProjectError::InvalidDocument)?;
        store_tracked_limit(path, &bytes, false, crate::AUDIO_EXPORT_MAX_BYTES)?;
        Ok(bytes.len())
    }

    /// Writes a raw audio AAF or Video AAF ZIP for the immutable snapshot.
    pub fn write_aaf(
        &self,
        path: &Path,
        destination: crate::AafDestination,
        allow_loss: bool,
        linked_audio: bool,
    ) -> Result<serde_json::Value, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let (bytes, mut report) = self
            .document
            .export_aaf(destination, allow_loss, linked_audio, || false)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        report["bytes"] = serde_json::json!(bytes.len());
        report["revision"] = serde_json::json!(self.revision);
        Ok(report)
    }

    /// Writes a portable OpenTimelineIO ZIP without replacing an existing file.
    pub fn write_otio(&self, path: &Path) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .export_otio()
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a portable FCPXML ZIP without replacing an existing file.
    pub fn write_fcpxml(&self, path: &Path) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .export_fcpxml()
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes numbered PNG frames to a new directory using this immutable snapshot.
    pub fn write_png_sequence(
        &self,
        path: &Path,
        options: AnimationOptions<'_>,
    ) -> Result<AnimationExport, ProjectError> {
        let mut summary = AnimationPlan::for_movie(&self.document, options)
            .map_err(ProjectError::InvalidDocument)?
            .summary;
        let mut directory = SequenceDirectory::create(path)?;
        let (width, height) = (summary.width, summary.height);
        let mut failure = None;
        summary.frames = 0;
        let drawn = draw_frames(
            Scene {
                document: &self.document,
                options,
                plan: AnimationPlan::for_movie,
                captions: None,
            },
            &stepped(summary.from, summary.to, options.step),
            &|pixels| crate::png_render::encode_png(width, height, pixels),
            &|| Ok(()),
            &mut |frame, bytes| {
                summary.frames += 1;
                summary.bytes += bytes.len() as u64;
                directory
                    .write_frame(frame.number, &bytes)
                    .map_err(|error| {
                        let message = error.to_string();
                        failure = Some(error);
                        message
                    })
            },
        );
        if let Err(message) = drawn {
            return Err(failure.unwrap_or(ProjectError::InvalidDocument(message)));
        }
        if !directory.is_current() {
            return Err(ProjectError::InvalidPath(
                "Sequence directory changed during export",
            ));
        }
        directory.completed = true;
        Ok(summary)
    }

    /// Writes a contact sheet of the timeline without replacing an existing file.
    pub fn write_contact_sheet(
        &self,
        path: &Path,
        options: ContactSheetOptions<'_>,
    ) -> Result<ContactSheet, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let (bytes, sheet) = self
            .document
            .render_contact_sheet(options)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(sheet)
    }

    /// Writes parts of the artwork as one picture without replacing an existing file.
    pub fn write_areas(
        &self,
        path: &Path,
        areas: &[crate::RenderArea<'_>],
        options: crate::AreaRenderOptions<'_>,
    ) -> Result<(usize, Vec<crate::RenderedArea>), ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let (bytes, areas) = self
            .document
            .render_areas(areas, options)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok((bytes.len(), areas))
    }

    /// Writes the editor's onion-skin preview without replacing an existing file.
    pub fn write_onion(
        &self,
        path: &Path,
        options: OnionOptions<'_>,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .render_onion(options)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Writes a self-contained Lottie animation without replacing an existing file.
    pub fn write_lottie(
        &self,
        path: &Path,
        options: AnimationOptions<'_>,
        mode: LottieMode,
    ) -> Result<AnimationExport, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let (bytes, summary) = self
            .document
            .lottie_export(options, mode, || false)
            .map_err(ProjectError::InvalidDocument)?;
        store(path, &bytes, false)?;
        Ok(summary)
    }

    /// Writes a Sculpt motion review PNG and its JSON sidecar without replacing files.
    pub fn write_sculpt_motion_review(
        &self,
        path: &Path,
        options: &crate::SculptMotionReviewOptions,
    ) -> Result<crate::SculptMotionReviewReport, ProjectError> {
        if !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
        {
            return Err(ProjectError::InvalidPath(
                "Sculpt motion review output must end in .png",
            ));
        }
        let sidecar = path.with_extension("json");
        for output in [path, sidecar.as_path()] {
            if export_exists(output)? {
                return Err(ProjectError::AlreadyExists(output.to_owned()));
            }
        }
        let review = self
            .sculpt_motion_review(options, || false)
            .map_err(ProjectError::InvalidDocument)?;
        let data =
            serde_json::to_vec_pretty(&review.report).map_err(ProjectError::InvalidProject)?;
        store_sprite_pair(path, &review.png, &sidecar, &data)?;
        Ok(review.report)
    }

    /// Writes a PNG and its JSON sidecar beside it without replacing existing files.
    pub fn write_sprite_sheet(
        &self,
        path: &Path,
        options: SpriteSheetOptions<'_>,
    ) -> Result<SpriteSheetExport, ProjectError> {
        if !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
        {
            return Err(ProjectError::InvalidPath(
                "Sprite sheet filename must end in .png",
            ));
        }
        let stem =
            path.file_stem()
                .and_then(|name| name.to_str())
                .ok_or(ProjectError::InvalidPath(
                    "Invalid sprite sheet filename stem",
                ))?;
        let filename = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(ProjectError::InvalidPath("Invalid sprite sheet filename"))?;
        let json = path.with_extension("json");
        for entry in [path, json.as_path()] {
            if export_exists(entry)? {
                return Err(ProjectError::AlreadyExists(entry.to_owned()));
            }
        }
        let sheet = self
            .document
            .render_named_sprite_sheet(options, stem, filename)
            .map_err(ProjectError::InvalidDocument)?;
        store_sprite_pair(path, &sheet.png, &json, &sheet.json)?;
        Ok(sheet.summary)
    }

    /// Writes a portable sprite sheet ZIP without replacing an existing file.
    pub fn write_sprite_sheet_zip(
        &self,
        path: &Path,
        options: SpriteSheetOptions<'_>,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .render_sprite_sheet_zip(options)
            .map_err(ProjectError::InvalidDocument)?;
        store_tracked_limit(path, &bytes, false, SPRITE_SHEET_MAX_ZIP_BYTES as u64)?;
        Ok(bytes.len())
    }

    /// Writes standard MIDI without replacing an existing file.
    pub fn write_midi(&self, path: &Path, options: MidiOptions<'_>) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_path_buf()));
        }
        let bytes = self
            .document
            .export_midi(options)
            .map_err(ProjectError::InvalidDocument)?;
        store_tracked_limit(path, &bytes, false, MIDI_MAX_BYTES as u64)?;
        Ok(bytes.len())
    }

    /// Writes a ZIP of aligned WAV stems without replacing an existing file.
    pub fn write_stems(&self, path: &Path, options: StemsOptions) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_path_buf()));
        }
        let bytes = self
            .document
            .export_stems(options)
            .map_err(ProjectError::InvalidDocument)?;
        store_tracked_limit(path, &bytes, false, STEMS_MAX_BYTES as u64)?;
        Ok(bytes.len())
    }

    /// Writes a stereo PCM16 bounce without replacing an existing file.
    pub fn write_wav_bounce(
        &self,
        path: &Path,
        start: Option<u32>,
        end: Option<u32>,
    ) -> Result<usize, ProjectError> {
        self.write_wav_bounce_with_depth(path, start, end, WavDepth::Pcm16)
    }

    /// Writes a stereo WAV at the chosen depth without replacing an existing file.
    pub fn write_wav_bounce_with_depth(
        &self,
        path: &Path,
        start: Option<u32>,
        end: Option<u32>,
        depth: WavDepth,
    ) -> Result<usize, ProjectError> {
        let wav = self
            .document
            .bounce_wav_with_depth(start, end, depth)
            .map_err(ProjectError::InvalidDocument)?;
        store_tracked_limit(path, &wav, false, crate::AUDIO_EXPORT_MAX_BYTES)?;
        Ok(wav.len())
    }
    /// Writes stereo PCM AIFF or float AIFC without replacing an existing file.
    pub fn write_aiff_bounce_with_depth(
        &self,
        path: &Path,
        start: Option<u32>,
        end: Option<u32>,
        depth: WavDepth,
    ) -> Result<usize, ProjectError> {
        let bytes = self
            .document
            .bounce_aiff_with_depth(start, end, depth)
            .map_err(ProjectError::InvalidDocument)?;
        store_tracked_limit(path, &bytes, false, crate::AUDIO_EXPORT_MAX_BYTES)?;
        Ok(bytes.len())
    }
    /// Writes Broadcast Wave without replacing an existing file.
    pub fn write_bwf_bounce_with_depth(
        &self,
        path: &Path,
        start: Option<u32>,
        end: Option<u32>,
        depth: WavDepth,
        bwf_from: Option<&str>,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .bounce_bwf_with_depth(start, end, depth, bwf_from)
            .map_err(ProjectError::InvalidDocument)?;
        store_tracked_limit(path, &bytes, false, crate::AUDIO_EXPORT_MAX_BYTES)?;
        Ok(bytes.len())
    }

    /// Writes stereo PCM16 or PCM24 FLAC without replacing an existing file.
    pub fn write_flac_bounce_with_depth(
        &self,
        path: &Path,
        start: Option<u32>,
        end: Option<u32>,
        depth: WavDepth,
    ) -> Result<usize, ProjectError> {
        if export_exists(path)? {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self
            .document
            .bounce_flac_with_depth(start, end, depth)
            .map_err(ProjectError::InvalidDocument)?;
        store_tracked_limit(path, &bytes, false, crate::AUDIO_EXPORT_MAX_BYTES)?;
        Ok(bytes.len())
    }
}

/// A validated sequence of edit commands. Targets are resolved against the
/// selection in the locked project revision when the batch is committed.
pub struct EditBatch(Vec<Change>, Vec<crate::batch::Step>);

impl TryFrom<Vec<Value>> for EditBatch {
    type Error = ProjectError;

    fn try_from(values: Vec<Value>) -> Result<Self, Self::Error> {
        if values.is_empty() {
            return Err(ProjectError::InvalidEdit("Empty batch".into()));
        }
        let count = values.len();
        let mut errors = crate::BatchErrors::default();
        let mut changes = Vec::with_capacity(count);
        let mut steps = Vec::with_capacity(count);
        for (index, value) in values.into_iter().enumerate() {
            let label = crate::change_label(index, count, &value);
            for change in Change::parse_all(&value) {
                match change {
                    Ok(change) => changes.push(change),
                    Err(error) => {
                        errors.add(&label, &error.to_string());
                        break;
                    }
                }
            }
            if errors.is_full() {
                break;
            }
            steps.push(crate::batch::Step::new(label, value));
        }
        errors.into_result().map_err(ProjectError::InvalidEdit)?;
        Ok(Self(changes, steps))
    }
}

impl EditBatch {
    /// Prepares a batch that can name files, as `place_image` does.
    ///
    /// `read` gets the name of a file and the most bytes that it may return.
    pub fn with_files(
        values: Vec<Value>,
        read: &mut crate::raster::batch_place::ReadFile<'_>,
    ) -> Result<Self, ProjectError> {
        let mut batch = Self::try_from(values)?;
        crate::raster::batch_place::load(&mut batch.0, &mut batch.1, read)
            .map_err(ProjectError::InvalidEdit)?;
        Ok(batch)
    }

    #[cfg(test)]
    pub(crate) fn into_changes(self) -> Vec<Change> {
        self.0
    }

    /// The sound clips that this batch places.
    pub fn placed_clips(&self) -> Vec<String> {
        let placed = self.0.iter().filter_map(|change| match change {
            Change::PlaceClip { id, .. } => Some(id.clone()),
            _ => None,
        });
        placed.collect()
    }

    /// The text layers that this batch writes.
    pub fn written_texts(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.0.iter().filter_map(Change::written_text).collect();
        ids.dedup();
        ids
    }
}

/// An episode edit whose local recordings were verified at the expected revision.
pub struct VerifiedEpisodeEdit(Box<crate::episode::EpisodeEdit>, u64);

/// A document that `ProjectFile::build_episode` made from an episode plan.
pub struct BuiltEpisode(Box<Document>);

/// A project mutation. A successful mutation advances the revision exactly once.
pub enum ProjectEdit {
    PasteVideoAttributes(crate::VideoAttributePaste, String),
    ImportPdf(crate::PdfInput, bool),
    InstallPdfOcr(Box<crate::PreparedPdfOcr>),
    PlaceVectorPdf(Box<crate::PreparedVectorPdf>, String, f64, f64, bool),
    ReplaceDrawAnimation(Box<Document>),
    EditInspectionHypothesis(crate::inspection::HypothesisEdit),
    CaptureInspection(
        Box<crate::inspection::Evidence>,
        crate::inspection::CaptureMode,
        bool,
    ),
    PlaceIdml(crate::PreparedIdml, bool),
    PlacePenpot(Box<crate::PreparedPenpot>, bool),
    RefreshPenpotLibrary(Box<crate::PreparedPenpot>, bool),
    Batch(EditBatch),
    RelinkPublicationBatch(crate::ArtworkSelection, String),
    PhotoAction(crate::photo_action::Edit),
    ArtworkReplace(crate::artwork_find::Edit),
    SimplifyPath(String, crate::SimplifyPathOptions),
    AudioKeys(crate::AudioKeyOptions, bool),
    PointTrack(crate::PointTrackRequest),
    SceneDetection(crate::SceneDetectionEdit),
    LevelControls(crate::LevelControlEdit),
    DrawPerspective(crate::DrawPerspectiveEdit),
    ArtworkGuides(crate::ArtworkGuideEdit),
    ArtworkView(crate::ArtworkViewEdit),
    SketchCorner(crate::SketchCornerRequest),
    SketchOffset(crate::SketchOffsetRequest),
    SketchBoundary(crate::SketchBoundaryRequest),
    SketchWindowMove(crate::SketchWindowMoveRequest),
    Preferences(crate::preferences::ProjectPreferences),
    PlacePng(Placement),
    AssetLink(Box<crate::AssetLinkEdit>),
    Recording(crate::recordings::RecordingEdit),
    /// Links the recording first, if it is new to the project, then adds one picture layer.
    PlaceFootage(
        Option<crate::recordings::PreparedRecording>,
        crate::FootagePlacement,
    ),
    RecordingSlate(crate::recordings::slate::Edit),
    Episode(Box<crate::episode::EpisodeEdit>),
    VerifiedEpisode(VerifiedEpisodeEdit),
    BuiltEpisode(BuiltEpisode),
    EpisodeBrand(crate::episode::brand::BrandEdit),
    ThumbnailCrop(crate::episode::thumbnail::ThumbnailCrop),
    EpisodeAudio(Option<Box<crate::episode::audio::EpisodeAudioSettings>>),
    EpisodePublication(crate::episode::PublicationEdit),
    EpisodeCaptionPass(crate::episode::CaptionPassEdit),
    EpisodeGraphics(crate::episode::graphics::GraphicEdit),
    EpisodeProduct(Box<crate::episode::graphics::ProductEdit>),
    PlaceSmart(PreparedSmart, String, f64, f64),
    ReplaceSmart(PreparedSmart, String),
    PlaceSequence(SequencePlacement),
    PlaceMov(Box<MovPlacement>),
    PlaceWav(WavPlacement),
    CorrectTakeTiming(Box<crate::take_timing::ApprovedCorrection>),
    GradientPreset(crate::GradientPresetEdit),
    ImportPluginBounce(Box<crate::plugin_bounce::PreparedPluginBounce>, bool),
    StripSilence(crate::strip_silence::StripSilenceOptions),
    SetBeatSample(crate::BeatSample),
    PlaceAaf(Box<crate::AafImport>),
    PlaceMidi(MidiImport, String, u32),
    RecordMidi(crate::MidiRecording),
    PlaceObj(ObjPlacement),
    SculptDetailSource(Option<crate::SculptDetailSource>),
    SculptComponents(Box<crate::sculpt_components::ComponentPlan>),
    SculptPhysicsBake(Box<crate::sculpt_physics::PreparedPhysics>),
    SculptEnvironment(Box<crate::sculpt_lighting::EnvironmentPlacement>),
    SculptDense(Box<crate::sculpt_density::PreparedDenseMesh>),
    SculptModifiers(Box<crate::sculpt_modifiers::ModifierEdit>),
    SculptOrganic(Box<crate::sculpt_organic::OrganicEdit>),
    PlaceGlb(Box<GlbPlacement>),
    /// Gives the clips of a file to a character.
    AddClips(String, Box<crate::ClipPlacement>),
    SetTexture(TexturePlacement),
    SetMeshMap(crate::MeshMapPlacement),
    ImportSheet(SheetImport),
    ImportSketchDxf(crate::SketchDxfImport, bool),
    ApplyMaterial(crate::MaterialApply),
    ImportMaterialSbs(crate::MaterialSbsImport, bool),
    CommentRevision(RevisionLayer, String),
    RevertRevisionLayer(RevisionLayer),
    FlattenMulticam,
    LinkAudioWindows {
        picture: String,
        audio: String,
    },
    JumpRevision(u64),
    NamedVersion(ProjectVersionEdit),
    Undo,
    Redo,
}

impl ProjectEdit {
    /// Normalizes raw PCM into a clip using the project clock captured before recording.
    pub fn record_pcm(
        document: &Document,
        input: crate::PcmCapture,
        bytes: &[u8],
        id: &str,
        start: u32,
    ) -> Result<Self, ProjectError> {
        input
            .placement(document, bytes, id, start)
            .map(Self::PlaceWav)
            .map_err(ProjectError::InvalidEdit)
    }

    /// Prepares editable notes from a stopped MIDI take at an absolute sample frame.
    pub fn record_midi(
        document: &Document,
        capture: crate::MidiCapture,
        id: &str,
        start: u32,
        track: u32,
    ) -> Result<Self, ProjectError> {
        document
            .prepare_midi_take(id, capture, start, track)
            .map(Self::RecordMidi)
            .map_err(ProjectError::InvalidEdit)
    }

    /// Prepares a self-contained source for a new Photo Smart Object layer.
    pub fn place_smart(bytes: &[u8], id: &str, x: f64, y: f64) -> Result<Self, ProjectError> {
        prepare_smart(bytes).map(|source| Self::PlaceSmart(source, id.to_owned(), x, y))
    }

    /// Prepares a Smart Object containing independently editable PNG or JPEG exposures.
    pub fn place_smart_stack(
        exposures: &[&[u8]],
        mode: crate::SmartStackMode,
        id: &str,
        x: f64,
        y: f64,
    ) -> Result<Self, ProjectError> {
        PreparedSmart::stack(exposures, mode)
            .map(|source| Self::PlaceSmart(source, id.to_owned(), x, y))
            .map_err(ProjectError::InvalidEdit)
    }

    /// Prepares contents to replace across all instances of a Smart Object.
    pub fn replace_smart(bytes: &[u8], id: &str) -> Result<Self, ProjectError> {
        prepare_smart(bytes).map(|source| Self::ReplaceSmart(source, id.to_owned()))
    }

    /// Parses a CSV or TSV sheet to append in one project revision.
    pub fn import_sheet(
        bytes: &[u8],
        format: Delimiter,
        id: &str,
        name: Option<&str>,
        as_text: bool,
    ) -> Result<Self, ProjectError> {
        SheetImport::new(bytes, format, id, name, as_text)
            .map(Self::ImportSheet)
            .map_err(ProjectError::InvalidEdit)
    }

    /// Prepares a normalized PNG assignment for one Sculpt material and UDIM tile.
    pub fn set_sculpt_environment(setup: &str, png: &[u8]) -> Result<Self, ProjectError> {
        crate::sculpt_lighting::EnvironmentPlacement::new(setup, png)
            .map(|placement| Self::SculptEnvironment(Box::new(placement)))
            .map_err(ProjectError::InvalidEdit)
    }

    pub fn set_texture(bytes: &[u8], material: &str, tile: u32) -> Result<Self, ProjectError> {
        TexturePlacement::new(bytes, material, tile)
            .map(Self::SetTexture)
            .map_err(ProjectError::InvalidEdit)
    }

    /// Prepares a linear PNG mesh map assignment to one occupied Sculpt tile.
    pub fn set_mesh_map(
        bytes: &[u8],
        material: &str,
        tile: u32,
        map: crate::SculptMeshMap,
    ) -> Result<Self, ProjectError> {
        crate::MeshMapPlacement::new(bytes, material, tile, map)
            .map(Self::SetMeshMap)
            .map_err(ProjectError::InvalidEdit)
    }

    /// Prepares an independently supplied local OBJ detail source.
    pub fn sculpt_detail_source(bytes: &[u8], name: &str) -> Result<Self, ProjectError> {
        crate::SculptDetailSource::new(bytes, name)
            .map(|source| Self::SculptDetailSource(Some(source)))
            .map_err(ProjectError::InvalidEdit)
    }

    /// Prepares a binary glTF model. Its objects join the scene of the project.
    /// `name` is the name of the file without its ending.
    pub fn place_glb(bytes: &[u8], name: Option<&str>) -> Result<Self, ProjectError> {
        GlbPlacement::new(bytes, name)
            .map(|model| Self::PlaceGlb(Box::new(model)))
            .map_err(ProjectError::InvalidEdit)
    }

    /// Prepares a standalone OBJ for placement in a project with no mesh.
    pub fn place_obj(bytes: &[u8]) -> Result<Self, ProjectError> {
        ObjPlacement::new(bytes)
            .map(Self::PlaceObj)
            .map_err(ProjectError::InvalidEdit)
    }

    /// Prepares a native-size PNG placement for a single revision.
    pub fn place_png(bytes: &[u8], id: &str, x: f64, y: f64) -> Result<Self, ProjectError> {
        Placement::new(bytes, id, x, y)
            .map(Self::PlacePng)
            .map_err(ProjectError::InvalidEdit)
    }

    /// Prepares numbered PNGs for an embedded video sequence on the existing timeline.
    pub fn place_sequence(
        frames: &[(String, Vec<u8>)],
        id: &str,
        start: u32,
        x: f64,
        y: f64,
    ) -> Result<Self, ProjectError> {
        SequencePlacement::new(frames, id, start, x, y)
            .map(Self::PlaceSequence)
            .map_err(ProjectError::InvalidEdit)
    }

    /// Prepares a source range from an embedded MOV for placement in the timeline.
    pub fn place_mov(
        bytes: &[u8],
        id: &str,
        start: u32,
        from: u32,
        to: Option<u32>,
        silent: bool,
    ) -> Result<Self, ProjectError> {
        if crate::CodecTools::is_h264_container(bytes) {
            return Self::place_mp4(bytes, id, start, from, to, silent);
        }
        MovPlacement::new(bytes, id, start, from, to, silent)
            .map(Box::new)
            .map(Self::PlaceMov)
            .map_err(ProjectError::InvalidEdit)
    }

    /// Prepares an H.264 MP4 or MOV source range for the existing timeline.
    pub fn place_mp4(
        bytes: &[u8],
        id: &str,
        start: u32,
        from: u32,
        to: Option<u32>,
        silent: bool,
    ) -> Result<Self, ProjectError> {
        MovPlacement::compressed(bytes, id, start, from, to, silent)
            .map(Box::new)
            .map(Self::PlaceMov)
            .map_err(ProjectError::InvalidEdit)
    }

    /// Prepares a native-size JPEG placement for a single revision.
    pub fn place_jpeg(bytes: &[u8], id: &str, x: f64, y: f64) -> Result<Self, ProjectError> {
        Placement::jpeg(bytes, id, x, y)
            .map(Self::PlacePng)
            .map_err(ProjectError::InvalidEdit)
    }

    /// Prepares a WAV clip placement at a zero-based sample frame.
    pub fn place_wav(bytes: &[u8], id: &str, start: u32) -> Result<Self, ProjectError> {
        WavPlacement::new(bytes, id, start)
            .map(Self::PlaceWav)
            .map_err(ProjectError::InvalidEdit)
    }

    /// Parses MIDI to add editable patterns and placements in one project revision.
    pub fn place_midi(
        bytes: &[u8],
        id: &str,
        start: u32,
        split: MidiSplitMode,
    ) -> Result<Self, ProjectError> {
        let import = MidiImport::new(bytes, split).map_err(ProjectError::InvalidEdit)?;
        Ok(Self::PlaceMidi(import, id.to_owned(), start))
    }

    /// Prepares a bounded local sample for one native Beats voice slot.
    pub fn set_beat_sample(
        bytes: &[u8],
        voice: &str,
        options: crate::BeatSampleOptions,
    ) -> Result<Self, ProjectError> {
        crate::BeatSample::new(bytes, voice, options)
            .map(Self::SetBeatSample)
            .map_err(ProjectError::InvalidEdit)
    }

    /// Prepares a WAV, AIFF, AIFC or FLAC source detected from its container.
    pub fn place_audio(bytes: &[u8], id: &str, start: u32) -> Result<Self, ProjectError> {
        WavPlacement::detect(bytes, id, start)
            .map(Self::PlaceWav)
            .map_err(ProjectError::InvalidEdit)
    }

    /// Gives the new clip of a sound placement its track, part of the file, level and fades.
    pub fn with_clip_settings(self, settings: crate::ClipSettings) -> Result<Self, ProjectError> {
        match self {
            Self::PlaceWav(placement) => placement
                .with_settings(settings)
                .map(Self::PlaceWav)
                .map_err(ProjectError::InvalidEdit),
            _ => Err(ProjectError::InvalidEdit(
                "Clip settings need a placement of a sound".into(),
            )),
        }
    }

    /// Prepares an AIFF or AIFC source at a zero-based sample frame.
    pub fn place_aiff(bytes: &[u8], id: &str, start: u32) -> Result<Self, ProjectError> {
        WavPlacement::aiff(bytes, id, start)
            .map(Self::PlaceWav)
            .map_err(ProjectError::InvalidEdit)
    }
    /// Prepares a native FLAC source at a zero-based sample frame.
    pub fn place_flac(bytes: &[u8], id: &str, start: u32) -> Result<Self, ProjectError> {
        WavPlacement::flac(bytes, id, start)
            .map(Self::PlaceWav)
            .map_err(ProjectError::InvalidEdit)
    }
}

#[derive(Debug)]
pub enum ProjectError {
    Conflict {
        current_revision: u64,
    },
    AlreadyExists(PathBuf),
    InvalidPath(&'static str),
    Storage {
        action: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    InvalidProject(serde_json::Error),
    UnsupportedFormat,
    InvalidDocument(String),
    InvalidEdit(String),
    NothingToUndo,
    NothingToRedo,
    RevisionOverflow,
    InputTooLarge,
    OutputTooLarge,
    /// The project file would be larger than its limit.
    ProjectTooLarge {
        /// Empty when the project has no file yet.
        project: PathBuf,
        size: usize,
        limit: usize,
        /// Name and bytes of each part of the file, the largest first.
        parts: Vec<(&'static str, usize)>,
    },
    /// The result of the command would not open again.
    Unreadable(String),
}

impl ProjectError {
    fn in_project(mut self, path: &Path) -> Self {
        if let Self::ProjectTooLarge { project, .. } = &mut self {
            *project = path.to_owned();
        }
        self
    }
}

impl fmt::Display for ProjectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Conflict { current_revision } => {
                write!(
                    f,
                    "Revision conflict. Current revision is {current_revision}"
                )
            }
            Self::AlreadyExists(path) => f.write_str(&crate::export_file::exists_message(path)),
            Self::Storage {
                action,
                path,
                source,
            } => {
                write!(f, "Cannot {action} {}: {source}", path.display())
            }
            Self::InvalidPath(message) => f.write_str(message),
            Self::InvalidProject(error) => write!(f, "Invalid project: {error}"),
            Self::UnsupportedFormat => f.write_str("Unsupported project version"),
            Self::InvalidDocument(error) | Self::InvalidEdit(error) => f.write_str(error),
            Self::NothingToUndo => f.write_str("Nothing to undo"),
            Self::NothingToRedo => f.write_str("Nothing to redo"),
            Self::RevisionOverflow => f.write_str("Revision overflow"),
            Self::InputTooLarge => f.write_str("Input exceeds 32 MiB"),
            Self::OutputTooLarge => f.write_str("Output exceeds 32 MiB"),
            Self::ProjectTooLarge {
                project,
                size,
                limit,
                parts,
            } => {
                let name = if project.as_os_str().is_empty() {
                    "The project file".into()
                } else {
                    project.display().to_string()
                };
                let parts: Vec<_> = parts
                    .iter()
                    .map(|(name, bytes)| format!("{name} {bytes} bytes"))
                    .collect();
                write!(
                    f,
                    "Nothing was saved. {name} would have {size} bytes, and the limit of a project file is {limit} bytes. Largest parts: {}. Make the largest part smaller, for example with smaller or fewer pictures",
                    parts.join(", ")
                )
            }
            Self::Unreadable(cause) => write!(
                f,
                "Nothing was saved, because Liris could not open the result of this command again. This is a defect in Liris, so please report it with the command. Cause: {cause}"
            ),
        }
    }
}

impl std::error::Error for ProjectError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Storage { source, .. } => Some(source),
            Self::InvalidProject(error) => Some(error),
            _ => None,
        }
    }
}

fn prepare_smart(bytes: &[u8]) -> Result<PreparedSmart, ProjectError> {
    SmartInput::detect(bytes)
        .and_then(|input| PreparedSmart::read(bytes, input))
        .map_err(ProjectError::InvalidEdit)
}

pub(crate) fn read_embedded_photo(bytes: &[u8]) -> Result<Document, String> {
    let project: StoredProjectData = serde_json::from_slice(bytes)
        .map_err(|error| format!("invalid Smart Object project: {error}"))?;
    if !project.smart_assets.is_empty() {
        return Err("nested Smart Objects are unsupported".into());
    }
    project
        .load()
        .map(|project| project.document)
        .map_err(|error| error.to_string())
}

pub(crate) fn write_embedded_photo(document: &Document) -> Result<Vec<u8>, String> {
    StoredProject {
        review: None,
        handoff: None,
        sync: None,
        format: FORMAT,
        revision: 0,
        document: document.clone(),
        versions: Vec::new(),
        past: VecDeque::new(),
        future: VecDeque::new(),
    }
    .encode(SMART_SOURCE_MAX_BYTES)
    .map_err(|error| format!("cannot retain Smart Object contents: {error}"))
}

/// Reads a project that an episode embeds as a scene.
pub(crate) fn read_embedded_scene(bytes: &[u8]) -> Result<Document, String> {
    let project: StoredProjectData =
        serde_json::from_slice(bytes).map_err(|error| format!("invalid Liris project: {error}"))?;
    project
        .load()
        .map(|project| project.document)
        .map_err(|error| error.to_string())
}

pub(crate) fn write_embedded_scene(document: &Document, limit: usize) -> Result<Vec<u8>, String> {
    encode_standalone_project(document.clone(), limit)
        .map_err(|error| format!("cannot embed the scene: {error}"))
}

pub(crate) fn write_publication_package_project(
    document: Document,
    limit: usize,
) -> Result<Vec<u8>, ProjectError> {
    encode_standalone_project(document, limit)
}

fn encode_standalone_project(document: Document, limit: usize) -> Result<Vec<u8>, ProjectError> {
    StoredProject {
        review: None,
        handoff: None,
        sync: None,
        format: FORMAT,
        revision: 0,
        document,
        versions: Vec::new(),
        past: VecDeque::new(),
        future: VecDeque::new(),
    }
    .encode(limit)
}

struct StoredProject {
    review: Option<RevisionReview>,
    handoff: Option<String>,
    sync: Option<SyncMark>,
    format: u32,
    revision: u64,
    document: Document,
    versions: Vec<SavedVersion>,
    past: VecDeque<Document>,
    future: VecDeque<Document>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredProjectData {
    #[serde(default)]
    review: Option<RevisionReview>,
    #[serde(default)]
    handoff: Option<String>,
    #[serde(default)]
    sync: Option<SyncMark>,
    format: u32,
    revision: u64,
    document: DocumentData,
    #[serde(default)]
    versions: Vec<SavedVersionData>,
    past: VecDeque<DocumentData>,
    future: VecDeque<DocumentData>,
    #[serde(default)]
    assets: Vec<AssetRecord>,
    #[serde(default)]
    audio_assets: Vec<WaveRecord>,
    #[serde(default)]
    mesh_assets: Vec<MeshRecord>,
    #[serde(default)]
    font_assets: Vec<FontRecord>,
    #[serde(default, deserialize_with = "crate::raster::deserialize_raw_records")]
    raw_assets: Vec<crate::raster::RawRecord>,
    #[serde(default)]
    smart_assets: Vec<SmartRecord>,
    #[serde(default)]
    pdf_assets: Vec<crate::PdfRecord>,
    #[serde(default)]
    recording_transcripts: Vec<StoredTranscript>,
    #[serde(default)]
    brand_logos: Vec<BrandAsset>,
}

#[derive(Serialize)]
struct StoredProjectView<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    review: Option<&'a RevisionReview>,
    #[serde(skip_serializing_if = "Option::is_none")]
    handoff: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sync: Option<&'a SyncMark>,
    format: u32,
    revision: u64,
    document: DocumentView<'a>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    versions: Vec<SavedVersionView<'a>>,
    past: Vec<DocumentView<'a>>,
    future: Vec<DocumentView<'a>>,
    #[serde(skip_serializing_if = "Assets::is_empty")]
    assets: &'a Assets,
    #[serde(skip_serializing_if = "WaveRecords::is_empty")]
    audio_assets: WaveRecords<'a>,
    #[serde(skip_serializing_if = "MeshPool::is_empty")]
    mesh_assets: &'a MeshPool,
    #[serde(skip_serializing_if = "FontPool::is_empty")]
    font_assets: &'a FontPool,
    #[serde(skip_serializing_if = "crate::raster::RawPool::is_empty")]
    raw_assets: &'a crate::raster::RawPool,
    #[serde(skip_serializing_if = "SmartPool::is_empty")]
    smart_assets: &'a SmartPool,
    #[serde(skip_serializing_if = "crate::PdfPool::is_empty")]
    pdf_assets: &'a crate::PdfPool,
    #[serde(skip_serializing_if = "slice_is_empty")]
    recording_transcripts: &'a [&'a StoredTranscript],
    #[serde(skip_serializing_if = "slice_is_empty")]
    brand_logos: &'a [BrandAsset],
}

fn slice_is_empty<T>(value: &&[T]) -> bool {
    value.is_empty()
}

fn load_transcripts(
    records: Vec<StoredTranscript>,
) -> Result<BTreeMap<String, Transcript>, ProjectError> {
    let invalid = ProjectError::InvalidDocument;
    if records.len() > MAX_POOL_RECORDS
        || records
            .iter()
            .try_fold(0_usize, |bytes, record| {
                bytes
                    .checked_add(record.plain_bytes)
                    .filter(|size| *size <= MAX_POOL_INFLATED)
            })
            .is_none()
    {
        return Err(invalid(
            "Pooled transcripts exceed the project history limits".into(),
        ));
    }
    let mut pool = BTreeMap::new();
    for record in records {
        let digest = record.digest.clone();
        if pool
            .insert(digest, Transcript::from_record(record).map_err(invalid)?)
            .is_some()
        {
            return Err(invalid("Duplicate pooled transcript digest".into()));
        }
    }
    Ok(pool)
}

/// The bytes of a project file and the sounds that are not inside them.
struct EncodedProject {
    bytes: Vec<u8>,
    sounds: Option<WavePool>,
}

impl StoredProjectData {
    fn load(self) -> Result<StoredProject, ProjectError> {
        self.load_with_sounds(None)
    }

    fn load_with_sounds(self, sounds: Option<&Path>) -> Result<StoredProject, ProjectError> {
        if self.format != FORMAT {
            return Err(ProjectError::UnsupportedFormat);
        }
        if let Some(mark) = &self.sync {
            mark.validate(self.revision)?;
        }
        check_version_metadata(&self.versions, self.revision)?;
        if let Some(note) = &self.handoff {
            handoff::validate_handoff(note).map_err(ProjectError::InvalidDocument)?;
        }
        let assets = Assets::from_records(self.assets).map_err(ProjectError::InvalidDocument)?;
        let audio_assets = WavePool::from_records(self.audio_assets, sounds)
            .map_err(ProjectError::InvalidDocument)?;
        let mesh_assets =
            MeshPool::from_records(self.mesh_assets).map_err(ProjectError::InvalidDocument)?;
        let font_assets =
            FontPool::from_records(self.font_assets).map_err(ProjectError::InvalidDocument)?;
        let raw_assets = crate::raster::RawPool::from_records(self.raw_assets)
            .map_err(ProjectError::InvalidDocument)?;
        let smart_assets =
            SmartPool::from_records(self.smart_assets).map_err(ProjectError::InvalidDocument)?;
        let pdf_assets =
            crate::PdfPool::from_records(self.pdf_assets).map_err(ProjectError::InvalidDocument)?;
        let transcripts = load_transcripts(self.recording_transcripts)?;
        let mut brand_assets = BrandAssetReader::new(self.brand_logos, BRAND_SNAPSHOT_LIMIT)
            .map_err(ProjectError::InvalidDocument)?;
        let stores = AssetStores {
            assets: &assets,
            audio_assets: &audio_assets,
            mesh_assets: &mesh_assets,
            font_assets: &font_assets,
            raw_assets: &raw_assets,
            smart_assets: &smart_assets,
            pdf_assets: &pdf_assets,
        };
        let mut typography = LayoutValidation::default();
        let mut load_document = |mut document: DocumentData| {
            for (id, digest) in std::mem::take(&mut document.recording_transcripts) {
                let invalid = ProjectError::InvalidDocument;
                let recording = document
                    .recordings
                    .iter_mut()
                    .find(|source| source.id == id)
                    .ok_or_else(|| {
                        invalid("Transcript reference names a missing recording".into())
                    })?;
                if recording.transcript.is_some() {
                    return Err(invalid(
                        "Recording has both inline and pooled transcript data".into(),
                    ));
                }
                recording.transcript =
                    Some(transcripts.get(&digest).cloned().ok_or_else(|| {
                        invalid("Recording references a missing pooled transcript".into())
                    })?);
            }
            document
                .with_assets(&stores, &mut typography, &mut brand_assets)
                .map_err(ProjectError::InvalidDocument)
        };
        if let Some(review) = &self.review {
            review.validate(self.revision, self.past.len(), self.future.len())?;
        }
        let project = StoredProject {
            review: self.review,
            handoff: self.handoff,
            sync: self.sync,
            format: self.format,
            revision: self.revision,
            document: load_document(self.document)?,
            versions: self
                .versions
                .into_iter()
                .map(|version| {
                    Ok(SavedVersion {
                        info: version.info,
                        document: load_document(version.document)?,
                    })
                })
                .collect::<Result<_, ProjectError>>()?,
            past: self
                .past
                .into_iter()
                .map(&mut load_document)
                .collect::<Result<_, _>>()?,
            future: self
                .future
                .into_iter()
                .map(load_document)
                .collect::<Result<_, _>>()?,
        };
        brand_assets
            .check_used()
            .map_err(ProjectError::InvalidDocument)?;
        if project.collect_smart_assets().len() != smart_assets.len() {
            return Err(ProjectError::InvalidDocument(
                "project contains unreferenced Smart Object records".into(),
            ));
        }
        assets
            .check_loaded_budget(&project.collect_assets())
            .map_err(ProjectError::InvalidDocument)?;
        if project.collect_raw_assets().len() != raw_assets.len() {
            return Err(ProjectError::InvalidDocument(
                "project contains unreferenced DNG source records".into(),
            ));
        }
        if project.collect_pdf_assets().len() != pdf_assets.len() {
            return Err(ProjectError::InvalidDocument(
                "project contains unreferenced PDF sources".into(),
            ));
        }
        let reachable = project.collect_transcripts();
        if reachable.len() > MAX_POOL_RECORDS
            || reachable
                .iter()
                .map(|record| record.plain_bytes)
                .sum::<usize>()
                > MAX_POOL_INFLATED
        {
            return Err(ProjectError::InvalidDocument(
                "Recording transcripts exceed the project history limits".into(),
            ));
        }
        if transcripts
            .keys()
            .any(|digest| !reachable.iter().any(|record| &record.digest == digest))
        {
            return Err(ProjectError::InvalidDocument(
                "Project contains an unreferenced pooled transcript".into(),
            ));
        }
        Ok(project)
    }
}

impl ProjectFile {
    /// Queries saved Draw layers against a pinned revision without opening a write transaction.
    pub fn find_similar_draw_layers(
        &self,
        basis: &str,
        criterion: &str,
        revision: u64,
    ) -> Result<Value, ProjectError> {
        let snapshot = self.read()?;
        if snapshot.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        let mut result = snapshot
            .document
            .find_similar_draw_layers(basis, criterion)
            .map_err(ProjectError::InvalidEdit)?;
        result["revision"] = serde_json::json!(revision);
        Ok(result)
    }

    /// Lists or recalls a named Draw selection at the requested saved revision.
    pub fn draw_selection_sets(
        &self,
        name: Option<&str>,
        revision: u64,
    ) -> Result<Value, ProjectError> {
        let snapshot = self.read()?;
        if snapshot.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        let mut result = snapshot
            .document
            .read_draw_selection_sets(name)
            .map_err(ProjectError::InvalidEdit)?;
        result["revision"] = serde_json::json!(revision);
        Ok(result)
    }

    /// The project path used by this handle.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Keeps a completed stdin take after a stale revision in a new private
    /// directory beside the project, without touching the project file.
    pub fn preserve_recording(
        &self,
        name: &str,
        samples: &[u8],
        metadata: &[u8],
    ) -> Result<PathBuf, ProjectError> {
        if !matches!(name, "take.pcm" | "take.ndjson") {
            return Err(ProjectError::InvalidPath(
                "Unknown recording recovery filename",
            ));
        }
        let parent = self.path.parent().unwrap_or_else(|| Path::new("."));
        for index in 1..=128 {
            let path = parent.join(format!(
                ".liris-recording-recovery-{}-{index}",
                std::process::id()
            ));
            match SequenceDirectory::create(&path) {
                Ok(mut directory) => {
                    directory.write_output(name, samples)?;
                    directory.write_output("capture.json", metadata)?;
                    directory.completed = true;
                }
                Err(ProjectError::AlreadyExists(_)) => continue,
                Err(error) => return Err(error),
            }
            return Ok(path);
        }
        Err(ProjectError::InvalidPath(
            "Cannot reserve a recording recovery directory",
        ))
    }

    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Reads a complete snapshot while allowing concurrent atomic commits.
    pub fn read(&self) -> Result<Snapshot, ProjectError> {
        let mut snapshot = self.load().map(StoredProject::into_snapshot)?;
        self.connect_media(&mut snapshot.document, None);
        Ok(snapshot)
    }

    /// Publishes reviewed print proof bytes under the project revision lock.
    pub fn write_stencil_print_proof(
        &self,
        expected: u64,
        path: &Path,
        png: &[u8],
    ) -> Result<(), ProjectError> {
        let _lock = self.lock()?;
        let snapshot = self.read()?;
        if snapshot.revision != expected {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        store(path, png, false)
    }

    /// Publishes bytes from a reviewed merge only at the expected source revision.
    pub fn write_selected_merge(
        &self,
        expected: u64,
        destination: &Path,
        bytes: &[u8],
    ) -> Result<(), ProjectError> {
        let _lock = self.lock()?;
        let snapshot = self.read()?;
        if snapshot.revision != expected {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        store(destination, bytes, false)
    }

    /// Finds literal matches within saved artwork text layers.
    pub fn find_artwork_text(
        &self,
        expected: Option<u64>,
        search: &crate::artwork_find::Search,
        occurrence: usize,
    ) -> Result<crate::artwork_find::Results, ProjectError> {
        let snapshot = self.read()?;
        if expected.is_some_and(|revision| snapshot.revision != revision) {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        crate::artwork_find::find(&snapshot.document, snapshot.revision, search, occurrence)
            .map_err(ProjectError::InvalidEdit)
    }

    /// Prepares the exact text changes and validates the candidate layout without saving.
    pub fn preview_artwork_replace(
        &self,
        expected: u64,
        request: &crate::artwork_find::Replacement,
    ) -> Result<crate::artwork_find::Preview, ProjectError> {
        let snapshot = self.read()?;
        if snapshot.revision != expected {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        crate::artwork_find::prepare(&snapshot.document, &self.path, expected, request, None)
            .map(|(preview, _)| preview)
            .map_err(ProjectError::InvalidEdit)
    }

    /// Commits a reviewed artwork replacement in one revision and Undo step.
    pub fn replace_artwork_text(
        &self,
        expected: u64,
        request: crate::artwork_find::Replacement,
        plan: String,
    ) -> Result<Snapshot, ProjectError> {
        self.update(
            Some(expected),
            ProjectEdit::ArtworkReplace(crate::artwork_find::Edit { request, plan }),
        )
    }

    /// Read source logging and current uses from the same saved revision.
    pub fn read_recording_slates(
        &self,
        expected: Option<u64>,
        id: Option<&str>,
        query: Option<&str>,
    ) -> Result<serde_json::Value, ProjectError> {
        let snapshot = self.read()?;
        if expected.is_some_and(|revision| revision != snapshot.revision) {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        let sources = snapshot
            .document
            .read_recording_slates(id, query)
            .map_err(ProjectError::InvalidEdit)?;
        Ok(serde_json::json!({"revision":snapshot.revision,"sources":sources}))
    }

    /// Reviews a project-local source logging change without opening its movie.
    pub fn preview_recording_slate(
        &self,
        expected: u64,
        id: &str,
        patch: &crate::recordings::slate::Patch,
    ) -> Result<serde_json::Value, ProjectError> {
        let snapshot = self.read()?;
        if snapshot.revision != expected {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        let preview = snapshot
            .document
            .preview_recording_slate(&self.path, expected, id, patch)
            .map_err(ProjectError::InvalidEdit)?;
        Ok(serde_json::json!(preview))
    }

    /// Applies an explicitly reviewed source slate in a single Undo step.
    pub fn edit_recording_slate(
        &self,
        expected: u64,
        id: String,
        patch: crate::recordings::slate::Patch,
        plan: String,
    ) -> Result<Snapshot, ProjectError> {
        self.update(
            Some(expected),
            ProjectEdit::RecordingSlate(crate::recordings::slate::Edit { id, patch, plan }),
        )
    }

    /// Searches the saved body story and returns part of its ordered match list.
    pub fn find_report(
        &self,
        expected: Option<u64>,
        search: &crate::report_find::Search,
        occurrence: usize,
    ) -> Result<crate::report_find::Results, ProjectError> {
        let snapshot = self.read()?;
        if expected.is_some_and(|revision| snapshot.revision != revision) {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        snapshot
            .document
            .search_report(snapshot.revision, search, occurrence)
            .map_err(ProjectError::InvalidEdit)
    }

    /// Reviews a literal replacement against a specific saved revision.
    pub fn preview_report_replace(
        &self,
        expected: u64,
        request: &crate::report_find::Replacement,
    ) -> Result<crate::report_find::Preview, ProjectError> {
        let snapshot = self.read()?;
        if snapshot.revision != expected {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        snapshot
            .document
            .preview_report_replace(expected, request)
            .map_err(ProjectError::InvalidEdit)
    }

    /// Applies an explicitly reviewed replacement as a single Undo step.
    pub fn replace_report(
        &self,
        expected: u64,
        request: crate::report_find::Replacement,
        plan: String,
    ) -> Result<Snapshot, ProjectError> {
        self.update(
            Some(expected),
            ProjectEdit::Batch(EditBatch(
                vec![Change::ApplyReportReplace(crate::report_find::Edit {
                    revision: expected,
                    request,
                    plan,
                })],
                Vec::new(),
            )),
        )
    }

    /// Compares the accepted paragraph story at one saved project revision.
    pub fn compare_docs(
        &self,
        revised: &Document,
        granularity: crate::CompareGranularity,
        expected: Option<u64>,
    ) -> Result<Value, ProjectError> {
        let snapshot = self.read()?;
        if expected.is_some_and(|expected| expected != snapshot.revision) {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        let mut plan = snapshot
            .document
            .compare_paragraphs(revised, granularity)
            .map_err(ProjectError::InvalidEdit)?;
        plan["revision"] = serde_json::json!(snapshot.revision);
        Ok(plan)
    }

    /// Applies reviewed paragraph changes in a single guarded Undo step.
    pub fn accept_doc_comparison(
        &self,
        revised: &Document,
        granularity: crate::CompareGranularity,
        expected: u64,
        digest: &str,
        selected: Option<&[usize]>,
    ) -> Result<Snapshot, ProjectError> {
        self.apply_doc_comparison(
            revised,
            granularity,
            expected,
            digest,
            crate::docs::compare::ComparisonSelection::Paragraphs(selected),
        )
    }

    /// Applies reviewed inline spans and optional whole paragraphs as a guarded Undo step.
    pub fn accept_doc_comparison_inline(
        &self,
        revised: &Document,
        granularity: crate::CompareGranularity,
        expected: u64,
        digest: &str,
        paragraphs: &[usize],
        selection: &crate::CompareInlineSelection,
    ) -> Result<Snapshot, ProjectError> {
        self.apply_doc_comparison(
            revised,
            granularity,
            expected,
            digest,
            crate::docs::compare::ComparisonSelection::Inline {
                paragraphs,
                selection,
            },
        )
    }

    fn apply_doc_comparison(
        &self,
        revised: &Document,
        granularity: crate::CompareGranularity,
        expected: u64,
        digest: &str,
        selection: crate::docs::compare::ComparisonSelection<'_>,
    ) -> Result<Snapshot, ProjectError> {
        let snapshot = self.read()?;
        if expected != snapshot.revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        let patch = snapshot
            .document
            .prepare_paragraph_comparison(revised, granularity, digest, selection)
            .map_err(ProjectError::InvalidEdit)?;
        if patch.is_empty() {
            return Ok(snapshot);
        }
        self.update(
            Some(expected),
            ProjectEdit::Batch(EditBatch(
                vec![Change::ApplyParagraphComparison(patch)],
                Vec::new(),
            )),
        )
    }

    /// Measures a simplification against the guarded saved path without writing.
    pub fn preview_simplify_path(
        &self,
        expected: u64,
        id: &str,
        options: crate::SimplifyPathOptions,
    ) -> Result<crate::PathSimplification, ProjectError> {
        let snapshot = self.read()?;
        if snapshot.revision != expected {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        snapshot
            .document
            .preview_simplify_path(id, options)
            .map_err(ProjectError::InvalidEdit)
    }

    /// Previews a stroke outline against one committed drawing revision.
    pub fn preview_outline_stroke(
        &self,
        revision: u64,
        id: &str,
    ) -> Result<crate::StrokeOutline, ProjectError> {
        let snapshot = self.read()?;
        if snapshot.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        snapshot
            .document
            .preview_outline_stroke(id)
            .map_err(ProjectError::InvalidEdit)
    }

    /// Reads an editable selection without changing the project.
    pub fn copy_selection(
        &self,
        ids: &[String],
        expected: Option<u64>,
    ) -> Result<Vec<u8>, ProjectError> {
        let snapshot = self.read()?;
        if expected.is_some_and(|revision| revision != snapshot.revision) {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        snapshot
            .document
            .selection_bundle(ids)
            .map_err(ProjectError::InvalidEdit)
    }

    /// Writes a selection to a new path without overwriting an existing file.
    pub fn write_selection(
        &self,
        output: &Path,
        ids: &[String],
        expected: Option<u64>,
    ) -> Result<usize, ProjectError> {
        let bytes = self.copy_selection(ids, expected)?;
        store(output, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Plans a paste and checks the resulting project against the save budget.
    pub fn preview_paste_selection(
        &self,
        expected: u64,
        bytes: &[u8],
        offset: [f64; 2],
    ) -> Result<crate::PastedSelection, ProjectError> {
        prepare_selection_paste(self.load()?, expected, bytes, offset).map(|(plan, _)| plan)
    }

    /// Commits the same guarded plan as preview, with one Undo entry.
    pub fn paste_selection(
        &self,
        expected: u64,
        bytes: &[u8],
        offset: [f64; 2],
    ) -> Result<crate::PastedSelection, ProjectError> {
        let _lock = self.lock()?;
        let (plan, encoded) = prepare_selection_paste(self.load()?, expected, bytes, offset)?;
        self.publish(&encoded, true)?;
        Ok(plan)
    }

    /// Checks the destination before preparing input. Creation repeats this
    /// check with the project lock held.
    pub fn check_new_destination(&self) -> Result<(), ProjectError> {
        if project_metadata(&self.path)?.is_some() && export_exists(&self.path)? {
            return Err(ProjectError::AlreadyExists(self.path.clone()));
        }
        Ok(())
    }

    /// Creates a revision-zero project. Returns an error if the destination exists.
    pub fn create(&self, document: Document) -> Result<Snapshot, ProjectError> {
        document.validate().map_err(ProjectError::InvalidDocument)?;
        let mut project = StoredProject {
            review: None,
            handoff: None,
            sync: None,
            format: FORMAT,
            revision: 0,
            document,
            versions: Vec::new(),
            past: VecDeque::new(),
            future: VecDeque::new(),
        };
        let encoded = project
            .encode_file(MAX_FILE_BYTES as usize)
            .map_err(|error| error.in_project(&self.path))?;
        let _lock = self.lock()?;
        self.check_new_destination()?;
        self.publish(&encoded, false)?;
        Ok(project.into_snapshot())
    }

    /// Makes the project of an episode plan, or changes only what differs from it.
    /// The full plan is one edit. If a part is wrong, nothing is saved.
    pub fn build_episode(
        &self,
        expected_revision: Option<u64>,
        mut plan: crate::episode::EpisodePlan,
    ) -> Result<(u64, crate::episode::EpisodeBuild), ProjectError> {
        plan.keep_media_root(|root| self.relative_media_root(root));
        let snapshot = match self.read() {
            Ok(snapshot) => snapshot,
            Err(error) => {
                if self.check_new_destination().is_err() {
                    return Err(error);
                }
                let mut document = plan.document().map_err(ProjectError::InvalidEdit)?;
                let report = document
                    .build_episode(plan, 0)
                    .map_err(ProjectError::InvalidEdit)?;
                return Ok((self.create(document)?.revision, report));
            }
        };
        if expected_revision.is_some_and(|expected| expected != snapshot.revision) {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        let mut document = snapshot.document;
        let report = document
            .build_episode(plan, snapshot.revision + 1)
            .map_err(ProjectError::InvalidEdit)?;
        if report.changed.is_empty() {
            return Ok((snapshot.revision, report));
        }
        let edit = ProjectEdit::BuiltEpisode(BuiltEpisode(Box::new(document)));
        let saved = self.update(Some(snapshot.revision), edit)?;
        Ok((saved.revision, report))
    }

    /// Verify replacement media outside the write lock, then commit against the same revision.
    pub fn update_episode(
        &self,
        revision: u64,
        edit: crate::episode::EpisodeEdit,
        media_root: Option<&Path>,
    ) -> Result<Snapshot, ProjectError> {
        use crate::{episode::EpisodeEdit, recordings::RecordingStatus};
        if !matches!(
            &edit,
            EpisodeEdit::ReplaceSource { .. }
                | EpisodeEdit::SetPictureHold { .. }
                | EpisodeEdit::Apply
        ) {
            return self.update(Some(revision), ProjectEdit::Episode(Box::new(edit)));
        }

        let snapshot = self.read()?;
        if snapshot.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        if snapshot
            .document
            .episode_draft()
            .is_some_and(|draft| draft.reviewed_revision != revision)
        {
            return Err(ProjectError::InvalidEdit(
                "The episode draft needs re-review against the current project revision".into(),
            ));
        }
        let recordings = snapshot
            .document
            .episode_media_checks(&edit)
            .map_err(ProjectError::InvalidEdit)?;
        if recordings.is_empty() {
            return self.update(Some(revision), ProjectEdit::Episode(Box::new(edit)));
        }
        let root = self
            .recording_root(&snapshot.document, media_root)
            .map_err(ProjectError::InvalidEdit)?;
        for source in recordings {
            let message = match root.status(source) {
                RecordingStatus::Available => continue,
                RecordingStatus::Missing => "is missing",
                RecordingStatus::Changed => "has changed",
                RecordingStatus::Unsafe => "could not be verified safely",
            };
            return Err(ProjectError::InvalidEdit(format!(
                "Required episode recording {:?} {message}",
                source.id
            )));
        }
        self.update(
            Some(revision),
            ProjectEdit::VerifiedEpisode(VerifiedEpisodeEdit(Box::new(edit), revision)),
        )
    }

    fn bind_artwork_review(
        &self,
        revision: u64,
        reviewed: &mut crate::publication::ReviewedArtwork,
    ) -> Result<String, ProjectError> {
        use sha2::{Digest, Sha256};
        let path = self
            .path
            .canonicalize()
            .map_err(|_| ProjectError::InvalidPath("Artwork review project path is unavailable"))?;
        reviewed.report["revision"] = serde_json::json!(revision);
        let mut digest = Sha256::new();
        digest.update(b"liris-publication-artwork-review-v1\0");
        digest.update(path.as_os_str().as_encoded_bytes());
        digest.update([0]);
        digest.update(
            serde_json::to_vec(&reviewed.report)
                .map_err(|error| ProjectError::InvalidEdit(error.to_string()))?,
        );
        let token = format!("{:x}", digest.finalize());
        reviewed.report["plan"] = serde_json::json!(token);
        Ok(token)
    }

    /// Reviews exact file matches without saving any document changes.
    pub fn preview_publication_artwork_batch(
        &self,
        revision: u64,
        selection: &crate::ArtworkSelection,
    ) -> Result<serde_json::Value, ProjectError> {
        self.preview_publication_artwork_page(revision, selection, None)
            .map(|(report, _)| report)
    }

    /// Optionally renders one selected page exactly as staged in the reviewed batch.
    pub fn preview_publication_artwork_page(
        &self,
        revision: u64,
        selection: &crate::ArtworkSelection,
        page: Option<&str>,
    ) -> Result<(serde_json::Value, Option<Vec<u8>>), ProjectError> {
        let snapshot = self.read()?;
        if revision != snapshot.revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        let mut reviewed = snapshot
            .document
            .review_artwork_batch(selection)
            .map_err(ProjectError::InvalidEdit)?;
        self.bind_artwork_review(revision, &mut reviewed)?;
        let proof = if let Some(page) = page {
            let document = reviewed.edited.as_ref().ok_or_else(|| {
                ProjectError::InvalidEdit(
                    "Review an applicable selection before rendering a page proof".into(),
                )
            })?;
            let includes_page = reviewed.report["uses"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|item| item["selected"] == true && item["placement"]["page"] == page);
            if !includes_page {
                return Err(ProjectError::InvalidEdit(
                    "Choose a page with a selected artwork placement".into(),
                ));
            }
            let boards = document.artboards();
            let board = boards
                .iter()
                .find(|board| board.id == page)
                .ok_or_else(|| {
                    ProjectError::InvalidEdit("Artwork proof page is unavailable".into())
                })?;
            if board.width.ceil() * board.height.ceil() > 2_000_000.0 {
                return Err(ProjectError::InvalidEdit(
                    "Artwork batch proof exceeds two million page pixels".into(),
                ));
            }
            let png = document
                .render_png(Some(page), 1, None)
                .map_err(ProjectError::InvalidEdit)?;
            if png.len() > 8 * 1024 * 1024 {
                return Err(ProjectError::InvalidEdit(
                    "Artwork batch proof exceeds 8 MiB".into(),
                ));
            }
            Some(png)
        } else {
            None
        };
        Ok((reviewed.report, proof))
    }

    /// Updates the current project under its sibling lock. When supplied,
    /// `expected_revision` must match the persisted revision.
    ///
    /// History keeps up to 50 undo snapshots. If project data exceeds 32 MiB,
    /// it drops the oldest undo snapshots first, then the farthest redo
    /// snapshots, until the current document and remaining history fit.
    pub fn update(
        &self,
        expected_revision: Option<u64>,
        edit: ProjectEdit,
    ) -> Result<Snapshot, ProjectError> {
        self.update_with_limit(expected_revision, edit, MAX_FILE_BYTES as usize)
    }

    /// Publishes a guarded edit only if it remains active when the atomic replacement is ready.
    pub fn update_cancellable(
        &self,
        expected_revision: u64,
        edit: ProjectEdit,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Snapshot, ProjectError> {
        self.update_with_limit_cancellable(
            Some(expected_revision),
            edit,
            MAX_FILE_BYTES as usize,
            &mut cancelled,
        )
    }

    fn update_with_limit(
        &self,
        expected_revision: Option<u64>,
        edit: ProjectEdit,
        limit: usize,
    ) -> Result<Snapshot, ProjectError> {
        self.update_with_limit_cancellable(expected_revision, edit, limit, &mut || false)
    }

    fn update_with_limit_cancellable(
        &self,
        expected_revision: Option<u64>,
        edit: ProjectEdit,
        limit: usize,
        cancelled: &mut dyn FnMut() -> bool,
    ) -> Result<Snapshot, ProjectError> {
        let _lock = self.lock()?;
        ensure_edit_active(cancelled)?;

        let mut project = self.load()?;
        if expected_revision.is_some_and(|expected| project.revision != expected) {
            return Err(ProjectError::Conflict {
                current_revision: project.revision,
            });
        }
        if let ProjectEdit::Batch(EditBatch(changes, ..)) = &edit
            && changes
                .iter()
                .any(|change| matches!(change, Change::EditCaptionGesture(_)))
        {
            let [Change::EditCaptionGesture(gesture)] = changes.as_slice() else {
                return Err(ProjectError::InvalidEdit(
                    "Relative caption timing must be its own edit".into(),
                ));
            };
            if expected_revision.is_none() {
                return Err(ProjectError::InvalidEdit(
                    "Relative caption timing requires the expected revision".into(),
                ));
            }
            let plan = project
                .document
                .preview_caption_gesture(gesture)
                .map_err(ProjectError::InvalidEdit)?;
            if plan.applied_frames == 0 {
                return Ok(project.into_snapshot());
            }
        }
        let revision = project
            .revision
            .checked_add(1)
            .ok_or(ProjectError::RevisionOverflow)?;
        let flattening_multicam = matches!(edit, ProjectEdit::FlattenMulticam);
        let jumping_history = matches!(edit, ProjectEdit::JumpRevision(..));
        let adding_comment = matches!(edit, ProjectEdit::CommentRevision(..));
        let editing_version = matches!(edit, ProjectEdit::NamedVersion(..));
        let restoring_version = matches!(
            edit,
            ProjectEdit::NamedVersion(ProjectVersionEdit::Restore { .. })
        );
        let verified_episode_media = matches!(&edit, ProjectEdit::VerifiedEpisode(VerifiedEpisodeEdit(_, checked))
            if Some(*checked) == expected_revision);
        if expected_revision.is_none()
            && matches!(&edit, ProjectEdit::Batch(EditBatch(changes, ..))
            if changes.iter().any(|change| matches!(change, Change::SetClipGrade(_))))
        {
            return Err(ProjectError::InvalidEdit(
                "Clip grade edits require an expected revision".into(),
            ));
        }
        match edit {
            ProjectEdit::PasteVideoAttributes(request, token) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Paste attributes requires the reviewed revision".into(),
                    ));
                }
                let review = project
                    .document
                    .review_video_attributes(&request)
                    .map_err(ProjectError::InvalidEdit)?;
                let current = self.bind_video_attribute_review(project.revision, &review.report)?;
                if token != current {
                    return Err(ProjectError::InvalidEdit(
                        "Picture attributes or selection changed. Review the paste again".into(),
                    ));
                }
                let document = review.candidate.ok_or_else(|| {
                    ProjectError::InvalidEdit(
                        "The picture attribute selection has blockers or no changes".into(),
                    )
                })?;
                project.commit_document(document, revision);
            }
            ProjectEdit::RelinkPublicationBatch(selection, token) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Applying an artwork batch requires the reviewed revision".into(),
                    ));
                }
                let mut reviewed = project
                    .document
                    .review_artwork_batch(&selection)
                    .map_err(ProjectError::InvalidEdit)?;
                let current = self.bind_artwork_review(project.revision, &mut reviewed)?;
                if token != current {
                    return Err(ProjectError::InvalidEdit(
                        "Artwork selection or file content changed. Preview the batch again."
                            .into(),
                    ));
                }
                let document = reviewed.edited.ok_or_else(|| {
                    ProjectError::InvalidEdit(
                        "The artwork review has no applicable matches or contains a blocking issue"
                            .into(),
                    )
                })?;
                project.commit_document(document, revision);
            }

            ProjectEdit::EditInspectionHypothesis(edit) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "editing an inspection hypothesis requires an expected revision".into(),
                    ));
                }
                project
                    .edit_document(revision, |edited| edited.edit_inspection_hypothesis(edit))?;
            }
            ProjectEdit::CaptureInspection(evidence, mode, approved) => {
                if !approved {
                    return Err(ProjectError::InvalidEdit(
                        "capture requires explicit approval of an owned local sample".into(),
                    ));
                }
                if mode != crate::inspection::CaptureMode::New && expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "appending or replacing inspection evidence requires an expected revision"
                            .into(),
                    ));
                }
                project.edit_document(revision, |edited| {
                    edited.capture_inspection(*evidence, mode)
                })?;
            }
            ProjectEdit::Preferences(prefs) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Project preferences require an expected revision".into(),
                    ));
                }
                if project.document.project_preferences() == prefs {
                    return Ok(project.into_snapshot());
                }
                let mut edited = project.document.clone();
                edited.project_preferences = prefs;
                project.commit_document(edited, revision);
            }
            ProjectEdit::ReplaceDrawAnimation(document) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "animation replacement requires an expected revision".into(),
                    ));
                }
                document.validate().map_err(ProjectError::InvalidDocument)?;
                project.commit_document(*document, revision);
            }
            ProjectEdit::PlaceVectorPdf(input, id, x, y, allow_loss) => {
                let mut edited = project.document.clone();
                input
                    .place(&mut edited, &id, x, y, allow_loss)
                    .map_err(ProjectError::InvalidEdit)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::InstallPdfOcr(prepared) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "PDF recognition requires a project revision".into(),
                    ));
                }
                project.edit_document(revision, |edited| edited.install_pdf_ocr(*prepared))?;
            }
            ProjectEdit::ImportPdf(input, replace) => {
                project.edit_document(revision, |edited| edited.attach_pdf(input, replace))?;
            }
            ProjectEdit::PlacePenpot(source, allow_loss) => {
                let mut edited = project.document.clone();
                source
                    .apply(&mut edited, allow_loss)
                    .map_err(ProjectError::InvalidEdit)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::RefreshPenpotLibrary(source, allow_loss) => {
                let mut edited = project.document.clone();
                source
                    .refresh_library(&mut edited, allow_loss)
                    .map_err(ProjectError::InvalidEdit)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::PlaceIdml(source, allow_loss) => {
                let mut edited = project.document.clone();
                source
                    .apply(&mut edited, allow_loss)
                    .map_err(ProjectError::InvalidEdit)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::ArtworkReplace(edit) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "artwork replacement requires the reviewed revision".into(),
                    ));
                }
                let (_, candidate) = crate::artwork_find::prepare(
                    &project.document,
                    &self.path,
                    project.revision,
                    &edit.request,
                    Some(&edit.plan),
                )
                .map_err(ProjectError::InvalidEdit)?;
                project.commit_document(candidate, revision);
            }
            ProjectEdit::PhotoAction(edit) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Photo action changes require an expected revision".into(),
                    ));
                }
                let candidate = project
                    .document
                    .apply_photo_action_edit(edit)
                    .map_err(ProjectError::InvalidEdit)?;
                project.commit_document(candidate, revision);
            }
            ProjectEdit::Batch(EditBatch(changes, steps)) => {
                if expected_revision.is_none() && changes.iter().any(|change| {
                    matches!(change, Change::SetMixTrack(edit) if edit.changes_solo_safe())
                }) {
                    return Err(ProjectError::InvalidEdit(
                        "Solo Safe changes require an expected revision".into(),
                    ));
                }

                if (expected_revision.is_none() || changes.len() != 1)
                    && changes.iter().any(|change| {
                        matches!(
                            change,
                            Change::Sequence(crate::audio::SequenceEdit::EditArrangements { .. })
                        )
                    })
                {
                    return Err(ProjectError::InvalidEdit(
                        "Pattern arrangement edits require a saved revision and one standalone action".into(),
                    ));
                }

                if changes
                    .iter()
                    .any(|change| matches!(change, Change::PhotoSamplerPoint { .. }))
                    && (expected_revision.is_none() || changes.len() != 1)
                {
                    return Err(ProjectError::InvalidEdit(
                        "Photo sampler edits require an expected revision and their own edit"
                            .into(),
                    ));
                }
                if changes
                    .iter()
                    .any(|change| matches!(change, Change::RefineMask { .. }))
                    && (expected_revision.is_none() || changes.len() != 1)
                {
                    return Err(ProjectError::InvalidEdit(
                        "Mask refinement requires the saved revision and one standalone edit"
                            .into(),
                    ));
                }
                if changes
                    .iter()
                    .any(|change| matches!(change, Change::EditLabelPreset { .. }))
                    && (expected_revision.is_none() || changes.len() != 1)
                {
                    return Err(ProjectError::InvalidEdit(
                        "Label preset changes require one standalone revision-guarded edit".into(),
                    ));
                }
                if (expected_revision.is_none() || changes.len() != 1)
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::EditDrawColors { .. }))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Draw color edits require an expected revision and one standalone edit"
                            .into(),
                    ));
                }
                if (expected_revision.is_none() || changes.len() != 1)
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::ReplaceClipPicture { .. }))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Picture replacement requires an expected revision and one standalone edit"
                            .into(),
                    ));
                }
                if changes
                    .iter()
                    .any(|change| matches!(change, Change::PunchAudioRange(_)))
                    && (expected_revision.is_none() || changes.len() != 1)
                {
                    return Err(ProjectError::InvalidEdit(
                        "Audio punch range requires the reviewed revision and one standalone edit"
                            .into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes.iter().any(
                        |change| matches!(change,Change::EditReport {edit} if edit.changes_index()),
                    )
                {
                    return Err(ProjectError::InvalidEdit(
                        "Report index edits require an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes.iter().any(|change| {
                        matches!(
                            change,
                            Change::EditPdf {
                                edit: crate::docs::pdf::PdfEdit::AddField { .. }
                            }
                        )
                    })
                {
                    return Err(ProjectError::InvalidEdit(
                        "Authoring a PDF form field requires an expected revision".into(),
                    ));
                }
                if changes
                    .iter()
                    .any(|change| matches!(change, Change::PasteVideoKeys(_)))
                    && (expected_revision.is_none() || changes.len() != 1)
                {
                    return Err(ProjectError::InvalidEdit(
                        "Video key paste requires the reviewed revision and one standalone edit"
                            .into(),
                    ));
                }
                if changes
                    .iter()
                    .any(|change| matches!(change, Change::ReverseVideoKeys(_)))
                    && (expected_revision.is_none() || changes.len() != 1)
                {
                    return Err(ProjectError::InvalidEdit(
                        "Video key reversal requires the reviewed revision and one standalone edit"
                            .into(),
                    ));
                }
                if changes
                    .iter()
                    .any(|change| matches!(change, Change::VideoRangeEdit(_)))
                    && (expected_revision.is_none() || changes.len() != 1)
                {
                    return Err(ProjectError::InvalidEdit(
                        "Video range editing requires the reviewed revision and one standalone edit".into(),
                    ));
                }
                if changes
                    .iter()
                    .any(|change| matches!(change, Change::EditVideoGuides { .. }))
                    && (expected_revision.is_none() || changes.len() != 1)
                {
                    return Err(ProjectError::InvalidEdit(
                        "Video guide editing requires the saved revision and one standalone edit"
                            .into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::CloseVideoGap(_)))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Closing a timeline gap requires an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes.iter().any(
                        |change| matches!(change, Change::SetTrack(edit) if edit.changes_output()),
                    )
                {
                    return Err(ProjectError::InvalidEdit(
                        "Changing track output requires the expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::SetFrameHold { .. }))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Frame hold requires an expected revision".into(),
                    ));
                }
                if changes
                    .iter()
                    .any(|change| matches!(change, Change::EditSlideTiming { .. }))
                    && (expected_revision.is_none() || changes.len() != 1)
                {
                    return Err(ProjectError::InvalidEdit(
                        "Slide timing requires an expected revision and one standalone edit".into(),
                    ));
                }
                if changes
                    .iter()
                    .any(|change| matches!(change, Change::PublicationDuplicate { .. }))
                    && (expected_revision.is_none() || changes.len() != 1)
                {
                    return Err(ProjectError::InvalidEdit(
                        "Publication duplication requires an expected revision and one standalone edit".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::EditPublicationNumbering { .. }))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Editing publication numbering requires an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::ArrangeSlideObjects { .. }))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Arranging slide objects requires an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes.iter().any(|change| {
                        matches!(
                            change,
                            Change::PaintTextFormat(_) | Change::PasteTextFragment(_)
                        )
                    })
                {
                    return Err(ProjectError::InvalidEdit(
                        "Painting text formatting and pasting text fragments require an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::EditReportStructure { .. }))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Report structure edits require an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes.iter().any(|change| {
                        matches!(
                            change,
                            Change::EditTextureStack { .. } | Change::EditTextureChannelMix { .. }
                        )
                    })
                {
                    return Err(ProjectError::InvalidEdit(
                        "Texture stack and channel mix edits require an expected revision".into(),
                    ));
                }
                if changes.iter().any(|change| {
                    matches!(
                        change,
                        Change::EditStencil {
                            edit: crate::StencilEdit::PlaceCopies { .. }
                        }
                    )
                }) && (expected_revision.is_none() || changes.len() != 1)
                {
                    return Err(ProjectError::InvalidEdit(
                        "Stencil placement requires an expected revision and one standalone edit"
                            .into(),
                    ));
                }
                if changes.iter().any(|change| {
                    matches!(
                        change,
                        Change::EditMaterial {
                            edit: crate::sculpt::procedural::MaterialEdit::Duplicate { .. }
                                | crate::sculpt::procedural::MaterialEdit::PasteBranch { .. }
                        }
                    )
                }) && (expected_revision.is_none() || changes.len() != 1)
                {
                    return Err(ProjectError::InvalidEdit(
                        "Material node duplication or transfer requires an expected revision and its own edit"
                            .into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes.iter().any(|change| {
                        matches!(
                            change,
                            Change::EditMaterial {
                                edit: crate::sculpt::procedural::MaterialEdit::SetNodeBypass { .. }
                                    | crate::sculpt::procedural::MaterialEdit::Comments { .. }
                            }
                        )
                    })
                {
                    return Err(ProjectError::InvalidEdit(
                        "Material node bypass and graph comments require an expected revision"
                            .into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes.iter().any(|change| {
                        matches!(change, Change::DevelopPhoto(edit)
                    if project.document.requires_photo_section_revision(edit))
                    })
                {
                    return Err(ProjectError::InvalidEdit(
                        "Changing a bypassed photo or its development section states requires an expected revision".into()
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::EditPhotoExportPreset { .. }))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Photo export preset edits require the reviewed revision".into(),
                    ));
                }

                if changes
                    .iter()
                    .any(|change| matches!(change, Change::ImportPhotoChoices(_)))
                    && (expected_revision.is_none() || changes.len() != 1)
                {
                    return Err(ProjectError::InvalidEdit(
                        "Reviewed photo imports require an expected revision and their own edit"
                            .into(),
                    ));
                }
                if changes.iter().any(|change| {
                    matches!(
                        change,
                        Change::EditPhotoMaskEffect { .. } | Change::ApplyPhotoMaskEffect { .. }
                    )
                }) && (expected_revision.is_none() || changes.len() != 1)
                {
                    return Err(ProjectError::InvalidEdit(
                        "Photo mask effects require the reviewed revision and their own edit"
                            .into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::DetachSymbol(_)))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Detaching a symbol requires the reviewed revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::DrawSelectionSet { .. }))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Draw selection set edits require the reviewed revision".into(),
                    ));
                }

                if expected_revision.is_none() && changes.iter().any(|change| {
                    matches!(change, Change::Sequence(crate::audio::SequenceEdit::SplitPlacement { id, .. })
                        if changes.len() != 1 || !project.document.is_recorded_pattern_placement(id))
                }) {
                    return Err(ProjectError::InvalidEdit(
                        "Authored placement splits and batched splits require the reviewed revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes.iter().any(|change| {
                        matches!(
                            change,
                            Change::Sequence(crate::audio::SequenceEdit::MakePatternUnique(_))
                        )
                    })
                {
                    return Err(ProjectError::InvalidEdit(
                        "Making a pattern independent requires the reviewed revision".into(),
                    ));
                }
                if expected_revision.is_none() && changes.iter().any(|change| {
                    matches!(change, Change::Sequence(crate::audio::SequenceEdit::NoteTool { tool, .. }) if tool.is_cut())
                }) {
                    return Err(ProjectError::InvalidEdit(
                        "Slicing, chopping and gluing notes require the reviewed revision".into(),
                    ));
                }
                if expected_revision.is_none() && changes.iter().any(|change| {
                    matches!(change, Change::Sequence(crate::audio::SequenceEdit::NoteTool { tool, .. }) if tool.groups_by_onset())
                }) {
                    return Err(ProjectError::InvalidEdit(
                        "Grouped arpeggiation requires the reviewed revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes.iter().any(|change| {
                        matches!(
                            change,
                            Change::EditClipGain { .. } | Change::RenderClipGain { .. }
                        )
                    })
                {
                    return Err(ProjectError::InvalidEdit(
                        "Clip gain edits require an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::EditFontLabels { .. }))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Project font label edits require an expected revision".into(),
                    ));
                }
                if expected_revision.is_none() && changes.iter().any(|change|
                    matches!(change, Change::EditDrawScene { edit } if edit.is_frame_time())
                ) {
                    return Err(ProjectError::InvalidEdit("Draw scene frame time edits require the reviewed project revision".into()));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::ObjectBlend { .. }))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Draw object blend editing requires an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes.iter().any(|change| {
                        matches!(
                            change,
                            Change::EditMotion {
                                edit: crate::timeline::motion_scene::MotionEdit::SetMaskStack { .. }
                            }
                        )
                    })
                {
                    return Err(ProjectError::InvalidEdit(
                        "Editing a layer mask stack requires an expected revision".into(),
                    ));
                }
                if changes.iter().any(|change| {
                    matches!(
                        change,
                        Change::Component {
                            edit: crate::components::ComponentEdit::TransferOverrides(_)
                        }
                    )
                }) && (expected_revision.is_none() || changes.len() != 1)
                {
                    return Err(ProjectError::InvalidEdit(
                        "Transferring component overrides requires a revision and its own edit"
                            .into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::PhotoDevelopVariant(_)))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Develop variant edits require an expected revision".into(),
                    ));
                }
                if changes
                    .iter()
                    .any(|change| matches!(change, Change::GroupSubtotals(_)))
                    && (expected_revision.is_none() || changes.len() != 1)
                {
                    return Err(ProjectError::InvalidEdit(
                        "Creating grouped subtotals requires a revision and its own edit".into(),
                    ));
                }
                if changes
                    .iter()
                    .any(|change| matches!(change, Change::DistinctRows(_)))
                    && (expected_revision.is_none() || changes.len() != 1)
                {
                    return Err(ProjectError::InvalidEdit(
                        "Removing duplicate rows requires a revision and its own edit".into(),
                    ));
                }
                if changes
                    .iter()
                    .any(|change| matches!(change, Change::SortRange(_)))
                    && (expected_revision.is_none() || changes.len() != 1)
                {
                    return Err(ProjectError::InvalidEdit(
                        "Worksheet sort requires a revision and its own edit".into(),
                    ));
                }
                if changes
                    .iter()
                    .any(|change| matches!(change, Change::FillDown(_)))
                    && (expected_revision.is_none() || changes.len() != 1)
                {
                    return Err(ProjectError::InvalidEdit(
                        "Fill Down requires a revision and its own edit".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::SetRangeFilter(_)))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Editing worksheet filters requires an expected revision".into(),
                    ));
                }
                if changes
                    .iter()
                    .any(|change| matches!(change, Change::SheetView(_)))
                    && (expected_revision.is_none() || changes.len() != 1)
                {
                    return Err(ProjectError::InvalidEdit(
                        "Saved sheet views require an expected revision and their own edit".into(),
                    ));
                }
                if changes
                    .iter()
                    .any(|change| matches!(change, Change::Sparkline(_)))
                    && (expected_revision.is_none() || changes.len() != 1)
                {
                    return Err(ProjectError::InvalidEdit(
                        "Sparklines require an expected revision and their own edit".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::SetFreezePanes(_)))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Editing freeze panes requires an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::SetClipLabel(_)))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Editing timeline clip labels requires an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes.iter().any(|change| {
                        matches!(
                            change,
                            Change::EditMaterial {
                                edit: crate::sculpt::procedural::MaterialEdit::Layout { .. }
                            }
                        )
                    })
                {
                    return Err(ProjectError::InvalidEdit(
                        "Material node layout requires an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::EditPhotoTrash { .. }))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Photo recovery edits require an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::EditPhotoStack { .. }))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Photo stack editing requires an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::EditPhotoSmartAlbum { .. }))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Smart album editing requires an expected revision".into(),
                    ));
                }
                if changes
                    .iter()
                    .any(|change| matches!(change, Change::EditPhotoCatalogFields { .. }))
                    && (expected_revision.is_none() || changes.len() != 1)
                {
                    return Err(ProjectError::InvalidEdit(
                        "Catalog field editing requires a revision and its own edit".into(),
                    ));
                }
                if changes
                    .iter()
                    .any(|change| matches!(change, Change::SyncPhotoCatalog(_)))
                    && (expected_revision.is_none() || changes.len() != 1)
                {
                    return Err(ProjectError::InvalidEdit(
                        "Catalog settings transfer requires a revision and its own edit".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::EditPathEndpoints { .. }))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Editing path endpoints requires an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::InsertPathAnchors { .. }))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Inserting path anchors requires an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::SplitDrawGrid { .. }))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Splitting a grid requires an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes.iter().any(|change| matches!(change, Change::Repair(stroke) if stroke.has_protection()))
                {
                    return Err(ProjectError::InvalidEdit("Protected repair requires an expected revision".into()));
                }
                if expected_revision.is_none()
                    && let Some(method) = changes.iter().find_map(|change| {
                        if let Change::Repair(stroke) = change {
                            stroke.revision_guard_name()
                        } else {
                            None
                        }
                    })
                {
                    return Err(ProjectError::InvalidEdit(format!(
                        "{method} repair requires an expected revision"
                    )));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::RelinkPublicationArtwork { .. }))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Publication artwork relink requires a project revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::AddFontFamily(_)))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Adding a font family requires a project revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes.iter().any(|change| {
                        matches!(
                            change,
                            Change::SetAdjustment { .. }
                                | Change::Create {
                                    adjustment: Some(_),
                                    ..
                                }
                        )
                    })
                {
                    return Err(ProjectError::InvalidEdit(
                        "Video adjustment edits require an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes.iter().any(
                        |change| matches!(change, Change::Envelope { edit } if edit.edits_pins()),
                    )
                {
                    return Err(ProjectError::InvalidEdit(
                        "Envelope pin edits require an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::OutlineStroke { .. }))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Outlining a stroke requires an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes.iter().any(|change| {
                        matches!(
                            change,
                            Change::MergeCaptionWithNext { .. } | Change::DuplicateCaption { .. }
                        )
                    })
                {
                    return Err(ProjectError::InvalidEdit(
                        "Merging or duplicating a caption requires an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::PasteToArtboards { .. }))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Pasting to artboards requires an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::SetBoardColorMode { .. }))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Artboard color mode edits require an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes.iter().any(|change| match change {
                        Change::SetPrototypeBoolean(_) | Change::ClearPrototypeBoolean { .. } => {
                            true
                        }
                        Change::SetInteraction(interaction) => interaction.state.is_some(),
                        _ => false,
                    })
                {
                    return Err(ProjectError::InvalidEdit(
                        "Prototype Boolean edits require an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes.iter().any(|change| {
                        matches!(
                            change,
                            Change::EditSketch {
                                edit: crate::sketch::SketchEdit::SetParallel { .. }
                                    | crate::sketch::SketchEdit::ClearParallel { .. },
                            }
                        )
                    })
                {
                    return Err(ProjectError::InvalidEdit(
                        "Sketch parallel edits require an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes.iter().any(|change| {
                        matches!(
                            change,
                            Change::EditSketch {
                                edit: crate::sketch::SketchEdit::ConstructArc { .. }
                            }
                        )
                    })
                {
                    return Err(ProjectError::InvalidEdit(
                        "Sketch arc construction requires an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes.iter().any(|change| {
                        matches!(
                            change,
                            Change::EditSketch {
                                edit: crate::sketch::SketchEdit::LayerState { .. }
                            }
                        )
                    })
                {
                    return Err(ProjectError::InvalidEdit(
                        "Sketch layer states require an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::ApplyWaveformSync(_)))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Waveform synchronization requires an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::ConsolidateClips(_)))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Consolidating clips requires an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::InvertTextureMaskValues { .. }))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Inverting texture mask values requires an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes.iter().any(|change| {
                        matches!(
                            change,
                            Change::CopyTextureMask(_) | Change::ImportTextureMask(_)
                        )
                    })
                {
                    return Err(ProjectError::InvalidEdit(
                        "Copying or importing a texture mask requires an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes.iter().any(|change| {
                        matches!(
                            change,
                            Change::EditStencil {
                                edit: crate::StencilEdit::SetMat { .. }
                                    | crate::StencilEdit::RemoveMat { .. }
                                    | crate::StencilEdit::AssignMat { .. }
                            }
                        )
                    })
                {
                    return Err(ProjectError::InvalidEdit(
                        "Manual stencil mat edits require an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::ApplyMixStrip { .. }))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Applying a mixer strip preset requires an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes.iter().any(|change| {
                        matches!(
                            change,
                            Change::WriteMixRange(_)
                                | Change::ThinMixAutomation(_)
                                | Change::TransferMixAutomation(_)
                        )
                    })
                {
                    return Err(ProjectError::InvalidEdit(
                        "Writing, thinning or transferring mixer automation requires an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::SplitAudioTrackMono(_)))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Splitting an Audio track into mono requires an expected revision".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::PrintAudioTrack(_)))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Printing an Audio track requires an expected revision".into(),
                    ));
                }
                if changes
                    .iter()
                    .any(|change| matches!(change, Change::HealAudioClip(_)))
                    && (expected_revision.is_none() || changes.len() != 1)
                {
                    return Err(ProjectError::InvalidEdit(
                        "Healing an Audio cut requires an expected revision and one standalone edit".into(),
                    ));
                }
                if expected_revision.is_none()
                    && changes
                        .iter()
                        .any(|change| matches!(change, Change::RepeatAudioClip(_)))
                {
                    return Err(ProjectError::InvalidEdit(
                        "Repeating an Audio clip requires an expected revision".into(),
                    ));
                }
                let edited = project
                    .document
                    .edited_batch(changes.into_iter().map(Ok), &steps)
                    .map_err(ProjectError::InvalidEdit)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::SketchCorner(request) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Sketch corner treatments require an expected revision".into(),
                    ));
                }
                let (_, edited) = project
                    .document
                    .plan_sketch_corner(&request)
                    .map_err(ProjectError::InvalidEdit)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::SketchOffset(request) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Sketch offsets require an expected revision".into(),
                    ));
                }
                let (_, edited) = project
                    .document
                    .plan_sketch_offset(&request)
                    .map_err(ProjectError::InvalidEdit)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::SketchBoundary(request) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Sketch boundary edits require an expected revision".into(),
                    ));
                }
                let (_, edited) = project
                    .document
                    .plan_sketch_boundary(&request)
                    .map_err(ProjectError::InvalidEdit)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::SketchWindowMove(request) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Sketch window moves require an expected revision".into(),
                    ));
                }
                let (_, edited) = project
                    .document
                    .plan_sketch_window_move(&request)
                    .map_err(ProjectError::InvalidEdit)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::ArtworkView(edit) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Saved artwork view edits require an expected revision".into(),
                    ));
                }
                project.edit_document(revision, |edited| edited.edit_artwork_view(edit))?;
            }
            ProjectEdit::ArtworkGuides(edit) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Layout guide edits require an expected revision".into(),
                    ));
                }
                project.edit_document(revision, |edited| edited.edit_artwork_guides(edit))?;
            }
            ProjectEdit::DrawPerspective(edit) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Draw perspective edits require an expected revision".into(),
                    ));
                }
                project.edit_document(revision, |edited| edited.edit_draw_perspective(&edit))?;
            }
            ProjectEdit::LevelControls(edit) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Audio level control edits require an expected revision".into(),
                    ));
                }
                project.edit_document(revision, |edited| edited.edit_level_controls(edit))?;
            }
            ProjectEdit::SceneDetection(edit) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Scene detection edits require an expected revision".into(),
                    ));
                }
                let edited = project
                    .document
                    .apply_scene_detection(edit)
                    .map_err(ProjectError::InvalidEdit)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::PointTrack(request) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Point tracking requires an expected revision".into(),
                    ));
                }
                let mut edited = project.document.clone();
                edited
                    .apply_point_track(&request)
                    .map_err(ProjectError::InvalidEdit)?;
                edited.validate().map_err(ProjectError::InvalidEdit)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::AudioKeys(options, replace) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Audio keys require an expected revision".into(),
                    ));
                }
                let mut edited = project.document.clone();
                edited
                    .bake_audio_keys(&options, replace)
                    .map_err(ProjectError::InvalidEdit)?;
                edited.validate().map_err(ProjectError::InvalidEdit)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::SimplifyPath(id, options) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Path simplification requires an expected revision".into(),
                    ));
                }
                project.edit_document(revision, |edited| edited.simplify_path(&id, options))?;
            }
            ProjectEdit::PlacePng(placement) => {
                project.edit_document(revision, |edited| edited.apply_raster(placement))?;
            }
            ProjectEdit::RecordingSlate(edit) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Recording slate edits require the reviewed revision".into(),
                    ));
                }
                let mut edited = project.document.clone();
                edited
                    .apply_recording_slate(&self.path, project.revision, edit)
                    .map_err(ProjectError::InvalidEdit)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::Recording(edit) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Linked recording edits require an expected revision".into(),
                    ));
                }
                project.edit_document(revision, |edited| edited.edit_recording(edit))?;
            }
            ProjectEdit::PlaceFootage(source, placement) => {
                project.edit_document(revision, |edited| {
                    if let Some(source) = source {
                        edited.edit_recording(crate::recordings::RecordingEdit::Attach(source))?;
                    }
                    edited.place_footage(placement)?;
                    edited.reconcile_saved_tracks()
                })?;
            }
            ProjectEdit::EpisodeAudio(settings) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Episode audio edits require an expected revision".into(),
                    ));
                }
                project.edit_document(revision, |edited| {
                    edited.edit_episode_audio(settings.map(|settings| *settings))
                })?;
            }
            ProjectEdit::ThumbnailCrop(crop) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Thumbnail crop edits require an expected revision".into(),
                    ));
                }
                project.edit_document(revision, |edited| edited.edit_thumbnail_crop(crop))?;
            }
            ProjectEdit::EpisodeBrand(edit) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Brand kit edits require an expected revision".into(),
                    ));
                }
                let mut edited = project.document.clone();
                edited.edit_brand(edit).map_err(ProjectError::InvalidEdit)?;
                edited.validate().map_err(ProjectError::InvalidEdit)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::Episode(edit)
            | ProjectEdit::VerifiedEpisode(VerifiedEpisodeEdit(edit, _)) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Episode edits require an expected revision".into(),
                    ));
                }
                if !verified_episode_media
                    && !project
                        .document
                        .episode_media_checks(&edit)
                        .map_err(ProjectError::InvalidEdit)?
                        .is_empty()
                {
                    return Err(ProjectError::InvalidEdit(
                        "Verify the episode source media before editing or applying the draft"
                            .into(),
                    ));
                }
                let mut edited = project.document.clone();
                edited
                    .edit_episode(*edit, project.revision, revision)
                    .map_err(ProjectError::InvalidEdit)?;
                edited.validate().map_err(ProjectError::InvalidEdit)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::BuiltEpisode(BuiltEpisode(document)) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "A built episode requires an expected revision".into(),
                    ));
                }
                document.validate().map_err(ProjectError::InvalidEdit)?;
                project.commit_document(*document, revision);
            }
            ProjectEdit::EpisodeCaptionPass(edit) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Episode caption passes require an expected revision".into(),
                    ));
                }
                let mut edited = project.document.clone();
                edited
                    .edit_episode_caption_pass(project.revision, edit)
                    .map_err(ProjectError::InvalidEdit)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::EpisodePublication(edit) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Episode publication edits require an expected revision".into(),
                    ));
                }
                project.edit_document(revision, |edited| edited.edit_episode_publication(edit))?;
            }
            ProjectEdit::EpisodeGraphics(edit) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Episode graphics edits require an expected revision".into(),
                    ));
                }
                project.edit_document(revision, |edited| edited.edit_episode_graphics(edit))?;
            }
            ProjectEdit::EpisodeProduct(edit) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Product insert edits require an expected episode revision".into(),
                    ));
                }
                project.edit_document(revision, |edited| edited.edit_product_insert(*edit))?;
            }
            ProjectEdit::AssetLink(edit) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "asset link edits require an expected revision".into(),
                    ));
                }
                project.edit_document(revision, |edited| edited.edit_asset_link(*edit))?;
            }
            ProjectEdit::PlaceSmart(source, id, x, y) => {
                project.edit_document(revision, |edited| {
                    edited.place_smart_object(source, id, x, y)
                })?;
            }
            ProjectEdit::ReplaceSmart(source, id) => {
                project
                    .edit_document(revision, |edited| edited.replace_smart_object(&id, source))?;
            }
            ProjectEdit::PlaceSequence(placement) => {
                let mut edited = project.document.clone();
                edited
                    .apply_sequence(placement)
                    .map_err(ProjectError::InvalidEdit)?;
                edited
                    .reconcile_saved_tracks()
                    .map_err(ProjectError::InvalidEdit)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::PlaceMov(placement) => {
                let mut edited = project.document.clone();
                edited
                    .apply_mov_placement(*placement)
                    .map_err(ProjectError::InvalidEdit)?;
                edited
                    .reconcile_saved_tracks()
                    .map_err(ProjectError::InvalidEdit)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::PlaceMidi(import, id, start) => {
                project.edit_document(revision, |edited| edited.apply_midi(import, &id, start))?;
            }
            ProjectEdit::RecordMidi(take) => {
                project.edit_document(revision, |edited| edited.apply_midi_take(take))?;
            }
            ProjectEdit::SetBeatSample(sample) => {
                project.edit_document(revision, |edited| edited.apply_beat_sample(sample))?;
            }
            ProjectEdit::PlaceAaf(import) => {
                let mut edited = project.document.clone();
                import
                    .attach(&mut edited)
                    .map_err(ProjectError::InvalidEdit)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::StripSilence(options) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Strip silence requires the expected revision".into(),
                    ));
                }
                let plan = project
                    .document
                    .preview_strip_silence(&options)
                    .map_err(ProjectError::InvalidEdit)?;
                if !plan.changed() {
                    return Ok(project.into_snapshot());
                }
                project.edit_document(revision, |edited| edited.apply_strip_silence(plan))?;
            }
            ProjectEdit::GradientPreset(edit) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "gradient preset edits require the expected revision".into(),
                    ));
                }
                project.edit_document(revision, |edited| edited.edit_gradient_presets(edit))?;
            }
            ProjectEdit::ImportPluginBounce(take, approved) => {
                if !approved || expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit("External plug-in bounce import requires approval and the expected revision".into()));
                }
                let mut edited = project.document.clone();
                take.apply(&mut edited, project.revision)
                    .map_err(ProjectError::InvalidEdit)?;
                edited
                    .reconcile_saved_tracks()
                    .map_err(ProjectError::InvalidEdit)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::CorrectTakeTiming(edit) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Take timing correction requires the expected revision".into(),
                    ));
                }
                let current = project.revision;
                project.edit_document(revision, |edited| edit.apply(edited, current))?;
            }
            ProjectEdit::PlaceWav(placement) => {
                let mut edited = project.document.clone();
                edited
                    .place_audio_clip(placement)
                    .map_err(ProjectError::InvalidEdit)?;
                edited
                    .reconcile_saved_tracks()
                    .map_err(ProjectError::InvalidEdit)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::PlaceObj(placement) => {
                project.edit_document(revision, |edited| edited.apply_obj(placement))?;
            }
            ProjectEdit::SculptEnvironment(placement) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Sculpt environment requires the expected revision".into(),
                    ));
                }
                project
                    .edit_document(revision, |edited| edited.set_sculpt_environment(*placement))?;
            }
            ProjectEdit::SculptOrganic(edit) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Sculpt brush edits require an expected project revision".into(),
                    ));
                }
                project.edit_document(revision, |edited| edited.edit_sculpt_strokes(*edit))?;
            }
            ProjectEdit::SculptModifiers(edit) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Sculpt modifier edits require an expected revision".into(),
                    ));
                }
                let mut document = project.document.clone();
                document
                    .edit_sculpt_modifiers(*edit)
                    .map_err(ProjectError::InvalidEdit)?;
                document.validate().map_err(ProjectError::InvalidEdit)?;
                project.commit_document(document, revision);
            }
            ProjectEdit::SculptDense(prepared) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Dense Sculpt import requires an expected project revision".into(),
                    ));
                }
                let mut document = project.document.clone();
                document
                    .add_sculpt_dense_object(*prepared)
                    .map_err(ProjectError::InvalidEdit)?;
                project.commit_document(document, revision);
            }
            ProjectEdit::SculptPhysicsBake(prepared) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Sculpt physics bake requires the expected revision".into(),
                    ));
                }
                project
                    .edit_document(revision, |edited| edited.install_sculpt_physics(*prepared))?;
            }
            ProjectEdit::SculptComponents(plan) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Sculpt component edits require an expected revision".into(),
                    ));
                }
                let mut edited = project.document.clone();
                edited
                    .apply_sculpt_components(*plan)
                    .map_err(ProjectError::InvalidEdit)?;
                edited.validate().map_err(ProjectError::InvalidEdit)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::SculptDetailSource(source) => {
                project
                    .edit_document(revision, |edited| edited.set_sculpt_detail_source(source))?;
            }
            ProjectEdit::PlaceGlb(placement) => {
                project.edit_document(revision, |edited| edited.apply_glb(*placement))?;
            }
            ProjectEdit::AddClips(object, clips) => {
                project.edit_document(revision, |edited| {
                    edited.add_sculpt_clips(Some(&object), &clips).map(drop)
                })?;
            }
            ProjectEdit::SetTexture(placement) => {
                project.edit_document(revision, |edited| edited.apply_texture(placement))?;
            }
            ProjectEdit::SetMeshMap(placement) => {
                project.edit_document(revision, |edited| edited.apply_mesh_map(placement))?;
            }
            ProjectEdit::ImportMaterialSbs(imported, allow_loss) => {
                let mut edited = project.document.clone();
                imported
                    .attach(&mut edited, allow_loss)
                    .map_err(ProjectError::InvalidEdit)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::ApplyMaterial(options) => {
                project.edit_document(revision, |edited| edited.apply_material_graph(options))?;
            }
            ProjectEdit::ImportSketchDxf(imported, allow_loss) => {
                let mut edited = project.document.clone();
                imported
                    .attach(&mut edited, allow_loss)
                    .map_err(ProjectError::InvalidEdit)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::ImportSheet(imported) => {
                project.edit_document(revision, |edited| edited.apply_sheet_import(imported))?;
            }
            ProjectEdit::CommentRevision(target, text) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "revision comments require an expected revision".into(),
                    ));
                }
                project.add_revision_comment(target, text, revision)?;
            }
            ProjectEdit::RevertRevisionLayer(target) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "selective revert requires an expected revision".into(),
                    ));
                }
                let edited = project.revert_revision_layer(&target)?;
                project.commit_document(edited, revision);
            }
            ProjectEdit::NamedVersion(edit) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Named version edits require an expected revision".into(),
                    ));
                }
                project.edit_version(edit, revision)?;
            }
            ProjectEdit::LinkAudioWindows { picture, audio } => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Linking recorder windows requires an expected revision".into(),
                    ));
                }
                let mut document = project.document.clone();
                document
                    .link_audio_windows(&picture, &audio)
                    .map_err(ProjectError::InvalidEdit)?;
                project.commit_document(document, revision);
            }
            ProjectEdit::FlattenMulticam => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "Flattening multicam requires an expected revision".into(),
                    ));
                }
                let mut document = project.document.clone();
                document
                    .flatten_multicam(cancelled)
                    .map_err(ProjectError::InvalidEdit)?;
                project.commit_document(document, revision);
            }
            ProjectEdit::JumpRevision(id) => {
                if expected_revision.is_none() {
                    return Err(ProjectError::InvalidEdit(
                        "jumping to a saved revision requires an expected revision".into(),
                    ));
                }
                project.jump_revision(id)?;
            }
            ProjectEdit::Undo => project.navigate_history(true, 1, Some(revision))?,
            ProjectEdit::Redo => project.navigate_history(false, 1, Some(revision))?,
        }
        project.revision = revision;
        project
            .document
            .validate()
            .map_err(ProjectError::InvalidDocument)?;
        let retained_history =
            (editing_version || jumping_history || flattening_multicam).then(|| {
                let past = if restoring_version || flattening_multicam {
                    project.past.len().min(HISTORY)
                } else {
                    project.past.len()
                };
                (past, project.future.len())
            });
        let encoded = project
            .encode_file(limit)
            .map_err(|error| error.in_project(&self.path))?;
        if let Some((past, future)) = retained_history
            && (project.past.len() != past || project.future.len() != future)
        {
            return Err(ProjectError::OutputTooLarge);
        }
        if adding_comment
            && !project
                .review
                .as_ref()
                .is_some_and(|review| review.comments.iter().any(|comment| comment.id == revision))
        {
            return Err(ProjectError::OutputTooLarge);
        }
        self.publish_cancellable(&encoded, true, cancelled)?;
        Ok(project.into_snapshot())
    }

    fn load(&self) -> Result<StoredProject, ProjectError> {
        let (file, metadata) = self.open_snapshot_file()?;
        let loaded = self.load_snapshot_file(&file);
        if loaded.is_ok() {
            return loaded;
        }
        // A commit between the two reads can remove a sound of the older revision.
        let (file, current) = self.open_snapshot_file()?;
        if current.modified().ok() == metadata.modified().ok() && current.len() == metadata.len() {
            return loaded;
        }
        self.load_snapshot_file(&file)
    }

    /// The folder of the sounds that are too large for the project file.
    fn sound_folder(&self) -> Result<PathBuf, ProjectError> {
        sibling(&self.path, ".liris-media")
    }

    /// Writes the project after its new sounds, so the file never names a sound
    /// that is not there. The caller holds the project lock.
    fn publish(&self, encoded: &EncodedProject, replace: bool) -> Result<(), ProjectError> {
        self.publish_cancellable(encoded, replace, &mut || false)
    }

    fn publish_cancellable(
        &self,
        encoded: &EncodedProject,
        replace: bool,
        cancelled: &mut dyn FnMut() -> bool,
    ) -> Result<(), ProjectError> {
        let folder = self.sound_folder()?;
        if let Some(sounds) = &encoded.sounds {
            ensure_edit_active(cancelled)?;
            sounds
                .save_files(&folder)
                .map_err(ProjectError::InvalidDocument)?;
        }
        check_opens(&encoded.bytes, &folder)?;
        store_tracked_limit_cancellable(
            &self.path,
            &encoded.bytes,
            replace,
            MAX_FILE_BYTES,
            cancelled,
        )?;
        match &encoded.sounds {
            Some(sounds) => sounds.remove_other_files(&folder),
            None => WavePool::default().remove_other_files(&folder),
        }
        Ok(())
    }

    fn open_snapshot_file(&self) -> Result<(File, Metadata), ProjectError> {
        project_metadata(&self.path)?;
        let mut options = File::options();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let file = options
            .open(&self.path)
            .map_err(storage("open", &self.path))?;
        let metadata = file.metadata().map_err(storage("inspect", &self.path))?;
        if !metadata.is_file() {
            return Err(ProjectError::InvalidPath("Project must be a regular file"));
        }
        Ok((file, metadata))
    }

    fn load_snapshot_file(&self, file: &File) -> Result<StoredProject, ProjectError> {
        let mut bytes = Vec::new();
        file.take(MAX_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(storage("read", &self.path))?;
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err(ProjectError::InputTooLarge);
        }
        let project: StoredProjectData =
            serde_json::from_slice(&bytes).map_err(ProjectError::InvalidProject)?;
        project.load_with_sounds(Some(&self.sound_folder()?))
    }

    pub(crate) fn lock(&self) -> Result<ProjectLock, ProjectError> {
        self.lock_with(File::lock)
    }

    pub(crate) fn try_lock(&self) -> Result<ProjectLock, ProjectError> {
        self.lock_with(|file| file.try_lock().map_err(Into::into))
    }

    fn lock_with(
        &self,
        acquire: impl Fn(&File) -> io::Result<()>,
    ) -> Result<ProjectLock, ProjectError> {
        project_metadata(&self.path)?;
        let path = sibling(&self.path, ".liris-lock")?;
        // The holder removes the lock file at the end. A writer that waited for it then holds a
        // file without a name and tries again with the file that has the name now.
        for _ in 0..MAX_LOCK_ATTEMPTS {
            lock_metadata(&path)?;
            let file = File::options()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&path)
                .map_err(storage("open lock", &path))?;
            // Never lock an entry that is not the regular file at this path.
            if !is_lock_path(&file, &path)? {
                continue;
            }
            acquire(&file).map_err(storage("lock", &path))?;
            if is_lock_path(&file, &path)? {
                return Ok(ProjectLock { file, path });
            }
        }
        Err(ProjectError::InvalidPath(
            "Project lock changed while opening it",
        ))
    }
}

const MAX_LOCK_ATTEMPTS: usize = 1000;

/// The right to change a project. Its file exists only while a command holds it.
pub(crate) struct ProjectLock {
    file: File,
    path: PathBuf,
}

impl Drop for ProjectLock {
    fn drop(&mut self) {
        // Another system refuses to remove an open file, so its lock file stays.
        if cfg!(unix) && is_lock_path(&self.file, &self.path).unwrap_or(false) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Opens the bytes as the next command will. A project that does not open must
/// never reach the disk: it would take the older project and its history with it.
fn check_opens(bytes: &[u8], sounds: &Path) -> Result<(), ProjectError> {
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(ProjectError::OutputTooLarge);
    }
    serde_json::from_slice::<StoredProjectData>(bytes)
        .map_err(ProjectError::InvalidProject)
        .and_then(|project| project.load_with_sounds(Some(sounds)))
        .map(drop)
        .map_err(|error| ProjectError::Unreadable(error.to_string()))
}

fn decode_project(bytes: &[u8]) -> Result<StoredProject, ProjectError> {
    let project: StoredProjectData =
        serde_json::from_slice(bytes).map_err(ProjectError::InvalidProject)?;
    project.load()
}

pub(crate) fn read_project_document(bytes: &[u8]) -> Result<Document, ProjectError> {
    Ok(decode_project(bytes)?.document)
}

impl StoredProject {
    fn into_snapshot(self) -> Snapshot {
        Snapshot {
            revision: self.revision,
            document: self.document,
        }
    }

    fn saved_documents(&self) -> impl Iterator<Item = &Document> {
        self.past
            .iter()
            .chain(&self.future)
            .chain(self.versions.iter().map(|version| &version.document))
    }

    fn collect_assets(&self) -> Assets {
        let mut assets = self.document.assets.clone();
        for snapshot in self.saved_documents() {
            assets.merge(&snapshot.assets);
        }
        assets
    }

    fn collect_audio_assets(&self) -> WavePool {
        let mut assets = self.document.audio_assets.clone();
        for snapshot in self.saved_documents() {
            assets.merge(&snapshot.audio_assets);
        }
        assets
    }

    fn collect_mesh_assets(&self) -> MeshPool {
        let mut assets = self.document.mesh_assets.clone();
        for snapshot in self.saved_documents() {
            assets.merge(&snapshot.mesh_assets);
        }
        assets
    }

    fn collect_font_assets(&self) -> FontPool {
        let mut assets = self.document.font_assets.clone();
        for snapshot in self.saved_documents() {
            assets.merge(&snapshot.font_assets);
        }
        assets
    }

    fn collect_raw_assets(&self) -> crate::raster::RawPool {
        let mut assets = self.document.raw_assets.clone();
        for snapshot in self.saved_documents() {
            assets.merge(&snapshot.raw_assets);
        }
        assets
    }

    fn collect_smart_assets(&self) -> SmartPool {
        let mut assets = self.document.smart_assets.clone();
        for snapshot in self.saved_documents() {
            assets.merge(&snapshot.smart_assets);
        }
        assets
    }

    fn collect_pdf_assets(&self) -> crate::PdfPool {
        let mut assets = self.document.pdf_assets.clone();
        for snapshot in self.saved_documents() {
            assets.merge(&snapshot.pdf_assets);
        }
        assets
    }

    fn collect_transcripts(&self) -> Vec<&StoredTranscript> {
        std::iter::once(&self.document)
            .chain(self.saved_documents())
            .flat_map(Document::recordings)
            .filter_map(|recording| recording.transcript.as_ref())
            .map(|transcript| (transcript.record().digest.as_str(), transcript.record()))
            .collect::<BTreeMap<_, _>>()
            .into_values()
            .collect()
    }

    fn collect_brand_assets(&self) -> (Vec<BrandAsset>, usize) {
        let mut logos = BTreeMap::new();
        let mut references = 0;
        for document in std::iter::once(&self.document).chain(self.saved_documents()) {
            if let Some(brand) = document
                .episode
                .as_deref()
                .and_then(crate::episode::Episode::installed_brand)
            {
                references += brand.asset_count();
                if let Some(logo) = brand.logo() {
                    logos.entry(logo.digest().to_owned()).or_insert(logo);
                }
            }
        }
        (logos.into_values().collect(), references)
    }

    fn view<'a>(
        &'a self,
        stores: &AssetStores<'a>,
        transcripts: &'a [&'a StoredTranscript],
        brand_logos: &'a [BrandAsset],
    ) -> StoredProjectView<'a> {
        StoredProjectView {
            review: self.persisted_review(),
            handoff: self.handoff.as_deref(),
            sync: self.sync.as_ref(),
            format: self.format,
            revision: self.revision,
            document: self.document.project_view(),
            versions: self
                .versions
                .iter()
                .map(|version| SavedVersionView {
                    info: &version.info,
                    document: version.document.project_view(),
                })
                .collect(),
            past: self.past.iter().map(Document::project_view).collect(),
            future: self.future.iter().map(Document::project_view).collect(),
            assets: stores.assets,
            audio_assets: stores.audio_assets.records(false),
            mesh_assets: stores.mesh_assets,
            font_assets: stores.font_assets,
            raw_assets: stores.raw_assets,
            smart_assets: stores.smart_assets,
            pdf_assets: stores.pdf_assets,
            recording_transcripts: transcripts,
            brand_logos,
        }
    }

    fn persisted_review(&self) -> Option<&RevisionReview> {
        self.review.as_ref().filter(|review| {
            review.current != self.revision
                || !review.past.is_empty()
                || !review.future.is_empty()
                || !review.comments.is_empty()
        })
    }

    fn review_size(&self) -> Result<usize, ProjectError> {
        let Some(review) = self.persisted_review() else {
            return Ok(0);
        };
        let mut size = CountBytes::default();
        serde_json::to_writer(&mut size, review).map_err(ProjectError::InvalidProject)?;
        Ok(size.0 + b"\"review\":,".len())
    }

    /// The project in one piece, with all its sounds.
    fn encode(&mut self, limit: usize) -> Result<Vec<u8>, ProjectError> {
        self.encode_as(limit, false).map(|encoded| encoded.bytes)
    }

    /// The project for a `ProjectFile`, which can hold large sounds next to it.
    fn encode_file(&mut self, limit: usize) -> Result<EncodedProject, ProjectError> {
        self.encode_as(limit, true)
    }

    fn encode_as(
        &mut self,
        limit: usize,
        allow_files: bool,
    ) -> Result<EncodedProject, ProjectError> {
        while self.past.len() > HISTORY {
            self.past.pop_front();
            self.drop_revision(true);
        }

        let mut size = CountBytes::default();
        serde_json::to_writer(
            &mut size,
            &self.view(
                &AssetStores {
                    assets: &Assets::default(),
                    audio_assets: &WavePool::default(),
                    mesh_assets: &MeshPool::default(),
                    font_assets: &FontPool::default(),
                    raw_assets: &crate::raster::RawPool::default(),
                    smart_assets: &SmartPool::default(),
                    pdf_assets: &crate::PdfPool::default(),
                },
                &[],
                &[],
            ),
        )
        .map_err(ProjectError::InvalidProject)?;
        loop {
            let assets = self.collect_assets();
            let audio_assets = self.collect_audio_assets();
            let in_files = allow_files && audio_assets.needs_files();
            let mesh_assets = self.collect_mesh_assets();
            let font_assets = self.collect_font_assets();
            let raw_assets = self.collect_raw_assets();
            let smart_assets = self.collect_smart_assets();
            let pdf_assets = self.collect_pdf_assets();
            let transcripts = self.collect_transcripts();
            let (brand_logos, brand_references) = self.collect_brand_assets();
            let mut brand_size = CountBytes::default();
            if !brand_logos.is_empty() {
                serde_json::to_writer(&mut brand_size, &brand_logos)
                    .map_err(ProjectError::InvalidProject)?;
                brand_size.0 += b",\"brand_logos\":".len();
            }
            let mut transcript_size = CountBytes::default();
            if !transcripts.is_empty() {
                serde_json::to_writer(&mut transcript_size, &transcripts)
                    .map_err(ProjectError::InvalidProject)?;
                transcript_size.0 += b",\"recording_transcripts\":".len();
            }
            if brand_references <= 2 * BRAND_SNAPSHOT_LIMIT
                && brand_logo_limits(&brand_logos, BRAND_SNAPSHOT_LIMIT)
                && assets.within_limits()
                && font_assets.within_limits()
                && raw_assets.within_limits()
                && smart_assets.within_limits()
                && pdf_assets.within_limits()
                && transcripts.len() <= MAX_POOL_RECORDS
                && transcripts
                    .iter()
                    .map(|record| record.plain_bytes)
                    .sum::<usize>()
                    <= MAX_POOL_INFLATED
                && self.document.typography_work()
                    + self
                        .saved_documents()
                        .map(Document::typography_work)
                        .sum::<usize>()
                    <= MAX_LAYOUT_WORK
                && size.0
                    + assets.field_bytes()
                    + audio_assets.record_bytes(in_files)
                    + mesh_assets.field_bytes()
                    + font_assets.field_bytes()
                    + raw_assets.field_bytes()
                    + smart_assets.field_bytes()
                    + pdf_assets.field_bytes()
                    + transcript_size.0
                    + brand_size.0
                    <= limit
            {
                // Verify the final snapshot IDs after any history compaction, before
                // replacing a readable project with the new bytes.
                if let Some(review) = &self.review {
                    review.validate(self.revision, self.past.len(), self.future.len())?;
                }
                let stores = AssetStores {
                    assets: &assets,
                    audio_assets: &audio_assets,
                    mesh_assets: &mesh_assets,
                    font_assets: &font_assets,
                    raw_assets: &raw_assets,
                    smart_assets: &smart_assets,
                    pdf_assets: &pdf_assets,
                };
                let mut view = self.view(&stores, &transcripts, &brand_logos);
                view.audio_assets = audio_assets.records(in_files);
                let bytes = serde_json::to_vec(&view).map_err(ProjectError::InvalidProject)?;
                drop(view);
                return Ok(EncodedProject {
                    bytes,
                    sounds: in_files.then_some(audio_assets),
                });
            }

            // Compact JSON removes the entry and, when another entry remains, a comma.
            // Retain the immediate undo/redo snapshots for embedded contents.
            // Their sources can no longer be recovered after compaction.
            let has_smart_objects = self.document.has_smart_objects();
            let retains_transcripts = |snapshot: &Document| {
                [snapshot, &self.document].into_iter().any(|document| {
                    document
                        .recordings()
                        .iter()
                        .any(|source| source.transcript.is_some())
                })
            };
            let keep_past = usize::from(self.past.back().is_some_and(|snapshot| {
                has_smart_objects || snapshot.has_smart_objects() || retains_transcripts(snapshot)
            }));
            let keep_future = usize::from(self.future.back().is_some_and(|snapshot| {
                has_smart_objects || snapshot.has_smart_objects() || retains_transcripts(snapshot)
            }));
            let dropping_past = self.past.len() > keep_past;
            let stack = if dropping_past {
                &mut self.past
            } else if self.future.len() > keep_future {
                &mut self.future
            } else {
                let mut parts = vec![
                    ("pictures", assets.field_bytes()),
                    ("sounds", audio_assets.record_bytes(in_files)),
                    ("3D meshes", mesh_assets.field_bytes()),
                    ("fonts", font_assets.field_bytes()),
                    ("camera raw files", raw_assets.field_bytes()),
                    ("Smart Objects", smart_assets.field_bytes()),
                    ("PDF files", pdf_assets.field_bytes()),
                    ("transcripts", transcript_size.0),
                    ("brand logos", brand_size.0),
                    ("layers and history", size.0),
                ];
                let total = parts.iter().map(|(_, bytes)| bytes).sum::<usize>();
                // A pool can be over its own limit while the file is not.
                if total <= limit {
                    return Err(ProjectError::OutputTooLarge);
                }
                parts.retain(|(_, bytes)| *bytes > 0);
                parts.sort_by_key(|(_, bytes)| std::cmp::Reverse(*bytes));
                parts.truncate(3);
                return Err(ProjectError::ProjectTooLarge {
                    project: PathBuf::new(),
                    size: total,
                    limit,
                    parts,
                });
            };
            let removed = stack.pop_front().ok_or(ProjectError::OutputTooLarge)?;
            let mut removed_size = CountBytes::default();
            serde_json::to_writer(&mut removed_size, &removed.project_view())
                .map_err(ProjectError::InvalidProject)?;
            size.0 -= removed_size.0 + usize::from(!stack.is_empty());
            let old_review_size = self.review_size()?;
            self.drop_revision(dropping_past);
            size.0 -= old_review_size - self.review_size()?;
        }
    }
}

impl Serialize for StoredProject {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (brand_logos, references) = self.collect_brand_assets();
        if references > 2 * BRAND_SNAPSHOT_LIMIT
            || !brand_logo_limits(&brand_logos, BRAND_SNAPSHOT_LIMIT)
        {
            return Err(serde::ser::Error::custom(
                "Brand assets exceed the project history limits",
            ));
        }
        self.view(
            &AssetStores {
                assets: &self.collect_assets(),
                audio_assets: &self.collect_audio_assets(),
                mesh_assets: &self.collect_mesh_assets(),
                font_assets: &self.collect_font_assets(),
                raw_assets: &self.collect_raw_assets(),
                smart_assets: &self.collect_smart_assets(),
                pdf_assets: &self.collect_pdf_assets(),
            },
            &self.collect_transcripts(),
            &brand_logos,
        )
        .serialize(serializer)
    }
}

#[derive(Default)]
struct CountBytes(usize);

impl Write for CountBytes {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 += bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn storage<'a>(
    action: &'static str,
    path: &'a Path,
) -> impl FnOnce(io::Error) -> ProjectError + 'a {
    move |source| ProjectError::Storage {
        action,
        path: path.to_owned(),
        source,
    }
}

fn project_metadata(path: &Path) -> Result<Option<Metadata>, ProjectError> {
    let metadata = optional_metadata(path)?;
    if let Some(entry) = &metadata {
        if entry.is_symlink() {
            return Err(ProjectError::InvalidPath(
                "Open the project directly instead of through a symbolic link",
            ));
        }
        if !entry.is_file() {
            return Err(ProjectError::InvalidPath("Project must be a regular file"));
        }
    }
    Ok(metadata)
}

fn lock_metadata(path: &Path) -> Result<Option<Metadata>, ProjectError> {
    let metadata = optional_metadata(path)?;
    if metadata.as_ref().is_some_and(|entry| !entry.is_file()) {
        return Err(ProjectError::InvalidPath(
            "Project lock must be a regular file",
        ));
    }
    Ok(metadata)
}

fn is_lock_path(file: &File, path: &Path) -> Result<bool, ProjectError> {
    let opened = file.metadata().map_err(storage("inspect lock", path))?;
    let Some(current) = lock_metadata(path)? else {
        return Ok(false);
    };
    Ok(opened.is_file() && same_file(&opened, &current))
}

/// Whether an export must stop, because it would replace something.
fn export_exists(path: &Path) -> Result<bool, ProjectError> {
    crate::export_file::is_taken(path).map_err(storage("inspect", path))
}

fn optional_metadata(path: &Path) -> Result<Option<Metadata>, ProjectError> {
    match path.symlink_metadata() {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(storage("inspect", path)(error)),
    }
}

#[cfg(unix)]
fn same_file(a: &Metadata, b: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    (a.dev(), a.ino()) == (b.dev(), b.ino())
}

#[cfg(not(unix))]
fn same_file(_: &Metadata, _: &Metadata) -> bool {
    true
}

fn sibling(path: &Path, suffix: &str) -> Result<PathBuf, ProjectError> {
    let mut name = path
        .file_name()
        .ok_or(ProjectError::InvalidPath("Expected a file path"))?
        .to_os_string();
    name.push(suffix);
    Ok(path.with_file_name(name))
}

pub(crate) fn store(path: &Path, bytes: &[u8], replace: bool) -> Result<(), ProjectError> {
    store_tracked(path, bytes, replace).map(|_| ())
}

/// Writes one sound of a project under the name of its digest.
pub(crate) fn store_sound(path: &Path, bytes: &[u8]) -> Result<(), ProjectError> {
    store_tracked_limit(path, bytes, true, u64::MAX).map(|_| ())
}

fn prepare_selection_paste(
    mut project: StoredProject,
    expected: u64,
    bytes: &[u8],
    offset: [f64; 2],
) -> Result<(crate::PastedSelection, EncodedProject), ProjectError> {
    if project.revision != expected {
        return Err(ProjectError::Conflict {
            current_revision: project.revision,
        });
    }
    let next = expected
        .checked_add(1)
        .ok_or(ProjectError::RevisionOverflow)?;
    let (document, plan) = project
        .document
        .clone()
        .with_pasted_selection(bytes, offset, expected, next)
        .map_err(ProjectError::InvalidEdit)?;
    let keep_past = (project.past.len() + 1).min(HISTORY);
    project.commit_document(document, next);
    project.revision = next;
    let encoded = project.encode_file(MAX_FILE_BYTES as usize)?;
    if project.past.len() != keep_past {
        return Err(ProjectError::OutputTooLarge);
    }
    Ok((plan, encoded))
}

fn store_sprite_pair(
    png: &Path,
    image: &[u8],
    json: &Path,
    metadata: &[u8],
) -> Result<(), ProjectError> {
    let first = store_tracked(png, image, false)?;
    let second = match store_tracked(json, metadata, false) {
        Ok(identity) => identity,
        Err(error) => {
            remove_tracked_output(png, &first);
            return Err(error);
        }
    };
    if !output_matches(png, &first) || !output_matches(json, &second) {
        remove_tracked_output(png, &first);
        remove_tracked_output(json, &second);
        return Err(ProjectError::InvalidPath(
            "Sprite sheet outputs changed during export",
        ));
    }
    Ok(())
}

fn remove_tracked_output(path: &Path, identity: &Metadata) {
    if output_matches(path, identity) {
        let _ = fs::remove_file(path);
    }
}

fn output_matches(path: &Path, identity: &Metadata) -> bool {
    path.symlink_metadata().is_ok_and(|metadata| {
        metadata.is_file()
            && same_sequence_entry(identity, &metadata)
            && metadata.len() == identity.len()
            && metadata.modified().ok() == identity.modified().ok()
    })
}

fn store_tracked(path: &Path, bytes: &[u8], replace: bool) -> Result<Metadata, ProjectError> {
    store_tracked_limit(path, bytes, replace, MAX_FILE_BYTES)
}

fn store_tracked_limit(
    path: &Path,
    bytes: &[u8],
    replace: bool,
    limit: u64,
) -> Result<Metadata, ProjectError> {
    store_tracked_limit_cancellable(path, bytes, replace, limit, &mut || false)
}

fn ensure_edit_active(cancelled: &mut dyn FnMut() -> bool) -> Result<(), ProjectError> {
    if cancelled() {
        return Err(ProjectError::InvalidEdit(
            "The edit was cancelled before publication".into(),
        ));
    }
    Ok(())
}

fn store_tracked_limit_cancellable(
    path: &Path,
    bytes: &[u8],
    replace: bool,
    limit: u64,
    cancelled: &mut dyn FnMut() -> bool,
) -> Result<Metadata, ProjectError> {
    ensure_edit_active(cancelled)?;
    static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);

    if bytes.len() as u64 > limit {
        return Err(if limit == MAX_FILE_BYTES {
            ProjectError::OutputTooLarge
        } else {
            ProjectError::InvalidDocument(format!("Output exceeds {} MiB", limit / (1024 * 1024)))
        });
    }
    let temp = sibling(
        path,
        &format!(
            ".{}.{}.tmp",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed),
        ),
    )?;
    let mut file = File::create_new(&temp).map_err(storage("create temporary file", &temp))?;
    let write_error = |error| storage("write", path)(error);
    let status = (|| -> Result<Metadata, ProjectError> {
        file.write_all(bytes).map_err(&write_error)?;
        file.sync_all().map_err(&write_error)?;
        let metadata = file.metadata().map_err(&write_error)?;
        drop(file);
        ensure_edit_active(cancelled)?;
        if replace {
            fs::rename(&temp, path).map_err(&write_error)?;
        } else {
            crate::export_file::publish(&temp, path).map_err(|error| {
                if error.kind() == io::ErrorKind::AlreadyExists {
                    ProjectError::AlreadyExists(path.to_owned())
                } else {
                    write_error(error)
                }
            })?;
        }
        Ok(metadata)
    })();
    if !replace || status.is_err() {
        let _ = fs::remove_file(temp);
    }
    status
}

struct SequenceDirectory<'a> {
    path: &'a Path,
    identity: Metadata,
    files: Vec<(PathBuf, Metadata)>,
    completed: bool,
}

impl<'a> SequenceDirectory<'a> {
    fn create(path: &'a Path) -> Result<Self, ProjectError> {
        let builder = fs::DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        builder.create(path).map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                ProjectError::AlreadyExists(path.to_owned())
            } else {
                storage("create sequence directory", path)(error)
            }
        })?;
        let identity = path
            .symlink_metadata()
            .map_err(storage("inspect sequence directory", path))?;
        if !identity.is_dir() {
            return Err(ProjectError::InvalidPath(
                "Sequence directory changed during creation",
            ));
        }
        Ok(Self {
            path,
            identity,
            files: Vec::new(),
            completed: false,
        })
    }

    fn is_current(&self) -> bool {
        self.path.symlink_metadata().is_ok_and(|metadata| {
            metadata.is_dir() && same_sequence_entry(&self.identity, &metadata)
        })
    }

    fn write_frame(&mut self, frame: u32, bytes: &[u8]) -> Result<(), ProjectError> {
        self.write_output(&format!("frame_{:05}.png", frame + 1), bytes)
    }

    fn write_output(&mut self, name: &str, bytes: &[u8]) -> Result<(), ProjectError> {
        self.write_output_limit(name, bytes, MAX_FILE_BYTES)
    }

    fn write_output_limit(
        &mut self,
        name: &str,
        bytes: &[u8],
        limit: u64,
    ) -> Result<(), ProjectError> {
        if !self.is_current() {
            return Err(ProjectError::InvalidPath(
                "Sequence directory changed during export",
            ));
        }
        let path = self.path.join(name);
        let identity = store_tracked_limit(&path, bytes, false, limit)?;
        self.files.push((path, identity));
        Ok(())
    }
}

impl Drop for SequenceDirectory<'_> {
    fn drop(&mut self) {
        if self.completed {
            return;
        }
        for (path, identity) in &self.files {
            if !self.is_current() {
                return;
            }
            if path.symlink_metadata().is_ok_and(|metadata| {
                metadata.is_file()
                    && same_sequence_entry(identity, &metadata)
                    && metadata.len() == identity.len()
                    && metadata.modified().ok() == identity.modified().ok()
            }) {
                let _ = fs::remove_file(path);
            }
        }
        if self.is_current() {
            let _ = fs::remove_dir(self.path);
        }
    }
}

fn same_sequence_entry(first: &Metadata, second: &Metadata) -> bool {
    let created = first.created().ok().zip(second.created().ok());
    #[cfg(not(unix))]
    if created.is_none() {
        return false;
    }
    same_file(first, second) && created.is_none_or(|(first, second)| first == second)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn material_duplication_refuses_unguarded_or_combined_project_edits() {
        let space = TestDirectory::new();
        let path = space.0.join("material-duplicate.json");
        let file = ProjectFile::new(&path);
        let mut document = Document::new(64, 48).unwrap();
        document
            .edit(&[json!({
                "op":"edit_material","edit":{"action":"new","name":"Glaze","preset":"sbs"}
            })])
            .unwrap();
        file.create(document).unwrap();
        let original = fs::read(&path).unwrap();
        let duplicate = json!({
            "op":"edit_material","edit":{"action":"duplicate","edit":{"nodes":["gradient"]}}
        });
        let ordinary = json!({"op":"edit_material","edit":{"action":"set_graph","seed":17}});
        for (expected, changes) in [
            (None, vec![duplicate.clone()]),
            (Some(0), vec![ordinary, duplicate.clone()]),
        ] {
            let error = file.update(expected, batch(changes)).unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("expected revision and its own edit")
            );
            assert_eq!(fs::read(&path).unwrap(), original);
            assert_eq!(file.read().unwrap().revision, 0);
        }
        let saved = file.update(Some(0), batch(vec![duplicate])).unwrap();
        assert_eq!(saved.revision, 1);
        assert_eq!(
            saved.document.material_graph_state().unwrap()["nodes"]
                .as_array()
                .unwrap()
                .len(),
            5
        );
    }

    #[test]
    fn retained_revision_copy_reopens_without_other_snapshots_or_pooled_artwork() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("source.json");
        let file = ProjectFile::new(&path);
        let a = raster_png();
        let b = crate::png_render::encode_png(1, 1, vec![32, 200, 16, 255]).unwrap();
        file.create(Document::new(12, 8).unwrap()).unwrap();
        file.update(
            Some(0),
            ProjectEdit::place_png(&a, "kept", 1.0, 2.0).unwrap(),
        )
        .unwrap();
        let expected = file
            .read()
            .unwrap()
            .document
            .render_png(None, 1, None)
            .unwrap();
        file.update(
            Some(1),
            batch(vec![json!({"op":"move","id":"kept","x":4,"y":2})]),
        )
        .unwrap();
        let tip = file
            .update(
                Some(2),
                ProjectEdit::place_png(&b, "later", 2.0, 4.0).unwrap(),
            )
            .unwrap();
        let later_asset = tip.document.inspect()["layers"][1]["raster"]["asset"]
            .as_str()
            .unwrap()
            .to_owned();
        file.update(
            Some(3),
            ProjectEdit::NamedVersion(ProjectVersionEdit::Create {
                id: "later-version".into(),
                name: "Private later state".into(),
            }),
        )
        .unwrap();
        file.update(
            Some(4),
            ProjectEdit::CommentRevision(
                RevisionLayer {
                    from: 1,
                    to: 2,
                    layer: "kept".into(),
                },
                "Private review note".into(),
            ),
        )
        .unwrap();
        file.update(Some(5), ProjectEdit::Undo).unwrap();

        let guard = file
            .edit_handoff(6, Some("Private handoff".into()))
            .unwrap()
            .revision;
        let original = fs::read(&path).unwrap();
        let output = workspace.0.join("copy.json");
        let copy = file.copy_revision(1, guard).unwrap();
        assert_eq!(
            file.write_revision_copy(1, guard, &output).unwrap(),
            copy.len()
        );
        assert_eq!(fs::read(&output).unwrap(), copy);
        let record: Value = serde_json::from_slice(&copy).unwrap();
        assert_eq!(record["revision"], 0);
        assert_eq!(record["assets"].as_array().unwrap().len(), 1);
        for field in ["review", "sync", "handoff", "versions"] {
            assert!(record.get(field).is_none(), "{field} in standalone copy");
        }
        assert_eq!(record["past"], json!([]));
        assert_eq!(record["future"], json!([]));
        let copied = ProjectFile::new(&output);
        let document = copied.read().unwrap().document;
        assert_eq!(document.layers[0].id, "kept");
        assert_eq!(document.layers[0].x, 1.0);
        assert!(document.asset_png(&later_asset).is_none());
        assert_eq!(document.render_png(None, 1, None).unwrap(), expected);
        assert!(matches!(
            copied.update(Some(0), ProjectEdit::Undo),
            Err(ProjectError::NothingToUndo)
        ));
        assert!(matches!(
            copied.update(Some(0), ProjectEdit::Redo),
            Err(ProjectError::NothingToRedo)
        ));
        copied
            .update(
                Some(0),
                batch(vec![json!({"op":"move","id":"kept","x":5,"y":2})]),
            )
            .unwrap();
        let edited = fs::read(&output).unwrap();
        assert!(matches!(
            file.write_revision_copy(1, guard, &output),
            Err(ProjectError::AlreadyExists(_))
        ));
        assert_eq!(fs::read(&output).unwrap(), edited);
        assert!(matches!(
            file.copy_revision(1, 5),
            Err(ProjectError::Conflict {
                current_revision: 7
            })
        ));
        let current = file.copy_revision(2, guard).unwrap();
        assert_eq!(
            read_project_document(&current)
                .unwrap()
                .render_png(None, 1, None)
                .unwrap(),
            file.read()
                .unwrap()
                .document
                .render_png(None, 1, None)
                .unwrap()
        );
        let redo = file.copy_revision(3, guard).unwrap();
        assert_eq!(
            read_project_document(&redo)
                .unwrap()
                .render_png(None, 1, None)
                .unwrap(),
            tip.document.render_png(None, 1, None).unwrap()
        );
        assert_eq!(fs::read(&path).unwrap(), original);

        file.update(
            Some(guard),
            batch(vec![json!({"op":"move","id":"kept","x":6,"y":2})]),
        )
        .unwrap();
        assert_eq!(file.named_versions(None).unwrap().versions.len(), 1);
        assert!(
            file.copy_revision(3, guard + 1)
                .unwrap_err()
                .to_string()
                .contains("unavailable")
        );
        file.update(
            Some(guard + 1),
            ProjectEdit::NamedVersion(ProjectVersionEdit::Delete {
                id: "later-version".into(),
                confirm: true,
            }),
        )
        .unwrap();
        assert!(
            file.copy_revision(3, guard + 2)
                .unwrap_err()
                .to_string()
                .contains("unavailable")
        );
    }

    #[test]
    fn revision_jump_preserves_history_metadata_and_refuses_pruning() {
        let space = TestDirectory::new();
        let path = space.0.join("jump.json");
        let file = ProjectFile::new(&path);
        file.create(Document::new(64, 48).unwrap()).unwrap();
        file.update(
            Some(0),
            batch(vec![json!({
                "op":"create","kind":"rectangle","id":"label","x":3,"y":5,"width":16,"height":12
            })]),
        )
        .unwrap();
        file.update(
            Some(1),
            batch(vec![json!({
                "op":"move","id":"label","x":19,"y":5
            })]),
        )
        .unwrap();
        file.update(
            Some(2),
            ProjectEdit::CommentRevision(
                RevisionLayer {
                    from: 1,
                    to: 2,
                    layer: "label".into(),
                },
                "Keep this edit for comparison".into(),
            ),
        )
        .unwrap();
        file.update(
            Some(3),
            ProjectEdit::NamedVersion(ProjectVersionEdit::Create {
                id: "tip".into(),
                name: "Prepared tip".into(),
            }),
        )
        .unwrap();

        let original = fs::read(&path).unwrap();
        let plan = file.preview_revision_jump(0, Some(4)).unwrap();
        assert_eq!(
            (plan.from, plan.to, plan.direction, plan.steps),
            (2, 0, "undo", 2)
        );
        assert_eq!(
            (plan.layers[0].id.as_str(), plan.layers[0].change),
            ("label", "removed")
        );
        assert_eq!(fs::read(&path).unwrap(), original);
        assert!(file.preview_revision_jump(2, Some(4)).is_err());
        assert!(file.preview_revision_jump(4, Some(4)).is_err());
        assert!(file.update(None, ProjectEdit::JumpRevision(0)).is_err());
        assert!(matches!(
            file.update(Some(3), ProjectEdit::JumpRevision(0)),
            Err(ProjectError::Conflict {
                current_revision: 4
            })
        ));
        assert!(matches!(
            file.update_with_limit(Some(4), ProjectEdit::JumpRevision(0), original.len() - 100),
            Err(ProjectError::ProjectTooLarge { .. })
        ));
        assert_eq!(fs::read(&path).unwrap(), original);

        let first = file.update(Some(4), ProjectEdit::JumpRevision(0)).unwrap();
        assert_eq!(first.revision, 5);
        assert!(first.document.layers.is_empty());
        let plan = file.preview_revision_jump(2, Some(5)).unwrap();
        assert_eq!(
            (plan.from, plan.to, plan.direction, plan.steps),
            (0, 2, "redo", 2)
        );
        assert_eq!(
            file.compare_revisions(1, 2, Some(5))
                .unwrap()
                .comments
                .len(),
            1
        );
        assert_eq!(file.named_versions(Some(5)).unwrap().versions[0].id, "tip");

        file.update(Some(5), ProjectEdit::Redo).unwrap();
        assert_eq!(file.revision_history(Some(6)).unwrap().current, 1);
        let restored = file.update(Some(6), ProjectEdit::JumpRevision(2)).unwrap();
        assert_eq!(restored.document.inspect()["layers"][0]["x"], 19.0);
        let history = file.revision_history(Some(7)).unwrap();
        assert_eq!(
            history
                .entries
                .iter()
                .map(|entry| entry.id)
                .collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
    }

    #[test]
    fn revision_jump_traverses_legacy_slots_without_claiming_new_ids() {
        let space = TestDirectory::new();
        let path = space.0.join("legacy.json");
        let file = ProjectFile::new(&path);
        file.create(Document::new(64, 48).unwrap()).unwrap();
        file.update(
            Some(0),
            batch(vec![json!({
                "op":"create","kind":"rectangle","id":"label","x":3,"y":5,"width":16,"height":12
            })]),
        )
        .unwrap();
        file.update(
            Some(1),
            batch(vec![json!({
                "op":"move","id":"label","x":19,"y":5
            })]),
        )
        .unwrap();
        let mut legacy = file.load().unwrap();
        legacy.review.as_mut().unwrap().past[1] = None;
        fs::write(&path, legacy.encode(MAX_FILE_BYTES as usize).unwrap()).unwrap();

        assert!(file.preview_revision_jump(1, Some(2)).is_err());
        let plan = file.preview_revision_jump(0, Some(2)).unwrap();
        assert_eq!((plan.steps, plan.unidentified_steps), (2, 1));
        file.update(Some(2), ProjectEdit::JumpRevision(0)).unwrap();
        assert_eq!(
            file.load().unwrap().review.unwrap().future,
            VecDeque::from([Some(2), None])
        );
        file.update(Some(3), ProjectEdit::JumpRevision(2)).unwrap();
        assert_eq!(
            file.load().unwrap().review.unwrap().past,
            VecDeque::from([Some(0), None])
        );
        file.update(Some(4), ProjectEdit::Undo).unwrap();
        assert_eq!(file.revision_history(Some(5)).unwrap().current, 5);
    }

    #[test]
    fn delimited_snapshot_export_is_sheet_specific_and_does_not_clobber() {
        let workspace = TestDirectory::new();
        let file = ProjectFile::new(workspace.0.join("table.json"));
        let original = file
            .create(Document::from_delimited(b"2,4\n", Delimiter::Csv, "Source").unwrap())
            .unwrap();
        let changed = file.update(Some(0), batch(vec![
            json!({"op":"add_sheet","id":"result","name":"Result"}),
            json!({"op":"set_range","sheet":"result","start":"A1","values":[["=SEQUENCE(1,2,10,2)"]]}),
        ])).unwrap();
        let output = workspace.0.join("result.tsv");
        assert_eq!(
            changed
                .write_delimited(&output, Delimiter::Tsv, Some("result"))
                .unwrap(),
            7
        );
        assert_eq!(fs::read(&output).unwrap(), b"10\t12\r\n");
        assert!(matches!(
            original.write_delimited(&output, Delimiter::Csv, None),
            Err(ProjectError::AlreadyExists(_))
        ));
        assert_eq!(fs::read(&output).unwrap(), b"10\t12\r\n");
        let missing = workspace.0.join("missing.csv");
        assert!(
            changed
                .write_delimited(&missing, Delimiter::Csv, Some("missing"))
                .is_err()
        );
        assert!(!missing.exists());
        assert_eq!(file.read().unwrap().revision, 1);
    }
    use serde_json::json;

    #[test]
    fn encoding_rejects_misaligned_history_before_replacing_a_readable_project() {
        let dir = TestDirectory::new();
        let file = ProjectFile::new(dir.0.join("snapshot.json"));
        file.create(Document::new(48, 32).unwrap()).unwrap();
        let mut saved = file.load().unwrap();
        saved.review_mut().past.push_back(None);
        assert!(matches!(
            saved.encode(1_000_000),
            Err(ProjectError::InvalidDocument(_))
        ));
        assert_eq!(file.read().unwrap().revision, 0);
    }

    pub(crate) struct TestDirectory(pub(crate) PathBuf);

    impl TestDirectory {
        pub(crate) fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            loop {
                let id = NEXT.fetch_add(1, Ordering::Relaxed);
                let path = std::env::temp_dir()
                    .join(format!("liris-project-{}-{id}", std::process::id(),));
                match fs::create_dir(&path) {
                    Ok(()) => return Self(path),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(error) => panic!("create {}: {error}", path.display()),
                }
            }
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn batch(edits: Vec<Value>) -> ProjectEdit {
        ProjectEdit::Batch(EditBatch::try_from(edits).unwrap())
    }

    #[test]
    fn color_mode_versions_reopen_and_undo_without_rewriting_base() {
        let workspace = TestDirectory::new();
        let file = ProjectFile::new(workspace.0.join("color-modes.json"));
        let mut doc = Document::new(80, 60).unwrap();
        doc.edit(&[
            json!({"op":"create","id":"a","kind":"rectangle","x":2,"y":9,"width":4,"height":6}),
            json!({"op":"add_color","id":"accent","value":"#f80"}),
            json!({"op":"bind_color","id":"a","field":"fill","token":"accent"}),
            json!({"op":"add_color_mode","id":"dark"}),
            json!({"op":"set_color","mode":"dark","id":"accent","value":"#167"}),
        ])
        .unwrap();
        file.create(doc).unwrap();
        file.update(
            Some(0),
            batch(vec![json!({"op":"use_color_mode","id":"dark"})]),
        )
        .unwrap();
        let active = file.read().unwrap().document.inspect();
        assert_eq!(active["layers"][0]["fill"], "#167");
        assert_eq!(active["color_tokens"][0]["value"], "#f80");
        let restored = file
            .update(Some(1), ProjectEdit::Undo)
            .unwrap()
            .document
            .inspect();
        assert!(restored.get("active_color_mode").is_none());
        assert_eq!(restored["layers"][0]["fill"], "#f80");
        let redone = file
            .update(Some(2), ProjectEdit::Redo)
            .unwrap()
            .document
            .inspect();
        assert_eq!(redone, active);
    }

    #[test]
    fn removed_prototype_board_restores_routes_on_undo_after_reopening() {
        let workspace = TestDirectory::new();
        let file = ProjectFile::new(workspace.0.join("prototype.json"));
        let mut doc = Document::new(80, 60).unwrap();
        doc.edit(&[
            json!({"op":"create","id":"a","kind":"rectangle","x":2,"y":9,"width":4,"height":6}),
            json!({"op":"add_board","id":"detail","name":"Detail","x":0,"y":0,"width":80,"height":60}),
            json!({"op":"set_interaction","board":"main","id":"a","trigger":"click","action":"navigate","target":"detail"}),
        ]).unwrap();
        file.create(doc).unwrap();
        file.update(
            Some(0),
            batch(vec![json!({"op":"remove_board","id":"detail"})]),
        )
        .unwrap();
        assert!(
            file.read()
                .unwrap()
                .document
                .inspect()
                .get("interactions")
                .is_none()
        );
        let restored = file.update(Some(1), ProjectEdit::Undo).unwrap();
        assert_eq!(
            restored
                .document
                .preview_prototype(None, &["a".into()])
                .unwrap()["board"],
            "detail"
        );
        let removed = file.update(Some(2), ProjectEdit::Redo).unwrap();
        assert!(removed.document.inspect().get("interactions").is_none());
    }

    #[test]
    fn nested_frames_reopen_in_undo_and_redo_history() {
        let workspace = TestDirectory::new();
        let file = ProjectFile::new(workspace.0.join("canvas-frame.json"));
        let mut doc = Document::new(80, 60).unwrap();
        doc.edit(&[
            json!({"op":"create","id":"a","kind":"rectangle","x":2,"y":9,"width":4,"height":6}),
            json!({"op":"create","id":"b","kind":"rectangle","x":12,"y":19,"width":8,"height":4}),
            json!({"op":"create","id":"c","kind":"rectangle","x":2,"y":9,"width":5,"height":5}),
            json!({"op":"group","id":"child","members":["a","b"]}),
            json!({"op":"group","id":"outer","members":["child","c"]}),
        ])
        .unwrap();
        let base = file.create(doc).unwrap();
        let placed=file.update(Some(0),batch(vec![
            json!({"op":"set_frame","id":"child","x":4,"y":6,"width":20,"height":20,"hug_width":true,"gap":2}),
            json!({"op":"set_frame","id":"outer","x":4,"y":6,"width":20,"height":20,"direction":"column","hug_height":true}),
            json!({"op":"set_frame_item","id":"a","fill_width":true,"min_width":2}),
        ])).unwrap();
        assert_eq!(placed.document.bounds("child").unwrap().width, 14.0);
        let cleared = file
            .update(
                Some(1),
                batch(vec![
                    json!({"op":"clear_frame","id":"child"}),
                    json!({"op":"ungroup","id":"child"}),
                ]),
            )
            .unwrap();
        assert_eq!(
            file.read().unwrap().document.inspect(),
            cleared.document.inspect()
        );
        let undo = file.update(Some(2), ProjectEdit::Undo).unwrap();
        assert_eq!(undo.document.inspect(), placed.document.inspect());
        let undo = file.update(Some(3), ProjectEdit::Undo).unwrap();
        assert_eq!(undo.document.inspect(), base.document.inspect());
        let redo = file.update(Some(4), ProjectEdit::Redo).unwrap();
        assert_eq!(redo.document.inspect(), placed.document.inspect());
        let redo = file.update(Some(5), ProjectEdit::Redo).unwrap();
        assert_eq!(redo.document.inspect(), cleared.document.inspect());
    }

    #[test]
    fn sheet_formatting_is_undoable_without_touching_values() {
        let workspace = TestDirectory::new();
        let file = ProjectFile::new(workspace.0.join("format-grid.json"));
        let mut doc = Document::new_docs().unwrap();
        doc.edit(&[
            json!({"op":"add_sheet","id":"grid"}),
            json!({"op":"set_cell","sheet":"grid","cell":"A1","input":"3.14159"}),
        ])
        .unwrap();
        let before = file.create(doc).unwrap();
        let after=file.update(Some(0),batch(vec![
            json!({"op":"format_range","sheet":"grid","range":"A1:B2","number_format":"percent","decimals":1,"bold":true}),
        ])).unwrap();
        assert_eq!(
            after.document.sheet_range("grid", "A1").unwrap()["rows"][0][0]["display"],
            "314.2%"
        );
        assert_eq!(
            file.read().unwrap().document.inspect(),
            after.document.inspect()
        );
        let undo = file.update(Some(1), ProjectEdit::Undo).unwrap();
        assert_eq!(undo.document.inspect(), before.document.inspect());
        let redo = file.update(Some(2), ProjectEdit::Redo).unwrap();
        assert_eq!(redo.document.inspect(), after.document.inspect());
    }

    #[test]
    fn sculpt_texture_brush_undo_restores_just_the_prior_tile() {
        let workspace = TestDirectory::new();
        let file = ProjectFile::new(workspace.0.join("painted-texture.json"));
        file.create(Document::from_obj(crate::sculpt::texture::tests::CROSS).unwrap())
            .unwrap();
        let blank = file
            .update(
                Some(0),
                batch(vec![
                    json!({"op":"create_texture","material":"A","tile":1001,"width":7,"height":3}),
                    json!({"op":"create_texture","material":"A","tile":1002,"width":7,"height":3}),
                ]),
            )
            .unwrap();
        let painted = file.update(Some(1),batch(vec![
            json!({"op":"paint_texture","material":"A","tile":1002,"size":1,"points":[[6.5,0.5]],"color":"#773366"}),
        ])).unwrap();
        assert_ne!(
            painted.document.texture_png("A", 1002).unwrap(),
            blank.document.texture_png("A", 1002).unwrap()
        );
        assert_eq!(
            painted.document.texture_png("A", 1001).unwrap(),
            blank.document.texture_png("A", 1001).unwrap()
        );
        assert_eq!(
            file.read().unwrap().document.inspect(),
            painted.document.inspect()
        );
        let undone = file.update(Some(2), ProjectEdit::Undo).unwrap();
        assert_eq!(undone.document.inspect(), blank.document.inspect());
        let redone = file.update(Some(3), ProjectEdit::Redo).unwrap();
        assert_eq!(redone.document.inspect(), painted.document.inspect());
    }

    #[test]
    fn attaches_delimited_sheet_as_one_persisted_revision_and_recalculates_dependents() {
        let workspace = TestDirectory::new();
        let project = ProjectFile::new(workspace.0.join("attach.json"));
        let mut document = Document::new(128, 96).unwrap();
        document.edit(&[
            serde_json::json!({"op":"create","id":"swatch","kind":"rectangle","x":4,"y":3,"width":23,"height":19}),
            serde_json::json!({"op":"add_paragraph","id":"heading","text":"Keep this"}),
            serde_json::json!({"op":"add_sheet","id":"calc"}),
            serde_json::json!({"op":"set_cell","sheet":"calc","cell":"A1","input":"=SUM(Incoming!B2:B3)"}),
        ]).unwrap();
        let original = project.create(document).unwrap();
        let edit = || {
            ProjectEdit::import_sheet(
                b"Name;Value\r\nAda;3\r\nKai;5\r\n",
                Delimiter::Csv,
                "incoming",
                Some("Incoming"),
                false,
            )
            .unwrap()
        };
        assert!(matches!(
            project.update(Some(1), edit()),
            Err(ProjectError::Conflict {
                current_revision: 0
            })
        ));
        let attached = project.update(Some(0), edit()).unwrap();
        assert_eq!(attached.revision, 1);
        let view = attached.document.inspect();
        assert_eq!(
            view["docs"]["sheets"][0]["cells"]["A1"]["value"].as_f64(),
            Some(8.0)
        );
        assert_eq!(view["docs"]["sheets"][1]["csv_separator"], "semicolon");
        assert_eq!(
            attached.document.svg().unwrap(),
            original.document.svg().unwrap()
        );
        assert_eq!(
            attached.document.export_txt().unwrap(),
            original.document.export_txt().unwrap()
        );
        assert_eq!(project.read().unwrap().document.inspect(), view);
        let undone = project.update(Some(1), ProjectEdit::Undo).unwrap();
        assert_eq!(undone.document.inspect(), original.document.inspect());
        let redone = project.update(Some(2), ProjectEdit::Redo).unwrap();
        assert_eq!(redone.document.inspect(), view);
        assert_eq!(redone.revision, 3);
    }

    #[test]
    fn attached_delimited_text_retains_original_literals() {
        let workspace = TestDirectory::new();
        let project = ProjectFile::new(workspace.0.join("strings.json"));
        project.create(Document::new(13, 17).unwrap()).unwrap();
        let bytes =
            "009\t5.00\tTRUE\t=C2*D2\t'word\t plain \t\t\"two\nlines\"\t東京\r\n".as_bytes();
        let attached = project
            .update(
                Some(0),
                ProjectEdit::import_sheet(bytes, Delimiter::Tsv, "recipients", None, true).unwrap(),
            )
            .unwrap();
        let state = attached.document.inspect();
        let sheet = &state["docs"]["sheets"][0];
        assert_eq!(sheet["name"], "recipients");
        assert_eq!(sheet["csv_separator"], "comma");
        for (address, text) in [
            ("A1", "009"),
            ("B1", "5.00"),
            ("C1", "TRUE"),
            ("D1", "=C2*D2"),
            ("E1", "'word"),
            ("F1", " plain "),
            ("H1", "two\nlines"),
            ("I1", "東京"),
        ] {
            assert_eq!(sheet["cells"][address]["value"], text);
        }
        assert_eq!(sheet["cells"]["F1"]["input"], " plain ");
        assert!(sheet["cells"].get("G1").is_none());
        assert_eq!(
            project
                .read()
                .unwrap()
                .document
                .export_delimited(Delimiter::Tsv, Some("recipients"))
                .unwrap(),
            bytes
        );
    }

    #[test]
    fn attach_rejects_duplicates_and_combined_budgets_without_a_new_revision() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("bounded.json");
        let project = ProjectFile::new(&path);
        let mut document = Document::new_docs().unwrap();
        document.edit(&[
            serde_json::json!({"op":"add_sheet","id":"base","name":"Contacts"}),
            serde_json::json!({"op":"set_cell","sheet":"base","cell":"A1","input":"=SEQUENCE(16384,1)"}),
        ]).unwrap();
        project.create(document).unwrap();
        let saved = fs::read(&path).unwrap();
        for (id, name, expected) in [
            ("base", None, "duplicate sheet ID"),
            ("fresh", Some(" contacts "), "duplicate sheet name"),
            ("added", None, "limit"),
        ] {
            let edit =
                ProjectEdit::import_sheet(b"Too many", Delimiter::Csv, id, name, false).unwrap();
            let error = project.update(Some(0), edit).unwrap_err();
            assert!(error.to_string().contains(expected), "{error}");
            assert_eq!(fs::read(&path).unwrap(), saved);
        }
        for (bytes, id, name) in [
            (b"x".as_slice(), "@selection", None),
            (b"x", "valid", Some(" ")),
            (b"\"unclosed", "valid", None),
        ] {
            assert!(matches!(
                ProjectEdit::import_sheet(bytes, Delimiter::Csv, id, name, false),
                Err(ProjectError::InvalidEdit(_))
            ));
        }
        assert_eq!(project.read().unwrap().revision, 0);
    }

    #[test]
    fn attached_sheet_respects_total_input_bytes_and_sheet_count() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("full-text.json");
        let project = ProjectFile::new(&path);
        let mut document = Document::new_docs().unwrap();
        let row = vec!["x".repeat(crate::GRID_MAX_INPUT_BYTES); crate::GRID_MAX_COLUMNS as usize];
        document
            .edit(&[
                serde_json::json!({"op":"add_sheet","id":"base"}),
                serde_json::json!({"op":"set_range","sheet":"base","start":"A1","values":[row]}),
            ])
            .unwrap();
        project.create(document).unwrap();
        let saved = fs::read(path).unwrap();
        let attached =
            ProjectEdit::import_sheet(b"x", Delimiter::Csv, "next", None, false).unwrap();
        assert!(
            project
                .update(Some(0), attached)
                .unwrap_err()
                .to_string()
                .contains("input limit")
        );
        assert_eq!(fs::read(&project.path).unwrap(), saved);

        let path = workspace.0.join("full-sheet-count.json");
        let project = ProjectFile::new(&path);
        let mut document = Document::new_docs().unwrap();
        let sheets = (0..crate::GRID_MAX_SHEETS)
            .map(|index| serde_json::json!({"op":"add_sheet","id":format!("sheet-{index}")}))
            .collect::<Vec<_>>();
        document.edit(&sheets).unwrap();
        project.create(document).unwrap();
        let attached = ProjectEdit::import_sheet(b"", Delimiter::Csv, "next", None, false).unwrap();
        assert!(
            project
                .update(Some(0), attached)
                .unwrap_err()
                .to_string()
                .contains("sheet limit")
        );
        assert_eq!(project.read().unwrap().revision, 0);
    }

    #[test]
    fn split_timed_raster_reopens_with_shared_assets_and_one_undo_step() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("timed-raster.json");
        let file = ProjectFile::new(&path);
        let mut doc = Document::from_png(&raster_png(), "image").unwrap();
        doc.edit(&[
            serde_json::json!({"op":"set_timeline","fps":30,"frames":24}),
            serde_json::json!({"op":"set_span","id":"image","start":2,"end":9}),
            serde_json::json!({"op":"set_key","id":"image","frame":0,"opacity":1}),
            serde_json::json!({"op":"set_key","id":"image","frame":12,"opacity":0.7}),
        ])
        .unwrap();
        let initial = file.create(doc).unwrap();
        let split = batch(vec![
            serde_json::json!({"op":"split_layer","id":"image","new_id":"later","frame":5}),
        ]);
        let result = file.update(Some(0), split).unwrap();
        assert_eq!(result.revision, 1);
        let reopened = file.read().unwrap();
        let view = reopened.document.inspect();
        assert_eq!(
            view["layers"][0]["raster"]["asset"],
            view["layers"][1]["raster"]["asset"]
        );
        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["assets"].as_array().unwrap().len(), 1);
        for frame in [0, 2, 4, 5, 8, 9] {
            let render = |doc: &Document| {
                doc.at_frame(frame)
                    .unwrap()
                    .render_png(None, 1, None)
                    .unwrap()
            };
            assert_eq!(render(&reopened.document), render(&initial.document));
        }
        let undone = file.update(Some(1), ProjectEdit::Undo).unwrap();
        assert_eq!(undone.document.inspect(), initial.document.inspect());
        let redone = file.update(Some(2), ProjectEdit::Redo).unwrap();
        assert_eq!(redone.document.inspect(), view);
    }

    #[test]
    fn placed_sequence_embeds_all_frames_and_survives_undo_redo() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("sequence.json");
        let file = ProjectFile::new(&path);
        let doc = Document::new(8, 4).unwrap();
        file.create(doc).unwrap();
        let red = crate::png_render::encode_png(1, 1, vec![255, 0, 0, 255]).unwrap();
        let green = crate::png_render::encode_png(1, 1, vec![0, 255, 0, 255]).unwrap();
        let inputs = vec![
            ("f03.png".into(), red.clone()),
            ("f01.png".into(), red),
            ("f02.png".into(), green),
        ];
        let edit = || ProjectEdit::place_sequence(&inputs, "take", 4, 1.0, 1.0).unwrap();
        assert!(matches!(
            file.update(Some(0), edit()),
            Err(ProjectError::InvalidEdit(_))
        ));
        assert_eq!(file.read().unwrap().revision, 0);
        file.update(
            Some(0),
            batch(vec![
                serde_json::json!({"op":"set_timeline","fps":12,"frames":7}),
            ]),
        )
        .unwrap();
        let placed = file.update(Some(1), edit()).unwrap();
        assert_eq!(placed.revision, 2);
        drop(inputs);
        let reopened = file.read().unwrap();
        assert_eq!(reopened.document.inspect(), placed.document.inspect());
        let value: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(value["assets"].as_array().unwrap().len(), 2);
        let sample = reopened.document.sample_frame(5).unwrap();
        let asset = sample["layers"][0]["raster"]["frame_asset"]
            .as_str()
            .unwrap();
        assert_eq!(
            sample["layers"][0]["span"],
            serde_json::json!({"start":4,"end":7})
        );
        assert!(reopened.document.asset_png(asset).is_some());
        let undo = file.update(Some(2), ProjectEdit::Undo).unwrap();
        assert!(undo.document.asset_png(asset).is_none());
        let redo = file.update(Some(3), ProjectEdit::Redo).unwrap();
        assert_eq!(redo.document.inspect(), placed.document.inspect());
        assert_eq!(redo.document.sample_frame(5).unwrap(), sample);
    }

    #[test]
    fn loading_legacy_sample_boundaries_repairs_current_undo_and_redo_without_writing() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("legacy-boundaries.json");
        let file = ProjectFile::new(&path);
        let mut doc = Document::new(16, 12).unwrap();
        let fps = 24_000.0 / 1001.0;
        doc.edit(&[json!({"op":"set_timeline","fps":fps,"frames":9})])
            .unwrap();
        file.create(doc).unwrap();
        let png = raster_png();
        let images = (0..9)
            .map(|i| (format!("take{i}.png"), png.clone()))
            .collect::<Vec<_>>();
        file.update(
            Some(0),
            ProjectEdit::place_sequence(&images, "video", 0, 0.0, 0.0).unwrap(),
        )
        .unwrap();
        let samples = 18018_u32;
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + samples * 4).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        for value in [16_u32, 0x20001, 48_000, 192_000, 0x100004] {
            wav.extend_from_slice(&value.to_le_bytes());
        }
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(samples * 4).to_le_bytes());
        wav.resize(44 + samples as usize * 4, 0);
        file.update(Some(1), ProjectEdit::place_wav(&wav, "cue", 0).unwrap())
            .unwrap();
        file.update(
            Some(2),
            batch(vec![json!({"op":"link","id":"video","clip":"cue"})]),
        )
        .unwrap();
        file.update(
            Some(3),
            batch(vec![
                json!({"op":"split_layer","id":"video","new_id":"tail","frame":1}),
            ]),
        )
        .unwrap();
        file.update(
            Some(4),
            batch(vec![
                json!({"op":"split_layer","id":"tail","new_id":"last","frame":2}),
            ]),
        )
        .unwrap();
        file.update(Some(5), ProjectEdit::Undo).unwrap();

        fn make_legacy(doc: &mut Value) {
            let Some(clips) = doc.pointer_mut("/audio/clips") else {
                return;
            };
            let mut copied = clips.clone();
            let fps = doc["timeline"]["fps"].as_f64().unwrap();
            let frame_to_old =
                |frame| crate::timeline::legacy_frame_sample(frame, 48_000, fps).floor() as u32;
            let layers = doc["layers"].as_array().unwrap();
            for clip in copied.as_array_mut().unwrap() {
                let Some(id) = clip["linked_layer"].as_str() else {
                    continue;
                };
                let layer = layers.iter().find(|layer| layer["id"] == id).unwrap();
                let start = frame_to_old(layer["span"]["start"].as_i64().unwrap());
                let end = frame_to_old(layer["span"]["end"].as_i64().unwrap());
                clip["start"] = json!(start);
                clip["offset"] = json!(start);
                clip["length"] = json!(end - start);
            }
            doc["audio"]["clips"] = copied;
        }

        let mut legacy: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        make_legacy(&mut legacy["document"]);
        for key in ["past", "future"] {
            for doc in legacy[key].as_array_mut().unwrap() {
                make_legacy(doc);
            }
        }
        legacy["document"]["audio"]["clips"][0]["locked"] = json!(true);
        assert_eq!(legacy["document"]["audio"]["clips"][0]["length"], 2001);
        let saved = serde_json::to_vec(&legacy).unwrap();
        fs::write(&path, &saved).unwrap();

        let current = file.read().unwrap().document.inspect();
        assert_eq!(current["audio"]["clips"][0]["length"], 2002);
        assert_eq!(current["audio"]["clips"][0]["locked"], true);
        assert_eq!(current["audio"]["clips"][1]["start"], 2002);
        assert_eq!(file.read().unwrap().document.inspect(), current);
        assert!(matches!(
            file.update(Some(5), ProjectEdit::Undo),
            Err(ProjectError::Conflict {
                current_revision: 6
            })
        ));
        assert_eq!(fs::read(&path).unwrap(), saved);

        let previous = file
            .update(Some(6), ProjectEdit::Undo)
            .unwrap()
            .document
            .inspect();
        assert_eq!(previous["audio"]["clips"][0]["length"], 18018);
        assert_eq!(
            file.update(Some(7), ProjectEdit::Redo)
                .unwrap()
                .document
                .inspect(),
            current
        );
        let future = file
            .update(Some(8), ProjectEdit::Redo)
            .unwrap()
            .document
            .inspect();
        assert_eq!(future["audio"]["clips"][1]["length"], 2002);
        assert_eq!(future["audio"]["clips"][2]["start"], 4004);
    }

    fn raster_png() -> Vec<u8> {
        crate::png_render::encode_png(2, 1, vec![20, 90, 220, 255, 98, 12, 180, 144]).unwrap()
    }

    #[test]
    fn ora_snapshot_export_is_atomic_and_reports_file_collision() {
        let work = TestDirectory::new();
        let file = ProjectFile::new(work.0.join("base.json"));
        let doc = Document::from_png(&raster_png(), "image").unwrap();
        let initial = file.create(doc).unwrap();
        let existing = work.0.join("existing.ora");
        fs::write(&existing, b"existing").unwrap();
        assert!(matches!(
            initial.write_ora(&existing),
            Err(ProjectError::AlreadyExists(_))
        ));
        assert_eq!(fs::read(&existing).unwrap(), b"existing");
        let output = work.0.join("base.ora");
        let count = initial.write_ora(&output).unwrap();
        let bytes = fs::read(&output).unwrap();
        assert_eq!(count, bytes.len());
        let reopened = Document::from_ora(&bytes).unwrap();
        assert_eq!(
            reopened.render_png(None, 1, None),
            initial.document.render_png(None, 1, None)
        );
    }

    #[test]
    fn sculpt_textures_deduplicate_with_photo_and_survive_history() {
        use crate::sculpt::texture::tests::CROSS;

        let work = TestDirectory::new();
        let path = work.0.join("shared.json");
        let file = ProjectFile::new(&path);
        let png = crate::png_render::encode_png(1, 1, vec![10, 110, 240, 255]).unwrap();
        let other = crate::png_render::encode_png(1, 1, vec![255, 80, 30, 255]).unwrap();
        file.create(Document::from_png(&png, "photo").unwrap())
            .unwrap();
        file.update(Some(0), ProjectEdit::place_obj(CROSS).unwrap())
            .unwrap();
        let first = file
            .update(Some(1), ProjectEdit::set_texture(&png, "A", 1001).unwrap())
            .unwrap();
        let both = file
            .update(
                Some(2),
                ProjectEdit::set_texture(&other, "A", 1002).unwrap(),
            )
            .unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["assets"].as_array().unwrap().len(), 2);
        assert!(saved["document"]["sculpt"].get("material_tiles").is_none());
        assert!(
            saved["past"]
                .as_array()
                .unwrap()
                .iter()
                .all(|snapshot| snapshot["sculpt"].get("material_tiles").is_none())
        );
        assert_eq!(
            file.read().unwrap().document.inspect(),
            both.document.inspect()
        );
        let asset = both.document.inspect()["sculpt"]["textures"][0]["asset"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(
            both.document.inspect()["layers"][0]["raster"]["asset"],
            asset
        );

        let target = work.0.join("texture.png");
        assert_eq!(
            both.write_texture_png(&target, "A", 1001).unwrap(),
            png.len()
        );
        assert_eq!(fs::read(&target).unwrap(), png);
        assert!(both.write_texture_png(&target, "A", 1002).is_err());
        assert!(
            file.update(Some(2), ProjectEdit::set_texture(&png, "A", 1002).unwrap())
                .is_err()
        );
        assert!(
            file.update(Some(3), ProjectEdit::set_texture(&png, "A", 1003).unwrap())
                .is_err()
        );
        assert_eq!(file.read().unwrap().revision, 3);
        let undone = file.update(Some(3), ProjectEdit::Undo).unwrap();
        assert_eq!(undone.document.inspect(), first.document.inspect());
        let redone = file.update(Some(4), ProjectEdit::Redo).unwrap();
        assert_eq!(redone.document.inspect(), both.document.inspect());
        let removed = file
            .update(
                Some(5),
                batch(vec![
                    json!({"op":"remove_texture","material":"A","tile":1001}),
                ]),
            )
            .unwrap();
        assert!(removed.document.texture_png("A", 1001).is_err());
        assert_eq!(removed.document.asset_png(&asset).unwrap(), png);
    }

    #[test]
    fn sculpt_assets_survive_shared_history_and_prune_discarded_revisions() {
        let work = TestDirectory::new();
        let path = work.0.join("shape.json");
        let file = ProjectFile::new(&path);
        let obj = b"v 0 0 0\nv 2 0 0\nv 2 2 1\nf 1 2 3\n";
        let initial = file.create(Document::from_txt(b"Draft").unwrap()).unwrap();
        let placed = file
            .update(Some(0), ProjectEdit::place_obj(obj).unwrap())
            .unwrap();
        let edited = file
            .update(
                Some(1),
                batch(vec![json!({
                    "op": "set_mesh", "x": 4.125, "rotate_y": 39.0123456789
                })]),
            )
            .unwrap();
        assert_ne!(
            placed.document.mesh_json().unwrap(),
            edited.document.mesh_json().unwrap()
        );
        assert_eq!(edited.document.export_txt().unwrap(), "Draft");
        assert_eq!(
            initial.document.inspect()["docs"],
            edited.document.inspect()["docs"]
        );
        let storage: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(storage["mesh_assets"].as_array().unwrap().len(), 1);
        assert!(storage["document"].get("mesh_assets").is_none());
        assert!(
            storage["past"]
                .as_array()
                .unwrap()
                .iter()
                .all(|snapshot| snapshot.get("mesh_assets").is_none())
        );
        assert!(
            file.update(Some(2), ProjectEdit::place_obj(obj).unwrap())
                .is_err()
        );
        let output = work.0.join("shape.obj");
        let count = edited.write_obj(&output).unwrap();
        assert_eq!(fs::read(&output).unwrap().len(), count);
        assert!(edited.write_obj(&output).is_err());
        assert_eq!(
            file.update(Some(2), ProjectEdit::Undo)
                .unwrap()
                .document
                .inspect(),
            placed.document.inspect()
        );
        assert_eq!(
            file.update(Some(3), ProjectEdit::Undo)
                .unwrap()
                .document
                .inspect(),
            initial.document.inspect()
        );
        assert_eq!(
            file.update(Some(4), ProjectEdit::Redo)
                .unwrap()
                .document
                .inspect(),
            placed.document.inspect()
        );
        assert_eq!(
            file.update(Some(5), ProjectEdit::Undo)
                .unwrap()
                .document
                .inspect(),
            initial.document.inspect()
        );
        file.update(
            Some(6),
            batch(vec![
                json!({"op":"set_paragraph","id":"p-1","text":"Revision"}),
            ]),
        )
        .unwrap();
        let storage: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(storage.get("mesh_assets").is_none());
    }

    #[test]
    fn docs_export_uses_saved_snapshot_and_never_replaces_output() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("writing.json");
        let text = workspace.0.join("writing.txt");
        let markdown = workspace.0.join("writing.md");
        let file = ProjectFile::new(&path);
        let initial = file
            .create(Document::from_txt(b"Morning\n").unwrap())
            .unwrap();
        let edited = file
            .update(
                Some(0),
                batch(vec![
                    json!({"op":"set_paragraph","id":"p-1","text":"Lake","style":"heading-2"}),
                ]),
            )
            .unwrap();
        assert_eq!(initial.write_txt(&text).unwrap(), 9);
        assert_eq!(fs::read(&text).unwrap(), b"Morning\r\n");
        assert!(edited.write_txt(&text).is_err());
        assert_eq!(fs::read(&text).unwrap(), b"Morning\r\n");
        assert_eq!(edited.write_md(&markdown).unwrap(), 8);
        assert_eq!(fs::read(&markdown).unwrap(), b"## Lake\n");
        assert!(initial.write_md(&markdown).is_err());
        assert_eq!(fs::read(&markdown).unwrap(), b"## Lake\n");
        assert_eq!(
            file.read().unwrap().document.inspect(),
            edited.document.inspect()
        );
        let undone = file.update(Some(1), ProjectEdit::Undo).unwrap();
        assert_eq!(undone.document.inspect(), initial.document.inspect());
        let redone = file.update(Some(2), ProjectEdit::Redo).unwrap();
        assert_eq!(redone.document.inspect(), edited.document.inspect());
    }

    #[test]
    fn long_sequence_png_cache_checks_identity_and_current_asset_references() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("original.json");
        let spare_path = workspace.0.join("replacement.json");
        let file = ProjectFile::new(&path);
        let spare = ProjectFile::new(&spare_path);
        let mut cache = crate::ProjectPngCache::default();
        file.create(Document::new(32, 24).unwrap()).unwrap();
        spare.create(Document::new(32, 24).unwrap()).unwrap();
        let placed = file
            .update(
                Some(0),
                ProjectEdit::place_png(&raster_png(), "current", 0.0, 0.0).unwrap(),
            )
            .unwrap();
        let state = placed.document.inspect();
        let asset = state["layers"][0]["raster"]["asset"].as_str().unwrap();
        let cold = file.read_png_cached(asset, &mut cache).unwrap().unwrap();
        let warm = file.read_png_cached(asset, &mut cache).unwrap().unwrap();
        assert_eq!(cold, warm);
        #[cfg(unix)]
        assert!(std::sync::Arc::ptr_eq(&cold, &warm));
        assert!(spare.read_png_cached(asset, &mut cache).unwrap().is_none());
        let revisited = file.read_png_cached(asset, &mut cache).unwrap().unwrap();
        assert!(!std::sync::Arc::ptr_eq(&warm, &revisited));
        assert_eq!(warm, revisited);
        file.update(Some(1), batch(vec![json!({"op":"delete","id":"current"})]))
            .unwrap();
        assert!(file.read_png_cached(asset, &mut cache).unwrap().is_none());

        spare.update(Some(0), batch(vec![json!({"op":"create","id":"other","kind":"rectangle","x":0,"y":0,"width":2,"height":2})])).unwrap();
        let alternate = fs::read(&spare_path).unwrap();
        file.update(Some(2), ProjectEdit::Undo).unwrap();
        let source = fs::read(&path).unwrap();
        // Warm a byte pool at revision 3, then atomically replace the file
        // with a different current document at that same revision.
        let mut replacement: Value = serde_json::from_slice(&alternate).unwrap();
        replacement["revision"] = json!(3);
        replacement.as_object_mut().unwrap().remove("review");
        assert!(file.read_png_cached(asset, &mut cache).unwrap().is_some());
        store(&path, &serde_json::to_vec(&replacement).unwrap(), true).unwrap();
        assert_eq!(file.read().unwrap().revision, 3);
        assert!(file.read_png_cached(asset, &mut cache).unwrap().is_none());
        store(&path, &source, true).unwrap();
        assert_eq!(file.read().unwrap().revision, 3);
        assert_eq!(
            file.read_png_cached(asset, &mut cache).unwrap().unwrap(),
            cold
        );
    }

    #[test]
    fn deduplicates_raster_assets_across_revisions_and_prunes_discarded_history() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("raster.json");
        let file = ProjectFile::new(&path);
        file.create(Document::new(32, 24).unwrap()).unwrap();
        let png = raster_png();
        let placed = file
            .update(
                Some(0),
                ProjectEdit::place_png(&png, "tile", 1.5, -2.0).unwrap(),
            )
            .unwrap();
        let state = placed.document.inspect();
        let asset = state["layers"][0]["raster"]["asset"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(state["selection"], "tile");
        assert_eq!(state["layers"][0]["x"], 1.5);
        assert_eq!(state["layers"][0]["y"], -2.0);
        assert_eq!(placed.revision, 1);
        assert_eq!(placed.document.asset_png(&asset), Some(png.as_slice()));
        let before = fs::read(&path).unwrap();
        assert!(matches!(
            file.update(
                Some(0),
                ProjectEdit::place_png(&png, "conflict", 0.0, 0.0).unwrap()
            ),
            Err(ProjectError::Conflict {
                current_revision: 1
            })
        ));
        assert_eq!(fs::read(&path).unwrap(), before);

        let two = file
            .update(
                Some(1),
                ProjectEdit::place_png(&png, "other", 4.0, 7.0).unwrap(),
            )
            .unwrap();
        assert_eq!(
            two.document.inspect()["layers"][1]["raster"]["asset"],
            asset
        );
        assert_eq!(two.document.inspect()["selection"], "other");
        let stored: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(stored["assets"].as_array().unwrap().len(), 1);
        assert!(stored["document"].get("assets").is_none());
        assert!(
            stored["past"]
                .as_array()
                .unwrap()
                .iter()
                .all(|doc| doc.get("assets").is_none())
        );

        file.update(Some(2), ProjectEdit::Undo).unwrap();
        let blank = file.update(Some(3), ProjectEdit::Undo).unwrap();
        assert!(blank.document.asset_png(&asset).is_none());
        let redone = file.update(Some(4), ProjectEdit::Redo).unwrap();
        assert_eq!(redone.document.asset_png(&asset), Some(png.as_slice()));
        file.update(Some(5), ProjectEdit::Undo).unwrap();
        file.update(
            Some(6),
            batch(vec![json!({
                "op":"create","kind":"rectangle","id":"vector","x":0,"y":0,"width":4,"height":4
            })]),
        )
        .unwrap();
        let pruned: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(pruned.get("assets").is_none());
        assert_eq!(pruned["future"], json!([]));
        assert!(file.read().unwrap().document.asset_png(&asset).is_none());
    }

    #[test]
    fn raster_adjustments_share_retained_sources_across_undo_redo_and_reset() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("adjust.json");
        let file = ProjectFile::new(&path);
        let seed = file
            .create(Document::from_png(&raster_png(), "swatch").unwrap())
            .unwrap();
        let original = seed.document.inspect()["layers"][0]["raster"]["asset"]
            .as_str()
            .unwrap()
            .to_owned();
        let adjusted = file
            .update(
                Some(0),
                batch(vec![
                    json!({"op":"adjust","id":"@selection","adjustment":{"kind":"invert"}}),
                    json!({"op":"adjust","id":"@selection","adjustment":{"kind":"desaturate"}}),
                ]),
            )
            .unwrap();
        let adjusted_state = adjusted.document.inspect();
        let changed = adjusted_state["layers"][0]["raster"]["asset"]
            .as_str()
            .unwrap();
        assert_ne!(changed, original);
        assert_eq!(adjusted_state["layers"][0]["raster"]["original"], original);
        let stored: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(stored["assets"].as_array().unwrap().len(), 2);
        let undo = file.update(Some(1), ProjectEdit::Undo).unwrap();
        assert_eq!(undo.document.inspect(), seed.document.inspect());
        assert!(undo.document.asset_png(changed).is_none());
        let redo = file.update(Some(2), ProjectEdit::Redo).unwrap();
        assert_eq!(redo.document.inspect(), adjusted_state);
        assert!(redo.document.asset_png(&original).is_some());
        let restored = file
            .update(
                Some(3),
                batch(vec![
                    json!({"op":"adjust","id":"swatch","adjustment":{"kind":"reset"}}),
                ]),
            )
            .unwrap();
        assert_eq!(restored.document.inspect(), seed.document.inspect());
        assert!(restored.document.asset_png(changed).is_none());

        let mut corrupt = stored;
        corrupt["document"]["layers"][0]["raster"]["original"] = json!("a".repeat(64));
        let error = serde_json::from_value::<StoredProjectData>(corrupt)
            .unwrap()
            .load()
            .err()
            .unwrap();
        assert!(error.to_string().contains("missing raster asset"));
    }

    #[test]
    fn raster_mask_undo_redo_retains_shared_assets_across_disk_reopens() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("masks.json");
        let file = ProjectFile::new(&path);
        let seed = file
            .create(Document::from_png(&raster_png(), "swatch").unwrap())
            .unwrap();
        let masked = file
            .update(
                Some(0),
                batch(vec![
                    json!({"op":"add_mask","id":"@selection","from":"hide"}),
                    json!({"op":"duplicate","id":"swatch","new_id":"copy"}),
                    json!({"op":"set_mask","id":"copy","density":0.2}),
                ]),
            )
            .unwrap();
        let state = masked.document.inspect();
        let mask = state["layers"][0]["raster"]["mask"]["asset"]
            .as_str()
            .unwrap();
        assert_eq!(state["layers"][1]["raster"]["mask"]["asset"], mask);
        let frozen: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(frozen["assets"].as_array().unwrap().len(), 2);
        let undo = file.update(Some(1), ProjectEdit::Undo).unwrap();
        assert_eq!(undo.document.inspect(), seed.document.inspect());
        assert!(undo.document.asset_png(mask).is_none());

        let file = ProjectFile::new(&path);
        let redo = file.update(Some(2), ProjectEdit::Redo).unwrap();
        assert_eq!(redo.document.inspect(), state);
        assert!(redo.document.asset_png(mask).is_some());
        let removed = file
            .update(
                Some(3),
                batch(vec![
                    json!({"op":"remove_mask","id":"swatch"}),
                    json!({"op":"remove_mask","id":"copy"}),
                ]),
            )
            .unwrap();
        assert!(removed.document.asset_png(mask).is_none());
        assert!(
            file.update(Some(4), ProjectEdit::Undo)
                .unwrap()
                .document
                .asset_png(mask)
                .is_some()
        );
    }

    #[test]
    fn place_mov_revision_is_atomic_and_undoable_with_same_id_soundtrack() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("placed-movie.json");
        let file = ProjectFile::new(&path);
        let mut source = Document::new(8, 6).unwrap();
        source
            .edit(&[json!({"op":"set_timeline","fps":24,"frames":2})])
            .unwrap();
        let frame_count = 4000_u32;
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + frame_count * 4).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        for value in [16_u32, 0x20001, 48_000, 192_000, 0x100004] {
            wav.extend_from_slice(&value.to_le_bytes());
        }
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frame_count * 4).to_le_bytes());
        wav.resize(44 + frame_count as usize * 4, 0);
        source
            .apply_wav(WavPlacement::new(&wav, "sample", 0).unwrap())
            .unwrap();
        let bytes = source
            .render_mov(AnimationOptions::default(), 90, true)
            .unwrap();

        let mut destination = Document::new(12, 10).unwrap();
        destination
            .edit(&[json!({"op":"set_timeline","fps":24,"frames":3})])
            .unwrap();
        destination
            .apply_wav(WavPlacement::new(&wav, "collision", 0).unwrap())
            .unwrap();
        let original = file.create(destination).unwrap().document.inspect();
        let original_file = fs::read(&path).unwrap();
        let duplicate = ProjectEdit::place_mov(&bytes, "collision", 4, 0, None, false).unwrap();
        assert!(
            file.update(Some(0), duplicate)
                .unwrap_err()
                .to_string()
                .contains("duplicate audio")
        );
        let edit = || ProjectEdit::place_mov(&bytes, "video", 4, 0, None, false).unwrap();
        assert!(matches!(
            file.update(Some(1), edit()),
            Err(ProjectError::Conflict {
                current_revision: 0
            })
        ));
        assert_eq!(fs::read(&path).unwrap(), original_file);

        let placed = file.update(Some(0), edit()).unwrap();
        let state = placed.document.inspect();
        assert_eq!(placed.revision, 1);
        assert_eq!(state["timeline"]["frames"], 6);
        assert_eq!(state["selection"], "video");
        assert_eq!(state["audio"]["clips"][1]["linked_layer"], "video");
        assert_eq!(state["audio"]["clips"][1]["start"], 8000);
        let data: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(data["audio_assets"].as_array().unwrap().len(), 1);
        assert_eq!(file.read().unwrap().document.inspect(), state);
        assert_eq!(
            file.update(Some(1), ProjectEdit::Undo)
                .unwrap()
                .document
                .inspect(),
            original
        );
        assert_eq!(
            file.update(Some(2), ProjectEdit::Redo)
                .unwrap()
                .document
                .inspect(),
            state
        );
    }

    #[test]
    fn mov_snapshot_is_atomic_and_keeps_existing_output() {
        let workspace = TestDirectory::new();
        let project = ProjectFile::new(workspace.0.join("mov.json"));
        let mut doc = Document::new(16, 12).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":24,"frames":3})])
            .unwrap();
        let snapshot = project.create(doc).unwrap();
        let output = workspace.0.join("render.mov");
        let options = AnimationOptions::default();
        let result = snapshot.write_mov(&output, options, 90, true).unwrap();
        let bytes = fs::read(&output).unwrap();
        assert_eq!((result.frames, result.bytes), (3, bytes.len() as u64));
        assert_eq!(
            bytes,
            snapshot.document.render_mov(options, 90, true).unwrap()
        );
        assert!(matches!(
            snapshot.write_mov(&output, options, 95, false),
            Err(ProjectError::AlreadyExists(_))
        ));
        assert_eq!(fs::read(output).unwrap(), bytes);
        let invalid = workspace.0.join("invalid.mov");
        assert!(snapshot.write_mov(&invalid, options, 0, true).is_err());
        assert!(!invalid.exists());
    }

    #[test]
    fn jpeg_snapshot_writes_once_and_invalid_requests_leave_no_file() {
        let workspace = TestDirectory::new();
        let project = ProjectFile::new(workspace.0.join("jpeg-render.json"));
        let doc = Document::from_png(&raster_png(), "tile").unwrap();
        let snapshot = project.create(doc).unwrap();
        let out = workspace.0.join("tile.jpg");
        let bytes = snapshot.document.render_jpeg(None, 1, None, 95).unwrap();
        assert_eq!(
            snapshot.write_jpeg(&out, None, 1, None, 95).unwrap(),
            bytes.len()
        );
        assert_eq!(fs::read(&out).unwrap(), bytes);
        assert!(matches!(
            snapshot.write_jpeg(&out, None, 1, None, 80),
            Err(ProjectError::AlreadyExists(_))
        ));
        assert_eq!(fs::read(&out).unwrap(), bytes);
        let invalid = workspace.0.join("error.jpg");
        assert!(snapshot.write_jpeg(&invalid, None, 1, None, 0).is_err());
        assert!(!invalid.exists());
        assert_eq!(project.read().unwrap().revision, 0);
    }

    #[test]
    fn arrangement_undo_redo_preserves_selection_and_unrelated_content() {
        let workspace = TestDirectory::new();
        let file = ProjectFile::new(workspace.0.join("arranged.json"));
        let mut doc = Document::new(80, 60).unwrap();
        doc.edit(&[
            json!({"op":"create","kind":"rectangle","id":"a","x":5,"y":12,"width":8,"height":9}),
            json!({"op":"create","kind":"rectangle","id":"b","x":15,"y":20,"width":12,"height":11}),
            json!({"op":"select","id":"a"}),
            json!({"op":"add_paragraph","id":"heading","text":"A title","style":"heading-1"}),
        ])
        .unwrap();
        let old = file.create(doc).unwrap().document.inspect();
        let arranged = file
            .update(
                Some(0),
                batch(vec![
                    json!({"op":"align","ids":["a","b"],"horizontal":"right","board":"main"}),
                ]),
            )
            .unwrap();
        let updated = arranged.document.inspect();
        assert_eq!(arranged.document.bounds("a").unwrap().x, 72.0);
        assert_eq!(updated["selection"], old["selection"]);
        assert_eq!(updated["docs"], old["docs"]);
        let undo = file.update(Some(1), ProjectEdit::Undo).unwrap();
        assert_eq!(undo.document.inspect(), old);
        let redo = file.update(Some(2), ProjectEdit::Redo).unwrap();
        assert_eq!(redo.document.inspect(), updated);
    }

    #[test]
    fn writes_gif_from_snapshot_only_once() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("animation.gif");
        let mut doc = Document::new(12, 8).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":12,"frames":2})])
            .unwrap();
        let snapshot = ProjectFile::new(workspace.0.join("project.json"))
            .create(doc)
            .unwrap();
        let options = AnimationOptions::default();
        let summary = snapshot.write_gif(&path, options, 2).unwrap();
        let bytes = fs::read(&path).unwrap();
        assert_eq!(summary.bytes, bytes.len() as u64);
        assert_eq!(bytes, snapshot.document.render_gif(options, 2).unwrap());
        assert!(matches!(
            snapshot.write_gif(&path, options, 1),
            Err(ProjectError::AlreadyExists(_))
        ));
        assert_eq!(fs::read(&path).unwrap(), bytes);
        let invalid = workspace.0.join("error.gif");
        assert!(snapshot.write_gif(&invalid, options, 65537).is_err());
        assert!(!invalid.exists());
    }

    #[test]
    fn onion_snapshot_history_and_png_writer_preserve_previous_content() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("layers.json");
        let file = ProjectFile::new(&path);
        let mut doc = Document::new(10, 10).unwrap();
        doc.edit(&[
            json!({"op":"set_timeline","fps":12,"frames":3}),
            json!({"op":"create","id":"mark","kind":"rectangle","x":1,"y":1,"width":3,"height":3}),
        ])
        .unwrap();
        let seed = file.create(doc).unwrap();
        let current = file
            .update(
                Some(0),
                batch(vec![json!({"op":"set_onion","id":"mark","enabled":false})]),
            )
            .unwrap();
        let snapshot = file.read().unwrap();
        assert_eq!(snapshot.document.inspect(), current.document.inspect());
        assert_eq!(snapshot.document.inspect()["layers"][0]["onion"], false);
        let undone = file.update(Some(1), ProjectEdit::Undo).unwrap();
        assert_eq!(undone.document.inspect(), seed.document.inspect());
        let redo = file.update(Some(2), ProjectEdit::Redo).unwrap();
        assert_eq!(redo.document.inspect(), current.document.inspect());
        let png = workspace.0.join("onion.png");
        let options = OnionOptions {
            frame: 1,
            ..Default::default()
        };
        let bytes = redo.write_onion(&png, options).unwrap();
        assert_eq!(bytes, fs::read(&png).unwrap().len());
        assert_eq!(
            fs::read(&png).unwrap(),
            redo.document.render_onion(options).unwrap()
        );
        assert!(matches!(
            undone.write_onion(&png, options),
            Err(ProjectError::AlreadyExists(_))
        ));
    }

    #[test]
    fn lottie_snapshot_writes_self_contained_json_without_clobber() {
        let workspace = TestDirectory::new();
        let file = ProjectFile::new(workspace.0.join("project.json"));
        let mut doc = Document::new(4, 3).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":12,"frames":2})])
            .unwrap();
        let saved = file.create(doc).unwrap();
        let path = workspace.0.join("animation.json");
        let summary = saved
            .write_lottie(&path, AnimationOptions::default(), LottieMode::Frames)
            .unwrap();
        let bytes = fs::read(&path).unwrap();
        assert_eq!(summary.bytes, bytes.len() as u64);
        assert_eq!(
            bytes,
            saved
                .document
                .render_lottie(AnimationOptions::default(), LottieMode::Frames)
                .unwrap()
        );
        assert!(matches!(
            saved.write_lottie(&path, AnimationOptions::default(), LottieMode::Vector),
            Err(ProjectError::AlreadyExists(_))
        ));
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn sprite_sheet_siblings_use_original_filename_and_protect_existing_paths() {
        let workspace = TestDirectory::new();
        let file = ProjectFile::new(workspace.0.join("project.json"));
        let mut doc = Document::new(4, 3).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":12,"frames":2})])
            .unwrap();
        let saved = file.create(doc).unwrap();
        let png = workspace.0.join("Lake walk 木.2.PNG");
        let json = png.with_extension("json");
        let zip = png.with_extension("zip");
        fs::write(&json, b"existing").unwrap();
        assert!(
            matches!(saved.write_sprite_sheet(&png,SpriteSheetOptions::default()),
            Err(ProjectError::AlreadyExists(path)) if path==json)
        );
        assert!(!png.exists());
        assert_eq!(fs::read(&json).unwrap(), b"existing");
        fs::remove_file(&json).unwrap();
        let summary = saved
            .write_sprite_sheet(&png, SpriteSheetOptions::default())
            .unwrap();
        assert_eq!((summary.width, summary.height), (8, 3));
        let bytes = fs::read(&json).unwrap();
        assert_eq!(summary.json_bytes, bytes.len() as u64);
        assert_eq!(summary.png_bytes, fs::metadata(&png).unwrap().len());
        let metadata: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(metadata["meta"]["image"], "Lake walk 木.2.PNG");
        assert!(metadata["frames"].get("Lake walk 木.2_0001").is_some());
        assert!(matches!(
            saved.write_sprite_sheet(&png, SpriteSheetOptions::default()),
            Err(ProjectError::AlreadyExists(_))
        ));
        let len = saved
            .write_sprite_sheet_zip(&zip, SpriteSheetOptions::default())
            .unwrap();
        assert_eq!(fs::read(&zip).unwrap().len(), len);
        assert!(matches!(
            saved.write_sprite_sheet_zip(&zip, SpriteSheetOptions::default()),
            Err(ProjectError::AlreadyExists(_))
        ));
    }

    #[test]
    fn sprite_sheet_pair_rolls_back_its_own_first_write_on_sidecar_conflict() {
        let workspace = TestDirectory::new();
        let png = workspace.0.join("share.png");
        let json = workspace.0.join("share.json");
        fs::write(&json, b"concurrent output").unwrap();
        assert!(store_sprite_pair(&png, b"Our PNG", &json, b"Our JSON").is_err());
        assert!(!png.exists());
        assert_eq!(fs::read(&json).unwrap(), b"concurrent output");
    }

    #[test]
    fn writes_apng_and_numbered_pngs_from_a_single_snapshot_without_clobbering() {
        let workspace = TestDirectory::new();
        let file = ProjectFile::new(workspace.0.join("movie.json"));
        let mut doc = Document::new(16, 12).unwrap();
        doc.edit(&[
            json!({"op":"create","kind":"rectangle","id":"tile","x":0,"y":1,"width":4,"height":3}),
            json!({"op":"set_timeline","fps":12,"frames":24}),
            json!({"op":"set_key","id":"tile","frame":0,"x":1}),
            json!({"op":"set_key","id":"tile","frame":23,"x":12}),
        ])
        .unwrap();
        let snapshot = file.create(doc).unwrap();
        file.update(
            Some(0),
            batch(vec![json!({"op":"set","id":"tile","fill":"#fff"})]),
        )
        .unwrap();
        let options = AnimationOptions {
            from: Some(6),
            to: Some(9),
            ..Default::default()
        };
        let dir = workspace.0.join("sequence");
        let sequence = snapshot.write_png_sequence(&dir, options).unwrap();
        assert_eq!((sequence.from, sequence.to, sequence.frames), (6, 9, 4));
        let mut size = 0;
        for frame in 6..=9 {
            let path = dir.join(format!("frame_{:05}.png", frame + 1));
            let bytes = fs::read(path).unwrap();
            assert_eq!(
                bytes,
                snapshot
                    .document
                    .at_frame(frame)
                    .unwrap()
                    .render_png(None, 1, None)
                    .unwrap()
            );
            size += bytes.len() as u64;
        }
        assert_eq!(sequence.bytes, size);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 4);
        assert!(matches!(
            snapshot.write_png_sequence(&dir, options),
            Err(ProjectError::AlreadyExists(_))
        ));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 4);

        let apng = workspace.0.join("animated.png");
        let result = snapshot.write_apng(&apng, options, 3).unwrap();
        let bytes = fs::read(&apng).unwrap();
        assert_eq!(result.bytes, bytes.len() as u64);
        assert_eq!(bytes, snapshot.document.render_apng(options, 3).unwrap());
        assert!(matches!(
            snapshot.write_apng(&apng, options, 1),
            Err(ProjectError::AlreadyExists(_))
        ));
        assert_eq!(fs::read(&apng).unwrap(), bytes);
        assert_eq!(file.read().unwrap().revision, 1);
    }

    #[test]
    fn sequence_cleanup_preserves_unrelated_or_replaced_files() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("incomplete-sequence");
        let mut dir = SequenceDirectory::create(&path).unwrap();
        dir.write_frame(0, b"first").unwrap();
        dir.write_frame(1, b"second").unwrap();

        fs::remove_file(path.join("frame_00002.png")).unwrap();
        fs::write(path.join("frame_00002.png"), b"replacement").unwrap();
        fs::write(path.join("outside.txt"), b"another process").unwrap();
        drop(dir);
        assert!(!path.join("frame_00001.png").exists());
        assert_eq!(
            fs::read(path.join("frame_00002.png")).unwrap(),
            b"replacement"
        );
        assert_eq!(
            fs::read(path.join("outside.txt")).unwrap(),
            b"another process"
        );
    }

    #[test]
    fn sequence_failure_does_not_leave_a_partially_written_directory() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("failed");
        let file = ProjectFile::new(workspace.0.join("movie.json"));
        let mut doc = Document::new(4, 4).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":12,"frames":2})])
            .unwrap();
        let snapshot = file.create(doc).unwrap();
        assert!(
            snapshot
                .write_png_sequence(
                    &path,
                    AnimationOptions {
                        to: Some(2),
                        ..Default::default()
                    }
                )
                .is_err()
        );
        assert!(!path.exists());

        let mut dir = SequenceDirectory::create(&path).unwrap();
        dir.write_frame(0, b"first").unwrap();
        drop(dir);
        assert!(!path.exists());
    }

    #[test]
    fn sequence_removes_a_written_frame_if_a_later_frame_fails() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("failed-after-first");
        let file = ProjectFile::new(workspace.0.join("movie.json"));
        let mut doc = Document::new(4, 4).unwrap();
        doc.edit(&[
            json!({"op":"create","kind":"path","id":"mark","x":0,"y":0,"width":4,"height":4,"d":"M0 0 L1 0 L1 1 Z"}),
            json!({"op":"transform","id":"mark","matrix":[1e308,0,0,1e308,0,0]}),
            json!({"op":"set_timeline","fps":12,"frames":2}),
            json!({"op":"set_key","id":"mark","frame":0,"x":0}),
            json!({"op":"set_key","id":"mark","frame":1,"x":10}),
        ]).unwrap();
        let snapshot = file.create(doc).unwrap();
        assert!(
            snapshot
                .document
                .at_frame(0)
                .unwrap()
                .render_png(None, 1, None)
                .is_ok()
        );
        let error = snapshot
            .write_png_sequence(&path, AnimationOptions::default())
            .unwrap_err();
        assert!(error.to_string().contains("cannot render frame 1"));
        assert!(!path.exists());
    }

    #[test]
    fn timeline_metadata_and_sampling_survive_project_history() {
        let workspace = TestDirectory::new();
        let file = ProjectFile::new(workspace.0.join("animation.json"));
        let mut source = Document::new(30, 20).unwrap();
        source.edit(&[json!({"op":"create","id":"layer","kind":"rectangle","x":1,"y":2,"width":4,"height":6})]).unwrap();
        let before = source.inspect();
        file.create(source).unwrap();
        let applied = file
            .update(
                Some(0),
                batch(vec![
                    json!({"op":"set_timeline","fps":24,"frames":20}),
                    json!({"op":"set_key","id":"layer","frame":1,"opacity":0.25}),
                    json!({"op":"set_key","id":"layer","frame":9,"opacity":0.75}),
                ]),
            )
            .unwrap();
        let edited = applied.document.inspect();
        let sampled = file.read().unwrap().document.at_frame(5).unwrap();
        assert_eq!(sampled.inspect()["layers"][0]["opacity"], 0.5);
        assert_eq!(file.read().unwrap().revision, 1);
        assert_eq!(
            file.update(Some(1), ProjectEdit::Undo)
                .unwrap()
                .document
                .inspect(),
            before
        );
        let restored = file.update(Some(2), ProjectEdit::Redo).unwrap();
        assert_eq!(restored.document.inspect(), edited);
        assert_eq!(
            restored.document.at_frame(5).unwrap().inspect(),
            sampled.inspect()
        );
    }

    #[test]
    fn audio_pool_and_history_preserve_shared_artwork_and_animation() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("shared.json");
        let file = ProjectFile::new(&path);
        let pixels =
            crate::png_render::encode_png(2, 1, vec![20, 90, 220, 255, 98, 12, 180, 144]).unwrap();
        let mut document = Document::from_png(&pixels, "tile").unwrap();
        document
            .edit(&[
                json!({"op":"set_timeline","fps":29.97,"frames":12}),
                json!({"op":"set_key","id":"tile","frame":2,"x":1}),
                json!({"op":"set_key","id":"tile","frame":7,"x":3}),
            ])
            .unwrap();
        let before = file.create(document).unwrap();
        let original_state = before.document.inspect();
        let frame = before
            .document
            .at_frame(4)
            .unwrap()
            .render_png(None, 1, None)
            .unwrap();

        let wave = crate::audio::tests::tone(2, 48_000, 96);
        file.update(Some(0), ProjectEdit::place_wav(&wave, "tile", 4).unwrap())
            .unwrap();
        assert!(matches!(
            file.update(Some(0), ProjectEdit::place_wav(&wave, "stale", 7).unwrap()),
            Err(ProjectError::Conflict {
                current_revision: 1
            })
        ));
        assert_eq!(file.read().unwrap().revision, 1);
        let mixed = file
            .update(Some(1), ProjectEdit::place_wav(&wave, "other", 60).unwrap())
            .unwrap();
        let mixed_state = mixed.document.inspect();
        let store = fs::read(&path).unwrap();
        let saved: Value = serde_json::from_slice(&store).unwrap();
        assert_eq!(saved["assets"].as_array().unwrap().len(), 1);
        assert_eq!(saved["audio_assets"].as_array().unwrap().len(), 1);
        assert!(saved["document"].get("audio_assets").is_none());
        assert!(
            saved["past"]
                .as_array()
                .unwrap()
                .iter()
                .all(|snapshot| snapshot.get("audio_assets").is_none())
        );
        let mut artwork = mixed_state.clone();
        artwork.as_object_mut().unwrap().remove("audio");
        assert_eq!(artwork, original_state);

        let mixed_wav = mixed.document.bounce_wav(None, None).unwrap();
        let bounce = workspace.0.join("mix.wav");
        assert_eq!(
            mixed.write_wav_bounce(&bounce, None, None).unwrap(),
            mixed_wav.len()
        );
        assert_eq!(fs::read(&bounce).unwrap(), mixed_wav);
        assert!(mixed.write_wav_bounce(&bounce, None, None).is_err());
        assert_eq!(fs::read(&path).unwrap(), store);

        let edited = file
            .update(
                Some(2),
                batch(vec![
                    json!({"op":"trim_clip","id":"other","start":66,"end":120}),
                ]),
            )
            .unwrap();
        assert_eq!(edited.document.inspect()["audio"]["clips"][1]["offset"], 6);
        let edited_state = edited.document.inspect();
        assert_eq!(
            file.update(Some(3), ProjectEdit::Undo)
                .unwrap()
                .document
                .inspect(),
            mixed_state
        );
        let redone = file.update(Some(4), ProjectEdit::Redo).unwrap();
        assert_eq!(redone.document.inspect(), edited_state);
        assert_eq!(
            redone
                .document
                .at_frame(4)
                .unwrap()
                .render_png(None, 1, None)
                .unwrap(),
            frame
        );

        let moved_art = file
            .update(
                Some(5),
                batch(vec![json!({"op":"move","id":"tile","x":2,"y":7})]),
            )
            .unwrap();
        assert_eq!(moved_art.document.inspect()["audio"], edited_state["audio"]);
    }

    #[test]
    fn mixed_wav_depths_share_history_assets_and_bounce_without_clobbering() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("mixed.json");
        let file = ProjectFile::new(&path);
        let wave = crate::audio::tests::tone(2, 48_000, 96);
        let base = Document::from_wav(&wave, "original").unwrap();
        let float = base
            .bounce_wav_with_depth(None, None, WavDepth::Float32)
            .unwrap();
        file.create(base).unwrap();
        file.update(
            Some(0),
            ProjectEdit::place_wav(&float, "first", 96).unwrap(),
        )
        .unwrap();
        file.update(
            Some(1),
            ProjectEdit::place_wav(&float, "second", 192).unwrap(),
        )
        .unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(saved["audio_assets"].as_array().unwrap().len(), 2);
        assert!(
            saved["document"]["audio"]["clips"][0]
                .get("bit_depth")
                .is_none()
        );
        assert_eq!(saved["document"]["audio"]["clips"][2]["bit_depth"], "32f");
        let complete = file.read().unwrap();
        let state = complete.document.inspect();
        let output = workspace.0.join("bounce.wav");
        let expected = complete
            .document
            .bounce_wav_with_depth(None, None, WavDepth::Pcm24)
            .unwrap();
        complete
            .write_wav_bounce_with_depth(&output, None, None, WavDepth::Pcm24)
            .unwrap();
        assert!(
            complete
                .write_wav_bounce_with_depth(&output, None, None, WavDepth::Float32)
                .is_err()
        );
        assert_eq!(fs::read(output).unwrap(), expected);
        file.update(Some(2), ProjectEdit::Undo).unwrap();
        let restored = file.update(Some(3), ProjectEdit::Redo).unwrap();
        assert_eq!(restored.document.inspect(), state);
    }

    #[test]
    fn large_sounds_are_files_next_to_the_project() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("song.json");
        let folder = workspace.0.join("song.json.liris-media");
        let file = ProjectFile::new(&path);
        let small = crate::audio::tests::tone(2, 48_000, 96);
        file.create(Document::from_wav(&small, "count").unwrap())
            .unwrap();
        assert!(!folder.exists(), "small sounds stay in the project");

        let mix = |document: &Document| document.bounce_wav(None, None).unwrap();
        let sounds = || fs::read_dir(&folder).map_or(0, |files| files.count());
        let large = crate::audio::tests::tone(2, 48_000, 1_200_000);
        let placed = file
            .update(
                Some(0),
                ProjectEdit::place_wav(&large, "drums", 96).unwrap(),
            )
            .unwrap();
        assert_eq!(sounds(), 2);
        assert!(fs::metadata(&path).unwrap().len() < 10_000);
        let read = file.read().unwrap();
        assert_eq!(read.document.inspect(), placed.document.inspect());
        assert_eq!(mix(&read.document), mix(&placed.document));

        // Undo removes the sound from the picture, and Redo still needs it.
        file.update(Some(1), ProjectEdit::Undo).unwrap();
        assert_eq!(sounds(), 2);
        let restored = file.update(Some(2), ProjectEdit::Redo).unwrap();
        assert_eq!(mix(&restored.document), mix(&placed.document));

        // A render job keeps its own copy.
        let job = workspace.0.join("job");
        let snapshot = restored.document.to_snapshot(&job).unwrap();
        assert!(snapshot.len() < 10_000);
        let copy = Document::from_snapshot(&snapshot, &job).unwrap();

        // A new edit drops the sound that no step of the history uses.
        file.update(Some(3), ProjectEdit::Undo).unwrap();
        file.update(
            Some(4),
            batch(vec![json!({"op":"set_clip","id":"count","gain_db":-3})]),
        )
        .unwrap();
        assert!(!folder.exists());
        assert_eq!(mix(&copy), mix(&placed.document));
    }

    #[test]
    fn a_project_that_does_not_open_never_replaces_one_that_does() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("art.json");
        let file = ProjectFile::new(&path);
        file.create(Document::new(20, 20).unwrap()).unwrap();
        file.update(
            Some(0),
            batch(vec![
                json!({"op":"create","id":"box","kind":"rectangle","x":0,"y":0,"width":8,"height":8,"fill":"#dd3519"}),
            ]),
        )
        .unwrap();
        let before = fs::read(&path).unwrap();
        // The edit is right, but one part of the file that it writes is not.
        let broken = |from: &str, to: &str| {
            let text = std::str::from_utf8(&before).unwrap();
            assert!(text.contains(from), "{text}");
            EncodedProject {
                bytes: text.replace(from, to).into_bytes(),
                sounds: None,
            }
        };
        for encoded in [
            broken("\"id\":\"box\"", "\"id\":\"\""),
            broken("\"revision\":1", "\"revision\":-1"),
        ] {
            let error = file.publish(&encoded, true).unwrap_err().to_string();
            assert!(error.starts_with("Nothing was saved"), "{error}");
            assert_eq!(fs::read(&path).unwrap(), before);

            let new = workspace.0.join("new.json");
            let error = ProjectFile::new(&new).publish(&encoded, false);
            assert!(matches!(error, Err(ProjectError::Unreadable(_))));
            assert!(!new.exists());
        }
        file.update(Some(1), ProjectEdit::Undo).unwrap();
        assert_eq!(file.read().unwrap().revision, 2);
    }

    #[test]
    fn a_missing_or_changed_sound_file_is_named_in_the_error() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("song.json");
        let file = ProjectFile::new(&path);
        let wave = crate::audio::tests::tone(2, 48_000, 1_200_000);
        file.create(Document::from_wav(&wave, "drums").unwrap())
            .unwrap();
        let moved = workspace.0.join("moved.json");
        fs::copy(&path, &moved).unwrap();
        let error = ProjectFile::new(&moved).read().unwrap_err().to_string();
        assert!(error.contains("moved.json.liris-media"), "{error}");

        let sound = fs::read_dir(workspace.0.join("song.json.liris-media"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let mut bytes = fs::read(&sound).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(&sound, &bytes).unwrap();
        let error = file
            .read()
            .unwrap()
            .document
            .bounce_wav(None, None)
            .unwrap_err();
        assert!(error.contains("is damaged"), "{error}");
        fs::write(&sound, &bytes[..bytes.len() - 4]).unwrap();
        let error = file.read().unwrap_err().to_string();
        assert!(error.contains("is not a sound that Liris wrote"), "{error}");
    }

    #[test]
    fn aiff_placement_reuses_wav_assets_and_bounce_is_no_clobber() {
        let workspace = TestDirectory::new();
        let project_path = workspace.0.join("audio.json");
        let file = ProjectFile::new(&project_path);
        let wav = crate::audio::tests::tone(2, 48_000, 96);
        let initial = file
            .create(Document::from_wav(&wav, "original").unwrap())
            .unwrap();
        let aiff = initial
            .document
            .bounce_aiff_with_depth(None, None, WavDepth::Pcm16)
            .unwrap();
        file.update(
            Some(0),
            ProjectEdit::place_audio(&aiff, "imported", 96).unwrap(),
        )
        .unwrap();
        assert!(ProjectEdit::place_aiff(&wav, "wrong", 0).is_err());
        assert!(ProjectEdit::place_wav(&aiff, "wrong", 0).is_err());
        let saved: Value = serde_json::from_slice(&fs::read(&project_path).unwrap()).unwrap();
        assert_eq!(saved["audio_assets"].as_array().unwrap().len(), 1);
        let snapshot = file.read().unwrap();
        let expected = snapshot
            .document
            .bounce_aiff_with_depth(Some(96), None, WavDepth::Pcm16)
            .unwrap();
        assert_eq!(expected, aiff);
        let output = workspace.0.join("bounce.aiff");
        assert_eq!(
            snapshot
                .write_aiff_bounce_with_depth(&output, Some(96), None, WavDepth::Pcm16)
                .unwrap(),
            aiff.len()
        );
        assert!(
            snapshot
                .write_aiff_bounce_with_depth(&output, None, None, WavDepth::Float32)
                .is_err()
        );
        assert_eq!(fs::read(output).unwrap(), aiff);
        file.update(Some(1), ProjectEdit::Undo).unwrap();
        let restored = file.update(Some(2), ProjectEdit::Redo).unwrap();
        assert_eq!(restored.document.inspect(), snapshot.document.inspect());
    }

    #[test]
    fn project_budget_prunes_wavs_referenced_only_by_evicted_audio_revisions() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("audio-budget.json");
        let file = ProjectFile::new(&path);
        let wave = crate::audio::tests::tone(1, 48_000, 96);
        let initial = file
            .create(Document::from_wav(&wave, "voice").unwrap())
            .unwrap();
        let initial_state = initial.document.inspect();
        let asset = initial_state["audio"]["clips"][0]["asset"]
            .as_str()
            .unwrap();
        let project = file.load().unwrap();
        let full = serde_json::to_vec(&project).unwrap();
        let metadata = serde_json::to_vec(&project.view(
            &AssetStores {
                assets: &Assets::default(),
                audio_assets: &WavePool::default(),
                mesh_assets: &MeshPool::default(),
                font_assets: &FontPool::default(),
                raw_assets: &crate::raster::RawPool::default(),
                smart_assets: &SmartPool::default(),
                pdf_assets: &crate::PdfPool::default(),
            },
            &[],
            &[],
        ))
        .unwrap();
        assert_eq!(
            full.len(),
            metadata.len() + project.collect_audio_assets().field_bytes()
        );

        let mut empty = initial.document;
        empty
            .edit(&[json!({"op":"remove_clip","id":"voice"})])
            .unwrap();
        let expected = StoredProject {
            review: None,
            handoff: None,
            sync: None,
            format: FORMAT,
            revision: 1,
            document: empty,
            versions: Vec::new(),
            past: VecDeque::new(),
            future: VecDeque::new(),
        };
        let expected = serde_json::to_vec(&expected).unwrap();
        let applied = file
            .update_with_limit(
                Some(0),
                batch(vec![json!({"op":"remove_clip","id":"voice"})]),
                expected.len(),
            )
            .unwrap();
        assert!(applied.document.asset_wav(asset).is_none());
        assert_eq!(fs::read(&path).unwrap(), expected);
        assert!(matches!(
            file.update(Some(1), ProjectEdit::Undo),
            Err(ProjectError::NothingToUndo)
        ));
    }

    #[test]
    fn pooled_brand_logo_bytes_are_included_in_the_exact_write_limit() {
        use crate::episode::brand::{BrandEdit, BrandPalette, BrandSpec, PreparedBrandKit};
        let workspace = TestDirectory::new();
        let file = ProjectFile::new(workspace.0.join("brand-budget.json"));
        let mut document = Document::new(64, 64).unwrap();
        let kit = PreparedBrandKit::create(
            BrandSpec {
                id: "budget".into(),
                version: 1,
                palette: BrandPalette {
                    foreground: "#ffffff".into(),
                    background: "#000000".into(),
                    accent: "#123456".into(),
                    colors: BTreeMap::new(),
                },
                layouts: Vec::new(),
            },
            None,
            Some(crate::png_render::encode_png(2, 2, [120, 55, 22, 255].repeat(4)).unwrap()),
        )
        .unwrap();
        document
            .edit_brand(BrandEdit::Apply {
                kit: Box::new(kit),
                replace: false,
            })
            .unwrap();
        file.create(document).unwrap();
        let mut project = file.load().unwrap();
        let bytes = serde_json::to_vec(&project).unwrap();
        assert!(matches!(
            project.encode(bytes.len() - 1),
            Err(ProjectError::ProjectTooLarge { .. })
        ));
        assert_eq!(project.encode(bytes.len()).unwrap(), bytes);
    }

    #[test]
    fn byte_budget_eviction_removes_assets_only_used_by_old_snapshots() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("raster-budget.json");
        let file = ProjectFile::new(&path);
        file.create(Document::from_png(&raster_png(), "tile").unwrap())
            .unwrap();
        let current = file.load().unwrap();
        let encoded = serde_json::to_vec(&current).unwrap();
        let reference = serde_json::to_vec(&current.view(
            &AssetStores {
                assets: &Assets::default(),
                audio_assets: &WavePool::default(),
                mesh_assets: &MeshPool::default(),
                font_assets: &FontPool::default(),
                raw_assets: &crate::raster::RawPool::default(),
                smart_assets: &SmartPool::default(),
                pdf_assets: &crate::PdfPool::default(),
            },
            &[],
            &[],
        ))
        .unwrap();
        assert_eq!(
            encoded.len(),
            reference.len() + current.collect_assets().field_bytes()
        );

        let bare = StoredProject {
            review: None,
            handoff: None,
            sync: None,
            format: FORMAT,
            revision: 1,
            document: Document::new(2, 1).unwrap(),
            versions: Vec::new(),
            past: VecDeque::new(),
            future: VecDeque::new(),
        };
        let limit = serde_json::to_vec(&bare).unwrap().len();
        file.update_with_limit(
            Some(0),
            batch(vec![json!({"op":"delete","id":"tile"})]),
            limit,
        )
        .unwrap();
        assert_eq!(fs::read(&path).unwrap(), serde_json::to_vec(&bare).unwrap());
        assert!(matches!(
            file.update(Some(1), ProjectEdit::Undo),
            Err(ProjectError::NothingToUndo)
        ));
    }

    #[test]
    fn smart_contents_budget_preserves_immediate_history_and_rejects_tampering() {
        let directory = TestDirectory::new();
        let path = directory.0.join("smart.json");
        let file = ProjectFile::new(&path);
        file.create(Document::new(10, 10).unwrap()).unwrap();
        let placed = file
            .update(
                Some(0),
                ProjectEdit::place_smart(&raster_png(), "embedded", 0.0, 0.0).unwrap(),
            )
            .unwrap();
        let source = placed.document.smart_object_project("embedded").unwrap();
        let before = fs::read(&path).unwrap();
        let mut tampered: Value = serde_json::from_slice(&before).unwrap();
        tampered["smart_assets"][0]["project"] = json!("e30=");
        let broken_path = directory.0.join("tampered.json");
        fs::write(&broken_path, serde_json::to_vec(&tampered).unwrap()).unwrap();
        assert!(matches!(
            ProjectFile::new(broken_path).read(),
            Err(ProjectError::InvalidDocument(_))
        ));

        let project = file.load().unwrap();
        let mut new_source = read_embedded_photo(source).unwrap();
        new_source
            .edit(&[json!({"op":"set","id":"source","opacity":0.4})])
            .unwrap();
        let new_source = write_embedded_photo(&new_source).unwrap();
        let mut candidate = StoredProject {
            review: None,
            handoff: None,
            sync: None,
            format: FORMAT,
            revision: 2,
            document: project.document,
            versions: Vec::new(),
            past: VecDeque::new(),
            future: VecDeque::new(),
        };
        candidate
            .document
            .replace_smart_object(
                "embedded",
                PreparedSmart::read(&new_source, SmartInput::Project).unwrap(),
            )
            .unwrap();
        let fits_without_undo = candidate.encode(MAX_FILE_BYTES as usize).unwrap().len();
        let result = file.update_with_limit(
            Some(1),
            ProjectEdit::replace_smart(&new_source, "embedded").unwrap(),
            fits_without_undo,
        );
        assert!(matches!(result, Err(ProjectError::ProjectTooLarge { .. })));
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(
            file.read()
                .unwrap()
                .document
                .smart_object_project("embedded")
                .unwrap(),
            source
        );
    }

    #[test]
    fn preserves_recent_history_with_a_small_project_budget() {
        let directory = TestDirectory::new();
        let path = directory.0.join("drawing.json");
        let file = ProjectFile::new(&path);
        let mut document = Document::new(40, 30).unwrap();
        document
            .edit(&[json!({
                "op": "create", "kind": "rectangle", "id": "shape",
                "x": 0, "y": 0, "width": 10, "height": 10
            })])
            .unwrap();
        let zero = file.create(document).unwrap();
        let document_size = serde_json::to_vec(&zero.document).unwrap().len();
        // Keep room for the undo document and its saved revision IDs.
        let limit = fs::metadata(&path).unwrap().len() as usize + document_size + 100;

        for x in 1..=3 {
            let snapshot = file
                .update_with_limit(
                    Some(x - 1),
                    batch(vec![json!({"op":"move","id":"shape","x":x,"y":0})]),
                    limit,
                )
                .unwrap();
            assert_eq!(snapshot.revision, x);
            assert_eq!(
                snapshot.document.inspect()["layers"][0]["x"].as_f64(),
                Some(x as f64)
            );
            assert!(fs::metadata(&path).unwrap().len() as usize <= limit);
            assert_eq!(file.load().unwrap().past.len(), 1);
        }

        assert!(matches!(
            file.update_with_limit(Some(2), ProjectEdit::Undo, limit),
            Err(ProjectError::Conflict {
                current_revision: 3
            })
        ));
        let undo = file
            .update_with_limit(Some(3), ProjectEdit::Undo, limit)
            .unwrap();
        assert_eq!(
            undo.document.inspect()["layers"][0]["x"].as_f64(),
            Some(2.0)
        );
        assert!(matches!(
            file.update_with_limit(Some(4), ProjectEdit::Undo, limit),
            Err(ProjectError::NothingToUndo)
        ));
        let redo = file
            .update_with_limit(Some(4), ProjectEdit::Redo, limit)
            .unwrap();
        assert_eq!(
            redo.document.inspect()["layers"][0]["x"].as_f64(),
            Some(3.0)
        );

        let before = fs::read(&path).unwrap();
        let error = file
            .update_with_limit(Some(5), ProjectEdit::Undo, 1)
            .unwrap_err();
        assert!(matches!(error, ProjectError::ProjectTooLarge { .. }));
        let message = error.to_string();
        for part in [
            &path.display().to_string(),
            "the limit of a project file is 1 bytes",
            "layers and history ",
        ] {
            assert!(message.contains(part), "{message}");
        }
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(file.read().unwrap().revision, 5);
    }

    #[test]
    fn evicts_undo_before_farthest_redo() {
        let document = |width| Document::new(width, 10).unwrap();
        let mut project = StoredProject {
            review: None,
            handoff: None,
            sync: None,
            format: FORMAT,
            revision: 3,
            document: document(20),
            versions: Vec::new(),
            past: VecDeque::from([document(10)]),
            future: VecDeque::from([document(40), document(30)]),
        };
        let one_entry = serde_json::to_vec(&document(10)).unwrap().len();
        let limit = serde_json::to_vec(&project).unwrap().len() - one_entry;
        let bytes = project.encode(limit).unwrap();
        assert_eq!(bytes.len(), limit);
        assert!(project.past.is_empty());
        assert_eq!(project.future.len(), 2);

        let bytes = project.encode(limit - one_entry - 1).unwrap();
        assert_eq!(bytes.len(), limit - one_entry - 1);
        assert_eq!(project.future.len(), 1);
        assert_eq!(project.future.front().unwrap().inspect()["width"], 30);
    }

    #[test]
    fn named_artboard_export_does_not_replace_a_competing_file() {
        let directory = TestDirectory::new();
        let snapshot = Snapshot {
            revision: 0,
            document: Document::new(64, 32).unwrap(),
        };
        let output = directory.0.join("01-main.svg");
        fs::write(&output, b"existing file").unwrap();

        assert!(snapshot.write_svg_for_board(&output, "main").is_err());
        assert_eq!(fs::read(&output).unwrap(), b"existing file");
        assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
    }

    #[test]
    fn rejects_a_directory_as_a_project_without_creating_a_lock() {
        let directory = TestDirectory::new();
        let path = directory.0.join("drawing.json");
        fs::create_dir(&path).unwrap();
        let file = ProjectFile::new(&path);
        assert!(matches!(file.read(), Err(ProjectError::InvalidPath(_))));
        assert!(matches!(
            file.update(None, ProjectEdit::Undo),
            Err(ProjectError::InvalidPath(_))
        ));
        assert!(!directory.0.join("drawing.json.liris-lock").exists());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_project_locks_even_when_the_target_is_missing() {
        let directory = TestDirectory::new();
        let path = directory.0.join("drawing.json");
        let target = directory.0.join("target");
        let lock = directory.0.join("drawing.json.liris-lock");
        let file = ProjectFile::new(&path);
        file.create(Document::new(40, 30).unwrap()).unwrap();
        assert!(!lock.exists(), "a finished command leaves no lock file");
        std::os::unix::fs::symlink(&target, &lock).unwrap();

        for target_exists in [false, true] {
            if target_exists {
                fs::write(&target, "keep").unwrap();
            }
            assert!(matches!(
                file.update(None, ProjectEdit::Undo),
                Err(ProjectError::InvalidPath(_))
            ));
            assert_eq!(target.exists(), target_exists);
        }
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep");
        assert_eq!(file.read().unwrap().revision, 0);
    }

    #[test]
    fn named_versions_keep_linked_picture_and_audio_after_history_eviction_and_pull() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("local.json");
        let file = ProjectFile::new(&path);
        let mut doc = Document::new(16, 12).unwrap();
        doc.edit(&[
            json!({"op":"set_timeline","fps":24,"frames":2}),
            json!({"op":"create","id":"counter","kind":"rectangle","x":4,"y":4,"width":8,"height":6}),
        ])
        .unwrap();
        file.create(doc).unwrap();
        let png = raster_png();
        let frames = [
            ("take01.png".into(), png.clone()),
            ("take02.png".into(), png),
        ];
        file.update(
            Some(0),
            ProjectEdit::place_sequence(&frames, "video", 0, 0.0, 0.0).unwrap(),
        )
        .unwrap();
        let wav = crate::audio::tests::tone(2, 48_000, 4_000);
        file.update(Some(1), ProjectEdit::place_wav(&wav, "cue", 0).unwrap())
            .unwrap();
        let original = file
            .update(
                Some(2),
                batch(vec![json!({"op":"link","id":"video","clip":"cue"})]),
            )
            .unwrap();
        file.update(
            Some(3),
            ProjectEdit::NamedVersion(ProjectVersionEdit::Create {
                id: "stage".into(),
                name: "Private local scene".into(),
            }),
        )
        .unwrap();
        assert_eq!(file.revision_history(Some(4)).unwrap().current, 3);
        assert_eq!(
            file.named_versions(Some(4)).unwrap().versions[0].captured_revision,
            3
        );
        file.update(
            Some(4),
            batch(vec![
                json!({"op":"unlink","id":"video"}),
                json!({"op":"remove_clip","id":"cue"}),
                json!({"op":"delete","id":"video"}),
            ]),
        )
        .unwrap();
        let mut revision = 5;
        for index in 0..=HISTORY {
            file.update(
                Some(revision),
                batch(vec![json!({
                    "op":"set","id":"counter","opacity":if index%2==0 {0.6} else {0.8}
                })]),
            )
            .unwrap();
            revision += 1;
        }
        let reopened = ProjectFile::new(&path);
        let persisted: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            persisted["versions"][0]["info"]["name"],
            "Private local scene"
        );
        let raster = persisted["assets"][0]["png"].as_str().unwrap();
        let audio = persisted["audio_assets"][0]["wav"].as_str().unwrap();
        let shared = reopened.export_shared_snapshot(revision).unwrap();
        let text = std::str::from_utf8(&shared).unwrap();
        assert!(!text.contains("Private local scene"));
        assert!(!text.contains(raster));
        assert!(!text.contains(audio));
        let shared_json: Value = serde_json::from_slice(&shared).unwrap();
        for key in ["versions", "assets", "audio_assets"] {
            assert!(shared_json.get(key).is_none(), "{key}");
        }
        let incoming = workspace.0.join("invalid-shared.json");
        assert!(
            ProjectFile::new(&incoming)
                .checkout_shared_snapshot(&fs::read(&path).unwrap())
                .is_err()
        );
        assert!(!incoming.exists());
        let copy = ProjectFile::new(workspace.0.join("checkout.json"));
        copy.checkout_shared_snapshot(&shared).unwrap();
        assert!(copy.named_versions(None).unwrap().versions.is_empty());
        let native_copy = workspace.0.join("native-copy.json");
        fs::copy(&path, &native_copy).unwrap();
        assert_eq!(
            ProjectFile::new(native_copy)
                .named_versions(None)
                .unwrap()
                .versions[0]
                .id,
            "stage"
        );

        let remote = ProjectFile::new(workspace.0.join("remote.json"));
        remote.create(Document::new(20, 20).unwrap()).unwrap();
        let directory = workspace.0.join("shared");
        fs::create_dir(&directory).unwrap();
        let sync = SyncFolder::open(fs::canonicalize(directory).unwrap()).unwrap();
        let published = sync
            .publish(
                &remote,
                "draft",
                SyncGuard {
                    if_revision: 0,
                    if_head: "empty".into(),
                    resolve: None,
                    allow_history: true,
                },
            )
            .unwrap();
        let head = published.comparison.head.unwrap();
        let pulled = sync
            .pull(
                &reopened,
                "draft",
                SyncGuard {
                    if_revision: revision,
                    if_head: head.token,
                    resolve: Some(SyncResolution::UseShared),
                    allow_history: false,
                },
            )
            .unwrap();
        revision = pulled.comparison.revision;
        assert_eq!(
            reopened.named_versions(Some(revision)).unwrap().versions[0].id,
            "stage"
        );
        let after_pull = reopened.read().unwrap().document.inspect();
        let restored = reopened
            .update(
                Some(revision),
                ProjectEdit::NamedVersion(ProjectVersionEdit::Restore { id: "stage".into() }),
            )
            .unwrap();
        assert_eq!(restored.document.inspect(), original.document.inspect());
        let undone = reopened
            .update(Some(restored.revision), ProjectEdit::Undo)
            .unwrap();
        assert_eq!(undone.document.inspect(), after_pull);
        assert_eq!(
            reopened.named_versions(None).unwrap().versions[0].name,
            "Private local scene"
        );

        let mut corrupt = persisted;
        corrupt["audio_assets"] = json!([]);
        let invalid = workspace.0.join("missing-audio.json");
        fs::write(&invalid, serde_json::to_vec(&corrupt).unwrap()).unwrap();
        assert!(ProjectFile::new(invalid).read().is_err());
    }

    #[test]
    fn named_version_writes_are_guarded_bounded_and_never_compact_unrelated_history() {
        let workspace = TestDirectory::new();
        let path = workspace.0.join("versions.json");
        let file = ProjectFile::new(&path);
        file.create(Document::new(16, 12).unwrap()).unwrap();
        file.update(
            Some(0),
            batch(vec![
                json!({"op":"create","id":"mark","kind":"rectangle","x":0,"y":0,"width":8,"height":8}),
            ]),
        )
        .unwrap();
        file.update(Some(1), ProjectEdit::Undo).unwrap();
        let version = || {
            ProjectEdit::NamedVersion(ProjectVersionEdit::Create {
                id: "draft".into(),
                name: "Draft".into(),
            })
        };
        let before = fs::read(&path).unwrap();
        assert!(matches!(
            file.update(None, version()),
            Err(ProjectError::InvalidEdit(_))
        ));
        assert!(matches!(
            file.update(Some(1), version()),
            Err(ProjectError::Conflict { .. })
        ));
        assert!(matches!(
            file.update_with_limit(Some(2), version(), before.len()),
            Err(ProjectError::ProjectTooLarge { .. })
        ));
        assert_eq!(fs::read(&path).unwrap(), before);
        file.update(Some(2), version()).unwrap();
        assert!(file.update(Some(3), version()).is_err());
        let redone = file.update(Some(3), ProjectEdit::Redo).unwrap();
        assert_eq!(redone.document.inspect()["layers"][0]["id"], "mark");
        let declined = fs::read(&path).unwrap();
        for edit in [
            ProjectVersionEdit::Delete {
                id: "draft".into(),
                confirm: false,
            },
            ProjectVersionEdit::Replace {
                id: "draft".into(),
                confirm: false,
            },
            ProjectVersionEdit::Rename {
                id: "draft".into(),
                name: "a".repeat(81),
            },
        ] {
            assert!(
                file.update(Some(4), ProjectEdit::NamedVersion(edit))
                    .is_err()
            );
            assert_eq!(fs::read(&path).unwrap(), declined);
        }
        file.update(
            Some(4),
            ProjectEdit::NamedVersion(ProjectVersionEdit::Rename {
                id: "draft".into(),
                name: "Retained".into(),
            }),
        )
        .unwrap();
        file.update(
            Some(5),
            ProjectEdit::NamedVersion(ProjectVersionEdit::Replace {
                id: "draft".into(),
                confirm: true,
            }),
        )
        .unwrap();
        let retained = file.named_versions(Some(6)).unwrap().versions.remove(0);
        assert_eq!(
            (
                retained.id.as_str(),
                retained.name.as_str(),
                retained.created_revision,
                retained.captured_revision
            ),
            ("draft", "Retained", 3, 5)
        );
        let restored = file
            .update(
                Some(6),
                ProjectEdit::NamedVersion(ProjectVersionEdit::Restore { id: "draft".into() }),
            )
            .unwrap();
        assert_eq!(restored.document.inspect()["layers"][0]["id"], "mark");
        file.update(
            Some(7),
            ProjectEdit::NamedVersion(ProjectVersionEdit::Delete {
                id: "draft".into(),
                confirm: true,
            }),
        )
        .unwrap();
        assert!(file.named_versions(Some(8)).unwrap().versions.is_empty());
        let mut revision = 8;
        for index in 0..MAX_PROJECT_VERSIONS {
            file.update(
                Some(revision),
                ProjectEdit::NamedVersion(ProjectVersionEdit::Create {
                    id: format!("kept-{index}"),
                    name: format!("Kept {index}"),
                }),
            )
            .unwrap();
            revision += 1;
        }
        let full = fs::read(&path).unwrap();
        assert!(file.update(Some(revision), version()).is_err());
        assert_eq!(fs::read(&path).unwrap(), full);
        assert_eq!(
            file.named_versions(Some(revision)).unwrap().versions.len(),
            MAX_PROJECT_VERSIONS
        );
    }
    #[test]
    fn clipboard_selection_carries_only_referenced_png_assets() {
        let workspace = TestDirectory::new();
        let source = ProjectFile::new(workspace.0.join("source.json"));
        let target = ProjectFile::new(workspace.0.join("target.json"));
        source.create(Document::new(60, 60).unwrap()).unwrap();
        target.create(Document::new(60, 60).unwrap()).unwrap();
        let png = raster_png();
        source
            .update(
                Some(0),
                ProjectEdit::place_png(&png, "tile", 4.0, 6.0).unwrap(),
            )
            .unwrap();
        let bundle = source.copy_selection(&["tile".into()], Some(1)).unwrap();
        let mut data: Value = serde_json::from_slice(&bundle).unwrap();
        assert_eq!(data["assets"].as_array().unwrap().len(), 1);
        let plan = target
            .preview_paste_selection(0, &bundle, [3.0, -2.0])
            .unwrap();
        assert_eq!(target.read().unwrap().revision, 0);
        assert_eq!(
            target.paste_selection(0, &bundle, [3.0, -2.0]).unwrap(),
            plan
        );
        let target_snapshot = target.read().unwrap();
        let layer = target_snapshot.document.inspect()["layers"][0].clone();
        let asset = layer["raster"]["asset"].as_str().unwrap();
        assert_eq!(asset, data["assets"][0]["asset"]);
        assert!(target_snapshot.document.raster_png(asset).is_some());
        data["assets"] = json!([]);
        assert!(
            target
                .paste_selection(1, &serde_json::to_vec(&data).unwrap(), [0.0, 0.0])
                .is_err()
        );
        assert_eq!(target.read().unwrap().revision, 1);
    }
}
