//! Editable vector documents with atomic changes and SVG export.

use std::{collections::HashSet, fmt::Write, sync::Arc};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

mod aaf;
mod animation_import;
pub use aaf::{
    AAF_EXCHANGE_MAX_BYTES, AAF_MAX_BYTES, AAF_MAX_MEDIA_BYTES, AafDestination, AafImport,
    AafMediaRequirement, AafOptions, AafSelection, AafTrackKind, read_aaf, read_aaf_exchange,
    resolve_aaf_exchange,
};
pub use animation_import::{ANIMATION_IMPORT_MAX_BYTES, AnimationImport, AnimationImportFormat};
mod animation_export;
mod area_render;
pub use area_render::{AreaRenderOptions, RENDER_MAX_AREAS, RenderArea, RenderedArea};
mod draw_animation_import;
pub use draw_animation_import::{
    DRAW_ANIMATION_MAX_BYTES, DrawAnimationFormat, PreparedDrawAnimation,
};
mod arrange;
mod artboards;
mod layer_comps;
use layer_comps::LayerComps;
pub use layer_comps::{
    LAYER_COMP_EXPORT_MAX_BYTES, LAYER_COMP_EXPORT_MAX_PIXELS, LayerCompExportEntry,
    LayerCompExportOptions, LayerCompImageFormat, LayerCompReport,
};
mod artboard_navigation;
mod artwork_views;
pub use artboard_navigation::{ArtboardDestination, Proof as ArtboardProof};
pub use artwork_views::{ArtworkView, ArtworkViewArea, ArtworkViewEdit};
mod artwork_guides;
mod video_guides;
use artwork_guides::ArtworkGuides;
pub use artwork_guides::{
    ArtworkGuide, ArtworkGuideEdit, GuideAnchor, GuideOrientation, GuidePosition, GuideSnap,
    GuideSnapRequest, ResolvedArtworkGuide,
};
use raster::sampler_points::{SamplerPoint, SamplerPointEdit};
use video_guides::VideoGuides;
pub use video_guides::{
    VIDEO_GUIDE_MAX_COUNT, VIDEO_GUIDE_MAX_INPUT, VIDEO_GUIDE_MAX_POSITION, VideoGuide,
    VideoGuideAxis, VideoGuideEdit, VideoGuideSettings, VideoGuideUnit,
};
mod audio;
pub use audio::MasteredFile;
pub use audio::analysis::{
    ANALYSIS_MAX_SECONDS, Analysis, AnalysisOptions, NoteTest, TestedNote, TimePoint,
};
pub use audio::mastering::{LoudnessTarget, Master};
pub use audio::{MIX_AUDITION_MAX_SECONDS, MixAuditionRange};
pub use audio::{
    audition_sample, consolidate, plugin_bounce, punch, roundtrip, stereo_review, strip_silence,
    take_timing, transients, waveform_sync,
};
mod batch;
mod boolean;
mod bounded_output;
mod bounds;
mod clipboard;
mod codecs;
mod components;
mod compound;
mod draw_appearance;
mod envelope;
mod selection_export;
use components::{ComponentEdit, ComponentLibrary};
use compound::{Compound, CompoundEdit};
use draw_appearance::{
    AppearanceEdit,
    effects::LiveEffect,
    pattern::{PatternFill, PatternTile},
};
pub use draw_appearance::{MAX_DRAW_EFFECTS, MAX_DRAW_PATTERNS};
pub use envelope::MAX_ENVELOPE_PINS;
mod color_tokens;
pub use codecs::{
    CODEC_INPUT_MAX_BYTES, CodecAudio, CodecMovie, CodecTools, Mp4Options, ProResOptions,
    ProResProfile, guard_media_tools,
};
mod pdf_file;
mod vector_pdf;
pub use color_tokens::{
    COLOR_EXPORT_MAX_BYTES, COLOR_IMPORT_MAX_BYTES, ColorFormat, MAX_COLOR_MODE_VALUES,
    MAX_COLOR_MODES,
};
use color_tokens::{ColorMode, ColorToken, PaintField};
pub use vector_pdf::PreparedVectorPdf;
mod docs;
pub use docs::ODS_MEDIA_TYPE;
pub use docs::XLSM_VBA_MAX_BYTES;
pub use docs::compare::{
    CompareGranularity, CompareInlineDecision, CompareInlineSelection,
    DOCS_COMPARE_MAX_INPUT_BYTES, DOCS_COMPARE_MAX_WORK, DocsCompareFormat,
};
pub use docs::find as report_find;
pub use docs::slides::arrange::{
    SlideAlignEdge, SlideArrangeTarget, SlideArrangement, SlideArrangementObject,
    SlideArrangementPlan, SlideDistributeAxis,
};
pub use docs::structure::{
    ReportStructureAction, ReportStructureBlock, ReportStructureLevel, ReportStructurePlan,
};
pub use docs::text_fragment::{TEXT_FRAGMENT_MAX_BYTES, TextFragment};
pub mod artwork_find;
pub use docs::pdf::bates as pdf_bates;
pub use docs::pdf::{
    PDF_IDENTITY_MAX_BYTES, PDF_IMPORT_MAX_BYTES, PDF_INSERT_MAX_POINTS, PDF_INSERT_MIN_POINTS,
    PDF_MAX_ANNOTATIONS, PDF_MAX_BOOKMARK_TITLE_BYTES, PDF_MAX_BOOKMARKS, PDF_MAX_FIELD_BYTES,
    PDF_MAX_FIELD_WIDGETS, PDF_MAX_FIELDS, PDF_MAX_LOCATIONS, PDF_MAX_NOTE_BYTES, PDF_MAX_PAGES,
    PDF_MAX_QUERY_BYTES, PDF_MAX_REDACTIONS, PDF_OCR_DEFAULT_DPI, PDF_PASSWORD_MAX_BYTES,
    PDF_REDACTION_DEFAULT_DPI, PDF_SIGNATURE_INPUT_MAX_BYTES, PdfFieldValue, PdfInput, PdfKind,
    PdfPassword, PreparedPdfOcr, pdf_ocr_status, pdf_security_status, verify_pdf_signatures,
};
use docs::pdf::{Pdf, PdfEdit, PdfPool, PdfRecord};
pub use docs::report::{
    ContentsEntry, ContentsLeader, ContentsRead, ReadingScript, ReadingUnit, Report, ReportAlign,
    ReportBlock, ReportContents, ReportFont, ReportLocations, ReportNumbering, ReportPage,
    ReportPageInfo, ReportPaper, ReportRead, ReportReference, ReportReferenceFormat,
    ReportResolution, ReportSection, ReportStyle, ReportTable, ReportWatermark, WatermarkTypeface,
};
mod gradient;
mod gradient_presets;
pub use gradient_presets::{GRADIENT_PRESET_MAX_BYTES, GradientPresetEdit, MAX_GRADIENT_PRESETS};
mod grid_split;
mod groups;
pub use grid_split::{DrawGridSplit, DrawGridSplitPlan, MAX_DRAW_GRID_AXIS, MAX_DRAW_GRID_CELLS};
mod object_blend;
use gradient::{Gradient, SvgPaintIds};
pub use gradient::{MAX_GRADIENT_REPEATS, MAX_GRADIENT_STOPS};
pub use object_blend::MAX_OBJECT_BLEND_STEPS;
mod mov_import;
pub use mov_import::MOV_IMPORT_MAX_BYTES;
mod fcpxml;
mod frame;
pub mod inspection;
mod interchange;
mod onion;
mod openraster;
mod photoshop;
pub use onion::{ONION_MAX_NEIGHBORS, OnionOptions, OnionRange};
pub use photoshop::{PHOTOSHOP_MAX_BYTES, PhotoshopFormat};
mod otio;
pub use interchange::{INTERCHANGE_MAX_BYTES, PreparedTimeline};
pub use openraster::ORA_MAX_BYTES;
use openraster::OpenRasterInfo;
pub use otio::OTIO_MAX_BYTES;
mod action_recipe;
pub mod photo_action;
pub use export_file::set_export_command;
pub use project::write_export;
pub use raster::{
    MASK_REFINE_MAX_PIXELS, MASK_REFINE_MAX_RADIUS, MASK_REFINE_MAX_ROUND_RADIUS, MaskRefinement,
    MaskRefinementFootprint, MaskRefinementPreview, MaskRefinementReport,
};
mod export_file;
mod extensions;
mod jpeg_render;
mod local_path;
mod operations;
pub use batch::{BatchErrors, change_label};
pub use operations::{audio_operations, check_operation, describe_operation, is_operation};
pub mod org;
mod path;
mod placement;
mod png_render;
pub mod preferences;
mod presentation;
mod project;
pub use action_recipe::{
    ACTION_MAX_BYTES, ActionPreview, ActionRecipe, ActionRecipeInfo, CapturedAction,
};
pub use extensions::{
    EXTENSION_MAX_BYTES, ExtensionError, ExtensionInfo, ExtensionManifest, ExtensionRegistry,
    ExtensionResult, ExtensionRun, RegistryView,
};
mod publication;
pub use publication::{
    ARTWORK_BATCH_MAX_BYTES, ARTWORK_BATCH_MAX_FILES, ARTWORK_BATCH_MAX_USES, ArtworkSelection,
    IDML_MAX_BYTES, IdmlReport, InDesignInspection, NativeArtworkBatchOptions, NativeCachedRaster,
    NativeCachedRasterInfo, NativeInDesignProvenance, PRESS_PROFILE_MAX_BYTES,
    PUBLICATION_ARTWORK_SOURCE_MAX_BYTES, PreparedIdml, PublicationBooklet, PublicationBookletKind,
    PublicationBookletOptions, PublicationBookletPage, PublicationBookletSide,
    PublicationDuplicate, PublicationEditionFormat, PublicationEditionOptions,
    PublicationEditionReport, PublicationNumberStyle, PublicationNumberedPage,
    PublicationNumbering, PublicationOverset, PublicationPressOptions, PublicationPressReport,
    PublicationProof, PublicationProofOptions, PublicationSection, PublicationSectionEdit,
    extract_indesign_cached_raster, inspect_indesign, inspect_indesign_page, is_indesign_binary,
};
use publication::{IndexEdit, Publication, PublicationEdit, StoryEdit};
pub use publication::{PUBLICATION_PACKAGE_MAX_BYTES, PublicationPackageOptions};
pub use raster::FootagePlacement;
pub use raster::ImportedImageCrop;
mod draw_color_edits;
mod draw_perspective;
mod draw_selection_sets;
mod draw_similar;
mod paste_boards;
pub use draw_color_edits::{DrawColorEdit, DrawColorReview};
use draw_perspective::DrawPerspective;
pub use draw_perspective::{
    DrawPerspectiveEdit, DrawPerspectiveGrid, DrawPlane, DrawProjection,
    MAX_PERSPECTIVE_PATH_COMMANDS,
};
pub use draw_similar::DRAW_SIMILAR_CRITERIA;
pub use paste_boards::{PasteBoardDestinations, PasteToArtboards};
mod design_sketch;
pub use design_sketch::{PreparedSketchDesign, SKETCH_DESIGN_MAX_BYTES, SketchDesignReport};
mod penpot;
mod prototype;
use penpot::LibraryOrigins;
pub use penpot::{LibraryRefreshReport, PENPOT_MAX_BYTES, PenpotReport, PreparedPenpot};
use prototype::{Interaction, PrototypeBoolean};
pub use prototype::{
    OverlayDismiss, PROTOTYPE_HTML_MAX_BOARDS, PROTOTYPE_HTML_MAX_BYTES, PROTOTYPE_HTML_MAX_PIXELS,
    PROTOTYPE_MAX_BOOLEANS, PROTOTYPE_MAX_CLICKS, PROTOTYPE_MAX_DELAY_MS, PROTOTYPE_MAX_EVENTS,
    PROTOTYPE_MAX_INTERACTIONS, PROTOTYPE_MAX_OVERLAYS, PrototypeEvent, PrototypeStep,
    Trigger as PrototypeTrigger,
};
use raster::depth::{DepthEdit, DepthPhoto};
pub use raster::depth::{DepthExport, DepthFormat, PHOTO_DEPTH_MAX_BYTES};
mod raster;
pub use raster::dimensions::{
    DensityUnit, PHOTO_MAX_PPI, PHOTO_MIN_PPI, PHOTO_PERSPECTIVE_MAX_COORDINATE,
    PhotoDimensionEdit, PhotoDimensions, PhotoInterpolation, PhotoLensEdge, PhotoLensReport,
    PhotoPerspectiveCrop, PhotoPerspectiveReport, PhotoRadialLens, PhotoResolution, PrintDensity,
};
pub use raster::{
    ASSET_VARIANT_MAX_BYTES, AssetLinkEdit, AssetLinkReview, AssetVariant, LinkedAsset,
    PreparedLinkedAsset, SlotEdit, SlotFit, VariantPreview,
};
pub mod episode;
pub mod recordings;
pub mod render_queue;
pub use raster::{
    MASK_FEATHER_MAX, PHOTO_REPAIR_CONTEXT_MAX, PHOTO_REPAIR_CONTEXT_MIN, PHOTO_REPAIR_METHODS,
};
pub use raster::{MAX_PHOTO_REPAIR_PROTECTED_AREAS, RepairAreaDetails, RepairProtection};
pub use raster::{PreparedSmart, SMART_SOURCE_MAX_BYTES, SmartStackMode};
mod sculpt;
mod sketch;
mod stencil;
pub use sculpt::SculptTextureRay;
pub use sculpt::procedural::MATERIAL_BRANCH_MAX_BYTES;
pub use sculpt::procedural::sbs::{MAX_SBS_BYTES, MaterialSbsImport};
pub use sculpt::procedural::{MaterialApply, MaterialOutput, MaterialPreview, PreviewMesh};
use sculpt::procedural::{MaterialEdit, MaterialGraph};
pub use sculpt::texture::TextureLayerPoint;
use sketch::{Sketch, SketchEdit};
pub use sketch::{
    SketchBoundaryKind, SketchBoundaryRequest, SketchCornerRequest, SketchCornerTreatment,
    SketchOffsetRequest, SketchUnit, SketchWindowMode, SketchWindowMoveRequest,
    SketchWindowRequest,
    dxf::{MAX_DXF_BYTES, SketchDxfImport},
};
pub use stencil::{
    MAX_STENCIL_COMMANDS, MAX_STENCIL_CONTOURS, MAX_STENCIL_INPUT_BYTES, MAX_STENCIL_KERF_MM,
    MAX_STENCIL_KERF_VERTICES, MAX_STENCIL_MAP_COLUMNS, MAX_STENCIL_MAP_SVG_BYTES,
    MAX_STENCIL_PIXELS, MAX_STENCIL_SHEETS, MAX_STENCIL_SVG_BYTES, STENCIL_DEFAULT_DPI,
    STENCIL_DEFAULT_THRESHOLD, STENCIL_FLATTEN_MM, STENCIL_MAP_DEFAULT_COLUMNS, StencilKerfMode,
    StencilPrintProofSpec, StencilProduction, StencilTiles,
};
use stencil::{Stencil, StencilEdit};
mod ink;
pub use ink::MAX_PROFILE_STOPS;
mod stroke_style;
mod svg_import;
pub use stroke_style::MAX_STROKE_DASHES;
use stroke_style::StrokeStyle;
mod timeline;
mod video_adjustment;
mod whole;
pub use video_adjustment::MAX_VIDEO_ADJUSTMENTS;
mod typography;
pub use animation_export::{
    ANIMATION_MAX_FRAMES, ANIMATION_MAX_PIXELS, APNG_MAX_BYTES, AnimationExport, AnimationOptions,
    CONTACT_SHEET_MAX_FRAMES, ContactSheet, ContactSheetOptions, GIF_MAX_BYTES, GIF_MAX_FPS,
    GIF_MAX_LOOPS, LOTTIE_MAX_BYTES, LottieMode, MOV_MAX_BYTES, MovAudioTrack, RENDER_MAX_JOBS,
    SPRITE_SHEET_MAX_PADDING, SPRITE_SHEET_MAX_ZIP_BYTES, SpriteSheet, SpriteSheetExport,
    SpriteSheetOptions, WEBP_MAX_BYTES, WEBP_MAX_LOOPS, WebpDirection, WebpExport,
    default_render_jobs,
};
use arrange::Arrange;
pub use artboards::Artboard;
use artboards::BoardPatch;
pub use audio::{
    AIFF_IMPORT_MAX_BYTES, AUDIO_EXPORT_MAX_BYTES, AUDIO_MAX_CLIPS, AUDIO_MAX_END,
    AUDIO_MAX_GAIN_DB, AUDIO_MIN_GAIN_DB, BEAT_SAMPLE_MAX_BYTES, BeatSample, BeatSampleOptions,
    ClipSettings, FLAC_IMPORT_MAX_BYTES, INSTRUMENT_MAX_LAYERS, MAX_MIX_BUSES, MAX_MIX_SENDS,
    MIDI_CAPTURE_MAX_BYTES, MIDI_CAPTURE_MAX_EVENTS, MIDI_IMPORT_MAX_BYTES, MIDI_MAX_BYTES,
    MIXER_MAX_ECHO_MS, MIXER_MAX_KEYS, MIXER_MAX_LOW_PASS_HZ, MIXER_MAX_RENDER_WORK,
    MIXER_MIN_LOW_PASS_HZ, MidiCapture, MidiDrums, MidiImport, MidiImportGroup, MidiImportSummary,
    MidiOptions, MidiRecording, MidiSplit, MidiSplitMode, MidiTiming, MonitorFilterPlan,
    MonitorMeter, MonitorOptions, PCM_CAPTURE_FORMATS, PCM_CAPTURE_MAX_BYTES, PCM_CAPTURE_MAX_RATE,
    PCM_CAPTURE_MIN_RATE, PcmCapture, RECORDING_MAX_SECONDS, SEQUENCE_MAX_BARS,
    SEQUENCE_MAX_EVENT_FRAMES, SEQUENCE_MAX_EXPANDED_EVENTS, SEQUENCE_MAX_INSTRUMENTS,
    SEQUENCE_MAX_NAME_BYTES, SEQUENCE_MAX_NOTES, SEQUENCE_MAX_PATTERNS, SEQUENCE_MAX_PLACEMENTS,
    SEQUENCE_TICKS_PER_BAR, SEQUENCE_TICKS_PER_QUARTER, STEMS_MAX_BYTES, STEMS_MAX_WAV_BYTES,
    SamplePlayback, StemsGroup, StemsOptions, TEMPO_MAX_POINTS, VOICE_MAX_NAME_BYTES,
    WAV_IMPORT_MAX_BYTES, WavDepth, mixer_effect_catalog,
};
use audio::{Audio, FadeShape, FadeSide, WavePool, WaveRecord, WaveRecords};
use boolean::BooleanMode;
pub use bounds::{Bounds, ViewBounds};
pub use clipboard::{MAX_SELECTION_BYTES, PastedSelection};
pub use docs::{
    DELIMITED_IMPORT_MAX_BYTES, DOCX_IMPORT_MAX_BYTES, Delimiter, GRID_MAX_CELLS,
    GRID_MAX_CHART_CATEGORIES, GRID_MAX_CHART_LABEL_CHARS, GRID_MAX_CHART_SERIES,
    GRID_MAX_CHART_TITLE_BYTES, GRID_MAX_CHARTS, GRID_MAX_COLUMNS, GRID_MAX_DECIMALS,
    GRID_MAX_INPUT_BYTES, GRID_MAX_PIVOTS, GRID_MAX_ROWS, GRID_MAX_SHEETS, GRID_MAX_STYLED_CELLS,
    GRID_MAX_TABLE_HEADER_BYTES, GRID_MAX_TABLE_NAME_BYTES, GRID_MAX_TABLES,
    GRID_MAX_TOTAL_INPUT_BYTES, GRID_TABLE_STYLES, MAX_DECK_TEXT_BYTES, MAX_SLIDE_FIELD_BYTES,
    MAX_SLIDE_TITLE_BYTES, MAX_SLIDES, MergeFormat, MergeRecipientQuery, OUTLINE_MAX_BYTES,
    PDF_MAX_BYTES, PPTX_IMPORT_MAX_BYTES, PPTX_MAX_BYTES, PhotoSlideLayout, PhotoSlidesOptions,
    PowerPointFormat, SLIDE_AV_MAX_BYTES, SLIDE_GIF_MAX_SECONDS, SLIDE_GIF_MAX_WIDTH,
    SLIDE_GIF_MIN_SECONDS, SLIDE_GIF_MIN_WIDTH, SLIDE_IMAGE_MAX_SCALE, SLIDE_IMAGES_MAX_BYTES,
    SLIDE_IMAGES_MAX_PIXELS, SLIDE_PICTURE_MAX_BYTES, SlideGifInfo, SlideGifOptions,
    SlideImageFormat, SlideImagesOptions, SlidePaper, SlidePdfInfo, SlidePdfLayout,
    SlidePdfOptions, SlideTimingEdit, TXT_IMPORT_MAX_BYTES, XLSX_IMPORT_MAX_BYTES,
};
use docs::{Docs, GridInput, Marks, ParagraphStyle, Run};
pub use docs::{PhotoContactSheetOptions, PhotoContactSheetPaper, PhotoContactSheetPlan};
use groups::{Group, Matrix};
use ink::points::PointPath;
pub use jpeg_render::{JPEG_DEFAULT_QUALITY, JPEG_MAX_BYTES};
use path::PathData;
pub use path::{
    MAX_ENDPOINT_COMMANDS, MAX_OUTLINE_OUTPUT_COMMANDS, MAX_OUTLINE_SOURCE_COMMANDS,
    MAX_SIMPLIFY_PATH_COMMANDS, MAX_SUBDIVISION_OUTPUT_COMMANDS, MAX_SUBDIVISION_SOURCE_COMMANDS,
    PathAnchorInsertion, PathAnchorPlan, PathEndpointEdit, PathSimplification, SimplifyPathOptions,
    StrokeOutline,
};
pub use png_render::monitor::{MonitorChannel, VideoMonitorOptions, VideoMonitorReport};
pub use png_render::scopes::{ScopeAlpha, VIDEO_SCOPE_MAX_COLUMNS, VideoScopes};
pub use png_render::snapshot::{VIDEO_SNAPSHOT_MAX_BYTES, VideoFrameSnapshot, VideoSnapshotView};
pub use png_render::{
    PNG_MAX_DIMENSION, PNG_MAX_PIXELS, PNG_MAX_SCALE, PNG_MAX_SURFACE_BYTES, PNG_MIN_SCALE,
};
use presentation::Blend;
pub use presentation::{BLEND_MODES, MAX_DISPLAY_NAME_BYTES};
pub use project::{
    EditBatch, MAX_FILE_BYTES, MAX_PROJECT_VERSIONS, PROJECT_HANDOFF_MAX_BYTES, ProjectEdit,
    ProjectError, ProjectFile, ProjectHandoff, ProjectPngCache, ProjectVersion, ProjectVersionEdit,
    ProjectVersions, RevisionComparison, RevisionHistory, RevisionJump, RevisionLayer,
    SharedSnapshotInfo, Snapshot, SyncComparison, SyncError, SyncFolder, SyncGuard, SyncHead,
    SyncResolution, SyncResult, SyncState, inspect_shared_snapshot,
};
use raster::{
    Adjustment, AssetRecord, Assets, BlankRaster, CloneStroke, MaskOrigin, Raster, RepairStroke,
    SampleMode, Stroke,
};
pub use raster::{
    JPEG_IMPORT_MAX_BYTES, PHOTO_IMPORT_MAX_BATCH_BYTES, PHOTO_MAX_ALBUMS,
    PHOTO_MAX_DEVELOP_VARIANTS, PHOTO_MAX_FILTERS, PHOTO_MAX_LIBRARY_DEVELOP_VARIANTS,
    PHOTO_MAX_LOCAL_COMPONENTS, PHOTO_MAX_LOCAL_MASKS, PHOTO_MAX_MASK_COMPONENTS,
    PHOTO_MAX_MASK_WORK, PHOTO_MAX_NAME_CHARS, PHOTO_MAX_PHOTOS, PHOTO_MAX_TONE_POINTS,
    PHOTO_PRINT_MAX_CELLS, PHOTO_PRINT_MAX_PAGES, PHOTO_PRINT_MAX_TEMPLATES,
    PHOTO_PRINT_TEMPLATE_MAX_BYTES, PHOTO_XMP_MAX_BYTES, PHOTO_XMP_MAX_TARGETS,
    PNG_IMPORT_MAX_BYTES, PNG_MAX_FOOTAGE_ASSETS, PNG_MAX_STATIC_ASSETS, PhotoCatalogCropEdit,
    PhotoDevelopmentEdit, PhotoExportFormat, PhotoLocalMask, PhotoOpticsEdit, PhotoPrintCell,
    PhotoPrintEdit, PhotoPrintFit, PhotoPrintLayout, PhotoPrintMargins, PhotoPrintPaper,
    PhotoPrintRect, PhotoPrintSettings, PhotoPrintStack, PhotoPrintTemplate, PhotoQuery,
    PhotoToneCurve, PhotoXmpEdit, PhotoXmpScope, SEQUENCE_MAX_BYTES, SEQUENCE_MAX_FRAMES,
    SEQUENCE_MAX_PIXELS, SEQUENCE_MIN_FRAMES,
};
pub use raster::{
    PHOTO_COLLECTION_MAX_BYTES, PHOTO_COLLECTION_MAX_EDGE, PHOTO_COLLECTION_MAX_OUTPUT_PIXELS,
    PHOTO_COLLECTION_MAX_PHOTOS, PHOTO_COLLECTION_MAX_SOURCE_PIXELS, PhotoCollectionReview,
    PhotoCollectionRow, PhotoCollectionSpec, PhotoCollectionStatus,
};
pub use raster::{PHOTO_EXPORT_MAX_PRESETS, PhotoExportDefaults};
pub use raster::{
    PHOTO_FIELD_CAPTION_LIMIT, PHOTO_FIELD_KEYWORD_LIMIT, PHOTO_FIELD_TEXT_LIMIT,
    PHOTO_FIELDS_MAX_KEYWORDS, PHOTO_FIELDS_MAX_TARGETS, PhotoCatalogFieldEdit,
};
pub use raster::{
    PHOTO_MASK_EFFECT_MAX_PRESETS, PHOTO_MASK_EFFECT_MAX_TARGETS, PhotoMaskEffectApply,
};
pub use raster::{
    PHOTO_MAX_SMART_ALBUMS, PHOTO_SMART_MAX_DEPTH, PHOTO_SMART_MAX_NODES, PHOTO_SMART_MAX_TEXT,
    PhotoSmartAlbumEdit,
};
pub use raster::{PHOTO_MAX_STACKS, PHOTO_STACK_MAX_MEMBERS, PhotoStackEdit};
pub use raster::{PHOTO_MAX_TRASH, PhotoTrashEdit};
pub use raster::{PHOTO_SYNC_MAX_TARGETS, PhotoCatalogSync};
pub use sculpt::animation as sculpt_animation;
pub use sculpt::components as sculpt_components;
pub use sculpt::density as sculpt_density;
pub use sculpt::geometry as sculpt_geometry;
pub use sculpt::lighting as sculpt_lighting;
pub use sculpt::modifiers as sculpt_modifiers;
pub use sculpt::motion_review::{
    MAX_MOTION_REVIEW_CELL_SIDE, MAX_MOTION_REVIEW_PIXELS, MAX_MOTION_REVIEW_SAMPLES,
    SculptMotionReview, SculptMotionReviewOptions, SculptMotionReviewReport,
};
pub use sculpt::organic as sculpt_organic;
pub use sculpt::physics as sculpt_physics;
pub use sculpt::rigging as sculpt_rigging;
pub use sculpt::scene as sculpt_scene;
pub use sculpt::{
    AddedClip, AddedClips, AnimatedGlbImportSummary, AnimatedGlbRange, AnimatedSceneGlbExport,
    AnimatedSceneGlbSummary, ClipPlacement, DECAL_SOURCE_MAX_BYTES, GLB_MAX_BYTES, GlbPlacement,
    MaterialSurface, MeshMapPlacement, ModelClip, ModelObject, ModelReport, OBJ_IMPORT_MAX_BYTES,
    ObjPlacement, SCULPT_BAKE_DEFAULT_RAYS, SCULPT_BAKE_DEFAULT_SIZE,
    SCULPT_BAKE_DETAIL_DEFAULT_DISTANCE, SCULPT_BAKE_MAX_DISTANCE, SCULPT_BAKE_MAX_RAYS,
    SCULPT_BAKE_MAX_SIZE, SCULPT_BAKE_MIN_SIZE, SCULPT_BAKE_RAY_BUDGET, SCULPT_MESH_MAP_MAX_BYTES,
    SCULPT_MESH_MAP_MAX_COUNT, SCULPT_MESH_MAP_MAX_DIMENSION, SCULPT_PNG_MAX_DIMENSION,
    SCULPT_PNG_MAX_PIXELS, SCULPT_TEXTURE_MAX_COUNT, SCULPT_TEXTURE_MAX_DIMENSION,
    SCULPT_TEXTURE_MAX_LAYERS, SCULPT_TEXTURE_MAX_PIXELS, SCULPT_TEXTURE_MAX_TILE, SceneGlbExport,
    SceneGlbSummary, SculptBakeCoverage, SculptBakeMap, SculptBakeOptions, SculptBakeProjection,
    SculptCameraFit, SculptDetailSource, SculptExportKind, SculptExportedCharacter, SculptEye,
    SculptInk, SculptMeshMap, SculptRenderOptions, SkippedFeature, TexturePlacement, TextureWrap,
    USD_MAX_BYTES, USDZ_MAX_BYTES, is_valid_sculpt_material_name,
};
use sculpt::{MeshPatch, MeshPool, MeshRecord, Sculpt};
pub use selection_export::{SelectionExportFormat, SelectionExportRequest, SelectionExportReview};
use timeline::captions::CaptionTracks;
pub use timeline::captions::{
    CaptionFormat, CaptionGesture, CaptionGestureKind, CaptionGesturePlan, MAX_CAPTION_BYTES,
    MAX_CAPTION_CUES, MAX_CAPTION_TEXT, MAX_CAPTION_TRACKS,
};
pub use timeline::clip_labels::presets as clip_label_presets;
pub use timeline::controller::{
    MAX_CONTROLLER_COORDINATE, MAX_CONTROLLER_KEYS, MAX_CONTROLLER_LINKS, MAX_MOTION_CONTROLLERS,
};
pub use timeline::cuts::gaps::{
    CloseVideoGap, VideoGap, VideoGapMove, VideoGapPlan, VideoGapScope, VideoGaps,
};
pub use timeline::cuts::range::{VideoRangeEdit, VideoRangeMode};
pub use timeline::frame_hold::{VideoFrameHold, VideoFrameHoldAudio, VideoFrameHoldReview};
pub use timeline::grade_library::{ClipGradePreset, GRADE_PRESET_MAX_BYTES};
pub use timeline::markers::{
    MAX_TIMELINE_MARKERS, TimelineMarker, TimelineMarkerEdit, TimelineMarkerKind,
    TimelineMarkerPatch,
};
pub use timeline::motion_scene::{MOTION_MAX_KEYS, MOTION_MAX_LAYERS, MOTION_MAX_PIXELS};
pub use timeline::multicam::{MULTICAM_MAX_ANGLES, MULTICAM_MAX_CUTS, MULTICAM_MAX_PIXELS};
pub use timeline::replace_picture::{PictureReplacement, PictureReplacementView};
use timeline::saved_tracks::{AddTrack, SavedTracks, SetTrack};
pub use timeline::scene_detection::{
    MAX_SCENE_CUTS, SceneCut, SceneDetectionEdit, SceneDetectionOptions, SceneDetectionPlan,
    SceneOutput, SceneSegment,
};
pub use timeline::symbols::scenes::MAX_DRAW_SCENES;
use timeline::symbols::{Instance, SymbolLibrary, scenes::DrawScenes};
pub use timeline::symbols::{
    MAX_COMPOSITION_PIXELS, MAX_SYMBOL_DEPTH, MAX_SYMBOL_FRAMES, MAX_SYMBOL_NODES, MAX_SYMBOLS,
};
pub use timeline::velocity::{
    MAX_POSITION_SPEED, MIN_VELOCITY_INFLUENCE, PositionVelocity, PositionVelocityPlan,
};
pub use timeline::{
    AUDIO_KEY_MAX_FRAMES, AudioKeyChannel, AudioKeyFrame, AudioKeyOptions, AudioKeyPlan,
    AudioKeyProperty, AudioKeyRequest,
};
pub use timeline::{
    DrawKeyShift, DrawKeyShiftReport, MAX_SHIFT_DRAW_KEYS, VideoKeyPaste, VideoKeyPasteReport,
    VideoKeyReverse, VideoKeyReverseReport,
};
use timeline::{KeyEasing, KeyProperty, Keyframe, Timeline};
pub use timeline::{
    LevelCapture, LevelControl, LevelControlEdit, LevelLink, LevelProperty, MAX_LEVEL_CONTROL_ROWS,
    MAX_LEVEL_CONTROLS,
};
pub use timeline::{
    POINT_TRACK_MAX_FRAMES, PointTrackApplication, PointTrackOptions, PointTrackPlan,
    PointTrackRequest,
};
pub use timeline::{
    TimelineClock, VIDEO_MAX_TRACKS_PER_KIND, VIDEO_TRACK_MAX_NAME_CHARS, VideoAudioRange,
    VideoSeekMatch, VideoSeekOptions, VideoSeekResult, VideoSeekTarget,
};
pub use timeline::{VideoAttributePaste, clip_grade::ClipGradeEdit};
pub use typography::FONT_SESSION_MAX_FACES;
use typography::{
    AddFont, AddFontCollection, AddFontFamily, AddText, FontCollection, FontPool, FontRecord,
    LayoutValidation, SetFontCollection, SetText, TextOnPath, Typography,
};
pub use typography::{
    FONT_COLLECTION_DEFAULT_COLOR, FONT_COLLECTION_MAX_NAME_CHARS, FONT_DEFAULT_SAMPLE,
    FONT_IMPORT_MAX_BYTES, FONT_MAX_BYTES, FONT_MAX_COLLECTIONS, FONT_MAX_PROJECT_BYTES,
    FONT_MAX_PROJECT_FACES, FONT_MAX_VARIATION_AXES, FONT_SAMPLE_MAX_CHARS, FontAxes, TextReport,
    inspect_font, preview_font, preview_font_with_axes, validate_font_sample,
};

#[derive(Clone, Debug, Deserialize)]
#[serde(try_from = "DocumentData")]
pub struct Document {
    width: f64,
    height: f64,
    layers: Vec<Layer>,
    groups: Vec<Group>,
    components: ComponentLibrary,
    penpot_libraries: LibraryOrigins,
    compounds: std::collections::BTreeMap<String, Compound>,
    patterns: std::collections::BTreeMap<String, PatternTile>,
    gradient_presets: Vec<gradient_presets::Preset>,
    artboards: Option<Vec<Artboard>>,
    prototype_booleans: Vec<PrototypeBoolean>,
    interactions: Vec<Interaction>,
    color_tokens: Vec<ColorToken>,
    color_modes: Vec<ColorMode>,
    active_color_mode: Option<String>,
    board_color_modes: std::collections::BTreeMap<String, String>,
    openraster: Option<OpenRasterInfo>,
    timeline: Option<Timeline>,
    timeline_markers: Vec<TimelineMarker>,
    symbols: Option<Arc<SymbolLibrary>>,
    draw_scenes: Option<DrawScenes>,
    symbol_frame: Option<u32>,
    tracks: Option<Arc<SavedTracks>>,
    captions: Option<Arc<CaptionTracks>>,
    recordings: Arc<[recordings::RecordingSource]>,
    /// The folder of the recordings, relative to the project file.
    media_root: Option<String>,
    episode: Option<Arc<episode::Episode>>,
    multicam: Option<Arc<timeline::multicam::Multicam>>,
    multicam_frame: Option<timeline::multicam::RenderedFrame>,
    motion_scene: Option<Arc<timeline::motion_scene::MotionScene>>,
    motion_frame: Option<timeline::motion_scene::MotionFrame>,
    motion_controllers: Option<Arc<timeline::controller::Controllers>>,
    expressions: Arc<std::collections::BTreeMap<String, timeline::expression::LayerExpressions>>,
    level_controls: Arc<std::collections::BTreeMap<String, LevelControl>>,
    draw_perspective: Option<DrawPerspective>,
    artwork_views: Vec<ArtworkView>,
    artwork_guides: Arc<ArtworkGuides>,
    video_guides: VideoGuides,
    photo_sampler_points: Vec<SamplerPoint>,
    layer_comps: Arc<LayerComps>,
    expression_blur: std::collections::BTreeMap<String, f64>,
    selection: Option<String>,
    assets: Assets,
    audio: Option<Audio>,
    audio_assets: WavePool,
    docs: Option<Docs>,
    pdf: Option<Arc<Pdf>>,
    pdf_assets: PdfPool,
    sculpt: Option<Sculpt>,
    sculpt_scene: Option<Arc<sculpt_scene::Scene>>,
    sculpt_animation: Option<Arc<sculpt_animation::SculptAnimation>>,
    sculpt_frame_bounds: Option<sculpt::Bounds>,
    sculpt_physics: Option<Arc<sculpt_physics::SculptPhysics>>,
    sculpt_physics_bake: Option<Arc<sculpt_physics::PhysicsCache>>,
    sculpt_lighting: Option<Arc<sculpt_lighting::Lighting>>,
    sculpt_cameras: Vec<sculpt::camera::NamedCamera>,
    sketch: Option<Arc<Sketch>>,
    stencil: Option<Arc<Stencil>>,
    publication: Option<Publication>,
    material_graph: Option<Arc<MaterialGraph>>,
    mesh_assets: MeshPool,
    font_assets: FontPool,
    raw_assets: raster::RawPool,
    depth_photo: Option<DepthPhoto>,
    print_density: Option<PrintDensity>,
    smart_assets: raster::SmartPool,
    font_collections: Vec<FontCollection>,
    font_labels: typography::FontLabels,
    photo_library: raster::PhotoLibrary,
    inspection: Option<Arc<inspection::Evidence>>,
    project_preferences: preferences::ProjectPreferences,
    photo_actions: Arc<photo_action::Library>,
    draw_selection_sets: Arc<draw_selection_sets::Library>,
    clip_label_presets: Arc<timeline::clip_labels::presets::LabelPresets>,
    /// Opens linked footage while this document renders. Never saved.
    media: Option<Arc<codecs::footage::FootageMedia>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DocumentData {
    width: f64,
    height: f64,
    layers: Vec<Layer>,
    #[serde(default)]
    groups: Vec<Group>,
    #[serde(default)]
    components: ComponentLibrary,
    #[serde(default)]
    penpot_libraries: LibraryOrigins,
    #[serde(default)]
    compounds: std::collections::BTreeMap<String, Compound>,
    #[serde(default)]
    patterns: std::collections::BTreeMap<String, PatternTile>,
    #[serde(default)]
    gradient_presets: Vec<gradient_presets::Preset>,
    #[serde(default, deserialize_with = "present")]
    artboards: Option<Vec<Artboard>>,
    #[serde(default)]
    prototype_booleans: Vec<PrototypeBoolean>,
    #[serde(default)]
    interactions: Vec<Interaction>,
    #[serde(default)]
    color_tokens: Vec<ColorToken>,
    #[serde(default)]
    color_modes: Vec<ColorMode>,
    #[serde(default, deserialize_with = "present")]
    active_color_mode: Option<String>,
    #[serde(default)]
    board_color_modes: std::collections::BTreeMap<String, String>,
    #[serde(default, deserialize_with = "present")]
    openraster: Option<OpenRasterInfo>,
    #[serde(default, deserialize_with = "present")]
    timeline: Option<Timeline>,
    #[serde(default)]
    timeline_markers: Vec<TimelineMarker>,
    #[serde(default, deserialize_with = "present")]
    symbols: Option<SymbolLibrary>,
    #[serde(default, deserialize_with = "present")]
    draw_scenes: Option<DrawScenes>,
    #[serde(default, deserialize_with = "present")]
    tracks: Option<SavedTracks>,
    #[serde(default, deserialize_with = "present")]
    captions: Option<CaptionTracks>,
    #[serde(default)]
    recordings: Vec<recordings::RecordingSource>,
    #[serde(default, deserialize_with = "present")]
    media_root: Option<String>,
    #[serde(default)]
    recording_transcripts: std::collections::BTreeMap<String, String>,
    #[serde(default, deserialize_with = "present")]
    episode: Option<episode::Episode>,
    #[serde(default, deserialize_with = "present")]
    multicam: Option<timeline::multicam::Multicam>,
    #[serde(default, deserialize_with = "present")]
    motion_scene: Option<timeline::motion_scene::MotionScene>,
    #[serde(default)]
    motion_controllers: Option<timeline::controller::Controllers>,
    #[serde(default)]
    expressions: std::collections::BTreeMap<String, timeline::expression::LayerExpressions>,
    #[serde(default)]
    level_controls: std::collections::BTreeMap<String, LevelControl>,
    #[serde(default, deserialize_with = "present")]
    draw_perspective: Option<DrawPerspective>,
    #[serde(default)]
    artwork_views: Vec<ArtworkView>,
    #[serde(default)]
    artwork_guides: ArtworkGuides,
    #[serde(default)]
    video_guides: VideoGuides,
    #[serde(default)]
    photo_sampler_points: Vec<SamplerPoint>,
    #[serde(default)]
    layer_comps: LayerComps,
    selection: Option<String>,
    #[serde(default)]
    assets: Vec<AssetRecord>,
    #[serde(default, deserialize_with = "present")]
    audio: Option<Audio>,
    #[serde(default)]
    audio_assets: Vec<WaveRecord>,
    #[serde(default, deserialize_with = "present")]
    docs: Option<Docs>,
    #[serde(default, deserialize_with = "present")]
    pdf: Option<Pdf>,
    #[serde(default)]
    pdf_assets: Vec<PdfRecord>,
    #[serde(default, deserialize_with = "present")]
    sculpt: Option<Sculpt>,
    #[serde(default, deserialize_with = "present")]
    sculpt_scene: Option<sculpt_scene::Scene>,
    #[serde(default, deserialize_with = "present")]
    sculpt_animation: Option<sculpt_animation::SculptAnimation>,
    #[serde(default, deserialize_with = "present")]
    sculpt_physics: Option<sculpt_physics::SculptPhysics>,
    #[serde(default, deserialize_with = "present")]
    sculpt_physics_bake: Option<sculpt_physics::PhysicsCache>,
    #[serde(default, deserialize_with = "present")]
    sculpt_lighting: Option<sculpt_lighting::Lighting>,
    #[serde(default)]
    sculpt_cameras: Vec<sculpt::camera::NamedCamera>,
    #[serde(default, deserialize_with = "present")]
    sketch: Option<Sketch>,
    #[serde(default, deserialize_with = "present")]
    stencil: Option<Stencil>,
    #[serde(default, deserialize_with = "present")]
    publication: Option<Publication>,
    #[serde(default, deserialize_with = "present")]
    material_graph: Option<MaterialGraph>,
    #[serde(default)]
    mesh_assets: Vec<MeshRecord>,
    #[serde(default)]
    font_assets: Vec<FontRecord>,
    #[serde(default, deserialize_with = "raster::deserialize_raw_records")]
    raw_assets: Vec<raster::RawRecord>,
    #[serde(default, deserialize_with = "present")]
    depth_photo: Option<DepthPhoto>,
    #[serde(default, deserialize_with = "present")]
    print_density: Option<PrintDensity>,
    #[serde(default)]
    smart_assets: Vec<raster::SmartRecord>,
    #[serde(default, deserialize_with = "typography::deserialize_collections")]
    font_collections: Vec<FontCollection>,
    #[serde(default)]
    font_labels: typography::FontLabels,
    #[serde(default)]
    photo_library: raster::PhotoLibrary,
    #[serde(default)]
    inspection: Option<inspection::Evidence>,
    #[serde(default)]
    project_preferences: preferences::ProjectPreferences,
    #[serde(default)]
    photo_actions: photo_action::Library,
    #[serde(default)]
    draw_selection_sets: draw_selection_sets::Library,
    #[serde(default)]
    clip_label_presets: timeline::clip_labels::presets::LabelPresets,
}

struct AssetStores<'a> {
    assets: &'a Assets,
    audio_assets: &'a WavePool,
    mesh_assets: &'a MeshPool,
    font_assets: &'a FontPool,
    raw_assets: &'a raster::RawPool,
    smart_assets: &'a raster::SmartPool,
    pdf_assets: &'a PdfPool,
}

impl TryFrom<DocumentData> for Document {
    type Error = String;

    fn try_from(data: DocumentData) -> Result<Self, Self::Error> {
        Self::from_data(data, None)
    }
}

impl Document {
    /// Writes a copy that a later process renders. Large sounds go to `folder`.
    pub(crate) fn to_snapshot(&self, folder: &std::path::Path) -> Result<Vec<u8>, String> {
        let mut view = self.view(true);
        if self.audio_assets.needs_files() {
            self.audio_assets.save_files(folder)?;
            view.audio_assets = Some(self.audio_assets.records(true));
        }
        serde_json::to_vec(&view).map_err(|error| error.to_string())
    }

    pub(crate) fn from_snapshot(bytes: &[u8], folder: &std::path::Path) -> Result<Self, String> {
        let data = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        Self::from_data(data, Some(folder))
    }

    fn from_data(mut data: DocumentData, sounds: Option<&std::path::Path>) -> Result<Self, String> {
        let assets = Assets::from_records(std::mem::take(&mut data.assets))?;
        let audio_assets = WavePool::from_records(std::mem::take(&mut data.audio_assets), sounds)?;
        let mesh_assets = MeshPool::from_records(std::mem::take(&mut data.mesh_assets))?;
        let font_assets = FontPool::from_records(std::mem::take(&mut data.font_assets))?;
        let raw_assets = raster::RawPool::from_records(std::mem::take(&mut data.raw_assets))?;
        let smart_assets = raster::SmartPool::from_records(std::mem::take(&mut data.smart_assets))?;
        let pdf_assets = PdfPool::from_records(std::mem::take(&mut data.pdf_assets))?;
        let document = data.with_assets(
            &AssetStores {
                assets: &assets,
                audio_assets: &audio_assets,
                mesh_assets: &mesh_assets,
                font_assets: &font_assets,
                raw_assets: &raw_assets,
                smart_assets: &smart_assets,
                pdf_assets: &pdf_assets,
            },
            &mut LayoutValidation::default(),
            &mut episode::brand::BrandAssetReader::default(),
        )?;
        assets.check_loaded_budget(&document.assets)?;
        if document.smart_assets.len() != smart_assets.len() {
            return Err("document contains unreferenced Smart Object records".into());
        }
        if document.raw_assets.len() != raw_assets.len() {
            return Err("document contains unreferenced DNG source records".into());
        }
        if document.pdf_assets.len() != pdf_assets.len() {
            return Err("document contains unreferenced PDF sources".into());
        }
        Ok(document)
    }
}

impl DocumentData {
    fn with_assets(
        self,
        stores: &AssetStores<'_>,
        typography: &mut LayoutValidation,
        brand_assets: &mut episode::brand::BrandAssetReader,
    ) -> Result<Document, String> {
        if !self.assets.is_empty()
            || !self.audio_assets.is_empty()
            || !self.mesh_assets.is_empty()
            || !self.font_assets.is_empty()
            || !self.raw_assets.is_empty()
            || !self.smart_assets.is_empty()
            || !self.pdf_assets.is_empty()
        {
            return Err("project snapshots must use the shared asset stores".into());
        }
        if !self.recording_transcripts.is_empty() {
            return Err("Unresolved recording transcript references".into());
        }
        let mut data = self;
        if let Some(scene) = &data.sculpt_scene {
            scene.validate(data.sculpt.as_ref())?;
        }
        let mut assets = stores.assets.referenced_by(
            data.layers
                .iter()
                .chain(data.symbols.iter().flat_map(SymbolLibrary::layers)),
            data.sculpt
                .iter()
                .chain(
                    data.sculpt_scene
                        .iter()
                        .flat_map(sculpt_scene::Scene::parked),
                )
                .flat_map(Sculpt::texture_assets)
                .chain(
                    data.sculpt_lighting
                        .iter()
                        .flat_map(sculpt_lighting::Lighting::references),
                ),
            &data.photo_library,
        )?;
        if let Some(episode) = &data.episode {
            assets.retain_episode_images(stores.assets, episode.product_images())?;
        }
        let audio_assets = stores.audio_assets.referenced_by(data.audio.as_ref())?;
        let mesh_assets = stores.mesh_assets.referenced_by(
            data.sculpt.iter().chain(
                data.sculpt_scene
                    .iter()
                    .flat_map(sculpt_scene::Scene::parked),
            ),
        )?;
        for sculpt in data.sculpt.iter_mut().chain(
            data.sculpt_scene
                .iter_mut()
                .flat_map(sculpt_scene::Scene::parked_mut),
        ) {
            mesh_assets.validate_loaded_state(sculpt)?;
        }
        sculpt::texture::validate_composites(
            data.sculpt.iter().chain(
                data.sculpt_scene
                    .iter()
                    .flat_map(sculpt_scene::Scene::parked),
            ),
            &assets,
        )?;
        let mut font_assets = stores.font_assets.referenced_by(
            &data.layers,
            &data.font_collections,
            data.captions.as_ref(),
        )?;
        if let Some(layout) = &data.publication {
            font_assets.retain_required(stores.font_assets, layout.story_fonts())?;
        }
        if let Some(episode) = &data.episode {
            font_assets.retain_required(stores.font_assets, episode.graphic_fonts())?;
            font_assets.retain_required(stores.font_assets, episode.brand_fonts())?;
        }
        if let Some(episode) = data.episode.as_mut() {
            episode.hydrate_brand(&font_assets, brand_assets)?;
        }
        typography.validate(&mut data.layers, &font_assets)?;
        let raw_assets = stores.raw_assets.referenced_by(
            &data.photo_library,
            data.depth_photo
                .as_ref()
                .map(|source| source.source.as_str()),
        )?;
        let smart_assets = stores.smart_assets.referenced_by(&data.layers)?;
        let pdf_assets = stores.pdf_assets.referenced_by(data.pdf.as_ref())?;
        let mut document = Document {
            width: data.width,
            height: data.height,
            layers: data.layers,
            groups: data.groups,
            components: data.components,
            penpot_libraries: data.penpot_libraries,
            compounds: data.compounds,
            patterns: data.patterns,
            gradient_presets: data.gradient_presets,
            artboards: data.artboards,
            prototype_booleans: data.prototype_booleans,
            interactions: data.interactions,
            color_tokens: data.color_tokens,
            color_modes: data.color_modes,
            active_color_mode: data.active_color_mode.filter(|id| id != "base"),
            board_color_modes: data.board_color_modes,
            openraster: data.openraster,
            timeline: data.timeline,
            timeline_markers: data.timeline_markers,
            symbols: data.symbols.map(Arc::new),
            draw_scenes: data.draw_scenes,
            symbol_frame: None,
            tracks: data.tracks.map(Arc::new),
            captions: data.captions.map(Arc::new),
            recordings: data.recordings.into(),
            media_root: data.media_root,
            episode: data.episode.map(Arc::new),
            multicam: data.multicam.map(Arc::new),
            multicam_frame: None,
            motion_scene: data.motion_scene.map(Arc::new),
            motion_frame: None,
            motion_controllers: data.motion_controllers.map(Arc::new),
            expressions: Arc::new(data.expressions),
            level_controls: Arc::new(data.level_controls),
            draw_perspective: data.draw_perspective,
            artwork_views: data.artwork_views,
            artwork_guides: Arc::new(data.artwork_guides),
            video_guides: data.video_guides,
            photo_sampler_points: data.photo_sampler_points,
            layer_comps: Arc::new(data.layer_comps),
            expression_blur: Default::default(),
            selection: data.selection,
            assets,
            audio: data.audio,
            audio_assets,
            docs: data.docs,
            pdf: data.pdf.map(Arc::new),
            pdf_assets,
            sculpt: data.sculpt,
            sculpt_scene: data.sculpt_scene.map(Arc::new),
            sculpt_animation: data.sculpt_animation.map(Arc::new),
            sculpt_frame_bounds: None,
            sculpt_physics: data.sculpt_physics.map(Arc::new),
            sculpt_physics_bake: data.sculpt_physics_bake.map(Arc::new),
            sculpt_lighting: data.sculpt_lighting.map(Arc::new),
            sculpt_cameras: data.sculpt_cameras,
            sketch: data.sketch.map(Arc::new),
            stencil: data.stencil.map(Arc::new),
            publication: data.publication,
            material_graph: data.material_graph.map(Arc::new),
            mesh_assets,
            font_assets,
            raw_assets,
            depth_photo: data.depth_photo,
            print_density: data.print_density,
            smart_assets,
            font_collections: data.font_collections,
            font_labels: data.font_labels,
            photo_library: data.photo_library,
            inspection: data.inspection.map(Arc::new),
            project_preferences: data.project_preferences,
            photo_actions: Arc::new(data.photo_actions),
            draw_selection_sets: Arc::new(data.draw_selection_sets),
            clip_label_presets: Arc::new(data.clip_label_presets),
            media: None,
        };
        document.refresh_loaded_compounds()?;
        document.reconcile_layer_comps();
        if let Some(evidence) = document.inspection() {
            evidence.validate_saved()?;
        }
        document.normalize_loaded_audio_links()?;
        document.refresh_track_locks();
        document.validate()?;
        document.validate_footage_links()?;
        document.validate_frame_layout()?;
        Ok(document)
    }
}

#[derive(Serialize)]
struct DocumentView<'a> {
    #[serde(serialize_with = "serialize_dimension")]
    width: f64,
    #[serde(serialize_with = "serialize_dimension")]
    height: f64,
    layers: &'a [Layer],
    #[serde(skip_serializing_if = "<[Group]>::is_empty")]
    groups: &'a [Group],
    #[serde(skip_serializing_if = "ComponentLibrary::is_empty")]
    components: &'a ComponentLibrary,
    #[serde(skip_serializing_if = "LibraryOrigins::is_empty")]
    penpot_libraries: &'a LibraryOrigins,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    compounds: &'a std::collections::BTreeMap<String, Compound>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    patterns: &'a std::collections::BTreeMap<String, PatternTile>,
    #[serde(skip_serializing_if = "<[gradient_presets::Preset]>::is_empty")]
    gradient_presets: &'a [gradient_presets::Preset],
    #[serde(skip_serializing_if = "Option::is_none")]
    artboards: Option<&'a [Artboard]>,
    #[serde(skip_serializing_if = "<[PrototypeBoolean]>::is_empty")]
    prototype_booleans: &'a [PrototypeBoolean],
    #[serde(skip_serializing_if = "<[Interaction]>::is_empty")]
    interactions: &'a [Interaction],
    #[serde(skip_serializing_if = "<[ColorToken]>::is_empty")]
    color_tokens: &'a [ColorToken],
    #[serde(skip_serializing_if = "<[ColorMode]>::is_empty")]
    color_modes: &'a [ColorMode],
    #[serde(skip_serializing_if = "Option::is_none")]
    active_color_mode: Option<&'a str>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    board_color_modes: &'a std::collections::BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    openraster: Option<&'a OpenRasterInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    timeline: Option<Timeline>,
    #[serde(skip_serializing_if = "<[TimelineMarker]>::is_empty")]
    timeline_markers: &'a [TimelineMarker],
    #[serde(skip_serializing_if = "Option::is_none")]
    symbols: Option<&'a SymbolLibrary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    draw_scenes: Option<&'a DrawScenes>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tracks: Option<&'a SavedTracks>,
    #[serde(skip_serializing_if = "Option::is_none")]
    captions: Option<&'a CaptionTracks>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    recordings: Vec<recordings::RecordingSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    media_root: Option<&'a str>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    recording_transcripts: std::collections::BTreeMap<&'a str, &'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    episode: Option<episode::EpisodeView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    multicam: Option<&'a timeline::multicam::Multicam>,
    #[serde(skip_serializing_if = "Option::is_none")]
    motion_scene: Option<&'a timeline::motion_scene::MotionScene>,
    #[serde(skip_serializing_if = "Option::is_none")]
    motion_controllers: Option<&'a timeline::controller::Controllers>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    expressions: &'a std::collections::BTreeMap<String, timeline::expression::LayerExpressions>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    level_controls: &'a std::collections::BTreeMap<String, LevelControl>,
    #[serde(skip_serializing_if = "Option::is_none")]
    draw_perspective: Option<&'a DrawPerspective>,
    #[serde(skip_serializing_if = "<[ArtworkView]>::is_empty")]
    artwork_views: &'a [ArtworkView],
    #[serde(skip_serializing_if = "ArtworkGuides::is_empty")]
    artwork_guides: &'a ArtworkGuides,
    #[serde(skip_serializing_if = "VideoGuides::is_empty")]
    video_guides: &'a VideoGuides,
    #[serde(skip_serializing_if = "<[SamplerPoint]>::is_empty")]
    photo_sampler_points: &'a [SamplerPoint],
    #[serde(skip_serializing_if = "LayerComps::is_empty")]
    layer_comps: &'a LayerComps,
    selection: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    assets: Option<&'a Assets>,
    #[serde(skip_serializing_if = "Option::is_none")]
    audio: Option<&'a Audio>,
    #[serde(skip_serializing_if = "Option::is_none")]
    audio_assets: Option<WaveRecords<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    docs: Option<&'a Docs>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pdf: Option<&'a Pdf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pdf_assets: Option<&'a PdfPool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sculpt: Option<&'a Sculpt>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sculpt_scene: Option<&'a sculpt_scene::Scene>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sculpt_animation: Option<&'a sculpt_animation::SculptAnimation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sculpt_physics: Option<&'a sculpt_physics::SculptPhysics>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sculpt_physics_bake: Option<&'a sculpt_physics::PhysicsCache>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sculpt_lighting: Option<&'a sculpt_lighting::Lighting>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    sculpt_cameras: &'a Vec<sculpt::camera::NamedCamera>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sketch: Option<&'a Sketch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stencil: Option<&'a Stencil>,
    #[serde(skip_serializing_if = "Option::is_none")]
    publication: Option<&'a Publication>,
    #[serde(skip_serializing_if = "Option::is_none")]
    material_graph: Option<&'a MaterialGraph>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mesh_assets: Option<&'a MeshPool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    font_assets: Option<&'a FontPool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    raw_assets: Option<&'a raster::RawPool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    depth_photo: Option<&'a DepthPhoto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    print_density: Option<PrintDensity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    smart_assets: Option<&'a raster::SmartPool>,
    #[serde(skip_serializing_if = "<[FontCollection]>::is_empty")]
    font_collections: &'a [FontCollection],
    #[serde(skip_serializing_if = "typography::FontLabels::is_empty")]
    font_labels: &'a typography::FontLabels,
    #[serde(skip_serializing_if = "raster::PhotoLibrary::is_empty")]
    photo_library: &'a raster::PhotoLibrary,
    #[serde(skip_serializing_if = "Option::is_none")]
    inspection: Option<&'a inspection::Evidence>,
    #[serde(skip_serializing_if = "preferences::ProjectPreferences::is_default")]
    project_preferences: preferences::ProjectPreferences,
    #[serde(skip_serializing_if = "photo_action::Library::is_empty")]
    photo_actions: &'a photo_action::Library,
    #[serde(skip_serializing_if = "draw_selection_sets::Library::is_empty")]
    draw_selection_sets: &'a draw_selection_sets::Library,
    #[serde(skip_serializing_if = "timeline::clip_labels::presets::LabelPresets::is_empty")]
    clip_label_presets: &'a timeline::clip_labels::presets::LabelPresets,
}

impl Serialize for Document {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.view(true).serialize(serializer)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Layer {
    kind: Shape,
    id: String,
    #[serde(
        default,
        deserialize_with = "presentation::deserialize_name",
        skip_serializing_if = "Option::is_none"
    )]
    name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    editorial_label: Option<timeline::clip_labels::ClipLabel>,
    #[serde(default = "Blend::normal", skip_serializing_if = "Blend::is_normal")]
    blend: Blend,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    fill: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    fill_token: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    stroke_token: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    gradient: Option<Gradient>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pattern: Option<PatternFill>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    effects: Vec<LiveEffect>,
    #[serde(default)]
    fill_rule: FillRule,
    #[serde(default = "default_stroke")]
    stroke: String,
    #[serde(default = "default_stroke_width")]
    stroke_width: f64,
    #[serde(default, skip_serializing_if = "StrokeStyle::is_default")]
    stroke_style: StrokeStyle,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    adjustment: Option<video_adjustment::Adjustment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    clip_grade: Option<timeline::multicam::Grade>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    d: Option<PathData>,
    /// The written form of `d`, while they agree.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    points: Option<PointPath>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    view_width: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    view_height: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    raster: Option<Raster>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    typography: Option<Typography>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    transform: Option<Matrix>,
    opacity: f64,
    visible: bool,
    #[serde(default = "default_visibility", skip_serializing_if = "onion::enabled")]
    onion: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    keep_area: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    guide: bool,
    locked: bool,
    #[serde(skip)]
    track_locked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    envelope: Option<envelope::Envelope>,
    #[serde(skip)]
    shape_cache: timeline::ShapeCache,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    keyframes: Vec<Keyframe>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    span: Option<timeline::LayerSpan>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    instance: Option<Instance>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Shape {
    Rectangle,
    Ellipse,
    Path,
    Raster,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum FillRule {
    #[default]
    Nonzero,
    Evenodd,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Change {
    PlaceImage(raster::batch_place::PlaceImage),
    PasteToArtboards {
        spec: PasteToArtboards,
    },
    DrawSelectionSet {
        edit: draw_selection_sets::Edit,
    },
    ObjectBlend {
        edit: object_blend::ObjectBlendEdit,
    },
    EditDrawColors {
        edit: DrawColorEdit,
    },
    Appearance {
        edit: AppearanceEdit,
    },
    Envelope {
        edit: envelope::EnvelopeEdit,
    },
    Compound {
        edit: CompoundEdit,
    },
    Component {
        edit: ComponentEdit,
    },
    PublicationDuplicate {
        edit: PublicationDuplicate,
    },
    EditPublicationNumbering {
        edit: PublicationSectionEdit,
    },
    Publication {
        edit: PublicationEdit,
    },
    Story {
        edit: StoryEdit,
    },
    RelinkPublicationArtwork {
        id: String,
        image_data: String,
        #[serde(default)]
        trim_native_to_page: bool,
    },
    PublicationIndex {
        edit: IndexEdit,
    },
    ImportStencil {
        svg: String,
        #[serde(default)]
        replace: bool,
    },
    TraceStencil {
        image_data: String,
        #[serde(default = "stencil::default_dpi")]
        dpi: f64,
        #[serde(default = "stencil::default_threshold")]
        threshold: u8,
        #[serde(default)]
        replace: bool,
    },
    EditStencil {
        edit: StencilEdit,
    },
    ImportPdf {
        data: String,
        #[serde(default)]
        replace: bool,
    },
    EditReport {
        edit: docs::report::ReportEdit,
    },
    EditReportStructure {
        heading: String,
        action: ReportStructureAction,
    },
    EditPdf {
        edit: PdfEdit,
    },
    EditSketch {
        edit: SketchEdit,
    },
    EditMaterial {
        edit: MaterialEdit,
    },
    EditDepthPhoto {
        edit: DepthEdit,
    },
    EditPhotoDimensions {
        edit: PhotoDimensionEdit,
    },
    EditMulticam {
        edit: timeline::multicam::MulticamEdit,
    },
    EditMotion {
        edit: timeline::motion_scene::MotionEdit,
    },
    EditExpression {
        edit: timeline::expression::ExpressionEdit,
    },
    EditFontLabels {
        edit: typography::FontLabelEdit,
    },
    AddFontCollection(AddFontCollection),
    SetFontCollection(SetFontCollection),
    RemoveFontCollection {
        id: String,
    },
    AddFont(AddFont),
    AddFontFamily(AddFontFamily),
    RemoveFont {
        collection: String,
        font: String,
    },
    AddText(AddText),
    AddTitle(typography::AddTitle),
    SetTitleKey {
        id: String,
        frame: u32,
        text: String,
    },
    RemoveTitleKey {
        id: String,
        frame: u32,
    },
    AddSymbol(timeline::symbols::AddSymbol),
    AddComposition(timeline::symbols::AddSymbol),
    SetComposition(timeline::symbols::SetSymbol),
    RemoveComposition {
        id: String,
    },
    SetSymbol(timeline::symbols::SetSymbol),
    RemoveSymbol {
        id: String,
    },
    PlaceSymbol(timeline::symbols::PlaceSymbol),
    SetSymbolInstance(timeline::symbols::SetSymbolInstance),
    EditSymbol(timeline::symbols::EditSymbol),
    Precompose(timeline::symbols::compositions::Precompose),
    UnpackComposition(timeline::symbols::compositions::UnpackComposition),
    DetachSymbol(timeline::symbols::detach::DetachSymbol),
    PlaceComposition(timeline::symbols::compositions::PlaceComposition),
    PlaceRecording(FootagePlacement),
    CropRecording {
        id: String,
        crop: Option<[u32; 4]>,
    },
    SetCompositionInstance(timeline::symbols::compositions::SetCompositionInstance),
    EditComposition(timeline::symbols::EditSymbol),
    EditDrawScene {
        edit: timeline::symbols::scenes::SceneEdit,
    },
    AddCaptionTrack(timeline::captions::AddCaptionTrack),
    SetCaptionTrack(timeline::captions::SetCaptionTrack),
    RemoveCaptionTrack {
        id: String,
    },
    AddCaption(timeline::captions::AddCaption),
    SetCaption(timeline::captions::SetCaption),
    EditCaptionGesture(CaptionGesture),
    SplitCaption {
        track: String,
        id: String,
        frame: u32,
        new_id: String,
    },
    MergeCaptionWithNext {
        track: String,
        id: String,
    },
    DuplicateCaption {
        track: String,
        id: String,
        new_id: String,
        start: u32,
    },
    RemoveCaption {
        track: String,
        id: String,
    },
    ImportCaptions(timeline::captions::ImportCaptions),
    SetText(SetText),
    TextOnPath(TextOnPath),
    OutlineText {
        id: String,
    },
    EditPathEndpoints {
        edit: PathEndpointEdit,
    },
    InsertPathAnchors {
        edit: PathAnchorInsertion,
    },
    SplitDrawGrid {
        edit: DrawGridSplit,
    },
    OutlineStroke {
        id: String,
    },
    Align(Arrange),
    Distribute(Arrange),
    SetAdjustment {
        id: String,
        patch: video_adjustment::AdjustmentPatch,
    },
    Create {
        kind: Shape,
        id: String,
        #[serde(default, deserialize_with = "present")]
        x: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        y: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        width: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        height: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        blend: Option<Blend>,
        #[serde(default, deserialize_with = "present")]
        fill: Option<String>,
        #[serde(default, deserialize_with = "present")]
        gradient: Option<Gradient>,
        #[serde(default)]
        fill_rule: FillRule,
        #[serde(default = "default_stroke")]
        stroke: String,
        #[serde(default = "default_stroke_width")]
        stroke_width: f64,
        #[serde(default, deserialize_with = "present")]
        stroke_style: Option<StrokeStyle>,
        #[serde(default, deserialize_with = "present")]
        adjustment: Option<video_adjustment::Adjustment>,
        #[serde(default, deserialize_with = "present")]
        d: Option<PathData>,
        #[serde(default, deserialize_with = "present")]
        points: Option<PointPath>,
        #[serde(default = "default_opacity")]
        opacity: f64,
        #[serde(default = "default_visibility")]
        visible: bool,
        #[serde(default)]
        locked: bool,
    },
    Move {
        id: String,
        x: f64,
        y: f64,
    },
    MovePoint {
        id: String,
        segment: usize,
        #[serde(default)]
        point: Option<usize>,
        x: f64,
        y: f64,
    },
    Set {
        id: String,
        #[serde(default, deserialize_with = "present")]
        name: Option<String>,
        #[serde(default, deserialize_with = "present")]
        blend: Option<Blend>,
        #[serde(default, deserialize_with = "present")]
        fill: Option<String>,
        #[serde(default, deserialize_with = "present")]
        gradient: Option<Gradient>,
        #[serde(default, deserialize_with = "present")]
        fill_rule: Option<FillRule>,
        #[serde(default, deserialize_with = "present")]
        stroke: Option<String>,
        #[serde(default, deserialize_with = "present")]
        stroke_width: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        stroke_style: Option<StrokeStyle>,
        #[serde(default, deserialize_with = "present")]
        d: Option<PathData>,
        #[serde(default, deserialize_with = "present")]
        points: Option<PointPath>,
        #[serde(default, deserialize_with = "present")]
        opacity: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        visible: Option<bool>,
        #[serde(default, deserialize_with = "present")]
        locked: Option<bool>,
        #[serde(default, deserialize_with = "present")]
        width: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        height: Option<f64>,
    },
    Delete {
        id: String,
    },
    Select {
        id: String,
    },
    EditLayerComps {
        edit: layer_comps::Edit,
    },
    EditSmart {
        id: String,
        changes: Vec<Value>,
    },
    SetSmartStackMode {
        id: String,
        mode: raster::SmartStackMode,
    },
    RasterizeSmart {
        id: String,
    },
    Duplicate {
        id: String,
        new_id: String,
    },
    Reorder {
        id: String,
        /// Counts the objects in the same group from the back.
        #[serde(default, deserialize_with = "present")]
        index: Option<usize>,
        #[serde(default, deserialize_with = "present")]
        above: Option<String>,
        #[serde(default, deserialize_with = "present")]
        below: Option<String>,
        #[serde(default, deserialize_with = "present")]
        to: Option<placement::End>,
        #[serde(default, deserialize_with = "present")]
        inside: Option<String>,
        /// The second half of an operation that adds and places an object.
        #[serde(skip)]
        placed: bool,
    },
    Group {
        id: String,
        members: Vec<String>,
    },
    SetFrame(frame::SetFrame),
    ApplyLayoutSuggestion(frame::LayoutSuggestion),
    SetFrameItem(frame::SetFrameItem),
    ClearFrameItem {
        id: String,
    },
    ClearFrame {
        id: String,
    },
    Ungroup {
        id: String,
    },
    Transform {
        id: String,
        matrix: Matrix,
    },
    Clip {
        id: String,
        mask: String,
    },
    Unclip {
        id: String,
    },
    /// Places a sound file. `audio_data` is base64 of a WAV, AIFF or FLAC file.
    PlaceClip {
        id: String,
        start: u32,
        audio_data: String,
        #[serde(default, deserialize_with = "present")]
        gain_db: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        muted: Option<bool>,
        #[serde(default, deserialize_with = "present")]
        track: Option<String>,
        #[serde(default, deserialize_with = "present")]
        from: Option<u32>,
        #[serde(default, deserialize_with = "present")]
        to: Option<u32>,
        #[serde(default, deserialize_with = "present")]
        fade_in: Option<u32>,
        #[serde(default, deserialize_with = "present")]
        fade_out: Option<u32>,
    },
    /// Loads a sound file into a sequencer voice.
    SetBeatSample {
        voice: String,
        audio_data: String,
        #[serde(default, deserialize_with = "present")]
        options: Option<BeatSampleOptions>,
    },
    MoveClip {
        id: String,
        start: u32,
    },
    TrimClip {
        id: String,
        start: u32,
        end: u32,
    },
    EditClipGain {
        edit: audio::clip_gain::ClipGainEdit,
    },
    RenderClipGain {
        id: String,
    },
    SetClip {
        id: String,
        #[serde(default, deserialize_with = "present")]
        gain_db: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        muted: Option<bool>,
        #[serde(default, deserialize_with = "present")]
        locked: Option<bool>,
    },
    FadeClip {
        id: String,
        side: FadeSide,
        length: u32,
        #[serde(default)]
        shape: FadeShape,
    },
    SplitClip {
        id: String,
        new_id: String,
        at: u32,
    },
    ConsolidateClips(audio::consolidate::ConsolidateClips),
    ApplyWaveformSync(audio::waveform_sync::SyncEdit),
    HealAudioClip(audio::heal::HealAudioClip),
    RepeatAudioClip(audio::repeat::RepeatAudioClip),
    PunchAudioRange(audio::punch::PunchAudioRange),
    PrintAudioTrack(audio::mixer::print::PrintAudioTrack),
    SplitAudioTrackMono(audio::mixer::split_mono::SplitAudioTrackMono),
    WriteMixRange(audio::mixer::write::WriteMixRange),
    ThinMixAutomation(audio::mixer::thin::ThinMixAutomation),
    TransferMixAutomation(audio::mixer::transfer::TransferMixAutomation),
    RemoveClip {
        id: String,
    },
    #[serde(skip)]
    Sequence(audio::SequenceEdit),
    InspectArrangements {},
    RemoveWorkbookMacros,
    AddSheet {
        id: String,
        #[serde(default, deserialize_with = "present")]
        name: Option<String>,
    },
    RenameSheet {
        id: String,
        name: String,
    },
    RemoveSheet {
        id: String,
    },
    AddChart(docs::ChartEdit),
    SetChart(docs::ChartEdit),
    RemoveChart {
        sheet: String,
        id: String,
    },
    AddTable(docs::TableEdit),
    SetTable(docs::TableEdit),
    RemoveTable {
        sheet: String,
        id: String,
    },
    SetCell {
        sheet: String,
        cell: String,
        input: String,
    },
    SetRange {
        sheet: String,
        start: String,
        values: Vec<Vec<GridInput>>,
    },
    SplitColumn(docs::SplitColumn),
    FillDown(docs::FillDown),
    SortRange(docs::SortRange),
    DistinctRows(docs::DistinctRows),
    GroupSubtotals(docs::GroupSubtotals),
    AddPivot(docs::PivotEdit),
    SetPivot(docs::PivotEdit),
    RefreshPivot {
        sheet: String,
        id: String,
    },
    ShowPivotDetails {
        sheet: String,
        id: String,
        cell: String,
        into: String,
        #[serde(default, deserialize_with = "present")]
        name: Option<String>,
    },
    RemovePivot {
        sheet: String,
        id: String,
    },
    FormatRange(docs::FormatRange),
    AddHighlightRule(docs::AddHighlightRule),
    ClearHighlightRules {
        sheet: String,
        range: String,
    },
    SetListValidation(docs::SetListValidation),
    SetFreezePanes(docs::SetFreezePanes),
    SheetView(docs::SheetViewEdit),
    Sparkline(docs::SparklineEdit),
    SetRangeFilter(docs::SetRangeFilter),
    ClearListValidation {
        sheet: String,
        range: String,
    },
    ClearRange {
        sheet: String,
        range: String,
    },
    AddParagraph {
        id: String,
        text: String,
        #[serde(default)]
        style: ParagraphStyle,
        #[serde(default, deserialize_with = "present")]
        after: Option<String>,
        #[serde(default, deserialize_with = "present")]
        runs: Option<Vec<Run>>,
    },
    SetParagraph {
        id: String,
        #[serde(default, deserialize_with = "present")]
        text: Option<String>,
        #[serde(default, deserialize_with = "present")]
        style: Option<ParagraphStyle>,
        #[serde(default, deserialize_with = "present")]
        runs: Option<Vec<Run>>,
    },
    PaintTextFormat(docs::format_painter::PaintTextFormat),
    CopyTextFragment(docs::text_fragment::TextRange),
    PasteTextFragment(docs::text_fragment::PasteTextFragment),
    FormatText {
        id: String,
        start: usize,
        end: usize,
        #[serde(default, deserialize_with = "present")]
        bold: Option<bool>,
        #[serde(default, deserialize_with = "present")]
        italic: Option<bool>,
        #[serde(default, deserialize_with = "present")]
        underline: Option<bool>,
        #[serde(default, deserialize_with = "present")]
        strike: Option<bool>,
        #[serde(default, deserialize_with = "present")]
        clear: Option<bool>,
    },
    ProposeParagraph(docs::ProposeParagraph),
    DecideReview(docs::DecideReview),
    AddComment(docs::AddComment),
    ReplyComment(docs::ReplyComment),
    ResolveComment {
        id: String,
        resolved: bool,
    },
    RemoveParagraph {
        id: String,
    },
    #[serde(skip_deserializing)]
    ApplyParagraphComparison(docs::compare::ComparisonPatch),
    #[serde(skip_deserializing)]
    ApplyReportReplace(docs::find::Edit),

    MoveParagraph {
        id: String,
        index: usize,
    },
    AddSlide {
        id: String,
        #[serde(default, deserialize_with = "present")]
        after: Option<String>,
        #[serde(flatten)]
        patch: docs::SlidePatch,
    },
    SetSlide {
        id: String,
        #[serde(flatten)]
        patch: docs::SlidePatch,
    },
    DuplicateSlide {
        id: String,
        new_id: String,
    },
    MoveSlide {
        id: String,
        index: usize,
    },
    RemoveSlide {
        id: String,
    },
    ImportOutline(docs::OutlineImport),
    EditSlideMaster {
        edit: docs::MasterEdit,
    },
    EditSlideLinks {
        edit: docs::SlideLinkEdit,
    },
    ArrangeSlideObjects {
        slide: String,
        objects: Vec<String>,
        operation: SlideArrangement,
        target: SlideArrangeTarget,
    },
    EditSlideComments {
        edit: docs::CommentEdit,
    },
    EditSlideMedia {
        edit: docs::MediaEdit,
    },
    EditSlideAv {
        edit: docs::SlideAvEdit,
    },
    EditSlideTiming {
        edit: docs::SlideTimingEdit,
    },
    SetSlidePlayback {
        id: String,
        playback: docs::Playback,
    },
    SetSlideFooter {
        footer: docs::SlideFooter,
    },
    SetSlideTheme {
        theme: docs::SlideTheme,
    },
    SetMesh(MeshPatch),
    SculptScene {
        edit: sculpt_scene::SceneEdit,
    },
    SculptRig {
        edit: sculpt_rigging::RigEdit,
    },
    SculptAnimation {
        edit: sculpt_animation::SculptAnimationEdit,
    },
    SculptPhysics {
        settings: Option<sculpt_physics::SculptPhysics>,
    },
    SculptLighting {
        edit: sculpt_lighting::LightingEdit,
    },
    SculptGeometry {
        edit: sculpt_geometry::GeometryEdit,
    },
    RemoveMesh {},
    SculptCamera {
        edit: sculpt::camera::CameraEdit,
    },
    CreateTexture(sculpt::texture::CreateTexture),
    AddTextureLayer(sculpt::texture::AddTextureLayer),
    EditTextureDecal {
        edit: sculpt::texture::TextureDecalEdit,
    },
    EditTextureStack {
        edit: sculpt::texture::TextureStackEdit,
    },
    EditTextureChannelMix {
        edit: sculpt::texture::TextureChannelMixEdit,
    },
    SetTextureLayer(sculpt::texture::SetTextureLayer),
    DuplicateTextureLayer(sculpt::texture::DuplicateTextureLayer),
    RemoveTextureLayer {
        material: String,
        tile: u32,
        layer: String,
    },
    FlattenTexture {
        material: String,
        tile: u32,
    },
    AddTextureMask(sculpt::texture::AddTextureMask),
    CopyTextureMask(sculpt::texture::CopyTextureMask),
    ImportTextureMask(sculpt::texture::ImportTextureMask),
    SetTextureMask(sculpt::texture::SetTextureMask),
    FillTextureChannel(sculpt::texture::FillTextureChannel),
    PaintTextureChannel(raster::TextureChannelStroke),
    RemoveTextureChannel {
        material: String,
        tile: u32,
        layer: String,
        channel: sculpt::texture::Channel,
    },
    PaintTextureMask(raster::TextureMaskStroke),
    InvertTextureMask {
        material: String,
        tile: u32,
        layer: String,
    },
    InvertTextureMaskValues {
        material: String,
        tile: u32,
        layer: String,
    },
    ClearTextureMask {
        material: String,
        tile: u32,
        layer: String,
    },
    RemoveTextureMask {
        material: String,
        tile: u32,
        layer: String,
    },
    PaintTexture(raster::TextureStroke),
    RemoveMeshMap {
        material: String,
        tile: u32,
        map: SculptMeshMap,
    },
    RemoveTexture {
        material: String,
        tile: u32,
    },
    EditTimelineMarker {
        edit: TimelineMarkerEdit,
    },
    SetTimeline {
        #[serde(deserialize_with = "timeline::deserialize_fps")]
        fps: f64,
        frames: u32,
    },
    SetKey {
        id: String,
        frame: u32,
        #[serde(default, deserialize_with = "present")]
        x: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        y: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        opacity: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        rotation: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        scale_x: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        scale_y: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        anchor_x: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        anchor_y: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        shape: Option<timeline::ShapeKey>,
        #[serde(default, deserialize_with = "present")]
        easing: Option<Box<KeyEasing>>,
    },
    ShiftDrawKeys(timeline::DrawKeyShift),
    ReverseVideoKeys(timeline::VideoKeyReverse),
    PasteVideoKeys(timeline::VideoKeyPaste),
    SetClipGrade(ClipGradeEdit),
    RemoveKey {
        id: String,
        frame: u32,
        #[serde(default, deserialize_with = "present")]
        property: Option<KeyProperty>,
    },
    SetMotionPath(timeline::MotionPathEdit),
    EditMotionController {
        edit: timeline::controller::ControllerEdit,
    },
    SetGuide {
        id: String,
        guide: bool,
    },
    DetachMotionGuide {
        id: String,
        from: u32,
    },
    ClearMotionPath {
        id: String,
        from: u32,
    },
    AddHint {
        id: String,
        frame: u32,
        #[serde(default, deserialize_with = "present")]
        start: Option<[f64; 2]>,
        #[serde(default, deserialize_with = "present")]
        end: Option<[f64; 2]>,
    },
    MoveHint {
        id: String,
        frame: u32,
        hint: String,
        side: timeline::HintSide,
        x: f64,
        y: f64,
    },
    RemoveHint {
        id: String,
        frame: u32,
        hint: String,
    },
    ClearHints {
        id: String,
        frame: u32,
    },
    SaveTracks,
    SaveAudioTracks,
    SetMixTrack(audio::mixer::SetMixTrack),
    ApplyMixStrip {
        track: String,
        preset: audio::mixer::strip::MixStripPreset,
    },
    AddMixBus {
        id: String,
        name: String,
    },
    RemoveMixBus {
        id: String,
    },
    AddTrack(AddTrack),
    SetTrack(SetTrack),
    RemoveTrack {
        id: String,
    },
    MoveToTrack {
        id: String,
        track: String,
    },
    SetClipLabel(timeline::clip_labels::SetClipLabel),
    EditVideoGuides {
        #[serde(default)]
        board: Option<String>,
        edit: VideoGuideEdit,
    },
    EditLabelPreset {
        edit: timeline::clip_labels::presets::Edit,
    },
    SetSpan {
        id: String,
        start: u32,
        end: u32,
    },
    ClearSpan {
        id: String,
    },
    MoveSpan {
        id: String,
        start: u32,
    },
    SetFrameHold {
        id: String,
        hold: VideoFrameHold,
    },
    ReplaceClipPicture {
        id: String,
        replacement: PictureReplacement,
    },
    RetimeClip {
        id: String,
        rate: f64,
        #[serde(default)]
        reverse: bool,
        #[serde(default)]
        ripple: bool,
        #[serde(default)]
        preserve_pitch: bool,
        #[serde(default, deserialize_with = "present")]
        duration: Option<raster::DurationPolicy>,
    },
    SetKeepArea {
        id: String,
        enabled: bool,
    },
    SetOnion {
        id: String,
        #[serde(default, deserialize_with = "present")]
        enabled: Option<bool>,
        #[serde(default, deserialize_with = "present")]
        solo: Option<bool>,
    },
    SplitLayer {
        id: String,
        new_id: String,
        frame: u32,
    },
    JoinThroughEdit(timeline::JoinThroughEdit),
    Link {
        id: String,
        clip: String,
    },
    Unlink {
        id: String,
    },
    Slip {
        id: String,
        frames: i32,
    },
    Roll {
        left: String,
        right: String,
        frames: i32,
    },
    Slide {
        left: String,
        id: String,
        right: String,
        frames: i32,
    },
    CloseVideoGap(CloseVideoGap),
    VideoRangeEdit(VideoRangeEdit),
    Ripple {
        id: String,
        edge: timeline::RippleEdge,
        frames: i32,
    },
    Paint(Stroke),
    Clone(CloneStroke),
    Heal(CloneStroke),
    Repair(RepairStroke),
    AddPhoto(raster::AddPhoto),
    ImportPhotoChoices(raster::catalog::import_choices::Choices),
    CreateVirtualCopy {
        source: String,
        id: String,
        name: String,
    },
    DetachVirtualCopy {
        id: String,
    },
    SetPhoto(raster::SetPhoto),
    DevelopPhoto(PhotoDevelopmentEdit),
    PhotoDevelopVariant(raster::catalog::develop_variants::Edit),
    SyncPhotoCatalog(PhotoCatalogSync),
    EditPhotoTrash {
        edit: PhotoTrashEdit,
    },
    EditPhotoStack {
        edit: PhotoStackEdit,
    },
    EditPhotoExportPreset {
        edit: raster::PhotoExportPresetEdit,
    },
    EditPhotoMaskEffect {
        edit: raster::PhotoMaskEffectEdit,
    },
    ApplyPhotoMaskEffect {
        request: PhotoMaskEffectApply,
    },
    EditPhotoSmartAlbum {
        edit: PhotoSmartAlbumEdit,
    },
    EditPhotoCatalogFields {
        edit: PhotoCatalogFieldEdit,
    },
    ImportXmp(PhotoXmpEdit),
    RemovePhoto {
        id: String,
    },
    PlacePhoto(raster::PlacePhoto),
    EditPhotoPrint {
        edit: PhotoPrintEdit,
    },
    AddAlbum {
        id: String,
        name: String,
    },
    SetAlbum {
        id: String,
        name: String,
    },
    RemoveAlbum {
        id: String,
    },
    IncludePhoto {
        album: String,
        id: String,
    },
    ExcludePhoto {
        album: String,
        id: String,
    },
    SaveFilter(raster::SavePhotoFilter),
    RemoveFilter {
        id: String,
    },
    AddRaster(BlankRaster),
    PhotoSamplerPoint {
        edit: SamplerPointEdit,
    },
    RefineMask {
        id: String,
        operation: MaskRefinement,
    },
    AddMask {
        id: String,
        #[serde(default)]
        from: MaskOrigin,
    },
    SetMask {
        id: String,
        #[serde(default, deserialize_with = "present")]
        enabled: Option<bool>,
        #[serde(default, deserialize_with = "present")]
        density: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        feather: Option<f64>,
    },
    RemoveMask {
        id: String,
    },
    ApplyMask {
        id: String,
    },
    Adjust {
        id: String,
        adjustment: Adjustment,
    },
    Boolean {
        id: String,
        mode: BooleanMode,
        members: [String; 2],
    },
    AddBoard {
        id: String,
        name: String,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    },
    SetBoard {
        id: String,
        #[serde(default, deserialize_with = "present")]
        name: Option<String>,
        #[serde(default, deserialize_with = "present")]
        x: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        y: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        width: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        height: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        locked: Option<bool>,
    },
    FitBoard {
        id: String,
        #[serde(default, deserialize_with = "present")]
        target: Option<String>,
    },
    RemoveBoard {
        id: String,
    },
    SetPrototypeBoolean(PrototypeBoolean),
    ClearPrototypeBoolean {
        variable: String,
    },
    SetInteraction(Interaction),
    ClearInteraction {
        board: String,
        id: String,
        #[serde(default)]
        trigger: PrototypeTrigger,
    },
    ReorderBoard {
        id: String,
        index: usize,
    },
    AddColor {
        id: String,
        #[serde(default, deserialize_with = "present")]
        name: Option<String>,
        value: String,
    },
    SetColor {
        id: String,
        #[serde(default, deserialize_with = "present")]
        name: Option<String>,
        #[serde(default, deserialize_with = "present")]
        value: Option<String>,
        #[serde(default, deserialize_with = "present")]
        mode: Option<String>,
    },
    AddColorMode {
        id: String,
        #[serde(default, deserialize_with = "present")]
        name: Option<String>,
        #[serde(default, deserialize_with = "present")]
        from: Option<String>,
    },
    RenameColorMode {
        id: String,
        name: String,
    },
    RemoveColorMode {
        id: String,
    },
    ImportColors {
        json: String,
        #[serde(default)]
        update: bool,
    },
    UseColorMode {
        id: String,
    },
    SetBoardColorMode {
        id: String,
        #[serde(deserialize_with = "serde::Deserialize::deserialize")]
        mode: Option<String>,
    },
    RemoveColor {
        id: String,
    },
    BindColor {
        id: String,
        field: PaintField,
        token: String,
    },
    UnbindColor {
        id: String,
        field: PaintField,
    },
}

impl Change {
    /// Reads one written operation. An operation that adds an object and places it gives two.
    fn parse_all(value: &Value) -> impl Iterator<Item = Result<Self, serde_json::Error>> {
        let (first, second) = match placement::split(value) {
            Some([add, place]) => (Self::parse(&add), Some(Self::parse(&place))),
            None => (Self::parse(value), None),
        };
        let second = second.map(|change| {
            change.map(|mut change| {
                if let Self::Reorder { placed, .. } = &mut change {
                    *placed = true;
                }
                change
            })
        });
        std::iter::once(first).chain(second)
    }

    fn parse(value: &Value) -> Result<Self, serde_json::Error> {
        let name = value.get("op").and_then(Value::as_str);
        if name.is_some_and(|name| {
            operations::sequence_operations()
                .iter()
                .any(|known| known == name)
        }) {
            return audio::SequenceEdit::deserialize(value).map(Self::Sequence);
        }
        Self::deserialize(value).map_err(|error| match name {
            Some(name) if !operations::is_operation(name) => {
                <serde_json::Error as serde::de::Error>::custom(operations::unknown_operation(name))
            }
            _ => error,
        })
    }

    fn layer_or_group_id_mut(&mut self) -> Option<&mut String> {
        match self {
            Self::Envelope { edit } => Some(edit.id_mut()),
            Self::InsertPathAnchors { edit } => Some(edit.id_mut()),
            Self::SplitDrawGrid { edit } => Some(edit.id_mut()),
            Self::Create { id, .. }
            | Self::SetText(SetText { id, .. })
            | Self::TextOnPath(TextOnPath { id, .. })
            | Self::OutlineText { id, .. }
            | Self::SetTitleKey { id, .. }
            | Self::RemoveTitleKey { id, .. }
            | Self::OutlineStroke { id }
            | Self::SetAdjustment { id, .. }
            | Self::Move { id, .. }
            | Self::MovePoint { id, .. }
            | Self::Set { id, .. }
            | Self::Delete { id }
            | Self::Select { id }
            | Self::Duplicate { id, .. }
            | Self::EditSmart { id, .. }
            | Self::SetSmartStackMode { id, .. }
            | Self::RasterizeSmart { id }
            | Self::Reorder { id, .. }
            | Self::Group { id, .. }
            | Self::SetFrameItem(frame::SetFrameItem { id, .. })
            | Self::ClearFrameItem { id }
            | Self::Ungroup { id, .. }
            | Self::Transform { id, .. }
            | Self::Clip { id, .. }
            | Self::Unclip { id, .. }
            | Self::Paint(Stroke { id, .. })
            | Self::Clone(CloneStroke { id, .. })
            | Self::Heal(CloneStroke { id, .. })
            | Self::Repair(RepairStroke { id, .. })
            | Self::RefineMask { id, .. }
            | Self::AddMask { id, .. }
            | Self::SetMask { id, .. }
            | Self::RemoveMask { id }
            | Self::ApplyMask { id }
            | Self::Adjust { id, .. }
            | Self::SetKey { id, .. }
            | Self::RemoveKey { id, .. }
            | Self::ShiftDrawKeys(timeline::DrawKeyShift { id, .. })
            | Self::ReverseVideoKeys(timeline::VideoKeyReverse { id, .. })
            | Self::SetClipGrade(ClipGradeEdit { id, .. })
            | Self::PasteVideoKeys(timeline::VideoKeyPaste {
                destination: id, ..
            })
            | Self::SetMotionPath(timeline::MotionPathEdit { id, .. })
            | Self::SetGuide { id, .. }
            | Self::DetachMotionGuide { id, .. }
            | Self::ClearMotionPath { id, .. }
            | Self::AddHint { id, .. }
            | Self::MoveHint { id, .. }
            | Self::RemoveHint { id, .. }
            | Self::ClearHints { id, .. }
            | Self::SetSpan { id, .. }
            | Self::ClearSpan { id }
            | Self::MoveSpan { id, .. }
            | Self::RetimeClip { id, .. }
            | Self::ReplaceClipPicture { id, .. }
            | Self::SetFrameHold { id, .. }
            | Self::RenderClipGain { id }
            | Self::SplitLayer { id, .. }
            | Self::SetKeepArea { id, .. }
            | Self::SetOnion { id, .. }
            | Self::Link { id, .. }
            | Self::Unlink { id }
            | Self::Slip { id, .. }
            | Self::Slide { id, .. }
            | Self::Ripple { id, .. }
            | Self::SetInteraction(Interaction { id, .. })
            | Self::ClearInteraction { id, .. }
            | Self::BindColor { id, .. }
            | Self::UnbindColor { id, .. }
            | Self::SetSymbolInstance(timeline::symbols::SetSymbolInstance { id, .. })
            | Self::UnpackComposition(timeline::symbols::compositions::UnpackComposition { id })
            | Self::DetachSymbol(timeline::symbols::detach::DetachSymbol { id })
            | Self::SetCompositionInstance(
                timeline::symbols::compositions::SetCompositionInstance { id, .. },
            ) => Some(id),
            Self::EditFontLabels { .. }
            | Self::AddFontCollection(_)
            | Self::SetFontCollection(_)
            | Self::RemoveFontCollection { .. }
            | Self::AddFont(_)
            | Self::AddFontFamily(_)
            | Self::RemoveFont { .. }
            | Self::AddText(_)
            | Self::AddTitle(_)
            | Self::AddSymbol(_)
            | Self::AddComposition(_)
            | Self::SetComposition(_)
            | Self::RemoveComposition { .. }
            | Self::SetSymbol(_)
            | Self::RemoveSymbol { .. }
            | Self::PlaceSymbol(_)
            | Self::EditSymbol(_)
            | Self::Precompose(_)
            | Self::PlaceComposition(_)
            | Self::PlaceRecording(_)
            | Self::CropRecording { .. }
            | Self::EditComposition(_)
            | Self::EditDrawScene { .. }
            | Self::AddCaptionTrack(_)
            | Self::SetCaptionTrack(_)
            | Self::RemoveCaptionTrack { .. }
            | Self::AddCaption(_)
            | Self::SetCaption(_)
            | Self::EditCaptionGesture(_)
            | Self::SplitCaption { .. }
            | Self::MergeCaptionWithNext { .. }
            | Self::DuplicateCaption { .. }
            | Self::RemoveCaption { .. }
            | Self::ImportCaptions(_)
            | Self::AddPhoto(_)
            | Self::ImportPhotoChoices(_)
            | Self::CreateVirtualCopy { .. }
            | Self::DetachVirtualCopy { .. }
            | Self::SetPhoto(_)
            | Self::DevelopPhoto(_)
            | Self::PhotoDevelopVariant(_)
            | Self::SyncPhotoCatalog(_)
            | Self::EditPhotoTrash { .. }
            | Self::EditPhotoStack { .. }
            | Self::EditPhotoExportPreset { .. }
            | Self::EditPhotoMaskEffect { .. }
            | Self::ApplyPhotoMaskEffect { .. }
            | Self::EditPhotoSmartAlbum { .. }
            | Self::EditPhotoCatalogFields { .. }
            | Self::ImportXmp(_)
            | Self::RemovePhoto { .. }
            | Self::PlacePhoto(_)
            | Self::EditPhotoPrint { .. }
            | Self::AddAlbum { .. }
            | Self::SetAlbum { .. }
            | Self::RemoveAlbum { .. }
            | Self::IncludePhoto { .. }
            | Self::ExcludePhoto { .. }
            | Self::SaveFilter(_)
            | Self::RemoveFilter { .. }
            | Self::AddRaster(_)
            | Self::SetFrame(_)
            | Self::ApplyLayoutSuggestion(_)
            | Self::ClearFrame { .. }
            | Self::Align(_)
            | Self::Distribute(_)
            | Self::MoveClip { .. }
            | Self::TrimClip { .. }
            | Self::PlaceClip { .. }
            | Self::SetBeatSample { .. }
            | Self::SetClip { .. }
            | Self::EditClipGain { .. }
            | Self::FadeClip { .. }
            | Self::SplitClip { .. }
            | Self::ConsolidateClips(_)
            | Self::ApplyWaveformSync(_)
            | Self::HealAudioClip(_)
            | Self::RepeatAudioClip(_)
            | Self::PunchAudioRange(_)
            | Self::PrintAudioTrack(_)
            | Self::SplitAudioTrackMono(_)
            | Self::WriteMixRange(_)
            | Self::ThinMixAutomation(_)
            | Self::TransferMixAutomation(_)
            | Self::RemoveClip { .. }
            | Self::PhotoSamplerPoint { .. }
            | Self::Sequence(_)
            | Self::InspectArrangements {}
            | Self::RemoveWorkbookMacros
            | Self::AddSheet { .. }
            | Self::RenameSheet { .. }
            | Self::RemoveSheet { .. }
            | Self::AddChart(_)
            | Self::SetChart(_)
            | Self::RemoveChart { .. }
            | Self::AddTable(_)
            | Self::SetTable(_)
            | Self::RemoveTable { .. }
            | Self::SetCell { .. }
            | Self::SetRange { .. }
            | Self::SplitColumn(_)
            | Self::FillDown(_)
            | Self::SortRange(_)
            | Self::DistinctRows(_)
            | Self::GroupSubtotals(_)
            | Self::ClearRange { .. }
            | Self::AddPivot(_)
            | Self::SetPivot(_)
            | Self::RefreshPivot { .. }
            | Self::ShowPivotDetails { .. }
            | Self::RemovePivot { .. }
            | Self::FormatRange(_)
            | Self::AddHighlightRule(_)
            | Self::ClearHighlightRules { .. }
            | Self::SetListValidation(_)
            | Self::SetFreezePanes(_)
            | Self::SheetView(_)
            | Self::Sparkline(_)
            | Self::SetRangeFilter(_)
            | Self::SetClipLabel(_)
            | Self::EditLabelPreset { .. }
            | Self::EditVideoGuides { .. }
            | Self::ClearListValidation { .. }
            | Self::AddParagraph { .. }
            | Self::SetParagraph { .. }
            | Self::PaintTextFormat(_)
            | Self::CopyTextFragment(_)
            | Self::PasteTextFragment(_)
            | Self::FormatText { .. }
            | Self::ProposeParagraph(_)
            | Self::DecideReview(_)
            | Self::AddComment(_)
            | Self::ReplyComment(_)
            | Self::ResolveComment { .. }
            | Self::RemoveParagraph { .. }
            | Self::ApplyParagraphComparison(_)
            | Self::ApplyReportReplace(_)
            | Self::MoveParagraph { .. }
            | Self::AddSlide { .. }
            | Self::SetSlide { .. }
            | Self::DuplicateSlide { .. }
            | Self::MoveSlide { .. }
            | Self::RemoveSlide { .. }
            | Self::ImportOutline(..)
            | Self::EditSlideMaster { .. }
            | Self::EditSlideLinks { .. }
            | Self::ArrangeSlideObjects { .. }
            | Self::EditSlideComments { .. }
            | Self::EditSlideMedia { .. }
            | Self::SetSlidePlayback { .. }
            | Self::EditSlideTiming { .. }
            | Self::EditSlideAv { .. }
            | Self::SetSlideFooter { .. }
            | Self::SetSlideTheme { .. }
            | Self::SetMesh(..)
            | Self::SculptScene { .. }
            | Self::SculptGeometry { .. }
            | Self::SculptRig { .. }
            | Self::SculptAnimation { .. }
            | Self::SculptPhysics { .. }
            | Self::SculptLighting { .. }
            | Self::RemoveMesh {}
            | Self::SculptCamera { .. }
            | Self::CreateTexture(_)
            | Self::AddTextureLayer(_)
            | Self::EditTextureDecal { .. }
            | Self::EditTextureStack { .. }
            | Self::EditTextureChannelMix { .. }
            | Self::SetTextureLayer(_)
            | Self::DuplicateTextureLayer(_)
            | Self::RemoveTextureLayer { .. }
            | Self::FlattenTexture { .. }
            | Self::AddTextureMask(_)
            | Self::CopyTextureMask(_)
            | Self::ImportTextureMask(_)
            | Self::SetTextureMask(_)
            | Self::FillTextureChannel(_)
            | Self::PaintTextureChannel(_)
            | Self::RemoveTextureChannel { .. }
            | Self::PaintTextureMask(_)
            | Self::InvertTextureMask { .. }
            | Self::InvertTextureMaskValues { .. }
            | Self::ClearTextureMask { .. }
            | Self::RemoveTextureMask { .. }
            | Self::PaintTexture(_)
            | Self::RemoveTexture { .. }
            | Self::RemoveMeshMap { .. }
            | Self::JoinThroughEdit(..)
            | Self::CloseVideoGap(..)
            | Self::VideoRangeEdit(..)
            | Self::Roll { .. }
            | Self::SaveTracks
            | Self::SaveAudioTracks
            | Self::SetMixTrack(_)
            | Self::ApplyMixStrip { .. }
            | Self::AddMixBus { .. }
            | Self::RemoveMixBus { .. }
            | Self::AddTrack(_)
            | Self::SetTrack(_)
            | Self::RemoveTrack { .. }
            | Self::MoveToTrack { .. }
            | Self::SetTimeline { .. }
            | Self::Appearance { .. }
            | Self::Compound { .. }
            | Self::Boolean { .. }
            | Self::AddBoard { .. }
            | Self::SetBoard { .. }
            | Self::FitBoard { .. }
            | Self::RemoveBoard { .. }
            | Self::ReorderBoard { .. }
            | Self::SetPrototypeBoolean(_)
            | Self::ClearPrototypeBoolean { .. }
            | Self::AddColor { .. }
            | Self::SetColor { .. }
            | Self::RemoveColor { .. }
            | Self::AddColorMode { .. }
            | Self::RenameColorMode { .. }
            | Self::RemoveColorMode { .. }
            | Self::ImportColors { .. }
            | Self::UseColorMode { .. }
            | Self::SetBoardColorMode { .. }
            | Self::PublicationDuplicate { .. }
            | Self::Publication { .. }
            | Self::EditPublicationNumbering { .. }
            | Self::Component { .. }
            | Self::Story { .. }
            | Self::PublicationIndex { .. }
            | Self::RelinkPublicationArtwork { .. }
            | Self::ImportStencil { .. }
            | Self::TraceStencil { .. }
            | Self::EditStencil { .. }
            | Self::EditSketch { .. }
            | Self::EditReport { .. }
            | Self::EditReportStructure { .. }
            | Self::EditPdf { .. }
            | Self::ImportPdf { .. }
            | Self::EditMulticam { .. }
            | Self::EditTimelineMarker { .. }
            | Self::EditMaterial { .. }
            | Self::EditDepthPhoto { .. }
            | Self::EditPhotoDimensions { .. }
            | Self::EditMotion { .. }
            | Self::EditMotionController { .. }
            | Self::EditExpression { .. }
            | Self::EditLayerComps { .. }
            | Self::PasteToArtboards { .. }
            | Self::DrawSelectionSet { .. }
            | Self::ObjectBlend { .. }
            | Self::EditDrawColors { .. }
            | Self::EditPathEndpoints { .. }
            | Self::PlaceImage(_) => None,
        }
    }
}

fn default_fill() -> String {
    "#000000".to_owned()
}

fn default_stroke() -> String {
    "none".to_owned()
}

fn default_stroke_width() -> f64 {
    1.0
}

fn default_opacity() -> f64 {
    1.0
}

fn default_visibility() -> bool {
    true
}

// An omitted patch field keeps its current value. A present field must contain
// the same type accepted by the document schema.
fn present<'de, T, D>(deserializer: D) -> Result<Option<T>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    T::deserialize(deserializer).map(Some)
}

impl Document {
    pub fn new(width: u32, height: u32) -> Result<Self, String> {
        Self::new_sized(f64::from(width), f64::from(height))
    }

    /// Creates a document with positive viewport dimensions, including fractional pixels.
    pub fn new_sized(width: f64, height: f64) -> Result<Self, String> {
        Self::try_from(DocumentData {
            width,
            height,
            layers: Vec::new(),
            groups: Vec::new(),
            components: ComponentLibrary::default(),
            penpot_libraries: LibraryOrigins::default(),
            compounds: Default::default(),
            patterns: Default::default(),
            gradient_presets: Vec::new(),
            artboards: None,
            prototype_booleans: Vec::new(),
            interactions: Vec::new(),
            color_tokens: Vec::new(),
            color_modes: Vec::new(),
            active_color_mode: None,
            board_color_modes: Default::default(),
            openraster: None,
            timeline: None,
            timeline_markers: Vec::new(),
            symbols: None,
            draw_scenes: None,
            tracks: None,
            captions: None,
            recordings: Vec::new(),
            media_root: None,
            recording_transcripts: Default::default(),
            episode: None,
            multicam: None,
            motion_scene: None,
            motion_controllers: None,
            expressions: Default::default(),
            level_controls: Default::default(),
            draw_perspective: None,
            artwork_views: Vec::new(),
            artwork_guides: Default::default(),
            video_guides: Default::default(),
            photo_sampler_points: Vec::new(),
            layer_comps: Default::default(),
            selection: None,
            assets: Vec::new(),
            audio: None,
            audio_assets: Vec::new(),
            docs: None,
            pdf: None,
            pdf_assets: Vec::new(),
            sculpt: None,
            sculpt_scene: None,
            sculpt_animation: None,
            sculpt_physics: None,
            sculpt_physics_bake: None,
            sculpt_lighting: None,
            sculpt_cameras: Vec::new(),
            sketch: None,
            stencil: None,
            publication: None,
            material_graph: None,
            mesh_assets: Vec::new(),
            font_assets: Vec::new(),
            raw_assets: Vec::new(),
            depth_photo: None,
            print_density: None,
            smart_assets: Vec::new(),
            font_collections: Vec::new(),
            font_labels: Default::default(),
            photo_library: raster::PhotoLibrary::default(),
            inspection: None,
            project_preferences: preferences::ProjectPreferences::default(),
            photo_actions: photo_action::Library::default(),
            draw_selection_sets: Default::default(),
            clip_label_presets: Default::default(),
        })
    }

    /// Applies changes in order and commits only if every change succeeds.
    /// Edit IDs equal to `@selection` refer to the selection at the start of the batch.
    pub fn edit(&mut self, changes: &[Value]) -> Result<(), String> {
        *self = self.edited_changes(
            changes
                .iter()
                .flat_map(Change::parse_all)
                .map(|change| change.map_err(|error| error.to_string())),
        )?;
        Ok(())
    }

    fn edited_changes(
        &self,
        changes: impl IntoIterator<Item = Result<Change, String>>,
    ) -> Result<Self, String> {
        self.edited_batch(changes, &[])
    }

    fn edited_batch(
        &self,
        changes: impl IntoIterator<Item = Result<Change, String>>,
        steps: &[batch::Step],
    ) -> Result<Self, String> {
        let mut changes = changes.into_iter();
        let first = changes.next();
        if let Some(Ok(Change::Component {
            edit: components::ComponentEdit::TransferOverrides(edit),
        })) = &first
        {
            if changes.next().is_some() {
                return Err("component override transfer must be the only edit in a batch".into());
            }
            let plan = self.plan_role_transfer(edit)?;
            return self.edited_ordinary_changes(plan.changes.into_iter().map(Ok));
        }
        self.edited_steps(first.into_iter().chain(changes), steps, None)
    }

    fn edited_ordinary_changes(
        &self,
        changes: impl IntoIterator<Item = Result<Change, String>>,
    ) -> Result<Self, String> {
        self.edited_steps(changes, &[], None)
    }

    /// Applies a batch. With `steps`, an error names its operation. Then a second pass gives the
    /// errors of later operations too, if they do not depend on the first. It starts from the
    /// operation number `failed`, and keeps a copy of the document before each operation.
    fn edited_steps(
        &self,
        changes: impl IntoIterator<Item = Result<Change, String>>,
        steps: &[batch::Step],
        failed: Option<usize>,
    ) -> Result<Self, String> {
        let mut errors = BatchErrors::default();
        let mut missing = HashSet::new();
        let mut candidate = self.clone();
        let mut processed_pixels = 0;
        let mut photo_work = raster::PhotoImportWork::default();
        let mut text_work = 0;
        let mut format_work = 0;
        let mut grid_recalculations = 0;
        let mut frame_work = 0;
        let mut smart_work = 0;
        let mut component_guard = candidate.component_guard()?;
        let mut compound_guard = candidate.compound_guard()?;
        let mut blend_guard = candidate.object_blend_guard()?;
        let mut compound_work = 0;
        let mut consolidated = false;
        let mut waveform_sync = false;
        let mut printed_audio = false;
        let mut number = 0;
        for change in changes {
            if !matches!(&change, Ok(Change::Reorder { placed: true, .. })) {
                number += 1;
            }
            let step = steps.get(number.max(1) - 1);
            if let Some(step) = step
                && !errors.is_empty()
                && step.needs(&missing)
            {
                missing.extend(step.own().map(str::to_owned));
                errors.skip();
                continue;
            }
            let before = failed
                .is_some_and(|failed| number >= failed)
                .then(|| candidate.clone());
            let result = change.and_then(|mut change| {
                if matches!(&change, Change::ConsolidateClips(_))
                    && std::mem::replace(&mut consolidated, true)
                {
                    return Err("a batch can consolidate one audio range".into());
                }
                if matches!(&change, Change::ApplyWaveformSync(_))
                    && std::mem::replace(&mut waveform_sync, true)
                {
                    return Err("A batch can synchronize one recorder clip".into());
                }
                if matches!(&change, Change::PrintAudioTrack(_))
                    && std::mem::replace(&mut printed_audio, true)
                {
                    return Err("a batch can print one audio track".into());
                }
                if let Some(id) = change.layer_or_group_id_mut()
                    && id == "@selection"
                {
                    *id = self.resolve_selection(id)?.to_owned();
                }
                match &mut change {
                    Change::Align(options) | Change::Distribute(options) => {
                        options.resolve_selection(self)?
                    }
                    Change::Clone(CloneStroke {
                        source_layer: Some(id),
                        ..
                    })
                    | Change::Heal(CloneStroke {
                        source_layer: Some(id),
                        ..
                    }) if id == "@selection" => {
                        *id = self.resolve_selection(id)?.to_owned();
                    }
                    Change::Roll { left, right, .. } | Change::Slide { left, right, .. } => {
                        if left == "@selection" {
                            *left = self.resolve_selection(left)?.to_owned();
                        }
                        if right == "@selection" {
                            *right = self.resolve_selection(right)?.to_owned();
                        }
                    }
                    Change::Group { members, .. } => self.resolve_member_selections(members)?,
                    Change::Compound { edit } => edit.resolve_initial(self)?,
                    Change::ObjectBlend { edit } => edit.resolve_initial(self)?,
                    Change::Appearance { edit } => edit.resolve_initial(self)?,
                    Change::Boolean { members, .. } => self.resolve_member_selections(members)?,
                    Change::FitBoard {
                        target: Some(target),
                        ..
                    } if target == "@selection" => {
                        *target = self.resolve_selection(target)?.to_owned();
                    }
                    Change::Clip { mask, .. } if mask == "@selection" => {
                        *mask = self.resolve_selection(mask)?.to_owned();
                    }
                    _ => {}
                }
                change.name_whole_objects(&candidate);
                if let Change::EditSmart { changes, .. } = &change {
                    smart_work += changes.len();
                    if smart_work > raster::MAX_SMART_SOURCE_EDITS {
                        return Err(
                            "batch exceeds the Smart Object contents operation limit".into()
                        );
                    }
                }
                let component_boundary = matches!(
                    &change,
                    Change::Component { .. }
                        | Change::SetColor { .. }
                        | Change::RemoveColor { .. }
                        | Change::UseColorMode { .. }
                        | Change::RemoveColorMode { .. }
                        | Change::ImportColors { .. }
                );
                if component_boundary
                    && candidate.settle_components(&component_guard, &mut text_work)?
                {
                    candidate.reflow_frames(&mut frame_work)?;
                }
                let compound_edit = if let Change::Compound { edit } = &change {
                    compound_work += edit.work();
                    if compound_work > compound::MAX_MEMBER_CHANGES {
                        return Err("batch exceeds the Draw compound operation budget".into());
                    }
                    true
                } else {
                    false
                };
                let compound_paint = compound::affects_compound_paint(&change)
                    || matches!(&change, Change::Delete { .. });
                let compound_boundary = compound_edit
                    || compound_paint
                    || matches!(
                        &change,
                        Change::Align(_) | Change::Distribute(_) | Change::FitBoard { .. }
                    );
                if compound_boundary
                    && candidate.settle_compounds(&compound_guard, false, &mut compound_work)?
                {
                    compound_guard = candidate.compound_guard()?;
                }
                let blend_edit = matches!(&change, Change::ObjectBlend { .. });
                if blend_edit {
                    candidate.settle_object_blends(&blend_guard)?;
                }
                let affects_tracks = matches!(
                    &change,
                    Change::Delete { .. }
                        | Change::Duplicate { .. }
                        | Change::Reorder { .. }
                        | Change::Group { .. }
                        | Change::ApplyLayoutSuggestion(_)
                        | Change::Ungroup { .. }
                        | Change::Clip { .. }
                        | Change::Unclip { .. }
                        | Change::Boolean { .. }
                        | Change::Compound { .. }
                        | Change::ObjectBlend { .. }
                        | Change::Appearance { .. }
                        | Change::SetSpan { .. }
                        | Change::MoveSpan { .. }
                        | Change::RetimeClip { .. }
                        | Change::ClearSpan { .. }
                        | Change::SplitLayer { .. }
                        | Change::JoinThroughEdit(..)
                        | Change::Link { .. }
                        | Change::Unlink { .. }
                        | Change::PlaceClip { .. }
                        | Change::SetBeatSample { .. }
                        | Change::MoveClip { .. }
                        | Change::TrimClip { .. }
                        | Change::SplitClip { .. }
                        | Change::ConsolidateClips(_)
                        | Change::ApplyWaveformSync(_)
                        | Change::HealAudioClip(_)
                        | Change::RepeatAudioClip(_)
                        | Change::PunchAudioRange(_)
                        | Change::RemoveClip { .. }
                        | Change::SetTimeline { .. }
                        | Change::AddTitle(_)
                        | Change::EditMulticam { .. }
                        | Change::PlaceSymbol(_)
                        | Change::Precompose(_)
                        | Change::UnpackComposition(_)
                        | Change::PlaceComposition(_)
                        | Change::PlaceImage(_)
                        | Change::PlaceRecording(_)
                        | Change::SetCompositionInstance(_)
                        | Change::MoveToTrack { .. }
                        | Change::Slip { .. }
                        | Change::Roll { .. }
                        | Change::Slide { .. }
                        | Change::Ripple { .. }
                        | Change::CloseVideoGap(_)
                        | Change::VideoRangeEdit(_)
                );
                candidate.reconcile_draw_selection_sets();
                let affects_frames = change.affects_frames();
                let frame_pins = affects_frames.then(|| candidate.frame_pin_basis());
                let prior_layers = candidate.layers.len();
                let prior_groups = candidate.groups.len();
                let absolute_anchor = match &change {
                    Change::SetFrameItem(args) => args.absolute_anchor(&candidate)?,
                    _ => None,
                };
                candidate.apply(
                    change,
                    &mut processed_pixels,
                    &mut photo_work,
                    &mut text_work,
                    &mut format_work,
                    &mut grid_recalculations,
                )?;
                candidate.reconcile_draw_selection_sets();
                if blend_edit {
                    blend_guard = candidate.object_blend_guard()?;
                }
                candidate.validate_texture_decal_dependencies()?;
                candidate.validate_hierarchy()?;
                candidate.validate_compound_structure()?;
                if compound_paint {
                    candidate.settle_compounds(&compound_guard, true, &mut compound_work)?;
                }
                if compound_edit || compound_paint {
                    compound_guard = candidate.compound_guard()?;
                }
                if affects_tracks {
                    candidate.reconcile_saved_tracks()?;
                }
                let reflowed = if let Some(previous) = frame_pins {
                    candidate.reflow_resized_frames(&mut frame_work, previous)?
                } else {
                    false
                };
                let restored = if let Some(anchor) = absolute_anchor {
                    anchor.restore(&mut candidate)?
                } else {
                    false
                };
                if reflowed || restored {
                    candidate.validate_hierarchy()?;
                }
                if component_boundary {
                    component_guard = candidate.component_guard()?;
                }
                candidate.reconcile_draw_selection_sets();
                if affects_tracks
                    || prior_layers != candidate.layers.len()
                    || prior_groups != candidate.groups.len()
                {
                    candidate.reconcile_layer_comps();
                }
                Ok(())
            });
            let Err(error) = result else {
                continue;
            };
            let Some(step) = step else {
                return Err(format!("change {number}: {error}"));
            };
            if failed.is_none() && steps.len() > 1 {
                let again = steps.iter().flat_map(batch::Step::changes);
                return self.edited_steps(again, steps, Some(number));
            }
            errors.add(&step.label, &candidate.name_shape(error, step));
            let Some(before) = before.filter(|_| !errors.is_full()) else {
                break;
            };
            candidate = before;
            component_guard = candidate.component_guard()?;
            compound_guard = candidate.compound_guard()?;
            blend_guard = candidate.object_blend_guard()?;
            missing.extend(
                step.own()
                    .filter(|id| {
                        candidate.layers.iter().all(|layer| layer.id != *id)
                            && candidate.groups.iter().all(|group| group.id != *id)
                    })
                    .map(str::to_owned),
            );
        }
        errors.into_result()?;
        if candidate.settle_components(&component_guard, &mut text_work)? {
            candidate.reflow_frames(&mut frame_work)?;
            candidate.validate_hierarchy()?;
        }
        if candidate.settle_compounds(&compound_guard, false, &mut compound_work)? {
            candidate.reflow_frames(&mut frame_work)?;
            candidate.validate_hierarchy()?;
        }
        candidate.settle_object_blends(&blend_guard)?;
        candidate.settle_points();
        candidate.reconcile_draw_selection_sets();
        candidate.reconcile_layer_comps();
        candidate.retain_publication_references();
        candidate.retain_board_color_modes();
        if let Some(layout) = &candidate.publication {
            layout.validate(&candidate)?;
        }
        candidate.validate_arrangement_workspace()?;
        candidate.refresh_motion_guides()?;
        candidate.validate_timeline()?;
        candidate.validate_video_adjustments()?;
        candidate.validate_captions()?;
        candidate.validate_multicam()?;
        candidate.validate_motion()?;
        candidate.validate_motion_controllers()?;
        candidate.validate_level_controls()?;
        candidate.validate_draw_perspective()?;
        candidate.validate_artwork_guides()?;
        candidate.validate_artwork_views()?;
        candidate.validate_expressions()?;
        candidate.refresh_multicam_base()?;
        candidate.validate_symbols()?;
        candidate.validate_draw_scenes()?;
        self.validate_sketch_edit(&candidate)?;
        if let Some(graph) = &candidate.material_graph
            && !self
                .material_graph
                .as_ref()
                .is_some_and(|before| Arc::ptr_eq(before, graph))
        {
            graph.validate()?;
        }
        candidate.validate_depth_photo()?;
        candidate.validate_draw_appearance()?;
        candidate.validate_envelopes()?;
        candidate.validate_saved_tracks()?;
        candidate.validate_dash_work()?;
        if let Some(docs) = &mut candidate.docs {
            docs.validate()?;
            docs.calculate_grid()?;
        }
        candidate.refresh_raster_assets()?;
        candidate.smart_assets = candidate.smart_assets.referenced_by(&candidate.layers)?;
        candidate.raw_assets = candidate.raw_assets.referenced_by(
            &candidate.photo_library,
            candidate
                .depth_photo
                .as_ref()
                .map(|source| source.source.as_str()),
        )?;
        candidate.audio_assets = candidate
            .audio_assets
            .referenced_by(candidate.audio.as_ref())?;
        candidate.mesh_assets = candidate
            .mesh_assets
            .referenced_by(candidate.sculpt_states())?;
        candidate.validate_typography_budget()?;
        let mut font_assets = candidate.font_assets.referenced_by(
            &candidate.layers,
            &candidate.font_collections,
            candidate.captions.as_deref(),
        )?;
        if let Some(layout) = &candidate.publication {
            font_assets.retain_required(&candidate.font_assets, layout.story_fonts())?;
        }
        if let Some(episode) = &candidate.episode {
            font_assets.retain_required(&candidate.font_assets, episode.graphic_fonts())?;
            font_assets.retain_required(&candidate.font_assets, episode.brand_fonts())?;
        }
        candidate.font_assets = font_assets;
        candidate.validate_publication_wrap_flow()?;
        candidate.validate_sculpt_scene()?;
        candidate.validate_sculpt_animation()?;
        candidate.validate_sculpt_lighting()?;
        if !candidate.assets.within_limits() {
            return Err("document exceeds the embedded PNG asset limit".into());
        }
        Ok(candidate)
    }

    fn resolve_member_selections(&self, members: &mut [String]) -> Result<(), String> {
        for member in members
            .iter_mut()
            .filter(|member| member.as_str() == "@selection")
        {
            *member = self.resolve_selection(member)?.to_owned();
        }
        Ok(())
    }

    fn view(&self, include_assets: bool) -> DocumentView<'_> {
        DocumentView {
            width: self.width,
            height: self.height,
            layers: &self.layers,
            groups: &self.groups,
            components: &self.components,
            penpot_libraries: &self.penpot_libraries,
            compounds: &self.compounds,
            patterns: &self.patterns,
            gradient_presets: &self.gradient_presets,
            artboards: self.artboards.as_deref(),
            prototype_booleans: &self.prototype_booleans,
            interactions: &self.interactions,
            color_tokens: &self.color_tokens,
            color_modes: &self.color_modes,
            active_color_mode: self.active_color_mode.as_deref(),
            board_color_modes: &self.board_color_modes,
            openraster: self.openraster.as_ref(),
            timeline: self.timeline,
            timeline_markers: &self.timeline_markers,
            symbols: self.symbols.as_deref(),
            draw_scenes: self.draw_scenes.as_ref(),
            tracks: self.tracks.as_deref(),
            captions: self.captions.as_deref(),
            recordings: self.recordings.to_vec(),
            media_root: self.media_root.as_deref(),
            recording_transcripts: Default::default(),
            episode: self.episode.as_deref().map(|episode| episode.view(false)),
            multicam: self.multicam.as_deref(),
            motion_scene: self.motion_scene.as_deref(),
            motion_controllers: self.motion_controllers.as_deref(),
            expressions: &self.expressions,
            level_controls: &self.level_controls,
            draw_perspective: self.draw_perspective.as_ref(),
            artwork_views: &self.artwork_views,
            artwork_guides: &self.artwork_guides,
            video_guides: &self.video_guides,
            photo_sampler_points: &self.photo_sampler_points,
            layer_comps: &self.layer_comps,
            selection: self.selection.as_deref(),
            assets: (include_assets && !self.assets.is_empty()).then_some(&self.assets),
            audio: self.audio.as_ref(),
            audio_assets: (include_assets && !self.audio_assets.is_empty())
                .then(|| self.audio_assets.records(false)),
            docs: self.docs.as_ref(),
            pdf: self.pdf.as_deref(),
            pdf_assets: (include_assets && !self.pdf_assets.is_empty()).then_some(&self.pdf_assets),
            sculpt: self.sculpt.as_ref(),
            sculpt_scene: self.sculpt_scene.as_deref(),
            sculpt_animation: self.sculpt_animation.as_deref(),
            sculpt_physics: self.sculpt_physics.as_deref(),
            sculpt_physics_bake: self.sculpt_physics_bake.as_deref(),
            sculpt_lighting: self.sculpt_lighting.as_deref(),
            sculpt_cameras: &self.sculpt_cameras,
            sketch: self.sketch.as_deref(),
            stencil: self.stencil.as_deref(),
            publication: self.publication.as_ref(),
            material_graph: self.material_graph.as_deref(),
            mesh_assets: (include_assets && !self.mesh_assets.is_empty())
                .then_some(&self.mesh_assets),
            font_assets: (include_assets && !self.font_assets.is_empty())
                .then_some(&self.font_assets),
            smart_assets: (include_assets && !self.smart_assets.is_empty())
                .then_some(&self.smart_assets),
            raw_assets: (include_assets && !self.raw_assets.is_empty()).then_some(&self.raw_assets),
            depth_photo: self.depth_photo.as_ref(),
            print_density: self.print_density,
            font_collections: &self.font_collections,
            font_labels: &self.font_labels,
            photo_library: &self.photo_library,
            inspection: self.inspection(),
            project_preferences: self.project_preferences,
            photo_actions: &self.photo_actions,
            draw_selection_sets: &self.draw_selection_sets,
            clip_label_presets: &self.clip_label_presets,
        }
    }

    fn project_view(&self) -> DocumentView<'_> {
        let mut view = self.view(false);
        view.episode = self.episode.as_deref().map(|episode| episode.view(true));
        for (recording, stored) in self.recordings.iter().zip(&mut view.recordings) {
            if let Some(transcript) = &recording.transcript {
                view.recording_transcripts
                    .insert(&recording.id, &transcript.record().digest);
                stored.transcript = None;
            }
        }
        view
    }

    pub fn inspect(&self) -> Value {
        let mut view = self.view(false);
        view.recordings.clear();
        view.inspection = None;
        view.sculpt_scene = None;
        view.sculpt_physics = None;
        view.sculpt_physics_bake = None;
        let mut state = serde_json::to_value(view).expect("valid documents are JSON serializable");
        if !self.recordings.is_empty() {
            state["recordings"] = Value::Array(
                self.recordings
                    .iter()
                    .map(recordings::RecordingSource::summary)
                    .collect(),
            );
        }
        if let Some(clock) = self.timeline_clock() {
            state["timeline_clock"] = serde_json::json!(clock);
        }
        if self.inspection.is_some() {
            state["has_inspection"] = Value::Bool(true);
        }
        if self.draw_scenes.is_some() {
            state["scene_sequence"] = self
                .draw_scene_sequence()
                .expect("Draw scenes are validated");
        }
        if self.has_draw_envelopes() {
            state["draw_envelopes"] = self.inspect_envelopes().expect("envelopes are validated");
            if let Some(paths) = self.bent_group_paths().expect("envelopes are validated") {
                state["bent_paths"] = paths;
            }
        }
        if self.has_draw_appearance() {
            state["draw_appearance"] = self
                .appearance_preview()
                .expect("Draw appearance is validated");
        }
        if self.has_canvas_components() {
            state["components"] = self
                .canvas_components()
                .expect("component scene is validated");
        }
        if self.sketch.is_some() {
            state["sketch"] = self.sketch_state().expect("sketch geometry is validated");
        }
        if let Ok(layout) = self.publication_info() {
            state["publication"] = layout;
        }
        if self.multicam.is_some() {
            state["multicam"] = self.inspect_multicam();
        }
        if !self.expression_blur.is_empty() {
            state["sampled_blur"] = serde_json::json!(self.expression_blur);
        }
        if let Some(motion) = &self.motion_frame {
            state["motion_sample"] = serde_json::json!(motion);
        }
        if self.material_graph.is_some() {
            state["material_graph"] = self
                .material_graph_state()
                .expect("material graph is validated");
        }
        if !self.font_collections.is_empty() {
            state["font_collections"] = self.font_collections();
        }
        if let Some(tracks) = &self.tracks {
            state["tracks"] = tracks.view(self);
            let disabled: Vec<_> = tracks.disabled_picture_ids().collect();
            if !disabled.is_empty() {
                state["disabled_picture_clips"] = serde_json::json!(disabled);
            }
        }
        if self.sculpt_physics.is_some() {
            state["sculpt_physics"] = serde_json::json!(self.sculpt_physics_status());
        }
        if self.sculpt_scene.is_some() {
            state["sculpt_scene"] =
                serde_json::json!(self.inspect_sculpt_scene().expect("valid Sculpt scene"));
        }
        if let Some(tiles) = self.sculpt.as_ref().and_then(Sculpt::material_tiles) {
            state["sculpt"]["material_tiles"] =
                serde_json::to_value(tiles).expect("Sculpt tiles are JSON serializable");
        }
        if let Some(bounds) = self.sculpt_decal_base_bounds() {
            state["sculpt"]["base_bounds"] = bounds;
        }
        if let Some(deck) = state.get_mut("docs").and_then(|docs| docs.get_mut("deck")) {
            docs::strip_slide_media(deck);
        }
        if let Some(info) = self.docs.as_ref().and_then(Docs::workbook_macros_info) {
            state["docs"]["workbook_macros"] = info;
        }
        if let Some(sheets) = self.docs.as_ref().and_then(Docs::grid_inspection) {
            state["docs"]["sheets"] = sheets;
        }
        if let Some(audio) = &self.audio {
            audio.inspect_track_locks(&mut state["audio"]);
            if let Some(clock) = audio.inspect_beat_clock() {
                state["audio"]["beat_clock"] = clock;
            }
        }
        for (index, layer) in self.layers.iter().enumerate() {
            if layer.track_locked {
                state["layers"][index]["track_locked"] = Value::Bool(true);
            }
            let segments = layer.shape_segments();
            if !segments.is_empty() {
                state["layers"][index]["shape_segments"] = serde_json::to_value(segments)
                    .expect("shape tween segments are JSON serializable");
            }
            let paths = layer.motion_paths();
            if !paths.is_empty() {
                state["layers"][index]["motion_paths"] =
                    serde_json::to_value(paths).expect("motion path samples are JSON serializable");
            }
            if let Some(mask) = layer
                .raster
                .as_ref()
                .and_then(|raster| raster.mask.as_ref())
            {
                let info = &mut state["layers"][index]["raster"]["mask"];
                info["feather"] = Value::from(mask.feather);
                if let Some(asset) = self.inspected_feather_asset(mask) {
                    info["feather_asset"] = Value::String(asset.to_owned());
                }
            }
            state["layers"][index]["onion"] = Value::Bool(layer.onion);
            state["layers"][index]["keep_area"] = Value::Bool(layer.keep_area);
            if let Some(footage) = raster::layer_footage(layer)
                && let Some(shown) = layer
                    .raster
                    .as_ref()
                    .and_then(|raster| raster.sampled_frame)
            {
                state["layers"][index]["raster"]["footage"]["time_us"] =
                    Value::from(footage.shown_us(shown as u32));
            } else if let Some(asset) = self.multicam_display_asset(&layer.id).or_else(|| {
                let raster = layer.raster.as_ref()?;
                raster.sampled_frame.map(|_| raster.display_asset())
            }) {
                state["layers"][index]["raster"]["frame_asset"] = Value::String(asset.to_owned());
            }
            if let Some(geometry) = layer.title_key_geometry() {
                state["layers"][index]["typography"]["title_key_geometry"] = geometry;
            }
            if let Some(axes) = layer.available_font_axes(&self.font_assets) {
                state["layers"][index]["typography"]["available_axes"] = axes;
            }
            if layer.empty_path_text() {
                state["layers"][index]["typography"]["empty"] = Value::Bool(true);
            }
        }
        state
    }

    /// Returns anchors and handles in the layer's local path coordinates.
    pub fn points(&self, id: &str) -> Result<Value, String> {
        let index = self.layer_index(self.resolve_selection(id)?)?;
        let layer = &self.layers[index];
        let path = layer
            .d
            .as_ref()
            .ok_or_else(|| format!("layer {:?} is not a path", layer.id))?;
        if let Some(points) = &layer.points {
            return Ok(points.describe());
        }
        Ok(path.points())
    }

    /// Exports the first artboard in document order.
    pub fn svg(&self) -> Result<String, String> {
        self.require_no_adjustment_exchange("SVG")?;
        self.require_flattenable_export()?;
        self.svg_viewport(None, None)
    }

    /// Exports the viewport with the supplied artboard ID.
    pub fn svg_for_board(&self, id: &str) -> Result<String, String> {
        self.require_no_adjustment_exchange("SVG")?;
        self.require_flattenable_export()?;
        if let Some(document) = self.publication_projection(Some(id))? {
            return document.svg_viewport(Some(id), None);
        }
        self.svg_viewport(Some(id), None)
    }

    fn svg_viewport(
        &self,
        id: Option<&str>,
        native: Option<png_render::NativeSvg<'_>>,
    ) -> Result<String, String> {
        if self.has_symbol_instances() {
            return self.expanded_symbols()?.svg_viewport(id, native);
        }
        if self.has_draw_envelopes() {
            return self.project_envelopes()?.svg_viewport(id, native);
        }
        let boards = self.artboards();
        let board = match id {
            None => &boards[0],
            Some(id) => boards
                .iter()
                .find(|board| board.id == id)
                .ok_or_else(|| format!("unknown artboard {id:?}"))?,
        };
        if let std::borrow::Cow::Owned(view) = self.board_palette(&board.id)? {
            return view.svg_viewport(id, native);
        }
        self.validate()?;
        let camera = self.draw_camera_viewbox(board);
        let (viewport, zoom) = camera
            .as_ref()
            .map_or((board, 1.0), |(view, scale)| (view, *scale));
        let Artboard {
            x,
            y,
            width,
            height,
            ..
        } = viewport;
        let (output_width, output_height) = (board.width, board.height);
        let mut output = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{output_width}\" height=\"{output_height}\" viewBox=\"{x} {y} {width} {height}\">\n",
        );
        let visible = self.svg_visible_nodes()?;
        let (raster_grid, native_assets) = match native {
            Some(native) => (
                Some(png_render::RasterGrid::new(
                    *x,
                    *y,
                    native.scale * zoom,
                    native.width,
                    native.height,
                )),
                Some(native.assets),
            ),
            None => (None, None),
        };
        let paints = SvgPaintIds {
            rasters: self.write_raster_defs(&mut output, &visible, native_assets)?,
            gradients: self.write_gradient_defs(&mut output, &visible),
            patterns: self.write_pattern_defs(&mut output, &visible)?,
            effects: self.write_effect_defs(&mut output, &visible)?,
        };
        self.write_svg_layers(&mut output, &paints, &visible, raster_grid, viewport)?;
        output.push_str("</svg>\n");
        Ok(output)
    }

    fn apply(
        &mut self,
        change: Change,
        processed_pixels: &mut u64,
        photo_work: &mut raster::PhotoImportWork,
        text_work: &mut usize,
        format_work: &mut usize,
        grid_recalculations: &mut usize,
    ) -> Result<(), String> {
        match change {
            Change::PasteToArtboards { spec } => self.paste_to_artboards(&spec)?,
            Change::DrawSelectionSet { edit } => self.edit_draw_selection_sets(edit)?,
            Change::PublicationDuplicate { edit } => self.apply_publication_duplicate(&edit)?,
            Change::Publication { edit } => self.edit_publication(edit)?,
            Change::EditPublicationNumbering { edit } => self.edit_publication_numbering(edit)?,
            Change::Compound { edit } => self.edit_compound(edit)?,
            Change::Appearance { edit } => self.edit_appearance(edit)?,
            Change::ObjectBlend { edit } => self.edit_object_blend(edit)?,
            Change::EditDrawColors { edit } => self.edit_draw_colors(&edit)?,
            Change::Envelope { edit } => self.edit_envelope(edit)?,
            Change::Component { edit } => self.edit_component(edit, text_work)?,
            Change::Story { edit } => self.edit_publication_story(edit)?,
            Change::RelinkPublicationArtwork {
                id,
                image_data,
                trim_native_to_page,
            } => self.relink_publication_artwork_base64(
                &id,
                &image_data,
                trim_native_to_page,
                processed_pixels,
            )?,
            Change::PublicationIndex { edit } => self.edit_publication_index(edit)?,
            Change::ImportPdf { data, replace } => {
                self.attach_pdf(PdfInput::from_base64(&data)?, replace)?
            }
            Change::EditReport { edit } => self.edit_report(edit)?,
            Change::EditReportStructure { heading, action } => {
                self.apply_report_structure(&heading, action)?
            }
            Change::EditPdf { edit } => self.edit_pdf(edit)?,
            Change::EditSketch { edit } => self.edit_sketch(edit)?,
            Change::EditMaterial { edit } => self.edit_material(edit)?,
            Change::EditDepthPhoto { edit } => self.edit_depth_photo(edit, processed_pixels)?,
            Change::EditPhotoDimensions { edit } => {
                self.edit_photo_dimensions(edit, processed_pixels)?
            }
            Change::ImportStencil { svg, replace } => self.import_stencil(&svg, replace)?,
            Change::TraceStencil {
                image_data,
                dpi,
                threshold,
                replace,
            } => self.trace_stencil_base64(&image_data, threshold, dpi, replace)?,
            Change::EditStencil { edit } => self.edit_stencil(edit)?,
            Change::EditMulticam { edit } => self.edit_multicam(edit)?,
            Change::EditMotion { edit } => self.edit_motion(edit)?,
            Change::EditExpression { edit } => self.edit_expression(edit)?,
            Change::EditFontLabels { edit } => self.edit_font_labels(edit)?,
            Change::AddFontCollection(args) => self.add_font_collection(args)?,
            Change::SetFontCollection(args) => self.set_font_collection(args)?,
            Change::RemoveFontCollection { id } => self.remove_font_collection(&id)?,
            Change::AddFont(args) => self.add_collection_font(args)?,
            Change::AddFontFamily(args) => self.add_collection_font_family(args)?,
            Change::RemoveFont { collection, font } => {
                self.remove_collection_font(&collection, &font)?
            }
            Change::AddText(args) => self.add_text(args, text_work)?,
            Change::AddTitle(args) => self.add_title(args, text_work)?,
            Change::SetTitleKey { id, frame, text } => {
                self.set_title_key(&id, frame, text, text_work)?
            }
            Change::RemoveTitleKey { id, frame } => self.remove_title_key(&id, frame)?,
            Change::AddSymbol(args) => self.add_symbol(args, false)?,
            Change::AddComposition(args) => self.add_symbol(args, true)?,
            Change::SetComposition(args) => self.set_composition(args)?,
            Change::RemoveComposition { id } => self.remove_composition(&id)?,
            Change::SetSymbol(args) => self.set_symbol(args)?,
            Change::RemoveSymbol { id } => self.remove_symbol(&id)?,
            Change::PlaceSymbol(args) => self.place_symbol(args)?,
            Change::SetSymbolInstance(args) => self.set_symbol_instance(args)?,
            Change::EditSymbol(args) => self.edit_symbol(args)?,
            Change::Precompose(args) => self.precompose(args)?,
            Change::UnpackComposition(args) => self.unpack_composition(args)?,
            Change::DetachSymbol(args) => self.detach_symbol(args)?,
            Change::PlaceComposition(args) => self.place_composition(args)?,
            Change::PlaceImage(place) => self.place_image(place)?,
            Change::PlaceRecording(args) => self.place_footage(args)?,
            Change::CropRecording { id, crop } => self.crop_footage(&id, crop)?,
            Change::SetCompositionInstance(args) => self.set_composition_instance(args)?,
            Change::EditComposition(args) => self.edit_composition(args)?,
            Change::EditDrawScene { edit } => self.edit_draw_scene(edit)?,
            Change::AddCaptionTrack(input) => self.add_caption_track(input)?,
            Change::SetCaptionTrack(input) => self.set_caption_track(input)?,
            Change::RemoveCaptionTrack { id } => self.remove_caption_track(&id)?,
            Change::AddCaption(input) => self.add_caption(input)?,
            Change::SetCaption(input) => self.set_caption(input)?,
            Change::EditCaptionGesture(input) => self.edit_caption_gesture(&input)?,
            Change::SplitCaption {
                track,
                id,
                frame,
                new_id,
            } => self.split_caption(&track, &id, frame, new_id)?,
            Change::MergeCaptionWithNext { track, id } => {
                self.merge_caption_with_next(&track, &id)?
            }
            Change::DuplicateCaption {
                track,
                id,
                new_id,
                start,
            } => self.duplicate_caption(track, &id, new_id, start)?,
            Change::RemoveCaption { track, id } => self.remove_caption(&track, &id)?,
            Change::ImportCaptions(input) => self.import_captions(input)?,
            Change::SetText(args) => self.set_text(args, text_work)?,
            Change::TextOnPath(args) => self.text_on_path(args, text_work)?,
            Change::OutlineText { id } => self.outline_text(&id)?,
            Change::EditPathEndpoints { edit } => self.edit_path_endpoints(&edit)?,
            Change::InsertPathAnchors { edit } => self.insert_path_anchors(&edit)?,
            Change::SplitDrawGrid { edit } => self.split_draw_grid(&edit)?,
            Change::OutlineStroke { id } => self.outline_stroke(&id)?,
            Change::SetAdjustment { id, patch } => self.set_video_adjustment(&id, patch)?,
            Change::Create {
                kind,
                id,
                x,
                y,
                width,
                height,
                blend,
                fill,
                gradient,
                fill_rule,
                stroke,
                stroke_width,
                stroke_style,
                adjustment,
                d,
                points,
                opacity,
                visible,
                locked,
            } => {
                if matches!(kind, Shape::Raster) {
                    return Err("create raster layers by importing or placing PNG".into());
                }
                let fill = match gradient.as_ref() {
                    Some(gradient) => {
                        if fill.is_some() {
                            return Err("fill and gradient are mutually exclusive".into());
                        }
                        gradient.validate()?;
                        gradient.stops()[0].color.clone()
                    }
                    None => fill.unwrap_or_else(default_fill),
                };
                // Path coordinates are document pixels unless the call places them.
                let path = matches!(kind, Shape::Path);
                let measure = |value: Option<f64>, name: &str, standard: f64| {
                    value.or(path.then_some(standard)).ok_or_else(|| {
                        format!("layer {id:?} needs {name}; only a path can leave it out")
                    })
                };
                let (x, y) = (measure(x, "x", 0.0)?, measure(y, "y", 0.0)?);
                let width = measure(width, "width", self.width)?;
                let height = measure(height, "height", self.height)?;
                let d = match &points {
                    Some(_) if d.is_some() => {
                        return Err("d and points are mutually exclusive".into());
                    }
                    Some(points) => Some(PathData::try_from(points.data())?),
                    None => d,
                };
                self.append(Layer {
                    kind,
                    id,
                    name: None,
                    blend: blend.unwrap_or(Blend::Normal),
                    x,
                    y,
                    width,
                    height,
                    fill,
                    fill_token: None,
                    stroke_token: None,
                    gradient,
                    pattern: None,
                    effects: Vec::new(),
                    fill_rule,
                    stroke,
                    stroke_width,
                    stroke_style: stroke_style.unwrap_or_default(),
                    adjustment,
                    clip_grade: None,
                    d,
                    points,
                    view_width: matches!(kind, Shape::Path).then_some(width),
                    view_height: matches!(kind, Shape::Path).then_some(height),
                    transform: None,
                    raster: None,
                    typography: None,
                    envelope: None,
                    shape_cache: Default::default(),
                    instance: None,
                    keyframes: Vec::new(),
                    span: None,
                    opacity,
                    visible,
                    onion: true,
                    keep_area: false,
                    guide: false,
                    locked,
                    track_locked: false,
                    editorial_label: None,
                })?;
            }
            Change::Move { id, x, y } => self.move_object(&id, x, y)?,
            Change::MovePoint {
                id,
                segment,
                point,
                x,
                y,
            } => {
                let index = self.unlocked_index(&id)?;
                let layer = &mut self.layers[index];
                if layer.typography.is_some() {
                    return Err("outline editable text before moving its path points".into());
                }
                if let Some(points) = &layer.points {
                    let command = layer.d.as_ref().and_then(|d| d.pairs(segment));
                    if point.is_none_or(|point| Some(point + 1) == command) {
                        let mut points = points.clone();
                        points.move_segment(segment, kurbo::Point::new(x, y))?;
                        layer.write_points(points)?;
                        return Ok(());
                    }
                    // A moved handle gives a curve that points cannot describe.
                    layer.detach_points();
                }
                let path = layer
                    .d
                    .as_mut()
                    .ok_or_else(|| format!("layer {:?} is not a path", layer.id))?;
                let point = match point {
                    Some(point) => point,
                    None => path.pairs(segment).unwrap_or(0).saturating_sub(1),
                };
                path.move_point(segment, point, x, y)?;
            }
            Change::Set {
                id,
                name,
                mut blend,
                fill,
                gradient,
                fill_rule,
                stroke,
                stroke_width,
                stroke_style,
                d,
                points,
                mut opacity,
                mut visible,
                locked,
                width,
                height,
            } => {
                if d.is_some() && points.is_some() {
                    return Err("d and points are mutually exclusive".into());
                }
                if fill.is_some() && gradient.is_some() {
                    return Err("fill and gradient are mutually exclusive".into());
                }
                if let Some(index) = self.groups.iter().position(|group| group.id == id) {
                    if fill.is_some()
                        || gradient.is_some()
                        || fill_rule.is_some()
                        || stroke.is_some()
                        || stroke_width.is_some()
                        || stroke_style.is_some()
                        || d.is_some()
                        || points.is_some()
                        || locked.is_some()
                        || width.is_some()
                        || height.is_some()
                    {
                        return Err(
                            "group set only supports name, blend, opacity and visible".into()
                        );
                    }
                    self.set_group_presentation(index, name, blend, opacity, visible)?;
                    return Ok(());
                }
                let index = self.layer_index(&id)?;
                self.set_content_presentation(&id, &mut blend, &mut opacity, &mut visible)?;
                let layer = &mut self.layers[index];
                if matches!(layer.kind, Shape::Raster)
                    && (fill.is_some()
                        || gradient.is_some()
                        || fill_rule.is_some()
                        || stroke.is_some()
                        || stroke_width.is_some()
                        || stroke_style.is_some()
                        || d.is_some()
                        || points.is_some())
                {
                    return Err("raster layers do not have vector paint or path data".into());
                }
                let modifies_layer = name.is_some()
                    || blend.is_some()
                    || fill.is_some()
                    || gradient.is_some()
                    || fill_rule.is_some()
                    || stroke.is_some()
                    || stroke_width.is_some()
                    || stroke_style.is_some()
                    || d.is_some()
                    || points.is_some()
                    || opacity.is_some()
                    || visible.is_some()
                    || width.is_some()
                    || height.is_some();
                if modifies_layer {
                    layer.require_unlocked()?;
                }
                if let Some(name) = name {
                    layer.name = presentation::parse_name(&name)?;
                }
                if let Some(blend) = blend {
                    layer.blend = blend;
                }
                if let Some(fill) = fill {
                    layer.write_solid_paint(PaintField::Fill, fill);
                    layer.gradient = None;
                }
                if let Some(gradient) = gradient {
                    gradient.validate()?;
                    layer.fill = gradient.stops()[0].color.clone();
                    layer.gradient = Some(gradient);
                    layer.pattern = None;
                    layer.fill_token = None;
                }
                if let Some(fill_rule) = fill_rule {
                    layer.fill_rule = fill_rule;
                }
                if let Some(stroke) = stroke {
                    layer.write_solid_paint(PaintField::Stroke, stroke);
                }
                if let Some(stroke_width) = stroke_width {
                    layer.stroke_width = stroke_width;
                }
                if let Some(stroke_style) = stroke_style {
                    layer.stroke_style = stroke_style;
                }
                if let Some(d) = d {
                    if layer.typography.is_some() {
                        return Err("outline editable text before replacing its path data".into());
                    }
                    layer.detach_points();
                    layer.d = Some(d);
                }
                if let Some(points) = points {
                    if !matches!(layer.kind, Shape::Path) || layer.typography.is_some() {
                        return Err(format!("layer {:?} is not a path", layer.id));
                    }
                    layer.write_points(points)?;
                }
                if let Some(opacity) = opacity {
                    layer.opacity = opacity;
                }
                if let Some(visible) = visible {
                    layer.visible = visible;
                }
                if let Some(locked) = locked {
                    layer.locked = locked;
                }
                if let Some(width) = width {
                    layer.width = width;
                }
                if let Some(height) = height {
                    layer.height = height;
                }
                layer.validate()?;
            }
            Change::Delete { id } => self.delete_object(&id)?,
            Change::Select { id } => {
                self.layer_index(&id)?;
                self.selection = Some(id);
            }
            Change::EditLayerComps { edit } => self.edit_layer_comps(edit)?,
            Change::EditSmart { id, changes } => {
                self.edit_smart_object(&id, &changes, processed_pixels)?
            }
            Change::SetSmartStackMode { id, mode } => {
                self.set_smart_stack_mode(&id, mode, processed_pixels)?
            }
            Change::RasterizeSmart { id } => self.rasterize_smart_object(&id)?,
            Change::Duplicate { id, new_id } => self.duplicate_object(&id, &new_id)?,
            Change::Reorder {
                id,
                index,
                above,
                below,
                to,
                inside,
                placed: _,
            } => self.place_node(
                &id,
                &placement::Placement {
                    index,
                    above: above.as_deref(),
                    below: below.as_deref(),
                    to,
                    inside: inside.as_deref(),
                },
            )?,
            Change::Group { id, members } => self.group(id, members)?,
            Change::SetFrame(args) => self.set_frame(args)?,
            Change::ApplyLayoutSuggestion(args) => self.apply_layout_suggestion(args)?,
            Change::SetFrameItem(args) => self.set_frame_item(args)?,
            Change::ClearFrameItem { id } => self.clear_frame_item(&id)?,
            Change::ClearFrame { id } => self.clear_frame(&id)?,
            Change::Ungroup { id } => self.ungroup(&id)?,
            Change::Transform { id, matrix } => self.transform(&id, matrix)?,
            Change::Align(options) => self.arrange(options, false)?,
            Change::Distribute(options) => self.arrange(options, true)?,
            Change::Clip { id, mask } => self.set_clip(&id, Some(mask))?,
            Change::Unclip { id } => self.set_clip(&id, None)?,
            Change::PlaceClip {
                id,
                start,
                audio_data,
                gain_db,
                muted,
                track,
                from,
                to,
                fade_in,
                fade_out,
            } => {
                let settings = audio::ClipSettings {
                    track,
                    gain_db,
                    muted,
                    from,
                    to,
                    fade_in,
                    fade_out,
                };
                let clip = audio::WavPlacement::detect(&audio::decode(&audio_data)?, &id, start)?;
                self.place_audio_clip(clip.with_settings(settings)?)?;
            }
            Change::SetBeatSample {
                voice,
                audio_data,
                options,
            } => {
                let options = options
                    .unwrap_or_else(|| BeatSampleOptions::new(&voice, 60, SamplePlayback::Gate));
                self.apply_beat_sample(BeatSample::new(
                    &audio::decode(&audio_data)?,
                    &voice,
                    options,
                )?)?;
            }
            Change::MoveClip { id, start } => self.move_clip(&id, start)?,
            Change::TrimClip { id, start, end } => self.trim_clip(&id, start, end)?,
            Change::EditClipGain { edit } => self.edit_clip_gain(edit)?,
            Change::RenderClipGain { id } => self.render_clip_gain(&id)?,
            Change::SetClip {
                id,
                gain_db,
                muted,
                locked,
            } => self.set_audio_clip(&id, gain_db, muted, locked)?,
            Change::FadeClip {
                id,
                side,
                length,
                shape,
            } => self.fade_clip(&id, side, length, shape)?,
            Change::SplitClip { id, new_id, at } => self.split_clip(&id, new_id, at)?,
            Change::ConsolidateClips(edit) => self.consolidate_clips(edit)?,
            Change::ApplyWaveformSync(edit) => self.apply_waveform_sync(&edit)?,
            Change::HealAudioClip(edit) => self.heal_audio_clip(edit)?,
            Change::RepeatAudioClip(edit) => self.repeat_audio_clip(edit)?,
            Change::PunchAudioRange(edit) => self.punch_audio_range(&edit)?,
            Change::PrintAudioTrack(edit) => self.print_audio_track(edit)?,
            Change::SplitAudioTrackMono(edit) => self.split_audio_track_mono(edit)?,
            Change::WriteMixRange(edit) => self.write_mix_range(edit)?,
            Change::ThinMixAutomation(edit) => self.thin_mix_automation(edit)?,
            Change::TransferMixAutomation(edit) => self.transfer_mix_automation(edit)?,
            Change::RemoveClip { id } => self.remove_clip(&id)?,
            Change::Sequence(edit) => self.edit_sequence(edit)?,
            Change::InspectArrangements {} => {
                return Err("Arrangement inspection is read-only".into());
            }
            Change::RemoveWorkbookMacros => self.remove_workbook_macros()?,
            Change::AddSheet { id, name } => self.add_sheet(id, name)?,
            Change::RenameSheet { id, name } => self.rename_sheet(&id, name)?,
            Change::RemoveSheet { id } => self.remove_sheet(&id)?,
            Change::AddChart(edit) => self.edit_chart(edit, true, grid_recalculations)?,
            Change::SetChart(edit) => self.edit_chart(edit, false, grid_recalculations)?,
            Change::RemoveChart { sheet, id } => self.remove_chart(&sheet, &id)?,
            Change::AddTable(edit) => self.edit_table(edit, true, grid_recalculations)?,
            Change::SetTable(edit) => self.edit_table(edit, false, grid_recalculations)?,
            Change::RemoveTable { sheet, id } => self.remove_table(&sheet, &id)?,
            Change::SetCell { sheet, cell, input } => {
                self.set_cell(&sheet, &cell, input, grid_recalculations)?
            }
            Change::SetRange {
                sheet,
                start,
                values,
            } => self.set_range(&sheet, &start, values, grid_recalculations)?,
            Change::AddPivot(edit) => self.edit_pivot(edit, true, grid_recalculations)?,
            Change::SetPivot(edit) => self.edit_pivot(edit, false, grid_recalculations)?,
            Change::RefreshPivot { sheet, id } => {
                self.refresh_pivot(&sheet, &id, grid_recalculations)?
            }
            Change::ShowPivotDetails {
                sheet,
                id,
                cell,
                into,
                name,
            } => self.show_pivot_details(&sheet, &id, &cell, into, name, grid_recalculations)?,
            Change::RemovePivot { sheet, id } => self.remove_pivot(&sheet, &id)?,
            Change::SplitColumn(spec) => self.split_column(spec, grid_recalculations)?,
            Change::FillDown(spec) => self.fill_down(spec, grid_recalculations)?,
            Change::SortRange(spec) => self.sort_range(spec, grid_recalculations)?,
            Change::DistinctRows(spec) => self.distinct_rows(spec, grid_recalculations)?,
            Change::GroupSubtotals(spec) => self.group_subtotals(spec)?,
            Change::FormatRange(edit) => self.format_range(edit, format_work)?,
            Change::AddHighlightRule(edit) => self.add_highlight_rule(edit)?,
            Change::ClearHighlightRules { sheet, range } => {
                self.clear_highlight_rules(&sheet, &range)?
            }
            Change::SetListValidation(edit) => self.set_list_validation(edit)?,
            Change::SetFreezePanes(edit) => self.set_freeze_panes(edit)?,
            Change::SheetView(edit) => self.edit_sheet_view(edit)?,
            Change::Sparkline(edit) => self.edit_sparklines(edit, grid_recalculations)?,
            Change::SetRangeFilter(edit) => self.set_range_filter(edit)?,
            Change::ClearListValidation { sheet, range } => {
                self.clear_list_validation(&sheet, &range)?
            }
            Change::ClearRange { sheet, range } => {
                self.clear_range(&sheet, &range, grid_recalculations)?
            }
            Change::AddParagraph {
                id,
                text,
                style,
                after,
                runs,
            } => {
                self.add_paragraph(id, text, style, after.as_deref(), runs.unwrap_or_default())?;
            }
            Change::SetParagraph {
                id,
                text,
                style,
                runs,
            } => self.set_paragraph(&id, text, style, runs)?,
            Change::PaintTextFormat(edit) => self.paint_text_format(&edit)?,
            Change::CopyTextFragment(_) => {
                return Err("Copying a text fragment is read-only".into());
            }
            Change::PasteTextFragment(edit) => self.paste_text_fragment(&edit)?,
            Change::FormatText {
                id,
                start,
                end,
                bold,
                italic,
                underline,
                strike,
                clear,
            } => self.format_text(
                &id,
                start,
                end,
                Marks {
                    bold,
                    italic,
                    underline,
                    strike,
                },
                clear,
            )?,
            Change::ProposeParagraph(edit) => self.propose_paragraph(edit)?,
            Change::DecideReview(edit) => self.decide_review(edit)?,
            Change::AddComment(edit) => self.add_comment(edit)?,
            Change::ReplyComment(edit) => self.reply_comment(edit)?,
            Change::ResolveComment { id, resolved } => self.resolve_comment(&id, resolved)?,
            Change::RemoveParagraph { id } => self.remove_paragraph(&id)?,
            Change::ApplyParagraphComparison(patch) => self.apply_paragraph_comparison(patch)?,
            Change::ApplyReportReplace(edit) => self.apply_report_replace(&edit)?,
            Change::MoveParagraph { id, index } => self.move_paragraph(&id, index)?,
            Change::AddSlide { id, after, patch } => self.add_slide(id, patch, after.as_deref())?,
            Change::SetSlide { id, patch } => self.set_slide(&id, patch)?,
            Change::DuplicateSlide { id, new_id } => self.duplicate_slide(&id, new_id)?,
            Change::MoveSlide { id, index } => self.move_slide(&id, index)?,
            Change::RemoveSlide { id } => self.remove_slide(&id)?,
            Change::EditSlideMaster { edit } => self.edit_slide_master(edit)?,
            Change::EditSlideLinks { edit } => self.edit_slide_links(edit)?,
            Change::ArrangeSlideObjects {
                slide,
                objects,
                operation,
                target,
            } => self.apply_slide_arrangement(&slide, &objects, operation, target)?,
            Change::EditSlideComments { edit } => self.edit_slide_comments(edit)?,
            Change::EditSlideMedia { edit } => self.edit_slide_media(edit)?,
            Change::EditSlideAv { edit } => self.edit_slide_av(edit)?,
            Change::EditSlideTiming { edit } => self.edit_slide_timing(&edit)?,
            Change::SetSlidePlayback { id, playback } => self.set_slide_playback(&id, playback)?,
            Change::SetSlideFooter { footer } => self.set_slide_footer(footer)?,
            Change::SetSlideTheme { theme } => self.set_slide_theme(theme),
            Change::ImportOutline(import) => self.import_outline(import)?,

            Change::SetMesh(patch) => self.set_mesh(patch)?,
            Change::SculptScene { edit } => self.edit_sculpt_scene(edit)?,
            Change::SculptRig { edit } => self.edit_sculpt_rig(edit)?,
            Change::SculptAnimation { edit } => self.edit_sculpt_animation(edit)?,
            Change::SculptPhysics { settings } => self.set_sculpt_physics(settings)?,
            Change::SculptLighting { edit } => self.edit_sculpt_lighting(edit)?,
            Change::SculptGeometry { edit } => self.edit_sculpt_geometry(edit)?,
            Change::RemoveMesh {} => self.remove_mesh()?,
            Change::SculptCamera { edit } => self.edit_sculpt_camera(edit)?,
            Change::CreateTexture(args) => self.create_texture(args, processed_pixels)?,
            Change::AddTextureLayer(args) => self.add_texture_layer(args, processed_pixels)?,
            Change::EditTextureDecal { edit } => {
                self.edit_texture_decal(edit, processed_pixels)?;
            }
            Change::EditTextureStack { edit } => {
                self.edit_texture_stack(&edit, processed_pixels)?
            }
            Change::EditTextureChannelMix { edit } => {
                self.edit_texture_channel_mix(&edit, processed_pixels)?
            }
            Change::SetTextureLayer(args) => self.set_texture_layer(args, processed_pixels)?,
            Change::DuplicateTextureLayer(args) => {
                self.duplicate_texture_layer(args, processed_pixels)?
            }
            Change::RemoveTextureLayer {
                material,
                tile,
                layer,
            } => self.remove_texture_layer(&material, tile, &layer, processed_pixels)?,
            Change::FlattenTexture { material, tile } => {
                self.flatten_texture(&material, tile, processed_pixels)?
            }
            Change::AddTextureMask(args) => self.add_texture_mask(args, processed_pixels)?,
            Change::CopyTextureMask(args) => self.copy_texture_mask(args, processed_pixels)?,
            Change::ImportTextureMask(args) => self.import_texture_mask(args, processed_pixels)?,
            Change::SetTextureMask(args) => self.set_texture_mask(args, processed_pixels)?,
            Change::FillTextureChannel(args) => {
                self.fill_texture_channel(args, processed_pixels)?
            }
            Change::PaintTextureChannel(stroke) => {
                self.paint_texture_channel(stroke, processed_pixels)?
            }
            Change::RemoveTextureChannel {
                material,
                tile,
                layer,
                channel,
            } => self.remove_texture_channel(&material, tile, &layer, channel, processed_pixels)?,
            Change::PaintTextureMask(stroke) => {
                self.paint_texture_mask(stroke, processed_pixels)?
            }
            Change::InvertTextureMask {
                material,
                tile,
                layer,
            } => self.edit_texture_mask(
                &material,
                tile,
                &layer,
                sculpt::texture::MaskEdit::Invert,
                processed_pixels,
            )?,
            Change::InvertTextureMaskValues {
                material,
                tile,
                layer,
            } => self.edit_texture_mask(
                &material,
                tile,
                &layer,
                sculpt::texture::MaskEdit::InvertValues,
                processed_pixels,
            )?,
            Change::ClearTextureMask {
                material,
                tile,
                layer,
            } => self.edit_texture_mask(
                &material,
                tile,
                &layer,
                sculpt::texture::MaskEdit::Clear,
                processed_pixels,
            )?,
            Change::RemoveTextureMask {
                material,
                tile,
                layer,
            } => self.edit_texture_mask(
                &material,
                tile,
                &layer,
                sculpt::texture::MaskEdit::Remove,
                processed_pixels,
            )?,
            Change::PaintTexture(stroke) => self.paint_texture(stroke, processed_pixels)?,
            Change::RemoveMeshMap {
                material,
                tile,
                map,
            } => self.remove_mesh_map(&material, tile, map)?,
            Change::RemoveTexture { material, tile } => self.remove_texture(&material, tile)?,
            Change::EditTimelineMarker { edit } => self.edit_timeline_marker(edit)?,
            Change::SetTimeline { fps, frames } => self.set_timeline(Timeline { fps, frames })?,
            Change::SetKey {
                id,
                frame,
                x,
                y,
                opacity,
                rotation,
                scale_x,
                scale_y,
                anchor_x,
                anchor_y,
                shape,
                easing,
            } => {
                self.set_key(
                    &id,
                    Keyframe {
                        frame,
                        x,
                        y,
                        opacity,
                        rotation,
                        scale_x,
                        scale_y,
                        anchor_x,
                        anchor_y,
                        shape,
                        hints: Vec::new(),
                        motion_path: None,
                        easing,
                    },
                )?;
            }
            Change::ShiftDrawKeys(edit) => self.shift_draw_keys(edit)?,
            Change::ReverseVideoKeys(edit) => self.reverse_video_keys(&edit)?,
            Change::PasteVideoKeys(edit) => self.paste_video_keys(&edit)?,
            Change::RemoveKey {
                id,
                frame,
                property,
            } => self.remove_key(&id, frame, property)?,
            Change::SetMotionPath(edit) => self.set_motion_path(edit)?,
            Change::EditMotionController { edit } => self.edit_motion_controller(edit)?,
            Change::SetGuide { id, guide } => self.set_guide(&id, guide)?,
            Change::DetachMotionGuide { id, from } => self.detach_motion_guide(&id, from)?,
            Change::ClearMotionPath { id, from } => self.clear_motion_path(&id, from)?,
            Change::AddHint {
                id,
                frame,
                start,
                end,
            } => self.edit_hints(&id, frame, timeline::HintEdit::Add { start, end })?,
            Change::MoveHint {
                id,
                frame,
                hint,
                side,
                x,
                y,
            } => self.edit_hints(
                &id,
                frame,
                timeline::HintEdit::Move {
                    hint,
                    side,
                    point: [x, y],
                },
            )?,
            Change::RemoveHint { id, frame, hint } => {
                self.edit_hints(&id, frame, timeline::HintEdit::Remove(hint))?
            }
            Change::ClearHints { id, frame } => {
                self.edit_hints(&id, frame, timeline::HintEdit::Clear)?
            }
            Change::Boolean { id, mode, members } => self.combine(id, mode, members)?,
            Change::Paint(stroke) => self.paint_raster(stroke, processed_pixels)?,
            Change::Clone(stroke) => {
                self.sample_raster(stroke, SampleMode::Clone, processed_pixels)?
            }
            Change::Heal(stroke) => {
                self.sample_raster(stroke, SampleMode::Heal, processed_pixels)?
            }
            Change::Repair(stroke) => self.repair_raster(stroke, processed_pixels)?,
            Change::PhotoSamplerPoint { edit } => self.edit_sampler_points(edit)?,
            Change::RefineMask { id, operation } => {
                self.refine_mask(&id, operation, processed_pixels)?
            }
            Change::AddMask { id, from } => self.add_raster_mask(&id, from, processed_pixels)?,
            Change::SetMask {
                id,
                enabled,
                density,
                feather,
            } => self.set_raster_mask(&id, enabled, density, feather)?,
            Change::RemoveMask { id } => self.remove_raster_mask(&id)?,
            Change::ApplyMask { id } => self.apply_raster_mask(&id, processed_pixels)?,
            Change::AddPhoto(args) => self.add_photo(args, photo_work, processed_pixels)?,
            Change::ImportPhotoChoices(choice) => {
                self.import_photo_choices(choice, photo_work, processed_pixels)?
            }
            Change::CreateVirtualCopy { source, id, name } => {
                self.create_virtual_copy(&source, id, name)?
            }
            Change::DetachVirtualCopy { id } => self.detach_virtual_copy(&id)?,
            Change::SetPhoto(args) => self.set_photo(args)?,
            Change::PhotoDevelopVariant(edit) => {
                self.edit_develop_variant(edit, processed_pixels, &mut photo_work.mask_work)?
            }
            Change::DevelopPhoto(args) => {
                self.develop_photo(args, processed_pixels, &mut photo_work.mask_work)?
            }
            Change::EditPhotoExportPreset { edit } => self.edit_photo_export_preset(edit)?,
            Change::EditPhotoMaskEffect { edit } => self.edit_photo_mask_effect(edit)?,
            Change::ApplyPhotoMaskEffect { request } => {
                self.apply_photo_mask_effect(&request, processed_pixels, &mut photo_work.mask_work)?
            }
            Change::SyncPhotoCatalog(args) => {
                self.sync_photo_catalog(args, processed_pixels, &mut photo_work.mask_work)?
            }
            Change::EditPhotoTrash { edit } => self.edit_photo_trash(&edit)?,
            Change::EditPhotoStack { edit } => self.edit_photo_stack(&edit)?,
            Change::EditPhotoSmartAlbum { edit } => self.edit_photo_smart_album(&edit)?,
            Change::EditPhotoCatalogFields { edit } => self.edit_photo_catalog_fields(edit)?,
            Change::ImportXmp(args) => self.import_xmp(args, photo_work, processed_pixels)?,
            Change::RemovePhoto { id } => self.remove_photo(&id)?,
            Change::PlacePhoto(args) => self.place_photo(args)?,
            Change::EditPhotoPrint { edit } => self.edit_photo_print(edit)?,
            Change::AddAlbum { id, name } => self.add_photo_album(id, name)?,
            Change::SetAlbum { id, name } => self.set_photo_album(&id, name)?,
            Change::RemoveAlbum { id } => self.remove_photo_album(&id)?,
            Change::IncludePhoto { album, id } => self.set_photo_membership(&album, &id, true)?,
            Change::ExcludePhoto { album, id } => self.set_photo_membership(&album, &id, false)?,
            Change::SaveFilter(args) => self.save_photo_filter(args)?,
            Change::RemoveFilter { id } => self.remove_photo_filter(&id)?,
            Change::AddRaster(options) => self.add_blank_raster(options, processed_pixels)?,
            Change::Adjust { id, adjustment } => {
                self.adjust_raster(&id, adjustment, processed_pixels)?
            }
            Change::SaveTracks => self.save_video_tracks()?,
            Change::SaveAudioTracks => self.save_audio_tracks()?,
            Change::SetMixTrack(edit) => self.set_mix_track(edit)?,
            Change::ApplyMixStrip { track, preset } => self.apply_mix_strip(&track, preset)?,
            Change::AddMixBus { id, name } => self.add_mix_bus(&id, &name)?,
            Change::RemoveMixBus { id } => self.remove_mix_bus(&id)?,
            Change::AddTrack(edit) => self.add_video_track(edit)?,
            Change::SetTrack(edit) => self.set_video_track(edit)?,
            Change::RemoveTrack { id } => self.remove_video_track(&id)?,
            Change::MoveToTrack { id, track } => self.move_to_video_track(&id, &track)?,
            Change::SetClipGrade(edit) => self.set_clip_grade(edit)?,
            Change::SetClipLabel(edit) => self.set_clip_label(edit)?,
            Change::EditLabelPreset { edit } => self.edit_label_preset(edit)?,
            Change::EditVideoGuides { board, edit } => {
                self.edit_video_guides(board.as_deref(), edit)?
            }
            Change::SetSpan { id, start, end } => {
                self.set_span(&id, timeline::LayerSpan { start, end })?
            }
            Change::ClearSpan { id } => self.clear_span(&id)?,
            Change::MoveSpan { id, start } => self.move_span(&id, start)?,
            Change::SetFrameHold { id, hold } => self.set_frame_hold(&id, hold)?,
            Change::ReplaceClipPicture { id, replacement } => {
                self.replace_clip_picture(&id, &replacement)?;
            }

            Change::RetimeClip {
                id,
                rate,
                reverse,
                ripple,
                preserve_pitch,
                duration,
            } => self.retime_clip(&id, rate, reverse, ripple, preserve_pitch, duration)?,
            Change::SetKeepArea { id, enabled } => self.set_keep_area(&id, enabled)?,
            Change::SetOnion { id, enabled, solo } => self.set_onion(&id, enabled, solo)?,
            Change::SplitLayer { id, new_id, frame } => self.split_layer(&id, new_id, frame)?,
            Change::JoinThroughEdit(edit) => self.join_through_edit(edit)?,
            Change::Link { id, clip } => self.link_audio(&id, &clip)?,
            Change::Unlink { id } => self.unlink_audio(&id)?,
            Change::Slip { .. }
            | Change::Roll { .. }
            | Change::Slide { .. }
            | Change::Ripple { .. } => self.apply_cut(&change)?,
            Change::CloseVideoGap(edit) => self.close_video_gap(&edit)?,
            Change::VideoRangeEdit(edit) => {
                self.edit_video_range(&edit)?;
            }
            Change::AddBoard {
                id,
                name,
                x,
                y,
                width,
                height,
            } => {
                self.add_board(Artboard {
                    id,
                    name,
                    x,
                    y,
                    width,
                    height,
                    locked: false,
                })?;
            }
            Change::SetBoard {
                id,
                name,
                x,
                y,
                width,
                height,
                locked,
            } => {
                self.set_board(
                    &id,
                    BoardPatch {
                        name,
                        x,
                        y,
                        width,
                        height,
                        locked,
                    },
                )?;
            }
            Change::FitBoard { id, target } => self.fit_board(&id, target.as_deref())?,
            Change::RemoveBoard { id } => self.remove_board(&id)?,
            Change::SetPrototypeBoolean(variable) => self.set_prototype_boolean(variable)?,
            Change::ClearPrototypeBoolean { variable } => {
                self.clear_prototype_boolean(&variable)?
            }
            Change::SetInteraction(interaction) => self.set_interaction(interaction)?,
            Change::ClearInteraction { board, id, trigger } => {
                self.clear_interaction(&board, &id, trigger)?
            }
            Change::ReorderBoard { id, index } => self.reorder_board(&id, index)?,
            Change::AddColor { id, name, value } => self.add_color(id, name, value)?,
            Change::SetColor {
                id,
                name,
                value,
                mode,
            } => self.set_color(&id, name, value, mode)?,
            Change::AddColorMode { id, name, from } => self.add_color_mode(id, name, from)?,
            Change::RenameColorMode { id, name } => self.rename_color_mode(&id, name)?,
            Change::RemoveColorMode { id } => self.remove_color_mode(&id)?,
            Change::UseColorMode { id } => self.use_color_mode(&id)?,
            Change::SetBoardColorMode { id, mode } => {
                self.set_board_color_mode(&id, mode.as_deref())?
            }
            Change::ImportColors { json, update } => self.import_colors(&json, update)?,
            Change::RemoveColor { id } => self.remove_color(&id)?,
            Change::BindColor { id, field, token } => self.bind_color(&id, field, token)?,
            Change::UnbindColor { id, field } => self.unbind_color(&id, field)?,
        }
        Ok(())
    }

    fn resolve_selection<'a>(&'a self, id: &'a str) -> Result<&'a str, String> {
        if id == "@selection" {
            return self
                .selection
                .as_deref()
                .ok_or_else(|| "no layer selected".into());
        }
        Ok(id)
    }

    fn layer_index(&self, id: &str) -> Result<usize, String> {
        self.layers
            .iter()
            .position(|layer| layer.id == id)
            .ok_or_else(|| {
                if self.groups.iter().any(|group| group.id == id) {
                    format!("{id:?} is a group; this command needs one layer")
                } else {
                    format!("unknown layer or group {id:?}")
                }
            })
    }

    fn unlocked_index(&self, id: &str) -> Result<usize, String> {
        let index = self.layer_index(id)?;
        self.layers[index].require_unlocked()?;
        Ok(index)
    }

    fn append(&mut self, layer: Layer) -> Result<(), String> {
        layer.validate()?;
        if self.layers.iter().any(|existing| existing.id == layer.id)
            || self.groups.iter().any(|group| group.id == layer.id)
        {
            return Err(format!("duplicate layer ID {:?}", layer.id));
        }
        self.layers.push(layer);
        Ok(())
    }

    fn validate(&self) -> Result<(), String> {
        self.validate_document(true)
    }

    fn validate_document(&self, check_tracks: bool) -> Result<(), String> {
        self.validate_arrangement_workspace()?;
        recordings::validate(&self.recordings)?;
        if let Some(folder) = &self.media_root {
            recordings::validate_media_root(folder)?;
        }
        self.validate_episode()?;
        if !valid_dimension(self.width) || !valid_dimension(self.height) {
            return Err(format!(
                "document dimensions must be between 1 and {}",
                u32::MAX
            ));
        }
        if let Some(density) = self.print_density {
            density.validate()?;
        }
        let mut ids = HashSet::new();
        for layer in &self.layers {
            layer.validate()?;
            if !ids.insert(layer.id.as_str()) {
                return Err(format!("duplicate layer ID {:?}", layer.id));
            }
        }
        if let Some(selection) = &self.selection
            && !ids.contains(selection.as_str())
        {
            return Err(format!("selection refers to unknown layer {selection:?}"));
        }
        self.validate_envelope_count()?;
        self.validate_dash_work()?;
        self.components.validate(self)?;
        self.penpot_libraries.validate()?;
        self.validate_compound_structure()?;
        self.validate_object_blends()?;
        self.validate_draw_appearance()?;
        self.validate_gradient_presets()?;
        self.validate_artboards()?;
        if let Some(layout) = &self.publication {
            layout.validate(self)?;
        }
        self.validate_interactions(&ids)?;
        self.validate_color_tokens()?;
        self.validate_board_color_modes()?;
        if let Some(info) = &self.openraster {
            info.validate()?;
        }
        self.validate_motion_guides()?;
        self.validate_level_controls()?;
        self.validate_draw_perspective()?;
        self.validate_artwork_guides()?;
        self.video_guides.validate()?;
        self.validate_sampler_points()?;
        self.validate_artwork_views()?;
        self.layer_comps.validate()?;
        self.validate_timeline()?;
        self.validate_video_adjustments()?;
        self.validate_clip_grades()?;
        if let Some(audio) = &self.audio {
            audio.validate()?;
        }
        if check_tracks {
            self.validate_saved_tracks()?;
            self.validate_mix_membership()?;
            self.validate_captions()?;
            self.validate_multicam()?;
            self.validate_motion()?;
            self.validate_motion_controllers()?;
            self.validate_expressions()?;
            self.validate_symbols()?;
            self.validate_draw_scenes()?;
        }
        if let Some(docs) = &self.docs {
            docs.validate()?;
        }
        if let Some(sketch) = &self.sketch {
            sketch.validate()?;
        }
        self.validate_sculpt_cameras()?;
        if let Some(graph) = &self.material_graph {
            graph.validate()?;
        }
        if check_tracks && let Some(stencil) = &self.stencil {
            stencil.validate()?;
        }
        self.audio_assets.referenced_by(self.audio.as_ref())?;
        self.mesh_assets.referenced_by(self.sculpt_states())?;
        self.validate_sculpt_scene()?;
        self.validate_sculpt_physics()?;
        self.validate_sculpt_lighting()?;
        self.validate_sculpt_modifiers()?;
        self.validate_texture_decal_dependencies()?;
        self.validate_sculpt_organic()?;
        self.validate_typography_budget()?;
        self.font_labels.validate()?;
        self.font_assets.referenced_by(
            &self.layers,
            &self.font_collections,
            self.captions.as_deref(),
        )?;
        self.assets.referenced_by(
            self.picture_layers(),
            self.sculpt_raster_references(),
            &self.photo_library,
        )?;
        self.raw_assets.referenced_by(
            &self.photo_library,
            self.depth_photo
                .as_ref()
                .map(|source| source.source.as_str()),
        )?;
        self.validate_depth_photo()?;
        self.photo_actions.validate()?;
        self.validate_draw_selection_sets()?;
        self.clip_label_presets.validate()?;
        self.smart_assets.referenced_by(&self.layers)?;
        if !self.assets.within_limits() {
            return Err("document exceeds the embedded PNG asset limit".into());
        }
        self.validate_hierarchy()
    }
}

fn valid_dimension(value: f64) -> bool {
    (1.0..=f64::from(u32::MAX)).contains(&value)
}

fn serialize_dimension<S: serde::Serializer>(
    value: &f64,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    if valid_dimension(*value) && value.fract() == 0.0 {
        serializer.serialize_u32(*value as u32)
    } else {
        serializer.serialize_f64(*value)
    }
}

fn valid_hex_paint(paint: &str) -> bool {
    paint.strip_prefix('#').is_some_and(|hex| {
        matches!(hex.len(), 3 | 6) && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

fn valid_layer_id(id: &str) -> bool {
    let mut chars = id.bytes();
    chars
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && chars.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

impl Layer {
    fn require_unlocked(&self) -> Result<(), String> {
        if self.track_locked {
            return Err(format!("layer {:?} is on a locked track", self.id));
        }
        if self.locked {
            return Err(format!("layer {:?} is locked", self.id));
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), String> {
        if let Some(binding) = &self.pattern {
            binding.validate()?;
            if matches!(self.kind, Shape::Raster)
                || self.instance.is_some()
                || self.gradient.is_some()
                || self.fill_token.is_some()
                || self.typography.is_some()
            {
                return Err("vector pattern fills require an ordinary vector shape without another fill binding".into());
            }
        }
        if self.instance.is_some()
            && (!matches!(self.kind, Shape::Rectangle)
                || self.fill != "none"
                || self.stroke != "none"
                || self.gradient.is_some()
                || self.fill_token.is_some()
                || self.stroke_token.is_some()
                || self.keyframes.iter().any(|key| key.shape.is_some()))
        {
            return Err(
                "symbol instances support transforms, opacity and timing, without painted geometry"
                    .into(),
            );
        }
        // These character sets make IDs and paint safe to embed in SVG attributes.
        if !valid_layer_id(&self.id) {
            return Err(format!("invalid layer ID {:?}", self.id));
        }
        if let Some(name) = &self.name {
            presentation::validate_name(name)?;
        }
        if self.blend.is_pass_through() {
            return Err(format!(
                "layer {:?} cannot use pass-through blend mode",
                self.id
            ));
        }
        if matches!(self.kind, Shape::Raster)
            && (self.fill_token.is_some() || self.stroke_token.is_some())
        {
            return Err("raster layers cannot bind color tokens".into());
        }
        if self.gradient.is_some() && self.fill_token.is_some() {
            return Err("gradient fills cannot bind color tokens".into());
        }
        if let Some(gradient) = &self.gradient {
            if matches!(self.kind, Shape::Raster) {
                return Err("raster layers cannot have gradient fills".into());
            }
            gradient.validate()?;
            if self.fill != gradient.stops()[0].color {
                return Err("layer fill must match the gradient's first stop color".into());
            }
        }
        for (property, paint) in [("fill", &self.fill), ("stroke", &self.stroke)] {
            if paint != "none" && !valid_hex_paint(paint) {
                return Err(format!(
                    "layer {:?} {property} must be #RGB, #RRGGBB or none",
                    self.id
                ));
            }
        }
        self.stroke_style.validate()?;
        if !self.stroke_width.is_finite() || self.stroke_width <= 0.0 {
            return Err(format!(
                "layer {:?} requires a positive finite stroke width",
                self.id
            ));
        }
        if !(0.0..=1.0).contains(&self.opacity) {
            return Err(format!(
                "layer {:?} opacity must be between 0 and 1",
                self.id
            ));
        }
        let valid_axis = |position: f64, size: f64| {
            position.is_finite() && size.is_finite() && size > 0.0 && (position + size).is_finite()
        };
        if !valid_axis(self.x, self.width) || !valid_axis(self.y, self.height) {
            return Err(format!(
                "layer {:?} requires finite bounds and positive dimensions",
                self.id
            ));
        }
        if matches!(self.kind, Shape::Ellipse)
            && (self.width / 2.0 == 0.0 || self.height / 2.0 == 0.0)
        {
            return Err(format!(
                "layer {:?} requires positive ellipse radii",
                self.id
            ));
        }
        if let Some(raster) = &self.raster {
            if !matches!(self.kind, Shape::Raster) {
                return Err(format!(
                    "vector layer {:?} cannot contain raster metadata",
                    self.id
                ));
            }
            if self.x + self.width <= self.x || self.y + self.height <= self.y {
                return Err(format!(
                    "raster layer {:?} exceeds the coordinate precision",
                    self.id
                ));
            }
            raster.validate()?;
        }
        match self.kind {
            Shape::Path => {
                if self.d.is_none() {
                    return Err(format!("path layer {:?} requires points or d", self.id));
                }
                let valid_view = |view: Option<f64>, size: f64| {
                    view.is_some_and(|view| {
                        let scale = size / view;
                        view.is_finite() && view > 0.0 && scale.is_finite() && scale > 0.0
                    })
                };
                if !valid_view(self.view_width, self.width)
                    || !valid_view(self.view_height, self.height)
                {
                    return Err(format!(
                        "path layer {:?} requires finite positive view dimensions and scale",
                        self.id
                    ));
                }
            }
            Shape::Rectangle | Shape::Ellipse | Shape::Raster => {
                if self.d.is_some() || self.view_width.is_some() || self.view_height.is_some() {
                    return Err(format!(
                        "layer {:?} has path fields but is not a path",
                        self.id
                    ));
                }
                if matches!(self.kind, Shape::Raster)
                    && (self.raster.is_none()
                        || self.fill != "none"
                        || self.stroke != "none"
                        || !matches!(self.fill_rule, FillRule::Nonzero)
                        || self.stroke_width != 1.0
                        || !self.stroke_style.is_default())
                {
                    return Err(format!(
                        "raster layer {:?} requires image metadata without vector paint",
                        self.id
                    ));
                }
            }
        }
        self.validate_ink()?;
        self.validate_live_effects()?;
        self.validate_envelope()
    }

    fn write_svg_geometry(
        &self,
        output: &mut String,
        paints: &SvgPaintIds,
        paint: SvgGeometryPaint,
        parent: Matrix,
    ) -> Result<(), String> {
        if matches!(self.kind, Shape::Raster) {
            self.write_raster_svg(output, &paints.rasters);
            return Ok(());
        }
        if self.has_ink() && !matches!(paint, SvgGeometryPaint::Clip | SvgGeometryPaint::Fill) {
            return self.write_svg_ink(output, paints, paint, parent);
        }
        let id = if matches!(paint, SvgGeometryPaint::Stroke | SvgGeometryPaint::Tile) {
            String::new()
        } else {
            format!(" id=\"{}\"", self.id)
        };
        let geometry = match self.kind {
            Shape::Rectangle => format!(
                "rect{id} x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"",
                self.x, self.y, self.width, self.height
            ),
            Shape::Ellipse => {
                let rx = self.width / 2.0;
                let ry = self.height / 2.0;
                format!(
                    "ellipse{id} cx=\"{}\" cy=\"{}\" rx=\"{rx}\" ry=\"{ry}\"",
                    self.x + rx,
                    self.y + ry
                )
            }
            Shape::Path => {
                let d = self.d.as_ref().expect("validated path data").as_str();
                format!("path{id} d=\"{d}\"")
            }
            Shape::Raster => unreachable!(),
        };
        write!(output, "  <{geometry}").expect("writing to a String is infallible");
        let path = matches!(self.kind, Shape::Path);
        if self.transform.is_some() || path {
            output.push_str(" transform=\"");
            if let Some(matrix) = self.transform {
                matrix.write_svg(output);
                if path {
                    output.push(' ');
                }
            }
            if path {
                let scale_x = self.width / self.view_width.expect("validated view width");
                let scale_y = self.height / self.view_height.expect("validated view height");
                write!(
                    output,
                    "translate({} {}) scale({scale_x} {scale_y})",
                    self.x, self.y
                )
                .expect("writing to a String is infallible");
            }
            output.push('"');
        }
        presentation::write_name(self.name.as_deref(), output);
        if paint == SvgGeometryPaint::Clip {
            self.blend.write_mask_metadata(output);
            if self.uses_document_stroke() {
                output.push_str(" vector-effect=\"non-scaling-stroke\"");
            }
            if matches!(self.fill_rule, FillRule::Evenodd) {
                output.push_str(" clip-rule=\"evenodd\"");
            }
            output.push_str("/>\n");
            return Ok(());
        }
        if paint == SvgGeometryPaint::Layer {
            self.blend.write_layer(output);
        }
        if paint == SvgGeometryPaint::Stroke {
            output.push_str(" fill=\"none\"");
        } else {
            self.write_svg_fill(output, &paints.gradients, &paints.patterns);
        }
        if matches!(paint, SvgGeometryPaint::Layer | SvgGeometryPaint::Tile) {
            write!(output, " opacity=\"{}\"", self.opacity)
                .expect("writing to a String is infallible");
        }
        if matches!(self.fill_rule, FillRule::Evenodd) {
            output.push_str(" fill-rule=\"evenodd\"");
        }
        if paint != SvgGeometryPaint::Fill && self.stroke != "none" {
            let stroke = self.resolved_stroke(parent)?;
            write!(
                output,
                " stroke=\"{}\" stroke-width=\"{}\"",
                self.stroke, stroke.width
            )
            .expect("writing to a String is infallible");
            stroke.write_svg_style(output, true);
        }
        writeln!(output, "/>").expect("writing to a String is infallible");
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SvgGeometryPaint {
    Layer,
    Tile,
    Clip,
    Fill,
    Stroke,
}

#[cfg(test)]
#[path = "../tests/support/ffmpeg.rs"]
mod test_ffmpeg;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ellipse(id: &str) -> Value {
        json!({
            "op": "create", "kind": "ellipse", "id": id,
            "x": 20, "y": 28, "width": 40, "height": 24, "fill": "#ff6535"
        })
    }

    #[test]
    fn edits_round_trip_and_paint_in_layer_order() {
        let mut document = Document::new(128, 96).unwrap();
        document
            .edit(&[
                ellipse("dot"),
                json!({
                    "op": "create", "kind": "rectangle", "id": "box",
                    "x": -1.5, "y": 12, "width": 90, "height": 60
                }),
                json!({"op": "duplicate", "id": "dot", "new_id": "hidden"}),
                json!({"op": "set", "id": "hidden", "visible": false}),
                json!({"op": "move", "id": "dot", "x": 10, "y": 20}),
                json!({"op": "set", "id": "dot", "width": 20, "height": 18, "opacity": 0.5}),
                json!({"op": "reorder", "id": "box", "index": 0}),
                json!({"op": "select", "id": "dot"}),
            ])
            .unwrap();
        let state = document.inspect();
        assert_eq!(state["selection"], "dot");
        assert_eq!(state["layers"][0]["fill"], "#000000");
        assert_eq!(state["layers"][0]["opacity"], 1.0);
        assert_eq!(state["layers"][0]["visible"], true);
        assert_eq!(state["layers"][0]["locked"], false);
        let restored: Document = serde_json::from_value(state.clone()).unwrap();
        assert_eq!(restored.inspect(), state);
        let svg = restored.svg().unwrap();
        assert!(svg.contains("viewBox=\"0 0 128 96\""));
        assert!(svg.contains("<rect id=\"box\" x=\"-1.5\" y=\"12\""));
        assert!(svg.contains(
            "<ellipse id=\"dot\" cx=\"20\" cy=\"29\" rx=\"10\" ry=\"9\" fill=\"#ff6535\" opacity=\"0.5\"/>"
        ));
        assert!(svg.find("id=\"box\"").unwrap() < svg.find("id=\"dot\"").unwrap());
        assert!(!svg.contains("hidden"));
    }

    #[test]
    fn schema_and_invalid_geometry_roll_back_entire_batches() {
        let mut document = Document::new(10, 10).unwrap();
        document.edit(&[ellipse("dot")]).unwrap();
        let before = document.inspect();
        for rejected in [
            ellipse("dot"),
            ellipse("dot\" onclick=\"alert(1)"),
            json!({"op": "move", "id": "dot", "x": 3, "y": 5, "fill": "#eee"}),
            json!({"op": "set", "id": "dot", "width": 0}),
            json!({"op": "set", "id": "dot", "opacity": 1.1}),
            json!({"op": "set", "id": "dot", "visible": null}),
            json!({"op": "set", "id": "dot", "fill": "url(https://example.invalid/color)"}),
            json!({"op": "reorder", "id": "dot", "index": 2}),
        ] {
            assert!(document.edit(&[ellipse("extra"), rejected]).is_err());
            assert_eq!(document.inspect(), before);
        }
    }

    #[test]
    fn locks_protect_layers_and_deleting_selected_layer_clears_selection() {
        let mut document = Document::new(10, 10).unwrap();
        document
            .edit(&[
                ellipse("dot"),
                json!({"op": "set", "id": "dot", "locked": true}),
                json!({"op": "select", "id": "dot"}),
            ])
            .unwrap();
        for rejected in [
            json!({"op": "move", "id": "dot", "x": 0, "y": 0}),
            json!({"op": "duplicate", "id": "dot", "new_id": "copy"}),
            json!({"op": "set", "id": "dot", "locked": false, "fill": "#fff"}),
            json!({"op": "delete", "id": "dot"}),
            json!({"op": "reorder", "id": "dot", "index": 0}),
        ] {
            assert!(document.edit(&[rejected]).is_err());
        }
        document
            .edit(&[
                json!({"op": "set", "id": "dot", "locked": false}),
                json!({"op": "delete", "id": "dot"}),
            ])
            .unwrap();
        assert_eq!(document.inspect()["selection"], Value::Null);
        assert_eq!(document.inspect()["layers"], json!([]));
    }

    fn path(d: &str) -> Value {
        json!({
            "op": "create", "kind": "path", "id": "curve",
            "x": 10, "y": 14, "width": 40, "height": 20, "d": d,
            "fill": "none", "stroke": "#356", "stroke_width": 2.5
        })
    }

    #[test]
    fn path_data_and_view_dimensions_survive_resize_and_reopen() {
        let original = "M0,0 L4 8 Q12 2 20 16 C24 18 32 2 40 0 Z";
        let mut document = Document::new(100, 100).unwrap();
        document.edit(&[path(original)]).unwrap();

        let replacement = "M.5-2e-1 L+5 10 C20 20,30 10,40 20";
        document
            .edit(&[
                json!({"op":"set", "id":"curve", "width":80, "height":10, "d":replacement}),
                json!({"op":"move", "id":"curve", "x":6, "y":9}),
                json!({"op":"duplicate", "id":"curve", "new_id":"copy"}),
            ])
            .unwrap();
        let state = document.inspect();
        let layer = &state["layers"][0];
        assert_eq!(layer["d"], replacement);
        assert_eq!(layer["view_width"], 40.0);
        assert_eq!(layer["view_height"], 20.0);
        let restored: Document = serde_json::from_value(state.clone()).unwrap();
        assert_eq!(restored.inspect(), state);
        let svg = restored.svg().unwrap();
        assert_eq!(
            svg.matches("transform=\"translate(6 9) scale(2 0.5)\"")
                .count(),
            2
        );
        assert!(svg.contains(&format!("d=\"{replacement}\"")));
        assert!(svg.contains("fill=\"none\" opacity=\"1\" stroke=\"#356\" stroke-width=\"2.5\""));
    }

    #[test]
    fn path_points_are_local_and_keep_command_indices() {
        let mut document = Document::new(100, 100).unwrap();
        document
            .edit(&[
                path("M0 0 Q1-2-3-4 Z M2,3 C4 5,6 7,8 9"),
                json!({"op":"select", "id":"curve"}),
            ])
            .unwrap();
        document
            .edit(&[
                json!({"op":"move_point","id":"@selection","segment":1,"point":0,"x":11,"y":12}),
                json!({"op":"move_point","id":"curve","segment":4,"point":2,"x":-4,"y":1.5}),
                json!({"op":"set","id":"curve","width":80}),
            ])
            .unwrap();

        let points = document.points("@selection").unwrap();
        assert_eq!(
            points,
            json!([
                {"segment":0,"point":0,"command":"M","role":"anchor","x":0.0,"y":0.0},
                {"segment":1,"point":0,"command":"Q","role":"control","x":11.0,"y":12.0},
                {"segment":1,"point":1,"command":"Q","role":"anchor","x":-3.0,"y":-4.0},
                {"segment":3,"point":0,"command":"M","role":"anchor","x":2.0,"y":3.0},
                {"segment":4,"point":0,"command":"C","role":"control","x":4.0,"y":5.0},
                {"segment":4,"point":1,"command":"C","role":"control","x":6.0,"y":7.0},
                {"segment":4,"point":2,"command":"C","role":"anchor","x":-4.0,"y":1.5},
            ])
        );
        assert!(
            document
                .svg()
                .unwrap()
                .contains("d=\"M0 0 Q11 12 -3-4 Z M2,3 C4 5,6 7,-4 1.5\"")
        );
        let reopened: Document = serde_json::from_value(document.inspect()).unwrap();
        assert_eq!(reopened.points("curve").unwrap(), points);
    }

    #[test]
    fn batch_aliases_target_the_initial_selection() {
        let mut document = Document::new(100, 100).unwrap();
        document
            .edit(&[
                path("M0 0 L1 1"),
                json!({"op":"duplicate","id":"curve","new_id":"other"}),
            ])
            .unwrap();

        let before = document.inspect();
        assert!(
            document
                .edit(&[
                    json!({"op":"select","id":"curve"}),
                    json!({"op":"move_point","id":"@selection","segment":1,"point":0,"x":5,"y":7}),
                ])
                .is_err()
        );
        assert_eq!(document.inspect(), before);

        document
            .edit(&[json!({"op":"select","id":"curve"})])
            .unwrap();
        document
            .edit(&[
                json!({"op":"select","id":"other"}),
                json!({"op":"move_point","id":"@selection","segment":1,"point":0,"x":5,"y":7}),
                json!({"op":"set","id":"@selection","fill":"#eee"}),
            ])
            .unwrap();

        let state = document.inspect();
        assert_eq!(state["selection"], "other");
        assert_eq!(document.points("curve").unwrap()[1]["x"], 5.0);
        assert_eq!(document.points("@selection").unwrap()[1]["x"], 1.0);
        assert_eq!(state["layers"][0]["fill"], "#eee");
        assert_eq!(state["layers"][1]["fill"], "none");
    }

    #[test]
    fn rejects_invalid_point_changes_without_affecting_the_batch() {
        let mut document = Document::new(100, 100).unwrap();
        document
            .edit(&[
                ellipse("dot"),
                path("M0 0 L1 1 Z"),
                json!({"op":"duplicate","id":"curve","new_id":"locked"}),
                json!({"op":"set","id":"locked","locked":true}),
            ])
            .unwrap();
        let before = document.inspect();
        assert!(document.points("@selection").is_err());
        assert!(document.points("dot").is_err());
        assert!(document.points("missing").is_err());
        assert!(document.points("locked").is_ok());
        for rejected in [
            json!({"op":"move_point","id":"@selection","segment":0,"point":0,"x":5,"y":7}),
            json!({"op":"move_point","id":"dot","segment":0,"point":0,"x":5,"y":7}),
            json!({"op":"move_point","id":"locked","segment":0,"point":0,"x":5,"y":7}),
            json!({"op":"move_point","id":"curve","segment":5,"point":0,"x":5,"y":7}),
            json!({"op":"move_point","id":"curve","segment":2,"point":0,"x":5,"y":7}),
            json!({"op":"move_point","id":"curve","segment":1,"point":1,"x":5,"y":7}),
            json!({"op":"move_point","id":"curve","segment":0,"point":-1,"x":5,"y":7}),
            json!({"op":"move_point","id":"curve","segment":0,"point":0,"x":null,"y":7}),
        ] {
            assert!(
                document
                    .edit(&[
                        json!({"op":"move_point","id":"curve","segment":1,"point":0,"x":2,"y":3}),
                        rejected,
                    ])
                    .is_err()
            );
            assert_eq!(document.inspect(), before);
        }
    }

    #[test]
    fn malformed_paths_and_strokes_are_rejected_atomically() {
        let mut document = Document::new(100, 100).unwrap();
        document.edit(&[ellipse("dot"), path("M0 0 L1 1")]).unwrap();
        let before = document.inspect();
        for malformed in [
            "",
            "M0 0 Z",
            "Q0 0 1 1",
            "M0 0 l1",
            "M0 0 A1 1 0 0 0 2",
            "M0 0 L1 1 2",
            "M0 0 L1",
            "M0 0 L1,,1",
            "M0 0 L,1 1",
            "M0 0 L1 1,",
            "M0 0,L1 1",
            "M0 0 L1e309 2",
            "M0 0 L1e- 2",
            "M0 0 L1 NaN",
            "M0 0 L1 1\" onload=\"x",
            "M0 0 L1\u{b}1",
        ] {
            let rejected = json!({"op":"set", "id":"curve", "d":malformed});
            assert!(
                document.edit(&[ellipse("extra"), rejected]).is_err(),
                "{malformed:?}"
            );
            assert_eq!(document.inspect(), before);
        }

        let mut missing_data = path("M0 0 L1 1");
        missing_data.as_object_mut().unwrap().remove("d");
        missing_data["id"] = json!("other");
        let mut data_on_ellipse = ellipse("extra");
        data_on_ellipse["d"] = json!("M0 0 L1 1");
        for rejected in [
            missing_data,
            data_on_ellipse,
            json!({"op":"set", "id":"curve", "d":null}),
            json!({"op":"set", "id":"dot", "d":"M0 0 L1 1"}),
            json!({"op":"set", "id":"curve", "view_width":1}),
            json!({"op":"set", "id":"dot", "stroke_width":0}),
            json!({"op":"set", "id":"dot", "stroke":"url(#paint)"}),
        ] {
            assert!(document.edit(&[rejected]).is_err());
            assert_eq!(document.inspect(), before);
        }

        for (field, value) in [
            ("d", json!("M0 0 Oops")),
            ("view_width", json!(0.0)),
            ("view_height", Value::Null),
        ] {
            let mut invalid = before.clone();
            invalid["layers"][1][field] = value;
            assert!(serde_json::from_value::<Document>(invalid).is_err());
        }
    }

    #[test]
    fn legacy_layers_reopen_and_support_stroke_edits() {
        let legacy = json!({
            "width":100, "height":100, "selection":null,
            "layers":[{
                "kind":"rectangle", "id":"frame", "x":0, "y":0, "width":20, "height":20,
                "fill":"#123", "opacity":1, "visible":true, "locked":false
            }]
        });
        let mut document: Document = serde_json::from_value(legacy).unwrap();
        assert_eq!(document.inspect()["layers"][0]["stroke"], "none");
        assert_eq!(document.inspect()["layers"][0]["stroke_width"], 1.0);
        assert!(!document.svg().unwrap().contains("stroke="));

        document
            .edit(&[
                ellipse("dot"),
                json!({"op":"set", "id":"frame", "fill":"none", "stroke":"#abc"}),
                json!({"op":"set", "id":"dot", "stroke":"#102030", "stroke_width":0.25}),
            ])
            .unwrap();
        let svg = document.svg().unwrap();
        assert!(svg.contains("fill=\"none\" opacity=\"1\" stroke=\"#abc\" stroke-width=\"1\""));
        assert!(svg.contains("stroke=\"#102030\" stroke-width=\"0.25\""));

        document
            .edit(&[json!({"op":"set", "id":"dot", "stroke":"none"})])
            .unwrap();
        assert!(!document.svg().unwrap().contains("#102030"));
        assert_eq!(document.inspect()["layers"][1]["stroke_width"], 0.25);
    }

    #[test]
    fn rejects_invalid_serialized_documents_and_rechecks_before_export() {
        assert!(Document::new(0, 20).is_err());
        let mut document = Document::new(10, 10).unwrap();
        document.edit(&[ellipse("dot")]).unwrap();

        let mut duplicate = document.inspect();
        let layers = duplicate["layers"].as_array_mut().unwrap();
        layers.push(layers[0].clone());
        assert!(serde_json::from_value::<Document>(duplicate).is_err());

        let mut dangling = document.inspect();
        dangling["selection"] = json!("missing");
        assert!(serde_json::from_value::<Document>(dangling).is_err());

        document.layers[0].visible = false;
        document.layers[0].fill = "invalid".into();
        assert!(document.svg().is_err());
    }
}
