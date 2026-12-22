mod action_recipes;
mod artwork_find;
mod asset_links;
mod desktop;
mod docs_compare;
mod docs_find;
mod draw_animation;
mod episode_download;
mod extensions;
mod project_handoff;
mod punch;
mod revisions;
mod roundtrip;
mod stereo_review;
mod transients;
mod vector_pdf;
use crate::audio::{AudioFormat, beat_export::Format as BeatExport, midi_import};
use crate::photo::{LayeredFormat, PHOTOSHOP_MEDIA, RasterInput};
use crate::sculpt_cli::MeshInput;
mod aaf;
mod animation_exchange;
mod audio_recording;
mod gradient_presets;
mod inspection;
mod layer_comps;
mod library;
mod library_cli;
mod material;
mod merge_recipients;
mod organizations;
mod pdf_bates;
mod photo_depth;
mod photo_print;
mod plugin_bounce;
mod plugin_render;
mod post;
mod preferences;
mod project_sync;
mod sbs;
mod sculpt_physics;
mod strip_silence;
mod video_snapshot;

use std::{
    borrow::Cow,
    collections::BTreeMap,
    convert::Infallible,
    io::{self, Write},
    net::Ipv4Addr,
    num::NonZeroU16,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use episode_download::download_episode;
use http_body_util::{BodyExt, Full, Limited, combinators::UnsyncBoxBody};
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Body, Bytes},
    header::{
        CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE, ETAG, HOST, HeaderMap,
        HeaderName, HeaderValue, IF_NONE_MATCH, ORIGIN, TRANSFER_ENCODING, X_CONTENT_TYPE_OPTIONS,
    },
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use liris::{
    AnimationOptions, Artboard, DELIMITED_IMPORT_MAX_BYTES, DOCX_IMPORT_MAX_BYTES, Delimiter,
    Document, EditBatch, JPEG_IMPORT_MAX_BYTES, MAX_FILE_BYTES, MergeFormat, OBJ_IMPORT_MAX_BYTES,
    ORA_MAX_BYTES, PNG_IMPORT_MAX_BYTES, PNG_MAX_SCALE, ProjectEdit, ProjectError, ProjectFile,
    SculptRenderOptions, TXT_IMPORT_MAX_BYTES, WAV_IMPORT_MAX_BYTES, WavDepth,
    XLSX_IMPORT_MAX_BYTES,
};
use percent_encoding::percent_decode_str;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    net::TcpListener,
    sync::{OwnedSemaphorePermit, Semaphore},
    task::spawn_blocking,
    time::timeout,
};

use library::{
    Library, ProjectInfo, absolute_target, checked_title, filename_slug, imported_title,
    imported_title_with_extensions, require_project,
};

const IO_TIMEOUT: Duration = Duration::from_secs(10);
const TEXTURE_READ_WAIT: Duration = Duration::from_secs(2);
const MAX_CONNECTIONS: usize = 64;
const IMPORT_LIMIT: usize = 4 * 1024 * 1024;
const PHOTO_LIST_LIMIT: usize = 8 * 1024;
const PHOTO_DEVELOPMENT_LIMIT: usize =
    crate::photo::development::MASK_INPUT_MAX_BYTES + PHOTO_LIST_LIMIT;
// Each input byte may expand to a six-byte JSON escape, plus space for target IDs.
const PHOTO_XMP_PREVIEW_LIMIT: usize = 6 * liris::PHOTO_XMP_MAX_BYTES + 256 * 1024;
const EDIT_LIMIT: usize = MAX_FILE_BYTES as usize;
const NEW_LIMIT: usize = 4096;
const MAX_FILENAME_BYTES: usize = 255;
const JSON: &str = "application/json";
const SMART_UPLOAD: &str = "application/octet-stream";
const TXT: &str = "text/plain";
const CSV: &str = "text/csv";
const TSV: &str = "text/tab-separated-values";
const CSV_UTF8: &str = "text/csv; charset=utf-8";
const TSV_UTF8: &str = "text/tab-separated-values; charset=utf-8";
const TXT_UTF8: &str = "text/plain; charset=utf-8";
const DOCX: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
const MARKDOWN: &str = "text/markdown; charset=utf-8";
const ORA: &str = "image/openraster";
const OBJ: &str = "model/obj";
const SVG: &str = "image/svg+xml";
const PNG: &str = "image/png";
const WEBP: &str = "image/webp";
const JPEG: &str = "image/jpeg";
const APNG: &str = "image/apng";
const GIF: &str = "image/gif";
const MOV: &str = "video/quicktime";
const MP4: &str = crate::video::movie_import::MP4_MEDIA_TYPE;
const WAV: &str = "audio/wav";
const HTML: &str = "text/html; charset=utf-8";
const CSS: &str = "text/css; charset=utf-8";
const INDEX: &[u8] = include_bytes!("../studio/index.html");
type Reply = Response<UnsyncBoxBody<Bytes, std::io::Error>>;
type ApiResult<T> = Result<T, ApiError>;

struct Options {
    project: PathBuf,
    port: u16,
    library: Option<PathBuf>,
    title: Option<String>,
    progress_port: Option<NonZeroU16>,
    sync_root: Option<PathBuf>,
    org_socket: Option<PathBuf>,
    org_service_uid: Option<u32>,
    approved_plugin: Option<String>,
}

struct Studio {
    project: PathBuf,
    info: ProjectInfo,
    library: Library,
    executable: PathBuf,
    demo: bool,
    progress_port: Option<NonZeroU16>,
    sync_folder: Option<liris::SyncFolder>,
    organizations: Option<organizations::Connection>,
    authority: String,
    localhost: String,
    uploads: Arc<Semaphore>,
    png_exports: Arc<Semaphore>,
    render_jobs: Arc<Semaphore>,
    asset_reads: Arc<Semaphore>,
    png_asset_cache: Mutex<liris::ProjectPngCache>,
    wav_bounces: Arc<Semaphore>,
    approved_plugin: Option<crate::audio::offline_clap::approved::ApprovedEffect>,
    plugin_render: plugin_render::Slot,
    docs_exports: Arc<Semaphore>,
    mesh_reads: Arc<Semaphore>,
}

struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn new(status: StatusCode, message: impl ToString) -> Self {
        Self {
            status,
            message: message.to_string(),
        }
    }

    fn invalid(message: impl ToString) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    fn not_found(message: impl ToString) -> Self {
        Self::new(StatusCode::NOT_FOUND, message)
    }

    fn unavailable(message: impl ToString) -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, message)
    }

    fn edit(error: ProjectError) -> Self {
        let status = match error {
            ProjectError::Conflict { .. } => StatusCode::CONFLICT,
            ProjectError::Storage { .. } => StatusCode::SERVICE_UNAVAILABLE,
            _ => StatusCode::UNPROCESSABLE_ENTITY,
        };
        Self::new(status, error)
    }

    fn into_reply(self) -> Reply {
        json_reply(self.status, json!({"error":self.message}))
    }
}

fn wav_bounce_capabilities() -> Value {
    json!({
        "bit_depths":crate::audio::WAV_DEPTHS.map(|depth| depth.as_str()),
        "default_bit_depth":"16",
        "maximum_output_sample_frames_by_bit_depth":crate::audio::depth_frame_limits(),
        "maximum_sample_endpoint":liris::AUDIO_MAX_END,
        "maximum_output_bytes":MAX_FILE_BYTES
    })
}

fn spreadsheet_edits_help() -> Value {
    json!({
        "route":"POST [PROJECT_PREFIX]/apply",
        "state":"GET [PROJECT_PREFIX]/state",
        "capabilities":crate::docs_cli::spreadsheet_help(),
        "add_example":{"op":"add_sheet","id":"budget","name":"Trip budget"},
        "set_example":{"op":"set_cell","sheet":"budget","cell":"D2","input":"=B2*C2"},
        "formatting":crate::docs_cli::sheet_format_help(),
        "group_subtotals_preview":"GET [PROJECT_PREFIX]/preview-group-subtotals?revision=N&definition=JSON",
        "distinct_rows_preview":"GET [PROJECT_PREFIX]/preview-distinct-rows?revision=N&sheet=ID&range=A1:B3&header=true&keys=JSON",
        "sort_range_preview":"GET [PROJECT_PREFIX]/preview-sort-range?revision=N&sheet=ID&range=A1:B3&header=true&keys=JSON",
        "fill_down_preview":"GET [PROJECT_PREFIX]/preview-fill-down?revision=N&sheet=ID&range=A1:A2&overwrite=false",
        "split_preview":"GET [PROJECT_PREFIX]/preview-split-column?revision=N&sheet=ID&range=A1:A2&separator=%2C",
        "split_example":{"op":"split_column","sheet":"budget","range":"A1:A2","separator":","},
        "range_example":{"op":"set_range","sheet":"budget","start":"A1","values":[["Item","Qty"],["Pass",3]]}
    })
}

fn merge_routes_help() -> Value {
    json!({
        "recipient_fields":"POST [PROJECT_PREFIX]/merge-recipient-fields",
        "recipient_review":"POST [PROJECT_PREFIX]/preview-merge-recipients",
        "recipient_finalize":"POST [PROJECT_PREFIX]/merge-recipients",
        "preview":"GET [PROJECT_PREFIX]/merge.json?revision=N&sheet=ID[&record=N]",
        "docx":"GET [PROJECT_PREFIX]/merge.docx?revision=N&sheet=ID[&from=N][&to=N]",
        "txt":"GET [PROJECT_PREFIX]/merge.txt?revision=N&sheet=ID[&from=N][&to=N]",
        "markdown":"GET [PROJECT_PREFIX]/merge.md?revision=N&sheet=ID[&from=N][&to=N]",
        "scope":crate::docs_cli::MERGE_SCOPE
    })
}

fn quicktime_help() -> Value {
    json!({
        "route":"GET [PROJECT_PREFIX]/export.mov?revision=N[&from=N&to=N&scale=N&board=ID&background=%23RRGGBB&quality=N&audio=auto|none]",
        "options":crate::video::quicktime::help()
    })
}

fn cut_preview_help() -> Value {
    json!({
        "route":"POST [PROJECT_PREFIX]/preview-edit",
        "maximum_json_bytes":EDIT_LIMIT,
        "request":{"revision":"integer","change":{"op":"slip","id":"layer","frames":2}},
        "ripple_request":{"revision":4,"change":{"op":"ripple","id":"layer","edge":"out","frames":-2}},
        "retime_request":{"revision":4,"change":{"op":"retime_clip","id":"layer","rate":50,"reverse":false,"ripple":true,"preserve_pitch":true}},
        "scope":crate::video::cut_help(),
        "span_preview":crate::video::span_preview_help(),
        "linked_clips":crate::video::link_help()
    })
}

fn sequence_upload_help() -> Value {
    json!({
        "route":"POST [PROJECT_PREFIX]/place-sequence",
        "maximum_json_bytes":crate::video::sequence::UPLOAD_MAX_BYTES,
        "media_type":JSON,
        "request":{"revision":"integer","id":"new-layer-id","start":0,"x":0,"y":0,
                   "frames":[{"name":"frame_00001.png","png":"standard padded base64 PNG"}]},
        "scope":crate::video::sequence::help()
    })
}

fn sculpt_routes_help() -> Value {
    json!({
        "import":"POST /import-obj",
        "place":"POST [PROJECT_PREFIX]/place-obj?revision=N",
        "mesh":"GET [PROJECT_PREFIX]/mesh.json?revision=N",
        "geometry":{"route":"POST [PROJECT_PREFIX]/sculpt-geometry?revision=N","actions":["read","preview","apply"],
                    "cli_describe":"liris sculpt describe edit-geometry"},
        "rigging":{"route":"POST [PROJECT_PREFIX]/sculpt-rig?revision=N","actions":["read","preview","apply"],
                   "cli_describe":"liris sculpt describe edit-rig"},
        "export":"GET [PROJECT_PREFIX]/export.obj?revision=N",
        "fit_camera":"GET [PROJECT_PREFIX]/sculpt-fit-camera?revision=N[&width=N&height=N&margin=PX&object=ID&frame=N&camera=NAME or projection=ortho|perspective&yaw=DEGREES&pitch=DEGREES&target=X,Y,Z&distance=RADII]",
        "png":"GET [PROJECT_PREFIX]/sculpt.png?revision=N[&width=N&height=N&view=shaded|color|wire|uv|material|roughness|metallic&camera=NAME or projection=ortho|perspective&yaw=DEGREES&pitch=DEGREES&zoom=FACTOR&target=X,Y,Z&distance=RADII&background=transparent|%23RRGGBB]",
        "motion_review":"GET [PROJECT_PREFIX]/sculpt-motion-sheet?revision=N&camera=NAME&from=N&to=N&samples=N&columns=N&width=N&height=N[&view=material|shaded|wire]",
        "motion_review_response":{"report":"Frame times, boxes and sampled alpha bounds","png":"Lossless PNG as base64"},
        "png_media_type":PNG,
        "set_texture":"POST [PROJECT_PREFIX]/set-texture?revision=N&material=NAME&tile=UDIM",
        "remove_texture":{"op":"remove_texture","material":"NAME","tile":1001},
        "texture_asset":"GET [PROJECT_PREFIX]/assets/SHA256.png",
        "texture_upload_media_type":PNG,
        "texture_limits":crate::sculpt_cli::texture_limits(),
        "maximum_png_pixels":liris::SCULPT_PNG_MAX_PIXELS,
        "png_options":crate::sculpt_cli::render_option_help(),
        "upload_media_type":TXT,
        "export_media_type":OBJ,
        "maximum_upload_bytes":OBJ_IMPORT_MAX_BYTES,
        "scope":crate::sculpt_cli::SCOPE
    })
}

fn docs_routes_help() -> Value {
    let mut help = json!({
        "import":"POST /import-txt",
        "text":"GET [PROJECT_PREFIX]/export.txt?revision=N",
        "markdown":"GET [PROJECT_PREFIX]/export.md?revision=N",
        "maximum_upload_bytes":TXT_IMPORT_MAX_BYTES,
        "import_docx":"POST /import-docx",
        "export_docx":"GET [PROJECT_PREFIX]/export.docx?revision=N",
        "import_odt":"POST /import-odt",
        "export_odt":"GET [PROJECT_PREFIX]/export.odt?revision=N",
        "import_rtf":"POST /import-rtf",
        "export_rtf":"GET [PROJECT_PREFIX]/export.rtf?revision=N",
        "import_legacy_doc":"POST /import-doc",
        "document_exchange":crate::docs_cli::exchange_help(),
        "import_csv":"POST /import-csv",
        "import_tsv":"POST /import-tsv",
        "import_sheet_csv":"POST [PROJECT_PREFIX]/import-sheet.csv?id=ID&revision=N[&name=NAME][&as_text=true]",
        "import_sheet_tsv":"POST [PROJECT_PREFIX]/import-sheet.tsv?id=ID&revision=N[&name=NAME][&as_text=true]",
        "import_sheet_scope":crate::docs_cli::IMPORT_SHEET_SCOPE,
        "import_sheet_response":["revision","action","sheet"],
        "export_csv":"GET [PROJECT_PREFIX]/export.csv?revision=N[&sheet=ID]",
        "export_tsv":"GET [PROJECT_PREFIX]/export.tsv?revision=N[&sheet=ID]",
        "csv_media_type":CSV,
        "tsv_media_type":TSV,
        "maximum_delimited_upload_bytes":DELIMITED_IMPORT_MAX_BYTES,
        "delimited_scope":crate::docs_cli::DELIMITED_SCOPE,
        "docx_media_type":DOCX,
        "maximum_docx_upload_bytes":DOCX_IMPORT_MAX_BYTES,
        "docx_scope":crate::docs_cli::DOCX_SCOPE,
        "import_xlsx":"POST /import-xlsx with optional without_charts=true and without_tables=true query flags",
        "export_xlsx":"GET [PROJECT_PREFIX]/export.xlsx?revision=N",
        "xlsx_media_type":XLSX,
        "maximum_xlsx_upload_bytes":XLSX_IMPORT_MAX_BYTES,
        "xlsx_scope":crate::docs_cli::XLSX_SCOPE,
        "inline_formatting":crate::docs_cli::inline_format_help(),
        "paragraph_review":crate::docs_cli::review_help(),
        "format_text":{"op":"format_text","id":"title","start":0,"end":5,"bold":true}
    });
    help["import_xlsm"] = json!("POST /import-xlsm[?preserve_vba=true]");
    help["export_xlsm"] = json!("GET [PROJECT_PREFIX]/export.xlsm?revision=N[&preserve_vba=true]");
    help["import_ods"] = json!("POST /import-ods");
    help["macro_removal"] = json!("POST [PROJECT_PREFIX]/apply with remove_workbook_macros");
    help["workbook_exchange"] = crate::workbook_cli::help();
    help
}

pub(super) fn help() -> Value {
    let photo_routes = json!({
        "import_ora":"POST /import-ora",
        "export_ora":"GET [PROJECT_PREFIX]/export.ora?revision=N",
        "ora_media_type":ORA,
        "maximum_ora_bytes":ORA_MAX_BYTES,
        "ora_scope":crate::photo::ORA_SCOPE,
        "import_psd":"POST /import-psd",
        "import_psb":"POST /import-psb",
        "export_psd":"GET [PROJECT_PREFIX]/export.psd?revision=N",
        "export_psb":"GET [PROJECT_PREFIX]/export.psb?revision=N",
        "photoshop_media_type":PHOTOSHOP_MEDIA,
        "maximum_photoshop_bytes":liris::PHOTOSHOP_MAX_BYTES,
        "photoshop_scope":crate::photo::PHOTOSHOP_SCOPE,
        "import":"POST /import-png",
        "place":"POST [PROJECT_PREFIX]/place-png?id=ID&revision=N&x=X&y=Y",
        "import_jpeg":"POST /import-jpeg",
        "place_jpeg":"POST [PROJECT_PREFIX]/place-jpeg?id=ID&revision=N&x=X&y=Y",
        "jpeg_media_type":JPEG,
        "maximum_jpeg_bytes":JPEG_IMPORT_MAX_BYTES,
        "jpeg_scope":crate::photo::JPEG_SCOPE,
        "asset":"GET [PROJECT_PREFIX]/assets/SHA256.png",
        "media_type":"image/png",
        "maximum_upload_bytes":PNG_IMPORT_MAX_BYTES
    });
    let mut help = json!({
        "usage":"liris studio PROJECT [--port N] [--library DIR] [--title NAME] [--progress-port N] [--sync-root DIR] [--approved-plugin FILE.json]",
        "arguments":[{"name":"project","type":"existing-project-file","required":true}],
        "options":[
            {"name":"--port","type":"port","default":0,"description":"Port 0 selects a free local port."},
            {"name":"--library","type":"directory","description":"Local project library. Defaults to PROJECT.studio-projects."},
            {"name":"--title","type":"string","description":"Display title. Defaults to the project filename stem."},
            {"name":"--sync-root","type":"directory","description":"Enable explicit project sync in an existing trusted local folder. Off by default."},
            {"name":"--progress-port","type":"nonzero-port","description":"Show a link to the progress board on localhost. Off by default."},
            {"name":"--approved-plugin","type":"local-approved-effect-json","description":"Opt this loopback Studio into one operator-reviewed offline effect. Off by default."}
        ],
        "startup_output":{"url":"http://127.0.0.1:PORT/","project":"ABSOLUTE_PATH","library":"ABSOLUTE_PATH"},
        "licenses":"/licenses",
        "new_project":{
            "route":"POST /new",
            "dimensions":{"type":"number","minimum":1,"maximum":u32::MAX},
            "background":{"type":"transparent-or-hex-rgb","required":false,"initial_raster_id":crate::photo::BLANK_ID}
        },
        "layer_edits":{
            "route":"POST [PROJECT_PREFIX]/apply",
            "example":{"op":"set","id":"mark","name":"Foreground wash","blend":"multiply"},
            "maximum_name_utf8_bytes":liris::MAX_DISPLAY_NAME_BYTES,
            "layer_blend_modes":liris::BLEND_MODES,
            "group_only_blend_modes":["pass-through"],
            "gradient_fill":crate::gradient_help(),
            "stroke_style":crate::stroke_style_help()
        },
        "type_edits":{
            "route":"POST [PROJECT_PREFIX]/apply",
            "capabilities":crate::typography_cli::capabilities(),
            "add_example":{"op":"add_text","id":"heading","text":"Tide charts","font":"EXISTING_FONT_ID","x":16,"y":24},
            "set_example":{"op":"set_text","id":"heading","size":48},
            "path_example":{"op":"text_on_path","id":"arc","text":"Tide charts","font":"EXISTING_FONT_ID","align":"center"},
            "baseline":crate::typography_cli::baseline_capabilities(),
            "baseline_example":{"op":"set_text","id":"arc","baseline":{"d":"M0 40 Q50 0 100 40","start":0,"end":1,"offset":0}},
            "outline_example":{"op":"outline_text","id":"heading"}
        },
        "arrangement_edits":{
            "route":"POST [PROJECT_PREFIX]/apply",
            "align_example":{"op":"align","ids":["one","two"],"horizontal":"left"},
            "distribute_example":{"op":"distribute","ids":["one","two","three"],"vertical":"gap"},
            "cli_describe":["liris draw describe align","liris canvas describe distribute"]
        },
        "timeline_export":"GET [PROJECT_PREFIX]/export.png?frame=N[&revision=N][&burn_captions=TRACK]",
        "freeze_panes":{"read":"GET [PROJECT_PREFIX]/state (docs.sheets[].freeze_panes)","edit":"POST [PROJECT_PREFIX]/apply with revision","example":{"op":"set_freeze_panes","sheet":"sheet-1","anchor":"B2"}},
        "video_through_edits":{"read":"GET [PROJECT_PREFIX]/through-edits?revision=N","preview":"POST [PROJECT_PREFIX]/preview-edit","edit":"POST [PROJECT_PREFIX]/apply","example":{"op":"join_through_edit","left":"take","right":"take-tail"}},
        "video_source_frames":{"match":"GET [PROJECT_PREFIX]/video-source-frame?revision=N&clip=ID&frame=N","image":"GET [PROJECT_PREFIX]/video-source-frame.png?revision=N&clip=ID&frame=N","reverse_match":"GET [PROJECT_PREFIX]/video-source-uses?revision=N&clip=ID&frame=SOURCE_FRAME","duplicates":"GET [PROJECT_PREFIX]/video-duplicate-frames?revision=N"},
        "video_clip_labels":{"read":"GET [PROJECT_PREFIX]/video-clip-labels?revision=N[&label=rose][&kind=video]","edit":"POST [PROJECT_PREFIX]/apply","example":{"op":"set_clip_label","clips":["video:cutaway"],"label":"rose"}},
        "draw_detach_symbol":"GET [PROJECT_PREFIX]/draw-detach-symbol?revision=N&id=ID with optional png=true",
        "draw_selection_sets":"GET [PROJECT_PREFIX]/draw-selection-sets?revision=N with optional name",
        "draw_find_similar":"GET [PROJECT_PREFIX]/draw-find-similar?revision=N&id=ID&by=CRITERION",
        "preview_draw_object_blend":"POST [PROJECT_PREFIX]/preview-draw-object-blend with revision, edit and optional board",
        "draw_scenes":{"stretch_preview":"GET [PROJECT_PREFIX]/draw-scene-stretch?revision=N&id=ID&frames=N[&frame=LOCAL]","read":"GET [PROJECT_PREFIX]/draw-scenes?revision=N[&id=ID][&step=previous|next]","preview":"GET [PROJECT_PREFIX]/symbols.svg?revision=N&frame=N","edits":"POST [PROJECT_PREFIX]/apply","example":{"op":"edit_draw_scene","edit":{"action":"create","id":"intro","name":"Intro","frames":12}}},
        "compositions":{"read":"GET [PROJECT_PREFIX]/compositions?revision=N","scope":"GET [PROJECT_PREFIX]/composition?revision=N&id=ID","preview":"GET [PROJECT_PREFIX]/symbols.svg?revision=N&symbol=ID&frame=N","edits":"POST [PROJECT_PREFIX]/apply","supports":crate::video::compositions::help()},
        "symbols":{"read":"GET [PROJECT_PREFIX]/symbols?revision=N","scope":"GET [PROJECT_PREFIX]/symbol?revision=N&id=ID","preview":"GET [PROJECT_PREFIX]/symbols.svg?revision=N[&symbol=ID][&frame=N][&board=ID]","edits":"POST [PROJECT_PREFIX]/apply","supports":crate::video::symbols::help()},
        "captions":{"read":"GET [PROJECT_PREFIX]/captions?revision=N","preview":"GET [PROJECT_PREFIX]/caption-overlay?revision=N&track=ID&frame=N[&board=ID]","export":"GET [PROJECT_PREFIX]/export.srt or /export.vtt?revision=N&track=ID","edits":"POST [PROJECT_PREFIX]/apply","supports":crate::video::captions::help()},
        "jpeg_export":{
            "route":"GET [PROJECT_PREFIX]/export.jpg?revision=N[&quality=N&board=ID&scale=N&background=%23RRGGBB&frame=N]",
            "media_type":JPEG,
            "quality":crate::jpeg_cli::quality_info(),
            "default_background":"#ffffff",
            "maximum_bytes":liris::JPEG_MAX_BYTES
        },
        "timeline_edits":{
            "route":"POST [PROJECT_PREFIX]/apply",
            "set_key_example":{"op":"set_key","id":"badge","frame":15,"rotation":90,"scale_x":-1,"scale_y":1,"anchor_x":8,"anchor_y":6},
            "remove_key_example":{"op":"remove_key","id":"badge","frame":15,"property":"anchor_x"},
            "easing_example":{"op":"set_key","id":"badge","frame":3,"easing":{"rotation":"ease-in-out","x":[0.7,0,0.85,1]}},
            "easing":crate::video::easing_help(),
            "layer_timing":crate::video::span_help()
        },
        "video_audio_export":"GET [PROJECT_PREFIX]/video.wav?revision=N[&from=N][&to=N][&bit_depth=16|24|32f]",
        "animation_export":"GET [PROJECT_PREFIX]/export.apng?revision=N[&board=ID&scale=N&background=%23RRGGBB&from=N&to=N&loop=N]",
        "gif_export":"GET [PROJECT_PREFIX]/export.gif?revision=N[&board=ID&scale=N&background=%23RRGGBB&from=N&to=N&loop=N]",
        "gif_limits":{
            "maximum_bytes":liris::GIF_MAX_BYTES,
            "maximum_playback_fps":liris::GIF_MAX_FPS,
            "minimum_frame_delay_centiseconds":2,
            "maximum_plays":liris::GIF_MAX_LOOPS,
            "maximum_frames":liris::ANIMATION_MAX_FRAMES,
            "maximum_total_pixels":liris::ANIMATION_MAX_PIXELS
        },
        "audio_routes":{
            "import":"POST /import-wav",
            "place":"POST [PROJECT_PREFIX]/place-wav?id=ID&start=N&revision=N",
            "set_beat_sample":"POST [PROJECT_PREFIX]/beat-sample?revision=N&voice=keys&name=Bells&root_key=60&playback=gate",
            "beat_sample_media_type":"application/octet-stream",
            "beat_sample_max_bytes":liris::BEAT_SAMPLE_MAX_BYTES,
            "beat_edits":["set_tempo_map","set_beat_synth","set_beat_sample_controls","reset_beat_instrument"],
            "asset":"GET [PROJECT_PREFIX]/assets/SHA256.wav",
            "bounce":"GET [PROJECT_PREFIX]/bounce.wav?revision=N[&start=N][&end=N][&bit_depth=16|24|32f]",
            "media_type":"audio/wav",
            "maximum_upload_bytes":WAV_IMPORT_MAX_BYTES
        },
        "paint_edits":{
            "route":"POST [PROJECT_PREFIX]/apply",
            "example":crate::photo::paint_example(),
            "add_layer_example":{"op":"add_raster","id":"retouch","background":"transparent"},
            "add_layer_defaults":crate::photo::RASTER_LAYER_DEFAULTS,
            "coordinates":crate::photo::PAINT_COORDINATES,
            "cli_describe":"liris photo describe paint"
        },
        "examples":["liris studio drawing.json", "liris studio drawing.json --port 4391 --title Drawing"]
    });
    help["sculpt_routes"] = sculpt_routes_help();
    help["spreadsheet_edits"] = spreadsheet_edits_help();
    help["sheet_sparklines"] = json!({
        "read": "GET [PROJECT_PREFIX]/state (docs.sheets[].sparklines)",
        "preview": "POST [PROJECT_PREFIX]/preview-edit with revision and one sparkline change",
        "commit": "POST [PROJECT_PREFIX]/edit with revision and the reviewed sparkline change",
        "set": {"op":"sparkline","sheet":"sheet-1","edit":{"action":"set","charts":[{"cell":"E1","range":"A1:D1","kind":"line","markers":true}]}},
        "remove": {"op":"sparkline","sheet":"sheet-1","edit":{"action":"remove","cells":["E1"]}},
        "cli_describe": "liris docs describe preview-sparklines",
    });
    help["sheet_views"] = json!({
        "read": "GET [PROJECT_PREFIX]/state (docs.sheets[].views)",
        "preview": "POST [PROJECT_PREFIX]/preview-edit with revision and restore change",
        "write": "POST [PROJECT_PREFIX]/apply with revision and one sheet_view change",
        "example": {"op":"sheet_view","sheet":"sheet-1","edit":{"action":"restore","id":"north"}},
        "scope": "Named views retain frozen panes and range-filter criteria in the native project. XLSX carries active supported panes and filters."
    });
    help["docs_routes"] = docs_routes_help();
    help["merge_routes"] = merge_routes_help();
    help["sequence_upload"] = sequence_upload_help();
    help["cut_preview"] = cut_preview_help();
    help["wav_bounce"] = wav_bounce_capabilities();
    help["photo_routes"] = photo_routes;
    help["desktop_bridge"] = json!(
        "liris studio --stdio PROJECT [--library DIR] [--sync-root DIR] [--title NAME] [--org-socket PATH --org-service-uid UID]"
    );
    help["desktop_organizations"] = json!({"available":liris::org::AVAILABLE,"requires":"--stdio --org-socket PATH --org-service-uid UID"});
    help["png_export"] = json!(
        "GET [PROJECT_PREFIX]/export.png with optional revision, board, frame, scale and background query options. A supplied revision must match the current project revision."
    );
    help["webp_export"] = json!(
        "GET [PROJECT_PREFIX]/export.webp?revision=N[&board=ID&scale=N&background=%23RRGGBB&from=N&to=N&loop=N&direction=forward|reverse|ping-pong]"
    );
    help["slides"] = crate::docs_cli::slide_help();
    help["slide_masters"] = crate::master_cli::help();
    help["slide_masters"]["inspection"] =
        json!("GET [PROJECT_PREFIX]/slide-masters?revision=N[&slide=ID]");
    help["slide_media"] = crate::slide_media_cli::help();
    help["slide_media"]["read"] = json!("GET [PROJECT_PREFIX]/slide-media?revision=N&slide=ID");
    help["slide_timing"] = json!({"preview":"POST [PROJECT_PREFIX]/preview-slide-timing",
        "edit":"POST [PROJECT_PREFIX]/apply with revision and edit_slide_timing",
        "commands":crate::docs_cli::deck_timing::VERBS});
    help["slide_links"] = json!({"read":"GET [PROJECT_PREFIX]/slide-links?revision=N&slide=ID","edit":"POST [PROJECT_PREFIX]/apply with revision and edit_slide_links","commands":crate::slide_links_cli::VERBS});
    help["slide_comments"] = json!({"read":"GET [PROJECT_PREFIX]/slide-comments?revision=N[&slide=ID]","edit":"POST [PROJECT_PREFIX]/apply with revision and edit_slide_comments","commands":crate::slide_comments_cli::VERBS});
    help["path_simplification"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-simplify-path",
        "edit":"POST [PROJECT_PREFIX]/simplify-path",
        "example":{"revision":1,"id":"outline","options":{"tolerance":0.5,"corner_angle":30}},
        "commands":crate::path_cli::SIMPLIFY_VERBS,
    });
    help["path_endpoints"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-edit with revision and change",
        "edit":"POST [PROJECT_PREFIX]/apply with expected revision",
        "example":{"op":"edit_path_endpoints","edit":{"action":"average_join","first":"left","second":"right","seam":"preserve"}},
    });
    help["clip_gain"] = json!({
        "edit":"POST [PROJECT_PREFIX]/apply with revision and edit_clip_gain",
        "preview":"POST [PROJECT_PREFIX]/preview-edit with revision and render_clip_gain",
        "render":"POST [PROJECT_PREFIX]/apply with revision and render_clip_gain",
        "example":{"op":"edit_clip_gain","edit":{"action":"adjust","id":"voice","delta_db":1}},
    });
    help["stroke_outline"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-outline-stroke",
        "edit":"POST [PROJECT_PREFIX]/apply using outline_stroke",
        "request":{"revision":1,"id":"ribbon"},
        "commands":crate::path_cli::OUTLINE_VERBS,
    });
    help["slide_masters"]["formats"] = json!({"import":"POST /import-pptx, /import-potx or /import-ppsx","export":"GET [PROJECT_PREFIX]/slides.pptx, slides.potx or slides.ppsx with revision=N&visible=true|false"});

    help["glb_export"] = crate::sculpt_cli::glb_help();
    help["scene_glb_export"] = crate::sculpt_cli::scene_glb_help();
    help["animated_scene_glb_export"] = crate::sculpt_cli::animated_glb_help();
    help["usd_export"] = crate::sculpt_cli::usd_help();
    help["mesh_import"] = crate::sculpt_cli::mesh_import_help();
    help["slide_export"] = crate::docs_cli::slide_export_help();
    help["slide_render"] = crate::docs_cli::slide_render_help();
    help["slide_import"] = crate::docs_cli::slide_import_help();
    help["slide_outline"] = crate::docs_cli::outline_help();
    help["color_tokens"] = crate::canvas::color_help();
    help["palette_export"] = crate::canvas::palette_help();
    help["palette_import"] = crate::canvas::palette_import_help();
    help["prototype"] = crate::canvas::prototype_help();
    help["prototype_export"] = crate::canvas::prototype_export_help();
    help["linked_clips"] = json!({
        "route":"POST [PROJECT_PREFIX]/apply",
        "inspection":"GET [PROJECT_PREFIX]/state",
        "scope":crate::video::link_help()
    });
    help["timeline_edits"]["shape_key"] = crate::video::shape_key_help();
    help["report_routes"] = json!({
        "edit":"POST [PROJECT_PREFIX]/apply",
        "inspection":"GET [PROJECT_PREFIX]/report?revision=N[&page=N]",
        "preview":"GET [PROJECT_PREFIX]/report-page.svg?revision=N&page=N",
        "export":"GET [PROJECT_PREFIX]/report.pdf?revision=N",
        "index_docx_export":"GET [PROJECT_PREFIX]/export-index.docx?revision=N",
        "index_docx_import":"POST /import-index-docx",
        "index_review":"POST [PROJECT_PREFIX]/preview-edit with revision and an edit_report index change. Apply the same reviewed change with the same saved revision.",
        "scope":crate::report_cli::help()
    });
    help["draw_key_shift"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-shift-keys",
        "request":{"revision":4,"scene":"dial","edit":{"id":"needle","by":5,"keys":[{"frame":3,"property":"x"}]}},
        "apply":{"op":"shift_draw_keys","id":"needle","by":5,"keys":[{"frame":3,"property":"x"}]}
    });
    help["pdf_routes"] = json!({
        "edit":"POST [PROJECT_PREFIX]/apply",
        "preview":"GET [PROJECT_PREFIX]/pdf-page.svg?revision=N&page=ID",
        "inspection":"GET [PROJECT_PREFIX]/pdf-pages?revision=N[&page=ID]",
        "page_insert":{"route":"POST [PROJECT_PREFIX]/apply","body":{"revision":"integer","changes":[
            {"op":"edit_pdf","edit":{"kind":"insert_blank_page","at":2,"width":115,"height":95}}]},
            "duplicate":{"op":"edit_pdf","edit":{"kind":"duplicate_page","page":"page-4","at":4}},
            "at":"one-based insertion slot before the current occupant, or page count plus one to append"},
        "form":"GET [PROJECT_PREFIX]/pdf-form?revision=N[&page=ID]",
        "field_authoring":{"preview":"POST [PROJECT_PREFIX]/preview-edit with revision and edit_pdf/add_field",
            "apply":"POST [PROJECT_PREFIX]/apply with the reviewed change and revision",
            "bounds":"[x0,y0,x1,y1] in displayed page points from the upper-left corner",
            "field_types":["text","checkbox"]},
        "security_status":"GET [PROJECT_PREFIX]/pdf-security-status",
        "open_protected":"POST [PROJECT_PREFIX]/pdf-unlock with revision, base64 PDF, password and replace consent",
        "protect_copy":"POST [PROJECT_PREFIX]/pdf-protect with revision and password",
        "sign_copy":"POST [PROJECT_PREFIX]/pdf-sign with revision, base64 PKCS#12 identity and passphrase",
        "verify_signature":"POST [PROJECT_PREFIX]/pdf-signatures to inspect a local PDF upload",
        "ocr_status":"GET [PROJECT_PREFIX]/pdf-ocr-status",
        "ocr_inspection":"GET [PROJECT_PREFIX]/pdf-ocr?revision=N&page=ID",
        "ocr_recognize":"POST [PROJECT_PREFIX]/pdf-recognize with revision, page, language and optional dpi",
        "search":"GET [PROJECT_PREFIX]/pdf-search?revision=N&query=TEXT[&page=ID]",
        "export":"GET [PROJECT_PREFIX]/pdf-export.pdf?revision=N",
        "extract_review":"GET [PROJECT_PREFIX]/pdf-extraction?revision=N&pages=PAGE-ID[,PAGE-ID...]",
        "extract":"GET [PROJECT_PREFIX]/pdf-extracted.pdf?revision=N&pages=PAGE-ID[,PAGE-ID...]",
        "bates":"POST /preview-pdf-bates or /export-pdf-bates with settings and ordered registered project IDs, pinned revisions and output basenames",
        "redaction_review":"GET [PROJECT_PREFIX]/pdf-redaction-review?revision=N[&dpi=N]",
        "redacted_copy":"GET [PROJECT_PREFIX]/pdf-redacted.pdf?revision=N[&dpi=N]",
        "scope":crate::pdf_cli::help()
    });
    help["sculpt_routes"]["scene"] = json!({
        "state":"GET [PROJECT_PREFIX]/state → sculpt_scene",
        "edit":"POST [PROJECT_PREFIX]/apply",
        "example":{"revision":0,"changes":[{"op":"sculpt_scene","edit":{"operations":[{"action":"create_primitive","id":"base","name":"Base","primitive":{"kind":"plane","width":2,"depth":2}}]}}]}
    });
    help["sculpt_routes"]["lighting"] = json!({
        "state":"GET [PROJECT_PREFIX]/state → sculpt_lighting",
        "environment":"POST [PROJECT_PREFIX]/sculpt-environment?revision=N&setup=ID with PNG bytes",
        "preview":"GET [PROJECT_PREFIX]/sculpt.png?revision=N&view=material&lighting=ID",
        "path":"POST [PROJECT_PREFIX]/sculpt-path?revision=N with action still, sequence or inspect"
    });
    help["sculpt_routes"]["physics"] = json!({
        "help":"liris sculpt describe set-physics",
        "status":"GET [PROJECT_PREFIX]/sculpt-physics?revision=N",
        "bake":"POST [PROJECT_PREFIX]/sculpt-physics?revision=N",
        "preview":"GET [PROJECT_PREFIX]/sculpt.png?revision=N&frame=FRAME"
    });
    help["sculpt_routes"]["mesh_maps"] = crate::sculpt_cli::mesh_map_help();
    help["sculpt_routes"]["material_graph"] = material::help();
    help["sculpt_routes"]["material_transfer"] = json!({
        "export":"GET [PROJECT_PREFIX]/material-branch?revision=N&nodes=ID[,ID...]",
        "preview":"POST [PROJECT_PREFIX]/preview-edit with revision and edit_material / paste_branch",
        "apply":"POST [PROJECT_PREFIX]/apply with revision and one reviewed paste_branch change",
        "example":{"revision":1,"change":{"op":"edit_material","edit":{"action":"paste_branch","edit":{"branch_json":"<version 1 branch JSON text>","mode":"internal","offset":[40,40],"bindings":{},"ids":{}}}}},
        "limits":{"branch_bytes":liris::MATERIAL_BRANCH_MAX_BYTES,"nodes":64,"wires":128}
    });
    help["sculpt_routes"]["material_sbs"] = sbs::help();
    help["sculpt_routes"]["sketch"] = json!({
        "edit":"POST [PROJECT_PREFIX]/apply",
        "inspection":"GET [PROJECT_PREFIX]/state",
        "svg":"GET [PROJECT_PREFIX]/sketch.svg?revision=N",
        "dxf":{
            "media_type":"application/dxf",
            "preview":"POST [PROJECT_PREFIX]/preview-sketch.dxf?revision=N",
            "import":"POST [PROJECT_PREFIX]/import-sketch.dxf?revision=N[&allow_loss=true]",
            "export_preflight":"GET [PROJECT_PREFIX]/sketch-dxf.json?revision=N",
            "export":"GET [PROJECT_PREFIX]/sketch.dxf?revision=N[&allow_loss=true]",
            "scope":"Editable text DXF model space. Import attaches one sketch to a project without a sketch and is undoable. Preview returns loss diagnostics without edits. Run liris sculpt describe import-dxf for supported entities."
        },
        "dwg":{
            "media_type":"application/acad",
            "preview":"POST [PROJECT_PREFIX]/preview-sketch.dwg?revision=N",
            "import":"POST [PROJECT_PREFIX]/import-sketch.dwg?revision=N[&allow_loss=true]",
            "export_preflight":"GET [PROJECT_PREFIX]/sketch-dwg.json?revision=N",
            "export":"GET [PROJECT_PREFIX]/sketch.dwg?revision=N[&allow_loss=true]",
            "scope":crate::sketch_dxf_cli::dwg_help()
        },
        "plot_info":"GET [PROJECT_PREFIX]/sketch-plot.json?revision=N",
        "plot_svg":"GET [PROJECT_PREFIX]/sketch-plot.svg?revision=N",
        "plot_pdf":"GET [PROJECT_PREFIX]/sketch-plot.pdf?revision=N",
        "plot_png":"GET [PROJECT_PREFIX]/sketch-plot.png?revision=N",
        "scope":crate::sketch_cli::help()
    });
    help["sculpt_routes"]["stencil"] = json!({
        "edit":"POST [PROJECT_PREFIX]/apply",
        "inspection":"GET [PROJECT_PREFIX]/stencil?revision=N",
        "svg":"GET [PROJECT_PREFIX]/stencil.svg?revision=N",
        "scope":crate::stencil_cli::help(),
        "placement":{"preview":"POST [PROJECT_PREFIX]/preview-edit with revision and edit_stencil place_copies",
                     "apply":"POST [PROJECT_PREFIX]/apply with the same guarded edit"},
        "print_proof":{"review":"POST [PROJECT_PREFIX]/stencil-print-proof",
            "png":"POST [PROJECT_PREFIX]/stencil-print-proof.png",
            "body":{"revision":1,"spec":{"paper":"letter","dpi":50,"bleed_mm":1.4,"marks":true}}},
        "manual_registration":{"inspection":"GET [PROJECT_PREFIX]/stencil-registration?revision=N",
           "svg":"GET [PROJECT_PREFIX]/stencil-registration.svg?revision=N",
           "purpose":"Original artwork, three manual alignment marks and a 12 mm print inset. Print at 100%."},
        "production":{
            "inspection":"GET [PROJECT_PREFIX]/stencil-production?revision=N[&sheet=N]",
            "map":"GET [PROJECT_PREFIX]/stencil-sheet-map[.svg]?revision=N&columns=N",
            "svg":"GET [PROJECT_PREFIX]/stencil-sheet.svg?revision=N&sheet=N",
            "dxf":"GET [PROJECT_PREFIX]/stencil-sheet.dxf?revision=N&sheet=N",
            "dry_run":"GET [PROJECT_PREFIX]/stencil-dry-run?revision=N&sheet=N",
            "scope":crate::stencil_cli::production_help()
        }
    });
    help["sculpt_routes"]["bake"] = crate::sculpt_cli::bake_help();
    help["sculpt_routes"]["material_preview"] = crate::sculpt_cli::material_preview_help();
    help["sculpt_routes"]["texture_edits"] = json!({
        "route":"POST [PROJECT_PREFIX]/apply",
        "scope":crate::sculpt_cli::texture_edit_help(),
        "layers":crate::sculpt_cli::texture_layer_help(),
        "masks":crate::sculpt_cli::texture_mask_help(),
        "channels":crate::sculpt_cli::texture_channel_help()
    });
    help["midi_import"] = midi_import::help();
    help["audio_exports"] = json!({
        "midi":BeatExport::Midi.help(),
        "stems":BeatExport::Stems.help()
    });
    help["audio_sequencer"] = json!({
        "edits":"POST [PROJECT_PREFIX]/apply",
        "state":"GET [PROJECT_PREFIX]/state",
        "bounce":"GET [PROJECT_PREFIX]/bounce.wav?revision=N",
        "scope":crate::audio::sequence_help()
    });
    let development = crate::photo::development::help();
    let mut mask_preview = development["batch_examples"]["masks"].clone();
    mask_preview.as_object_mut().unwrap().remove("op");
    mask_preview["revision"] = json!(3);
    help["photo_depth"] = json!({
        "import":"POST /import-depth-photo with the image bytes and application/octet-stream",
        "read":"GET [PROJECT_PREFIX]/photo-depth.json?revision=N",
        "inspect_export":"GET [PROJECT_PREFIX]/depth-export.json?revision=N&format=tiff&depth=32",
        "export":"GET [PROJECT_PREFIX]/depth-image?revision=N&format=tiff&depth=32",
        "edit":"POST [PROJECT_PREFIX]/apply with an edit_depth_photo change"
    });
    help["animation_exchange"] = json!({
        "inspect":"POST /read-animation?format=aep|aepx|lottie",
        "open":"POST /import-animation?format=aep|aepx|lottie[&composition=ID][&allow_loss=true]",
        "media_type":"application/octet-stream",
        "maximum_input_bytes":liris::ANIMATION_IMPORT_MAX_BYTES,
        "supports":crate::video::animation_exchange::describe("import-animation"),
    });
    help["aaf"] = json!({
        "inspect":"POST /read-aaf[?composition=ID] with AAF bytes",
        "open":"POST /import-aaf",
        "place":"POST [PROJECT_PREFIX]/place-aaf?revision=N",
        "read_export":"GET [PROJECT_PREFIX]/read-aaf-export?revision=N&destination=video|audio[&linked_audio=true]",
        "export":"GET [PROJECT_PREFIX]/export-aaf?revision=N&destination=video|audio[&linked_audio=true][&allow_loss=true]",
        "media_type":"application/octet-stream",
        "envelope":"4-byte little-endian JSON length, UTF-8 JSON {options,aaf_bytes,media:[{id,bytes}]}, AAF bytes, then media bytes in manifest order",
        "maximum_aaf_bytes":liris::AAF_MAX_BYTES,
        "maximum_media_bytes":liris::AAF_MAX_MEDIA_BYTES
    });
    help["recording_proxy"] = json!({
        "endpoint":"POST [PROJECT_PREFIX]/recording-proxy?revision=N",
        "cache":"The local Studio process reads LIRIS_PROXY_CACHE and LIRIS_MEDIA_ROOT from the host environment.",
        "request":{"action":"inspect","id":"recording-id"},
        "actions":["inspect","create","rebuild","progress","cancel","remove"],
    });
    help["recordings"] = json!({
        "endpoint":"POST [PROJECT_PREFIX]/recordings?revision=N",
        "preview":{"endpoint":"POST [PROJECT_PREFIX]/recording-preview?revision=N","example":{"id":"recording-id","time":"12.125","duration_ms":500,"representation":"original"},"time":"Supply decimal or rational seconds as time or a zero-based project frame as frame. The response includes a timestamped base64 PNG and a bounded base64 stereo WAV when available. Choose original, proxy, or proxy-or-original for explicit fallback."},
        "media_root":"The local Studio process reads LIRIS_MEDIA_ROOT. Paths in requests are root-relative.",
        "actions":{
            "list":{},"browse":{"path":""},"probe":{"path":"take.mp4"},
            "attach":{"path":"take.mp4","id":"optional-custom-id"},"status":{"id":"recording-id"},
            "preview_relink":{"id":"recording-id","path":"archive/take.mp4"},
            "relink":{"id":"recording-id","path":"archive/take.mp4"},
            "remove":{"id":"recording-id"},
        },
    });
    help["transcripts"] = json!({
        "endpoint":"POST [PROJECT_PREFIX]/transcripts?revision=N",
        "actions":{"read":{"id":"recording-id"},"preview":{"id":"recording-id","data":{}},
            "import":{"id":"recording-id","data":{},"replace":false},"remove":{"id":"recording-id"}},
        "timebase":"Integer microseconds from the recording origin. End is exclusive.",
    });
    help["episode_audio"] = json!({
        "endpoint":"POST [PROJECT_PREFIX]/episode-audio?revision=N",
        "actions":["read","save","preview"],
        "preview":{"action":"preview","first_sample":0,"duration_ms":1000},
        "time":"Program samples use the approved 48 kHz audio clock.",
    });
    help["episode_thumbnail"] = json!({
        "endpoint":"POST [PROJECT_PREFIX]/episode-thumbnail?revision=N",
        "actions":["preview","create","read","crop"],
        "preview":{"action":"preview","frame":0},
        "media_root":"The local Studio process uses LIRIS_MEDIA_ROOT for original media.",
    });
    help["brand_kit"] = json!({
        "endpoint":"POST [PROJECT_PREFIX]/brand-kit?revision=N",
        "actions":["read","pack","preview","apply","overrides","clear","export"],
        "workspace":"Canvas",
    });
    help["episode"] = json!({"endpoint":"POST [PROJECT_PREFIX]/episode?revision=N","actions":["read","preview","edit"],"workflow":"Preview a proposal, save a draft, review its choices and apply the accepted program.",
        "dissolve_blend":{"action":"dissolve","blend":["encoded","linear_light"],"default":"encoded","cli_describe":"liris video describe edit-episode-choice"}});
    help["recording_slate"] = crate::video::recording_slate::help();
    help["speech"] = json!({"endpoint":"POST [PROJECT_PREFIX]/speech?revision=N","actions":["search","preview","correct","timing"],"cli_describe":"liris video describe check-transcript-timing"});
    help["episode_render"] = json!({"endpoint":"POST [PROJECT_PREFIX]/episode-render","actions":["queue","list","run","cancel","inspect","remove"],
        "workflow":"Queue by revision and local MP4 basename. Run or resume from verified originals and checkpoints. The master is published beside the project.",
        "mastering":{"optional_queue_key":{"mastering":{"max_makeup_db":24.0,"aac_headroom_db":0.5,"recover_limiter_loss":false}},"makeup_range":[0.0,30.0],"aac_headroom_range":[0.5,6.0],"maximum_hours":12,
            "report":"pcm_mastering reports full-program measurements before AAC encoding. Optional limiter recovery measures up to three gain candidates within the same makeup cap. Encoded delivery verification is separate."}});
    help["video_clip_picture_replacement"] = json!({
        "preview":"GET [PROJECT_PREFIX]/video-clip-picture-replacement?revision=N&clip=ID&source=ID[&source_frame=N][&view=after-last]",
        "cli_describe":"liris video describe preview-clip-picture-replacement"
    });
    help["photo_sampler_points"] = json!({
        "read":"GET [PROJECT_PREFIX]/photo-sampler-points?revision=N[&size=1|3|5|11|31|51|101]",
        "fieldset":"Studio Photo → Project → Color samplers",
        "edit":{"op":"photo_sampler_point","edit":{"action":"add","id":"shadow","x":5.5,"y":6.5}},
        "scope":"Revision-guarded readouts use the native composite at 1×. Saved points are editable through the ordinary revision-guarded apply route.",
        "cli_describe":"liris photo describe read-sampler-points",
    });
    help["photo_mask_refinement"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-mask-refinement with {revision,id,operation}",
        "apply":"POST [PROJECT_PREFIX]/apply with one refine_mask edit and the saved revision"
    });
    help["draw_color_edits"] = json!({"review":"POST [PROJECT_PREFIX]/preview-edit with op edit_draw_colors",
        "cli_describe":"liris draw describe preview-color-edit"});
    help["photo_corner_suggestion"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-edit with revision and suggest_photo_corner change",
        "cli_describe":"liris photo describe suggest-repair-corner",
    });
    help["video_frame_hold"] = json!({"review":"GET [PROJECT_PREFIX]/video-frame-hold?revision=N&id=ID[&hold=JSON]","cli_describe":"liris video describe preview-frame-hold"});
    help["episode_publication"] = json!({"endpoint":"POST [PROJECT_PREFIX]/episode-publication?revision=N","actions":["read","edit","caption_file","metadata_file","frame","caption_pass_read","caption_pass_preview","caption_pass_edit"],"cli_describe":"liris video describe read-episode-publication"});
    help["episode_delivery"] = json!({"verify":"POST [PROJECT_PREFIX]/episode-delivery","download":"GET [PROJECT_PREFIX]/episode-delivery/JOB_ID","preset":liris::render_queue::episode::delivery_preset()});
    help["episode_package"] = json!({"operation":"POST [PROJECT_PREFIX]/episode-package?revision=N",
        "actions":["inspect","export"],"output":"new local folder next to the saved project",
        "thumbnail":"optional registered library project ID with exact saved thumbnail revision"});
    help["episode_graphics"] = json!({"endpoint":"POST [PROJECT_PREFIX]/episode-graphics?revision=N","actions":["read","edit","preview"],"cli_describe":"liris video describe edit-episode-graphics"});
    help["product_insert"] = json!({"endpoint":"POST [PROJECT_PREFIX]/product-insert?revision=N","actions":["preview","place","refresh"],"source":"Choose an existing Studio project ID and its revision.","cli_describe":"liris video describe preview-product-insert"});
    help["multicam"] = json!({
        "read":"GET [PROJECT_PREFIX]/state",
        "preview":"GET [PROJECT_PREFIX]/multicam.png?revision=N&frame=N[&angle=SOURCE_LAYER_ID]",
        "flatten_preview":"GET [PROJECT_PREFIX]/preview-flatten-multicam?revision=N",
        "flatten":"POST [PROJECT_PREFIX]/flatten-multicam with {revision}",
        "edits":"POST [PROJECT_PREFIX]/apply with edit_multicam",
        "supports":crate::video::multicam::describe("create-multicam"),
    });
    help["render_queue"] = json!({
        "read":"GET [PROJECT_PREFIX]/render-queue",
        "actions":"POST [PROJECT_PREFIX]/render-queue with enqueue, run, cancel, or remove",
        "download":"GET [PROJECT_PREFIX]/render-output/JOB",
        "expression_edit":{"op":"edit_expression","edit":{"kind":"set","layer":"lamp","property":"opacity","source":"value + 0.15*sin(time*pi)"}},
    });
    help["position_velocity"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-position-velocity",
        "apply":"POST [PROJECT_PREFIX]/apply-position-velocity",
        "body":{"revision":3,"edit":{"id":"marker","property":"x","from":2,"to":10,"outgoing":{"speed":115,"influence":61},"incoming":{"speed":-112,"influence":42}}}
    });
    help["motion"] = json!({
        "read":"GET [PROJECT_PREFIX]/motion?revision=N[&frame=N]",
        "preview":"GET [PROJECT_PREFIX]/motion.png?revision=N&frame=N",
        "edits":"POST [PROJECT_PREFIX]/apply with edit_motion",
        "supports":crate::video::motion_scene::describe("set-mask-key"),
        "motion_controllers":crate::video::controller::describe("edit-motion-controller"),
        "mask_stack":crate::video::mask_stack::describe("set-layer-masks"),
        "mask_draft":"GET [PROJECT_PREFIX]/motion.png?revision=N&frame=N&mask_draft=JSON",
    });
    help["photo_development"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-development",
        "export":"POST [PROJECT_PREFIX]/export-photo",
        "collection_review":"POST [PROJECT_PREFIX]/preview-collection-export",
        "collection_zip":"POST [PROJECT_PREFIX]/export-collection",
        "preview_example":{"revision":3,"id":"frame","exposure":1.25},
        "mask_preview_example":mask_preview,
        "export_example":{"revision":3,"id":"frame","format":"jpeg","quality":85},
        "maximum_request_json_bytes":PHOTO_DEVELOPMENT_LIMIT,
        "maximum_export_json_bytes":PHOTO_LIST_LIMIT,
        "scope":development
    });
    help["photo_catalog_fields"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-catalog-fields",
        "apply":"POST [PROJECT_PREFIX]/apply with edit_photo_catalog_fields",
        "preview_example":{"revision":2,"edit":{"action":"set","id":"ridge","fields":{"title":"Spring survey"}}},
        "scope":crate::photo::catalog_fields::help()
    });
    help["photo_catalog_sync"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-catalog-sync",
        "apply":"POST [PROJECT_PREFIX]/apply with sync_photo_catalog",
        "preview_example":{"revision":2,"source":"ridge","targets":["harbor","orchard"],"groups":["exposure"]},
        "scope":crate::photo::catalog_sync::help()
    });
    help["photo_xmp"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-xmp",
        "export":"POST [PROJECT_PREFIX]/export-xmp",
        "apply":"POST [PROJECT_PREFIX]/apply",
        "required_revision":true,
        "preview_request":{"revision":3,"ids":["frame"],"xmp":"UTF-8 XMP text","scope":"all"},
        "export_request":{"revision":3,"id":"frame"},
        "export_media_type":"application/rdf+xml",
        "maximum_preview_json_bytes":PHOTO_XMP_PREVIEW_LIMIT,
        "scope":crate::photo::sidecar::help()
    });
    help["slide_images"] = crate::docs_cli::slide_images_help();
    help["photo_slides"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-photo-slides",
        "export":"POST [PROJECT_PREFIX]/export-photo-slides",
        "request":{"revision":3,"album":"selects","layout":"2title","captions":true},
        "export_media_type":crate::docs_cli::PPTX_MEDIA_TYPE,
        "maximum_request_json_bytes":PHOTO_LIST_LIMIT,
        "scope":crate::photo::slides::help()
    });
    help["photo_library"] = json!({
        "query":"POST [PROJECT_PREFIX]/photos",
        "edit":"POST [PROJECT_PREFIX]/apply",
        "state":"GET [PROJECT_PREFIX]/state",
        "maximum_query_json_bytes":PHOTO_LIST_LIMIT,
        "query_examples":[{"revision":3,"query":{"rating":4,"flag":"pick"}},{"revision":3,"filter":"best"}],
        "scope":crate::photo::library::help()
    });
    help["font_collections"] = json!({
        "edit":"POST [PROJECT_PREFIX]/apply",
        "state":"GET [PROJECT_PREFIX]/state",
        "scope":crate::fonts_cli::collection_help()
    });
    help["project_font_labels"] = json!({
        "read": "GET [PROJECT_PREFIX]/project-font-labels?revision=N[&filter=ID|@favorites]",
        "edit": "POST [PROJECT_PREFIX]/apply with changes containing op=edit_font_labels and a guarded revision",
        "cli": "liris canvas describe edit-project-font-labels"
    });
    help["font_session"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-font-session with revision and fonts",
        "export":"POST [PROJECT_PREFIX]/export-font-session with revision, fonts, plan and acknowledge_rights=true",
        "cli":"liris canvas describe preview-font-session"
    });
    help["font_tools"] = json!({
        "inspect":"POST /inspect-font",
        "preview":"POST /preview-font.svg",
        "input_media_type":"application/octet-stream",
        "preview_media_type":SVG,
        "sample_header":"X-Liris-Sample (percent-encoded UTF-8)",
        "axes_header":"X-Liris-Axes (percent-encoded JSON, preview only)",
        "requires_same_origin":true,
        "scope":crate::fonts_cli::help()
    });
    help["artwork_find"] = json!({
        "find":"POST [PROJECT_PREFIX]/find-artwork-text with revision, search and occurrence",
        "preview":"POST [PROJECT_PREFIX]/preview-artwork-replace with revision and request",
        "apply":"POST [PROJECT_PREFIX]/replace-artwork-text with revision, request and plan",
        "max_json_bytes":artwork_find::MAX_BODY
    });
    help["docs_find"] = json!({
        "find":"POST [PROJECT_PREFIX]/find-report",
        "preview":"POST [PROJECT_PREFIX]/preview-replace-report",
        "find_example":{"revision":4,"search":{"query":"water","whole_word":true},"occurrence":1},
        "preview_example":{"revision":4,"request":{"search":{"query":"water","whole_word":true},"replacement":"lagoon","occurrence":1}},
        "replace":"POST [PROJECT_PREFIX]/replace-report with the exact preview request and its plan",
        "max_json_bytes":docs_find::MAX_BODY
    });
    help["docs_compare"] = json!({
        "preview":"POST [PROJECT_PREFIX]/compare-docs",
        "accept":"POST [PROJECT_PREFIX]/accept-docs-comparison",
        "preview_fields":{"revision":"integer","source":"base64-encoded revised bytes","format":"txt|docx|native","granularity":"word|character"},
        "accept_fields":{"plan":"preview plan digest","changes":"array of whole change IDs, omitted to accept all or to select only inline spans","inline":{"plan":"preview inline_plan digest","spans":[{"change":"one-based change ID","span":"one-based text span ID"}]}},
        "input_limit":liris::DOCS_COMPARE_MAX_INPUT_BYTES,
    });
    help["sheet_pivots"] = json!({
        "edit":"POST [PROJECT_PREFIX]/apply",
        "state":"GET [PROJECT_PREFIX]/state",
        "add_example":{"op":"add_pivot","sheet":"sales","id":"report","range":"A1:D8","at":"F2","rows":"Region","columns":"Product","values":"Sales"},
        "set_example":{"op":"set_pivot","sheet":"sales","id":"report","at":"F12","columns":""},
        "refresh_example":{"op":"refresh_pivot","sheet":"sales","id":"report"},
        "details_example":{"op":"show_pivot_details","sheet":"sales","id":"report","cell":"G4","into":"records"},
        "remove_example":{"op":"remove_pivot","sheet":"sales","id":"report"},
        "scope":crate::docs_cli::pivot::help()
    });
    help["sheet_tables"] = json!({
        "edit":"POST [PROJECT_PREFIX]/apply",
        "state":"GET [PROJECT_PREFIX]/state",
        "add_example":{"op":"add_table","sheet":"budget","id":"expenses","range":"A1:C5","name":"Expenses"},
        "set_example":{"op":"set_table","sheet":"budget","id":"expenses","style":"TableStyleMedium4","banded_rows":false},
        "remove_example":{"op":"remove_table","sheet":"budget","id":"expenses"},
        "scope":crate::docs_cli::table::help()
    });
    help["sheet_charts"] = json!({
        "preview":"GET [PROJECT_PREFIX]/chart.svg?revision=N&sheet=ID&chart=ID",
        "media_type":SVG,
        "edit":"POST [PROJECT_PREFIX]/apply with add_chart, set_chart or remove_chart",
        "scope":crate::docs_cli::chart::help()
    });
    help["bwf_routes"] = json!({
        "import":"POST /import-wav",
        "place":"POST [PROJECT_PREFIX]/place-wav?id=ID&start=N&revision=N",
        "bounce":"GET [PROJECT_PREFIX]/bounce.bwf?revision=N[&start=N][&end=N][&bit_depth=16|24|32f][&bwf_from=ID]",
        "media_type":AudioFormat::Bwf.media_type(),
        "scope":crate::audio::bwf_help()
    });
    help["flac_routes"] = json!({
        "import":"POST /import-flac",
        "place":"POST [PROJECT_PREFIX]/place-flac?id=ID&start=N&revision=N",
        "bounce":"GET [PROJECT_PREFIX]/bounce.flac?revision=N[&start=N][&end=N][&bit_depth=16|24]",
        "media_type":AudioFormat::Flac.media_type(),
        "scope":crate::audio::flac_help()
    });
    help["aiff_routes"] = json!({
        "import":"POST /import-aiff",
        "place":"POST [PROJECT_PREFIX]/place-aiff?id=ID&start=N&revision=N",
        "bounce":"GET [PROJECT_PREFIX]/bounce.aiff?revision=N[&start=N][&end=N][&bit_depth=16|24|32f]",
        "media_type":AudioFormat::Aiff.media_type(),
        "scope":crate::audio::aiff_help()
    });
    help["onion"] = json!({
        "route":"GET [PROJECT_PREFIX]/onion.png?revision=N&frame=N[&board=ID][&scale=N][&from=N&to=N | &all=true | &before=N&after=N][&opacity=A][&tint=BOOL][&fade=BOOL][&outlines=BOOL][&keys_only=BOOL][&before_color=%23RRGGBB][&after_color=%23RRGGBB][&overlay_only=BOOL]",
        "edits":"POST [PROJECT_PREFIX]/apply",
        "scope":crate::video::onion::help()
    });
    help["lottie_export"] = json!({
        "route":"GET [PROJECT_PREFIX]/export.lottie.json?revision=N[&board=ID][&scale=N][&background=%23RRGGBB][&from=N][&to=N][&lottie_mode=vector|frames]",
        "scope":crate::video::lottie::help()
    });
    help["sprite_sheet_export"] = json!({
        "route":"GET [PROJECT_PREFIX]/export.sprite-sheet.zip?revision=N[&board=ID][&scale=N][&background=%23RRGGBB][&from=N][&to=N][&columns=N][&padding=N]",
        "media_type":crate::video::INTERCHANGE_MEDIA_TYPE,
        "scope":crate::video::sprite_sheet::help()
    });
    help["video_range_edit"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-edit with change and revision",
        "edit":"POST [PROJECT_PREFIX]/apply with one reviewed change and revision",
        "report":"Reports removed and retained source/timeline sample ranges, fixed timing dependencies and possible rendered mix changes.",
        "example":{"op":"video_range_edit","track":"video-1","mode":"extract","start":3,"end":10,"scope":"track"}
    });
    help["video_gaps"] = json!({
        "list":"GET [PROJECT_PREFIX]/video-gaps?revision=N[&track=ID][&frame=N]",
        "preview":"GET [PROJECT_PREFIX]/video-gaps?revision=N&track=ID&start=N&end=N[&scope=sync|track]",
        "apply":"POST [PROJECT_PREFIX]/apply using the reviewed revision",
        "change":{"op":"close_video_gap","track":"video-1","start":8,"end":13,"scope":"sync"}
    });
    help["caption_gestures"] = crate::video::caption_gestures::help();
    help["video_grade_library"] = json!({
        "export":"POST [PROJECT_PREFIX]/export-clip-grade with revision, id and name",
        "validate":"POST [PROJECT_PREFIX]/read-clip-grade-preset with portable grade JSON",
        "reuse":"POST [PROJECT_PREFIX]/preview-paste-attributes with revision and spec containing preset, targets and groups:[grade]",
        "cli_describe":"liris video describe export-clip-grade"
    });
    help["video_frame_snapshots"] = json!({
        "capture":"GET [PROJECT_PREFIX]/video-frame-snapshot?revision=N&frame=N[&board=ID]",
        "inspect":"POST /inspect-video-frame-snapshot with local JSON bytes",
        "compare":"POST [PROJECT_PREFIX]/compare-video-frame-snapshot?revision=N&frame=N[&board=ID][&view=wipe|difference][&wipe=0..100] with local JSON bytes",
        "scope":"Capture and compare native frame pixels. Nothing is saved in a project."
    });
    help["video_monitor"] = json!({
        "read":"GET [PROJECT_PREFIX]/video-frame-monitor?revision=N&frame=N[&board=ID&view=rgb-straight&exposure=0&colorized=false&point=X,Y]",
        "cli_describe":"liris video describe render-frame-monitor"
    });
    help["video_guides"] = json!({
        "read":"GET [PROJECT_PREFIX]/video-guides?revision=N[&board=ID]",
        "preview":"POST [PROJECT_PREFIX]/preview-edit",
        "apply":"POST [PROJECT_PREFIX]/apply",
        "example":{"op":"edit_video_guides","edit":{"action":"lock","locked":true}}
    });
    help["video_scopes"] = json!({
        "read":"GET [PROJECT_PREFIX]/video-scopes?revision=N&frame=N[&board=ID&columns=64&alpha=visible]",
        "cli_describe":"liris video describe read-scopes"
    });
    help["video_clip_grade"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-clip-grade",
        "apply":"POST [PROJECT_PREFIX]/apply",
        "cli_describe":"liris video describe preview-clip-grade",
        "preview_example":{"revision":1,"edit":{"id":"shot","exposure":0.5},"frame":0},
        "apply_change":{"op":"set_clip_grade","id":"shot","exposure":0.5}
    });
    help["video_paste_attributes"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-paste-attributes",
        "apply":"POST [PROJECT_PREFIX]/paste-attributes",
        "payload":{"revision":1,"spec":{"source":"lead","targets":["echo"],"groups":["framing","opacity","blend"]}},
        "cli_describe":"liris video describe preview-paste-attributes"
    });
    help["video_key_paste"] = crate::video::paste_keys::help();
    help["video_key_reversal"] = crate::video::reverse_keys::help();
    help["video_tracks"] = json!({
        "output_preview":"POST [PROJECT_PREFIX]/preview-edit",
        "example":{"revision":4,"change":{"op":"set_track","id":"video-1","enabled":false}},
        "edit":"POST [PROJECT_PREFIX]/apply",
        "lanes":"GET [PROJECT_PREFIX]/video-lanes[?revision=N]",
        "state":"GET [PROJECT_PREFIX]/state",
        "scope":crate::video::tracks::help()
    });
    help["timeline_lanes"] = json!({
        "route":"GET [PROJECT_PREFIX]/video-lanes[?revision=N]",
        "scope":crate::video::lanes_help()
    });
    help["timeline_import"] = json!({
        "inspect":"POST /read-timeline with timeline ZIP bytes",
        "open":"POST /import-timeline[?allow_loss=true] with timeline ZIP bytes",
        "maximum_bytes":liris::INTERCHANGE_MAX_BYTES,
        "scope":crate::video::movie_import::timeline_import_help(),
    });
    help["compressed_media"] = json!({
        "availability":"GET /codec-status",
        "import":"POST /import-mp4 with video/mp4 bytes",
        "place":"POST [PROJECT_PREFIX]/place-mp4 with the same placement query as place-mov",
        "export":"GET [PROJECT_PREFIX]/export.mp4 with the same export query as export.mov",
        "scope":crate::video::quicktime::mp4_help(),
    });
    help["prores_export"] = json!({
        "route":"GET [PROJECT_PREFIX]/export.prores.mov?revision=N&profile=hq&alpha=false",
        "scope":crate::video::quicktime::prores_help(),
    });
    help["otio_export"] = json!({
        "route":"GET [PROJECT_PREFIX]/export.otio.zip?revision=N",
        "scope":crate::video::InterchangeFormat::Otio.help()
    });
    help["fcpxml_export"] = json!({
        "route":"GET [PROJECT_PREFIX]/export.fcpxml.zip?revision=N",
        "scope":crate::video::InterchangeFormat::Fcpxml.help()
    });
    help["quicktime_export"] = quicktime_help();
    help["quicktime_placement"] = json!({
        "route":"POST [PROJECT_PREFIX]/place-mov?revision=N&id=ID[&start=N][&from=N][&to=N][&silent=true]",
        "options":crate::video::movie_import::placement_help()
    });
    help["timeline_import"] = json!({
        "route":"POST /import-timeline",
        "filename_header":"X-Liris-Filename",
        "scope":crate::video::movie_import::timeline_import_help()
    });
    help["gradient_presets"] = json!({
        "list":"GET [PROJECT_PREFIX]/gradient-presets?revision=N",
        "export":"GET [PROJECT_PREFIX]/gradient-presets.json?revision=N",
        "edit":"POST [PROJECT_PREFIX]/gradient-presets with revision and edit",
        "cli_describe":"liris draw describe save-gradient-preset"
    });
    help["layer_mask"] = json!({
        "route":"POST [PROJECT_PREFIX]/apply",
        "asset_route":"GET [PROJECT_PREFIX]/assets/SHA256.png",
        "scope":crate::photo::mask_help()
    });
    help["repair_edits"] = json!({
        "route":"POST [PROJECT_PREFIX]/apply",
        "behavior":crate::photo::REPAIR_BEHAVIOR,
        "example":crate::photo::repair_example(),
        "methods":crate::photo::repair_methods(),
        "preserve_edges":crate::photo::repair_edge_option(),
        "stroke_smoothing":{"type":"number","minimum":0,"maximum":100,"default":0,"unit":"percent","maximum_effective_level":95,"operations":["repair","clone","heal"]},
        "preview":"POST [PROJECT_PREFIX]/preview-repair with revision, optional board, and change",
        "coordinates":crate::photo::PAINT_COORDINATES,
        "cli_describe":"liris photo describe repair"
    });
    help["layer_comps"] = json!({
        "list":"GET [PROJECT_PREFIX]/layer-comps?revision=N",
        "preview":"GET [PROJECT_PREFIX]/layer-comp-preview.json?id=ID&revision=N",
        "preview_png":"GET [PROJECT_PREFIX]/layer-comp-preview.png?id=ID&revision=N",
        "export":"POST [PROJECT_PREFIX]/export-layer-comps with revision, options and output plan, image or zip",
        "edit":"POST [PROJECT_PREFIX]/apply with revision and an edit_layer_comps change",
        "cli_describe":"liris photo describe edit-layer-comps"
    });
    help["smart_objects"] = crate::photo::smart_help();
    help["smart_object_routes"] = json!({
        "place":"POST [PROJECT_PREFIX]/place-smart?id=ID&revision=N&x=X&y=Y",
        "replace":"POST [PROJECT_PREFIX]/replace-smart?id=ID&revision=N",
        "inspect":"GET [PROJECT_PREFIX]/smart.json?id=ID&revision=N",
        "place_stack":"POST [PROJECT_PREFIX]/place-smart-stack?id=ID&revision=N&x=X&y=Y (2 to 12 PNG or JPEG files, each preceded by its unsigned 32-bit little-endian byte length; initial mode median)",
        "preview_stack":"GET [PROJECT_PREFIX]/smart-stack-preview.png?id=ID&revision=N&mode=MODE",
        "download":"GET [PROJECT_PREFIX]/smart-project.json?id=ID&revision=N",
        "edit":"POST [PROJECT_PREFIX]/apply",
        "upload_media":SMART_UPLOAD
    });
    help["publication"] = crate::canvas::publication::help();
    help["project_versions"] = json!({
        "list":"GET [PROJECT_PREFIX]/project-versions?revision=N",
        "edit":"POST [PROJECT_PREFIX]/project-version",
        "request":{"revision":3,"edit":{"action":"create","id":"proof-a","name":"Proof A"}},
        "max_versions":liris::MAX_PROJECT_VERSIONS,
        "scope":"Stored in local native project files. Shared sync and transfer exclude named versions and their private assets."
    });
    help["revision_review"] = json!({
        "history":"GET [PROJECT_PREFIX]/revision-history?revision=N",
        "copy":"GET [PROJECT_PREFIX]/revision-copy.json?revision=N&saved=ID downloads a standalone editable project",
        "compare":"GET [PROJECT_PREFIX]/revision-diff?revision=N&from=ID&to=ID",
        "preview":"GET [PROJECT_PREFIX]/revision-preview.png?revision=N&saved=ID",
        "comment":"POST [PROJECT_PREFIX]/revision-comment",
        "revert_layer":"POST [PROJECT_PREFIX]/revert-revision-layer",
        "preview_jump":"GET [PROJECT_PREFIX]/preview-revision-jump?revision=N&saved=ID",
        "jump":"POST [PROJECT_PREFIX]/jump-revision with {revision,saved}",
        "target":{"from":1,"to":2,"layer":"mark"}
    });
    help["project_sync"] = json!({"discovery":"GET /project-sync","setup":"--sync-root DIR"});
    help["photo_dimensions"] = json!({
        "read":"GET [PROJECT_PREFIX]/photo-dimensions?revision=N",
        "edit":"POST [PROJECT_PREFIX]/apply with edit_photo_dimensions",
        "example":{"op":"edit_photo_dimensions","edit":{"action":"set_density","resolution":{"x_ppi":300,"y_ppi":300}}},
        "perspective_geometry":"POST [PROJECT_PREFIX]/preview-edit with revision and change",
        "perspective_png":"POST [PROJECT_PREFIX]/photo-perspective-preview.png with revision and crop",
        "lens_png":"POST [PROJECT_PREFIX]/photo-lens-preview.png with revision and lens",
        "lens_change":{"op":"edit_photo_dimensions","edit":{"action":"radial_lens","lens":{"distortion":-35,"edge":"transparency"}}},
        "perspective_change":{"op":"edit_photo_dimensions","edit":{"action":"perspective_crop","crop":{"corners":[[12,10],[98,15],[111,72],[25,82]],"width":90,"interpolation":"bicubic"}}}
    });
    help["local_extensions"] = json!({
        "registry":"GET /extensions",
        "inspect":"POST /extensions/inspect",
        "install":"POST /extensions/install",
        "preview":"POST [PROJECT_PREFIX]/extensions/preview",
        "run":"POST [PROJECT_PREFIX]/extensions/run",
        "run_last":"POST [PROJECT_PREFIX]/extensions/run-last"
    });
    help["action_recipes"] = json!({
        "inspect":"POST /inspect-action",
        "preview":"POST [PROJECT_PREFIX]/preview-action, with optional proof:true and board for a version-two artwork recipe",
        "replay":"POST [PROJECT_PREFIX]/replay-action",
        "capture":"POST [PROJECT_PREFIX]/apply with capture_action set to the recipe name"
    });
    help["asset_links"] = json!({
        "list":"GET [PROJECT_PREFIX]/asset-links?revision=N",
        "place":"POST [PROJECT_PREFIX]/asset-link/place?revision=N&layer=ID&source_id=ID",
        "compare":"POST [PROJECT_PREFIX]/asset-link/compare?revision=N&layer=ID",
        "refresh":"POST [PROJECT_PREFIX]/asset-link/refresh?revision=N&layer=ID&source_sha256=HASH",
        "variants":"POST [PROJECT_PREFIX]/asset-variant/{preview|apply}?revision=N"
    });
    help["publication_stories"] = crate::canvas::stories::help();
    help["publication_tables"] = crate::canvas::tables::help();
    help["draw_compounds"] = crate::compound_cli::help();
    help["draw_appearance"] = crate::appearance_cli::help();
    help["sketch_windows"] = json!({"read":"POST [PROJECT_PREFIX]/read-sketch-window","preview":"POST [PROJECT_PREFIX]/preview-sketch-window-move","apply":"POST [PROJECT_PREFIX]/apply-sketch-window-move","payload":"{revision,request}"});
    help["sketch_boundaries"] = json!({"preview":"POST [PROJECT_PREFIX]/preview-sketch-boundary","apply":"POST [PROJECT_PREFIX]/apply-sketch-boundary","payload":"{revision,request}"});
    help["sketch_offsets"] = json!({"preview":"POST [PROJECT_PREFIX]/preview-sketch-offset","apply":"POST [PROJECT_PREFIX]/apply-sketch-offset","payload":"{revision,request}"});
    help["sketch_corners"] = json!({"preview":"POST [PROJECT_PREFIX]/preview-sketch-corner","apply":"POST [PROJECT_PREFIX]/apply-sketch-corner","payload":"{revision,request}"});
    help["sketch_arcs"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-edit with revision and a construct_arc sketch edit",
        "apply":"POST [PROJECT_PREFIX]/apply with revision and reviewed edit_sketch change",
        "example":{"revision":0,"change":{"op":"edit_sketch","edit":{"action":"construct_arc","request":{"id":"profile","layer":"drawing","construction":{"kind":"three_points","start":[8,0],"through":[0,8],"end":[-8,0]}}}}}
    });
    help["command_finder"] = json!({"search":"GET /commands?workspace=NAME&query=TEXT&offset=N","cli":"liris commands --workspace NAME --query TEXT","behavior":"Searches registered commands. Studio can open specific existing controls; searches and usage examples make no edits."});
    help["artwork_views"] = json!({"list":"GET [PROJECT_PREFIX]/artwork-views?revision=N","proof":"GET [PROJECT_PREFIX]/artwork-view.png?revision=N&name=NAME","edit":"POST [PROJECT_PREFIX]/edit-artwork-view","payload":{"edit":"{revision,edit}"},"cli_describe":"liris draw describe edit-artwork-view"});
    help["artboard_navigation"] = json!({
        "resolve":"GET [PROJECT_PREFIX]/artboard-navigation?revision=N&target=TARGET[&from=SELECTOR]",
        "proof":"GET [PROJECT_PREFIX]/artboard-proof.png?revision=N&target=TARGET[&from=SELECTOR]",
        "cli":"liris draw describe navigate-artboard"
    });
    help["artwork_guides"] = json!({"preview":"POST [PROJECT_PREFIX]/preview-guide-snap","edit":"POST [PROJECT_PREFIX]/edit-layout-guides","payload":{"preview":"{revision,request}","edit":"{revision,edit}"},"cli_describe":"liris canvas describe edit-layout-guides"});
    help["draw_perspective"] = json!({"preview":"POST [PROJECT_PREFIX]/preview-draw-perspective","edit":"POST [PROJECT_PREFIX]/edit-draw-perspective","payload":"{revision,edit}","cli_describe":"liris draw describe edit-perspective"});
    help["draw_scene_frame_time"] = json!({
        "preview":"GET [PROJECT_PREFIX]/draw-scene-frame-time?revision=N&id=ID&operation=insert|remove&frame=LOCAL&count=N[&sample=LOCAL]",
        "apply":"POST [PROJECT_PREFIX]/apply",
        "edit":{"op":"edit_draw_scene","edit":{"action":"frame_time","id":"intro","operation":"insert","frame":4,"count":3,"plan":"token-from-preview"}}
    });
    help["draw_envelopes"] = crate::envelope_cli::help();
    help["draw_vector_pdf"] = crate::vector_pdf_cli::help();
    help["draw_animation_import"] = crate::draw_animation_import_cli::help();
    help["canvas_components"] = crate::canvas::component_cli::help();
    help["publication_idml"] = crate::canvas::idml::help();
    help["publication_idml_routes"] = json!({
        "inspect_input":"POST /inspect-idml (optional ?page=N for native previews or ?recover=true for editable IDML text recovery)",
        "open":"POST /import-idml[?allow_loss=true]",
        "place":"POST [PROJECT_PREFIX]/place-idml?revision=N[&allow_loss=true]",
        "inspect_export":"GET [PROJECT_PREFIX]/idml-info?revision=N",
        "inspect_native_stories":"POST /inspect-indd-stories",
        "export_native_rendition":"POST /export-indd-rendition?graphic=UID",
        "import_native_stories":"POST /import-indd-stories?allow_loss=true",
        "export":"GET [PROJECT_PREFIX]/export.idml?revision=N[&allow_loss=true]",
        "upload_media": IDML_MEDIA
    });
    help["publication_cached_artwork"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-native-cached-artwork?revision=N&slot=ID",
        "place":"POST [PROJECT_PREFIX]/place-native-cached-artwork?revision=N&slot=ID&plan=TOKEN",
        "upload_media":"application/octet-stream",
        "payload":"Exact original INDD or INDT used for Story recovery (up to 16 MiB). Places only a verified cached JPEG or supported TIFF. TIFF requires a verified native crop."
    });
    help["canvas_sketch"] = crate::canvas::sketch_design::help();
    help["canvas_sketch_routes"] = json!({
        "inspect_input":"POST /inspect-sketch",
        "open":"POST /import-sketch[?allow_loss=true]",
        "inspect_export":"GET [PROJECT_PREFIX]/sketch-info?revision=N",
        "export":"GET [PROJECT_PREFIX]/export.sketch?revision=N[&allow_loss=true]"
    });
    help["canvas_penpot"] = crate::canvas::penpot::help();

    help["audio_editor_report"] = json!({
        "inspect":"POST /inspect-clap-editor-report",
        "content_type":"application/json",
        "max_json_bytes":crate::audio::editor_report::MAX_INPUT,
        "read_only":true,
        "scope":"Validate a saved CLAP editor observation without loading any module or changing a project."
    });
    help["audio_transients"] = json!({
        "review":"GET [PROJECT_PREFIX]/audio-transients?revision=N&clip=ID&from=N&to=N[&sensitivity=0.5]",
        "scope":"Read-only review of probable attacks in saved dry PCM. Studio seeks the local playhead and can explicitly audition the saved mix."
    });
    help["audio_stereo_review"] = json!({
        "read":"GET [PROJECT_PREFIX]/stereo-mix-review?revision=N&start=SAMPLE&end=SAMPLE[&window_ms=N]",
        "mono":"GET [PROJECT_PREFIX]/stereo-mix-review.wav?revision=N&start=SAMPLE&end=SAMPLE",
        "studio":"Audio mixer → Stereo compatibility",
        "scope":"Read the rendered stereo mix or audition its average-folded mono WAV without writing the project."
    });
    help["audio_split_mono"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-edit with revision and a split_audio_track_mono change",
        "apply":"POST [PROJECT_PREFIX]/apply with the reviewed revision and change",
        "example":{"op":"split_audio_track_mono","source":"audio-1","left":"voice-left","right":"voice-right"},
        "scope":"Audio mixer → Split stereo to mono. Preserves the stereo waveform source on a muted track."
    });
    help["plugin_automation_transfer"] = json!({
        "preview":"POST [PROJECT_PREFIX]/plugin-automation-transfer-preview with revision, packet_base64 and edit",
        "apply":"POST [PROJECT_PREFIX]/plugin-automation-transfer with the same input and the preview review digest",
        "example":{"action":"copy","parameter":7,"from":12,"to":40,"at":100},
        "scope":"The request must match the effect named by the Studio approval manifest. Apply only downloads a revised request."
    });
    help["audio_mix_transfer"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-edit with revision and change",
        "apply":"POST [PROJECT_PREFIX]/apply with expected revision and the reviewed edit",
        "example":{"op":"transfer_mix_automation","action":"copy","source":"audio:audio-1","lane":"gain","start":1000,"end":2200,"destination":"master","at":48000},
        "controls":"Audio mixer → Transfer automation",
    });
    help["video_label_presets"] = json!({
        "read":"GET [PROJECT_PREFIX]/video-label-presets?revision=N",
        "preview":"POST [PROJECT_PREFIX]/preview-edit with revision and edit_label_preset change",
        "apply":"POST [PROJECT_PREFIX]/apply with one reviewed edit",
        "cli":"liris video describe read-label-presets"
    });
    help["inspection_routes"] = json!({
        "sample":"GET [PROJECT_PREFIX]/inspection-sample.json",
        "inspect":"GET [PROJECT_PREFIX]/inspection?revision=N",
        "preflight":"POST [PROJECT_PREFIX]/inspection-preflight?revision=N",
        "capture":"POST [PROJECT_PREFIX]/inspection-capture?revision=N&mode=new|append|replace&approve_owned=true",
        "handoff":"GET [PROJECT_PREFIX]/inspection-handoff.zip?revision=N",
        "compare_images":"GET [PROJECT_PREFIX]/inspection-image-comparison?revision=N&baseline=ID&comparison=ID&channel=N&pixels=N",
        "image_difference":"GET [PROJECT_PREFIX]/inspection-image-difference.png with the same options",
        "cli":"liris inspect-app describe compare-images",
        "hypothesis":"POST [PROJECT_PREFIX]/inspection-hypothesis?revision=N with an inspection hypothesis edit",
        "verify":"POST [PROJECT_PREFIX]/inspection-verify?revision=N[&channel=N&pixels=N]"
    });
    help["preferences_routes"] = json!({
        "host":"GET or POST /preferences-host",
        "project":"GET or POST [PROJECT_PREFIX]/preferences-project",
        "shortcuts":"GET or POST /preferences-shortcuts with host revision and a set/reset change",
        "write":"Provide revision and either a changes object or reset:true."
    });

    help["audio_pattern_split"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-edit with revision and split_placement change",
        "apply":"POST the same split_placement change in a guarded edit batch",
        "cli_describe":"liris audio describe preview-split-placement"
    });
    help["audio_unique_pattern"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-edit with revision and make_pattern_unique change",
        "apply":"POST the same make_pattern_unique change in a guarded edit batch",
        "cli_describe":"liris audio describe preview-make-pattern-unique"
    });
    help["audio_pattern_arrangements"] = json!({
        "list":"POST [PROJECT_PREFIX]/preview-edit with revision and inspect_arrangements",
        "preview":"POST [PROJECT_PREFIX]/preview-edit with revision and an edit_arrangements change",
        "apply":"POST [PROJECT_PREFIX]/apply with revision and one reviewed arrangement edit"
    });
    help["docs_text_fragments"] = json!({
        "copy":"POST [PROJECT_PREFIX]/preview-edit with revision and a copy_text_fragment change",
        "file":"Save just version, text and runs from the copy response. The revision identifies the source snapshot.",
        "preview":"POST [PROJECT_PREFIX]/preview-edit with revision and a paste_text_fragment change. The fragment field is the original UTF-8 JSON text.",
        "paste":"POST [PROJECT_PREFIX]/apply with revision and a reviewed paste_text_fragment change"
    });
    help["docs_format_painter"] = json!({
        "read":"POST [PROJECT_PREFIX]/preview-edit with revision and a paint_text_format change without targets",
        "preview":"POST [PROJECT_PREFIX]/preview-edit with revision and a paint_text_format change",
        "apply":"POST [PROJECT_PREFIX]/apply with the reviewed revision and change",
        "example":{"op":"paint_text_format","source":{"id":"p-1","start":0},"targets":[{"id":"p-2","start":0,"end":4}]}
    });
    help["audio_roundtrip"] = json!({
        "measure":"POST /measure-roundtrip with application/octet-stream. Big-endian u32 lengths for options and reference, then UTF-8 JSON options, reference WAV, return WAV.",
        "read_only":true,
        "prepare":"GET /return-test?sample_rate=48000&max_delay_ms=N returns exact settings; /return-test.wav streams the same reference waveform",
        "cli_describe":"liris audio describe measure-roundtrip",
        "test_cli_describe":"liris audio describe prepare-return-test",
        "correct_take":"POST [PROJECT_PREFIX]/preview-take-timing or /correct-take-timing. Use application/octet-stream: big-endian u32 options length, UTF-8 JSON {revision, options, review?}, then the calibration return WAV. Options contain clip, settings, return_channel, same_origin and same_path."
    });
    help["audio_waveform_sync"] = json!({
        "preview":"GET [PROJECT_PREFIX]/preview-waveform-sync?revision=N&target=ID&reference=ID&from=SAMPLE&to=SAMPLE&length=SAMPLES[&anchor=SAMPLE]",
        "apply":"POST the guarded edit batch with op apply_waveform_sync, request object and reviewed start as at",
        "cli_describe":"liris audio describe preview-waveform-sync"
    });
    help["audio_punch"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-edit with revision and punch_audio_range change",
        "audition":"GET [PROJECT_PREFIX]/punch-audition.wav?revision=N&target=ID&take=ID&start=SAMPLE&end=SAMPLE&take_from=SAMPLE&output=after-beginning",
        "apply":"POST the guarded, standalone punch_audio_range edit",
        "cli_describe":"liris audio describe preview-punch-range"
    });
    help["audio_consolidation"] = json!({
        "preview":"GET [PROJECT_PREFIX]/preview-consolidate-clips?revision=N&track=ID&id=NEW_ID&start=FIRST&end=EXCLUSIVE_END[&allow_float32_rounding=true]",
        "apply":"POST the guarded edit batch with op consolidate_clips",
        "cli_describe":"liris audio describe preview-consolidate-clips"
    });
    help["audio_heal_clip"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-edit with revision and a heal_audio_clip change containing left and right clip IDs",
        "apply":"POST the same standalone change in a guarded edit batch",
        "cli_describe":"liris audio describe preview-heal-clip"
    });
    help["strip_silence"] = json!({
        "tracks":"GET [PROJECT_PREFIX]/strip-silence-tracks?revision=N",
        "preview":"POST [PROJECT_PREFIX]/preview-strip-silence with revision and options",
        "apply":"POST [PROJECT_PREFIX]/strip-silence with the reviewed revision and options",
        "cli_describe":"liris audio describe preview-strip-silence"
    });
    help["plugin_bounce_routes"] = json!({
        "tracks":"GET [PROJECT_PREFIX]/plugin-bounce-tracks?revision=N",
        "prepare":"GET [PROJECT_PREFIX]/plugin-bounce.zip?revision=N&track=ID&from=START&to=END",
        "read_automation":"POST [PROJECT_PREFIX]/plugin-automation-read",
        "parameters":"Load liris audio discover-plugin-parameters JSON, or use a separately approved read of the effect supplied with --approved-plugin.",
        "approved_parameters":"POST reserve-plugin-parameters with revision and execute:true. POST read-plugin-parameters with revision and the single-use job. POST cancel-plugin-parameters with revision and job. Returns a bounded version 1 parameter catalog without rendering.",
        "export_automation":"POST [PROJECT_PREFIX]/plugin-automation-export",
        "preview":"POST [PROJECT_PREFIX]/plugin-bounce-preview",
        "import":"POST [PROJECT_PREFIX]/plugin-bounce-import",
        "audition":"POST [PROJECT_PREFIX]/plugin-bounce-audition with revision, packet_base64, take_base64, optional from and to request-relative sample offsets. Returns paired stereo float WAV windows from the completed offline return (maximum four seconds).",
        "body":"Provide revision, id, plugin, packet_base64 and take_base64. Import also requires approved:true.",
        "scope":"Process the request WAV in a trusted external plug-in host. Studio embeds the approved returned WAV as a muted alternate.",
        "approved_render":"With --approved-plugin, GET /approved-plugin-audition reports the configured effect label and format. POST [PROJECT_PREFIX]/reserve-plugin-audition requires revision and execute:true and returns an expiring job. POST [PROJECT_PREFIX]/render-plugin-audition takes revision, job, packet_base64, optional from and to. POST [PROJECT_PREFIX]/cancel-plugin-audition takes revision and job."
    });
    help["canvas_penpot_routes"] = json!({
        "inspect_input":"POST /inspect-penpot",
        "open":"POST /import-penpot[?allow_loss=true]",
        "inspect_place":"POST [PROJECT_PREFIX]/inspect-penpot-place?revision=N[&library_only=true]",
        "place":"POST [PROJECT_PREFIX]/place-penpot?revision=N[&library_only=true][&allow_loss=true]",
        "inspect_refresh":"POST [PROJECT_PREFIX]/inspect-penpot-refresh?revision=N",
        "refresh_library":"POST [PROJECT_PREFIX]/refresh-penpot-library?revision=N[&allow_loss=true]",
        "inspect_export":"GET [PROJECT_PREFIX]/penpot-info?revision=N",
        "export":"GET [PROJECT_PREFIX]/export.penpot?revision=N[&allow_loss=true]",
        "upload_media": PENPOT_MEDIA
    });
    help["publication_routes"] = json!({
        "duplicate":{
            "preview":"POST [PROJECT_PREFIX]/preview-publication-duplicate",
            "example":{"revision":4,"spec":{"page":"page-2","scope":"spread"}},
            "apply":"POST [PROJECT_PREFIX]/apply using the reviewed revision",
            "change":{"op":"publication_duplicate","edit":{"page":"page-2","scope":"spread"}}
        },
        "overlay":"GET [PROJECT_PREFIX]/publication-overlay.svg?revision=N&board=ID",
        "proof":"GET [PROJECT_PREFIX]/publication-proof.pdf?revision=N[&layout=pages|spreads&scale=1|2|3&allow_overset=true]",
        "booklet":"GET [PROJECT_PREFIX]/publication-booklet[.pdf]?revision=N[&type=saddle-stitch|two-up-consecutive&space_between=PT&scale=N&allow_overset=true]",
        "numbering":"GET [PROJECT_PREFIX]/publication-numbering?revision=N[&edit=JSON]",
        "package":{
            "preview":"POST [PROJECT_PREFIX]/preview-publication-package",
            "export":"POST [PROJECT_PREFIX]/export-publication-package",
            "preview_example":{"revision":4,"options":{"proof":true,"acknowledge_fonts":false}},
            "export_example":{"revision":4,"options":{"proof":true,"acknowledge_fonts":false},"plan":"reviewed plan"}
        },
        "edition_report":"GET [PROJECT_PREFIX]/publication-edition?revision=N&format=epub|fixed-epub|pptx[&title=TEXT&author=TEXT&language=TAG&pages=1-3]",
        "edition":"GET [PROJECT_PREFIX]/publication-edition.epub or publication-edition.pptx with the same options and optional allow_loss=true",
        "press_report":"POST [PROJECT_PREFIX]/publication-press?revision=N with the CMYK printer ICC as application/octet-stream",
        "press_pdf":"POST [PROJECT_PREFIX]/publication-press.pdf?revision=N[&title=TEXT&condition=TEXT&bleed_mm=MM&scale=1|2|3&crop_marks=true&bleed_marks=true&allow_overset=true] with the same ICC profile",
        "story":"GET [PROJECT_PREFIX]/publication-story.svg?revision=N&board=ID",
        "preview":"GET [PROJECT_PREFIX]/publication-page.png?revision=N&board=ID",
        "edits":"POST [PROJECT_PREFIX]/apply",
        "state":"GET [PROJECT_PREFIX]/state"
    });
    help["heal_edits"] = json!({
        "route":"POST [PROJECT_PREFIX]/apply",
        "behavior":crate::photo::HEAL_BEHAVIOR,
        "example":crate::photo::sampled_stamp_example("heal"),
        "cli_describe":"liris photo describe heal"
    });
    help["draw_scene_camera"] = json!({
        "read":"GET [PROJECT_PREFIX]/motion?revision=N&frame=N",
        "png":"GET [PROJECT_PREFIX]/motion.png?revision=N&frame=N",
        "apply":"POST [PROJECT_PREFIX]/apply",
        "cli_describe":"liris draw describe set-scene-camera"
    });
    help["docs_read_aloud"] = json!({
        "endpoint":"GET [PROJECT_PREFIX]/read-aloud-script?revision=N",
        "options":["from","through","rate","include_citations"],
        "cli_describe":"liris docs describe read-aloud-script"
    });
    help["publication_native_cache_batch"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-native-cached-batch?revision=N&slots=ID,ID[&proof_page=PAGE]",
        "apply":"POST [PROJECT_PREFIX]/place-native-cached-batch?revision=N&slots=ID,ID&plan=TOKEN",
        "body":"application/octet-stream with exact original native source",
        "cli_describe":"liris canvas describe preview-native-cached-batch"
    });
    help["local_library"] = library_cli::help();
    help["audio_recording"] = audio_recording::help();
    help["scene_detection"] = json!({"preview":"POST [PROJECT_PREFIX]/preview-scene-detection","apply":"POST [PROJECT_PREFIX]/apply-scene-detection","payload":{"preview":"{revision,options}","apply":"{revision,edit}"},"cli_describe":"liris video describe preview-scene-detection"});
    help["point_track"] = json!({
        "frame":"GET [PROJECT_PREFIX]/point-track.png?revision=N&source=ID&board=ID&frame=N",
        "preview":"POST [PROJECT_PREFIX]/preview-point-track",
        "apply":"POST [PROJECT_PREFIX]/apply-point-track",
        "payload":"{revision,request:{options,application?,replace?}}"
    });
    help["audio_keys"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-audio-keys",
        "accept":"POST [PROJECT_PREFIX]/bake-audio-keys",
        "payload":"{revision,options:{from,until,target,property,channel,silence,full},replace?}",
        "cli_describe":"liris video describe preview-audio-keys",
    });
    help["level_controls"] = json!({
        "saved_data":"GET [PROJECT_PREFIX]/state (level_controls and expressions.layer_id.level_links)",
        "preview":"POST [PROJECT_PREFIX]/preview-level-control with {revision,capture}",
        "edit":"POST [PROJECT_PREFIX]/edit-level-controls with {revision,edit}",
        "cli_describe":"liris video describe edit-level-controls",
    });
    help["audio_window_links"] = json!({
        "preview":"POST [PROJECT_PREFIX]/preview-link-windows",
        "apply":"POST [PROJECT_PREFIX]/link-windows",
        "body":"{revision,picture,audio}",
        "cli_describe":"liris video describe link-windows"
    });
    help["audio_mixer"] = crate::audio::mixer::help();
    help["otio_import"] = json!({
        "route":"POST /import-otio",
        "filename_header":"X-Liris-Filename",
        "scope":crate::video::movie_import::otio_import_help()
    });
    help["quicktime_import"] = json!({
        "route":"POST /import-mov",
        "media_type":crate::video::movie_import::MEDIA_TYPE,
        "filename_header":"X-Liris-Filename",
        "options":crate::video::movie_import::help()
    });
    help
}

pub(super) fn run(args: &[String]) -> Result<Option<Value>, String> {
    if let Some(result) = library_cli::dispatch(args) {
        return result.map(Some);
    }
    if args.is_empty() || matches!(args, [flag] if flag == "--help" || flag == "-h") {
        return Ok(Some(help()));
    }
    let (native, args) = if args.first().is_some_and(|argument| argument == "--stdio") {
        (true, &args[1..])
    } else {
        (false, args)
    };
    if native
        && args
            .get(1..)
            .unwrap_or_default()
            .chunks_exact(2)
            .any(|pair| matches!(pair[0].as_str(), "--port" | "--progress-port"))
    {
        return Err("The Studio desktop bridge does not accept network ports".into());
    }
    let options = parse_options(args)?;
    if native && options.approved_plugin.is_some() {
        return Err("Approved offline plug-in audition requires loopback Studio".into());
    }
    if !native && (options.org_socket.is_some() || options.org_service_uid.is_some()) {
        return Err("Organization access requires the Studio desktop bridge (--stdio)".into());
    }
    let (studio, port) = Studio::open(options).map_err(|error| error.message)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(4)
        .build()
        .map_err(|error| error.to_string())?;
    if native {
        desktop::serve(studio, &runtime).map_err(|error| error.to_string())?;
    } else {
        runtime
            .block_on(serve(studio, port))
            .map_err(|error| error.to_string())?;
    }
    Ok(None)
}

fn parse_options(args: &[String]) -> Result<Options, String> {
    let Some((project, flags)) = args.split_first() else {
        return Err("Expected liris studio PROJECT. Run liris studio --help".into());
    };
    if project.starts_with("--") || !flags.len().is_multiple_of(2) {
        return Err("Expected liris studio PROJECT [options]. Run liris studio --help".into());
    }
    let mut options = Options {
        project: project.into(),
        port: 0,
        library: None,
        title: None,
        progress_port: None,
        sync_root: None,
        org_socket: None,
        org_service_uid: None,
        approved_plugin: None,
    };
    let mut port_set = false;
    for pair in flags.chunks_exact(2) {
        let flag = pair[0].as_str();
        let value = &pair[1];
        match flag {
            "--port" if !port_set => {
                options.port = value
                    .parse()
                    .map_err(|_| "Expected a port from 0 to 65,535")?;
                port_set = true;
            }
            "--library" if options.library.is_none() => options.library = Some(value.into()),
            "--sync-root" if options.sync_root.is_none() => options.sync_root = Some(value.into()),
            "--org-socket" if options.org_socket.is_none() => {
                options.org_socket = Some(value.into())
            }
            "--org-service-uid" if options.org_service_uid.is_none() => {
                options.org_service_uid = Some(
                    value
                        .parse()
                        .map_err(|_| "Expected a numeric organization service UID")?,
                );
            }
            "--approved-plugin" if options.approved_plugin.is_none() => {
                options.approved_plugin = Some(value.clone())
            }
            "--title" if options.title.is_none() => options.title = Some(value.clone()),
            "--progress-port" if options.progress_port.is_none() => {
                options.progress_port = Some(
                    value
                        .parse()
                        .map_err(|_| "Expected a progress port from 1 to 65,535")?,
                );
            }
            "--port" | "--library" | "--title" | "--progress-port" | "--sync-root"
            | "--org-socket" | "--org-service-uid" | "--approved-plugin" => {
                return Err(format!("Repeated {flag}"));
            }
            _ => {
                return Err(format!(
                    "Unknown Studio option {flag}. Run liris studio --help"
                ));
            }
        }
    }
    Ok(options)
}

fn library_targets(
    project: &Path,
    library: Option<&Path>,
    title: Option<&str>,
) -> ApiResult<(PathBuf, ProjectInfo, PathBuf)> {
    let project = absolute_target(project)?;
    require_project(&project)?;
    ProjectFile::new(&project)
        .read()
        .map_err(ApiError::unavailable)?;
    let title = match title {
        Some(name) => checked_title(name)?,
        None => project
            .file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(|stem| checked_title(stem).ok())
            .unwrap_or_else(|| "Drawing".into()),
    };
    let library = match library {
        Some(path) => absolute_target(path)?,
        None => {
            let mut path = project.clone().into_os_string();
            path.push(".studio-projects");
            PathBuf::from(path)
        }
    };
    Ok((project, ProjectInfo::new(String::new(), title), library))
}

impl Studio {
    fn open(options: Options) -> ApiResult<(Self, u16)> {
        let approved_plugin = options
            .approved_plugin
            .as_deref()
            .map(|path| {
                if !crate::audio::offline_clap::approved::supported() {
                    return Err(ApiError::invalid(
                        "Approved offline plug-in audition requires x86-64 GNU/Linux",
                    ));
                }
                crate::audio::offline_clap::approved::ApprovedEffect::read(path)
                    .map_err(ApiError::invalid)
            })
            .transpose()?;
        let organizations = match (&options.org_socket, options.org_service_uid) {
            (None, None) => None,
            (Some(path), Some(uid)) => Some(organizations::Connection::open(path, uid)?),
            _ => {
                return Err(ApiError::invalid(
                    "Specify both --org-socket and --org-service-uid",
                ));
            }
        };
        let sync_folder = options
            .sync_root
            .map(liris::SyncFolder::open)
            .transpose()
            .map_err(project_sync::error)?;
        let (project, info, library) = library_targets(
            &options.project,
            options.library.as_deref(),
            options.title.as_deref(),
        )?;
        let demo = options.title.as_deref() == Some("Alpine Lake")
            && project
                .file_name()
                .is_some_and(|name| name == "alpine.json");
        Ok((
            Self {
                info,
                project,
                library: Library::open(library)?,
                executable: std::env::current_exe().map_err(ApiError::unavailable)?,
                demo,
                progress_port: options.progress_port,
                sync_folder,
                organizations,
                authority: String::new(),
                localhost: String::new(),
                uploads: Arc::new(Semaphore::new(2)),
                png_exports: Arc::new(Semaphore::new(1)),
                render_jobs: Arc::new(Semaphore::new(1)),
                asset_reads: Arc::new(Semaphore::new(4)),
                png_asset_cache: Mutex::default(),
                wav_bounces: Arc::new(Semaphore::new(1)),
                approved_plugin,
                plugin_render: plugin_render::Slot::default(),
                docs_exports: Arc::new(Semaphore::new(1)),
                mesh_reads: Arc::new(Semaphore::new(1)),
            },
            options.port,
        ))
    }

    fn map_project(&self, id: Option<&str>) -> ApiResult<(ProjectInfo, PathBuf)> {
        match id {
            Some(id) => self.library.project(id),
            None => {
                require_project(&self.project)?;
                Ok((self.info.clone(), self.project.clone()))
            }
        }
    }

    fn get(
        &self,
        path: &str,
        query: Option<&str>,
        if_none_match: Option<&str>,
        docx_slot: Option<OwnedSemaphorePermit>,
    ) -> ApiResult<Reply> {
        if path == "/commands" {
            return command_search(query);
        }
        if path == "/project-sync" {
            return project_sync::discovery(self, query);
        }
        if path == "/projects" {
            return Ok(json_reply(StatusCode::OK, self.library.list(&self.info)?));
        }
        if path == "/codec-status" && query.is_none() {
            return Ok(json_reply(
                StatusCode::OK,
                liris::CodecTools::availability(),
            ));
        }
        let (id, endpoint) = project_route(path);
        if endpoint == "point-track.png" {
            let (revision, mut fields) =
                revision_query_fields(query, "Point tracking source frame")?;
            let source = fields
                .remove("source")
                .ok_or_else(|| ApiError::invalid("Expected a tracking source layer"))?;
            let board = fields
                .remove("board")
                .ok_or_else(|| ApiError::invalid("Expected an artboard"))?;
            let frame = fields
                .remove("frame")
                .and_then(|frame| frame.parse::<u32>().ok())
                .ok_or_else(|| ApiError::invalid("Expected a zero-based frame number"))?;
            if !fields.is_empty() {
                return Err(ApiError::invalid("Unexpected point tracking frame options"));
            }
            let (_, path) = self.map_project(id)?;
            let _worker = point_track_worker()?;
            let data = ProjectFile::new(path)
                .point_track_frame(revision, &source, &board, frame)
                .map_err(ApiError::edit)?;
            return Ok(response(StatusCode::OK, PNG, data));
        }
        if endpoint == "markers.csv" {
            let revision = required_revision(query, "Marker CSV export")?;
            let (info, path) = self.map_project(id)?;
            let data = ProjectFile::new(path)
                .marker_csv_at(revision)
                .map_err(ApiError::edit)?;
            return attachment(
                "text/csv; charset=utf-8",
                data,
                &export_filename(&info.filename, None, "-markers.csv"),
            );
        }
        if matches!(endpoint, "artwork-views" | "artwork-view.png") {
            let (revision, mut fields) = revision_query_fields(query, "Saved artwork views")?;
            let name = if endpoint == "artwork-view.png" {
                Some(
                    fields
                        .remove("name")
                        .ok_or_else(|| ApiError::invalid("Choose a saved artwork view"))?,
                )
            } else {
                None
            };
            if !fields.is_empty() {
                return Err(ApiError::invalid("Unexpected saved artwork view options"));
            }
            let (_, path) = self.map_project(id)?;
            let snapshot = ProjectFile::new(path).read().map_err(ApiError::edit)?;
            if snapshot.revision != revision {
                return Err(ApiError::edit(ProjectError::Conflict {
                    current_revision: snapshot.revision,
                }));
            }
            if let Some(name) = name {
                let _slot = self.png_exports.try_acquire().map_err(|_| {
                    ApiError::unavailable("Studio is rendering another export. Try again.")
                })?;
                let bytes = snapshot
                    .document
                    .render_artwork_view(&name)
                    .map_err(ApiError::invalid)?;
                return Ok(response(StatusCode::OK, PNG, bytes));
            }
            return Ok(json_reply(
                StatusCode::OK,
                json!({"revision":revision,"views":snapshot.document.inspect_artwork_views()}),
            ));
        }
        if matches!(endpoint, "artboard-navigation" | "artboard-proof.png") {
            let (revision, mut fields) = revision_query_fields(query, "Artboard navigation")?;
            let target = fields
                .remove("target")
                .ok_or_else(|| ApiError::invalid("Choose an artboard target"))?;
            let from = fields.remove("from");
            if !fields.is_empty() {
                return Err(ApiError::invalid("Unexpected artboard navigation options"));
            }
            let (_, path) = self.map_project(id)?;
            let snapshot = ProjectFile::new(path).read().map_err(ApiError::edit)?;
            if snapshot.revision != revision {
                return Err(ApiError::edit(ProjectError::Conflict {
                    current_revision: snapshot.revision,
                }));
            }
            if endpoint == "artboard-proof.png" {
                let _slot = self.png_exports.try_acquire().map_err(|_| {
                    ApiError::unavailable("Studio is rendering another export. Try again.")
                })?;
                let bytes = snapshot
                    .render_artboard_proof(&target, from.as_deref())
                    .map_err(ApiError::invalid)?;
                return Ok(response(StatusCode::OK, PNG, bytes));
            }
            let destination = snapshot
                .navigate_artboard(&target, from.as_deref())
                .map_err(ApiError::invalid)?;
            return Ok(json_reply(StatusCode::OK, json!(destination)));
        }
        if endpoint == "view-bounds" {
            let (revision, mut fields) = revision_query_fields(query, "Viewport bounds")?;
            let board = fields.remove("board");
            let target = fields
                .remove("target")
                .ok_or_else(|| ApiError::invalid("Choose a viewport fit target"))?;
            if !fields.is_empty() {
                return Err(ApiError::invalid("Unexpected viewport bounds options"));
            }
            let (_, path) = self.map_project(id)?;
            let snapshot = ProjectFile::new(path).read().map_err(ApiError::edit)?;
            if snapshot.revision != revision {
                return Err(ApiError::edit(ProjectError::Conflict {
                    current_revision: snapshot.revision,
                }));
            }
            let bounds = snapshot
                .document
                .view_bounds(board.as_deref(), &target)
                .map_err(ApiError::invalid)?;
            let mut data = json!(bounds);
            data["revision"] = json!(revision);
            return Ok(json_reply(StatusCode::OK, data));
        }
        if endpoint == "photo-sampler-points" {
            let (revision, mut fields) = revision_query_fields(query, "Photo sampler points")?;
            let size = fields
                .remove("size")
                .map(|value| value.parse::<u32>())
                .transpose()
                .map_err(|_| ApiError::invalid("Invalid sampler window size"))?
                .unwrap_or(1);
            if !fields.is_empty() {
                return Err(ApiError::invalid("Unexpected sampler point options"));
            }
            let (_, path) = self.map_project(id)?;
            let snapshot = ProjectFile::new(path).read().map_err(ApiError::edit)?;
            if snapshot.revision != revision {
                return Err(ApiError::edit(ProjectError::Conflict {
                    current_revision: snapshot.revision,
                }));
            }
            let _slot = self.png_exports.try_acquire().map_err(|_| {
                ApiError::unavailable("Studio is rendering another export. Try again.")
            })?;
            let result =
                crate::photo::sampler_points::read(&snapshot, size).map_err(ApiError::invalid)?;
            return Ok(json_reply(StatusCode::OK, result));
        }
        if endpoint == "photo-dimensions" {
            let (revision, fields) = revision_query_fields(query, "Photo dimensions")?;
            if !fields.is_empty() {
                return Err(ApiError::invalid("Photo dimensions take only a revision"));
            }
            let (_, path) = self.map_project(id)?;
            let snapshot = ProjectFile::new(path).read().map_err(ApiError::edit)?;
            if snapshot.revision != revision {
                return Err(ApiError::edit(ProjectError::Conflict {
                    current_revision: snapshot.revision,
                }));
            }
            return Ok(json_reply(
                StatusCode::OK,
                crate::photo::dimensions::view(&snapshot),
            ));
        }
        if endpoint == "asset-links" {
            return asset_links::list(self, id, query);
        }
        if let Some(request) = preferences::Request::new(id, endpoint, query) {
            return request?.read(self);
        }
        if matches!(endpoint, "gradient-presets" | "gradient-presets.json") {
            return gradient_presets::get(self, id, query, endpoint.ends_with(".json"));
        }
        if endpoint == "extensions" {
            return extensions::list(self, query);
        }
        if endpoint == "audio-transients" {
            return transients::review(self, id, query);
        }
        if endpoint == "preview-waveform-sync" {
            let (revision, mut fields) =
                revision_query_fields(query, "Waveform synchronization preview")?;
            let target = fields
                .remove("target")
                .ok_or_else(|| ApiError::invalid("Provide a target Audio clip ID"))?;
            let reference = fields
                .remove("reference")
                .ok_or_else(|| ApiError::invalid("Provide a reference Audio clip ID"))?;
            let anchor = fields
                .remove("anchor")
                .map(|value| value.parse::<u32>())
                .transpose()
                .map_err(|_| ApiError::invalid("Anchor requires a nonnegative sample offset"))?
                .unwrap_or(0);
            let mut sample = |key: &str| {
                fields
                    .remove(key)
                    .and_then(|value| value.parse::<u32>().ok())
                    .ok_or_else(|| {
                        ApiError::invalid(format!(
                            "Waveform synchronization requires an integer {key} sample value"
                        ))
                    })
            };
            let options = liris::waveform_sync::SyncRequest {
                target,
                reference,
                from: sample("from")?,
                to: sample("to")?,
                length: sample("length")?,
                anchor,
            };
            if !fields.is_empty() {
                return Err(ApiError::invalid(
                    "Unexpected waveform synchronization options",
                ));
            }
            let (_, path) = self.map_project(id)?;
            let _slot = self.wav_bounces.try_acquire().map_err(|_| {
                ApiError::unavailable("Studio is processing another audio request. Try again.")
            })?;
            let snapshot = ProjectFile::new(path).read().map_err(ApiError::edit)?;
            if snapshot.revision != revision {
                return Err(ApiError::edit(ProjectError::Conflict {
                    current_revision: snapshot.revision,
                }));
            }
            let report = snapshot
                .document
                .preview_waveform_sync(&options)
                .map_err(ApiError::invalid)?;
            return Ok(json_reply(
                StatusCode::OK,
                json!({"revision":revision,"match":report}),
            ));
        }
        if endpoint == "preview-consolidate-clips" {
            let (revision, mut fields) = revision_query_fields(query, "Consolidation preview")?;
            let track = fields
                .remove("track")
                .ok_or_else(|| ApiError::invalid("Provide an Audio track ID"))?;
            let new_id = fields
                .remove("id")
                .ok_or_else(|| ApiError::invalid("Provide a new clip ID"))?;
            let mut sample = |key: &str| {
                fields
                    .remove(key)
                    .and_then(|value| value.parse::<u32>().ok())
                    .ok_or_else(|| {
                        ApiError::invalid(format!(
                            "Consolidation preview requires an integer {key} sample"
                        ))
                    })
            };
            let start = sample("start")?;
            let end = sample("end")?;
            let allow_float32_rounding = fields
                .remove("allow_float32_rounding")
                .map(|value| value.parse::<bool>())
                .transpose()
                .map_err(|_| ApiError::invalid("Float32 rounding must be true or false"))?
                .unwrap_or(false);
            if !fields.is_empty() {
                return Err(ApiError::invalid(
                    "Unexpected consolidation preview options",
                ));
            }
            let (_, path) = self.map_project(id)?;
            let _slot = self.wav_bounces.try_acquire().map_err(|_| {
                ApiError::unavailable("Studio is processing another audio request. Try again.")
            })?;
            let snapshot = ProjectFile::new(path).read().map_err(ApiError::edit)?;
            if snapshot.revision != revision {
                return Err(ApiError::edit(ProjectError::Conflict {
                    current_revision: snapshot.revision,
                }));
            }
            let options = liris::consolidate::ConsolidateClips::new(
                track,
                new_id,
                start,
                end,
                allow_float32_rounding,
            );
            let plan = snapshot
                .document
                .preview_consolidate_clips(&options)
                .map_err(ApiError::invalid)?;
            return Ok(json_reply(
                StatusCode::OK,
                json!({"revision":revision,"plan":plan}),
            ));
        }
        if endpoint == "strip-silence-tracks" {
            return strip_silence::tracks(self, id, query);
        }
        if matches!(endpoint, "plugin-bounce-tracks" | "plugin-bounce.zip") {
            return plugin_bounce::get(self, id, endpoint, query);
        }
        if endpoint == "project-handoff" {
            return project_handoff::read(self, id, query);
        }
        if revisions::matches(endpoint) {
            return revisions::get(self, id, endpoint, query);
        }
        if matches!(endpoint, "photo-print-layout" | "photo-print-template") {
            return photo_print::read(self, id, endpoint, query);
        }
        if photo_depth::matches(endpoint) {
            let (info, path) = self.map_project(id)?;
            return photo_depth::get(self, endpoint, query, &info, path);
        }
        if !matches!(
            endpoint,
            "" | "state"
                | "setup"
                | "mixer"
                | "mix-strip-preset"
                | "monitor-filter-plan"
                | "video-lanes"
                | "video-guides"
                | "video-source-frame"
                | "video-source-frame.png"
                | "video-source-uses"
                | "video-duplicate-frames"
                | "video-frame-hold"
                | "video-clip-picture-replacement"
                | "through-edits"
                | "video-gaps"
                | "video-label-presets"
                | "video-clip-labels"
                | "video-seek"
                | "symbols"
                | "draw-find-similar"
                | "draw-selection-sets"
                | "draw-detach-symbol"
                | "draw-scenes"
                | "project-font-labels"
                | "draw-scene-stretch"
                | "draw-scene-frame-time"
                | "compositions"
                | "composition"
                | "symbol"
                | "symbols.svg"
                | "captions"
                | "caption-overlay"
                | "export.srt"
                | "export.vtt"
                | "export.svg"
                | "sketch.svg"
                | "stencil"
                | "stencil.svg"
                | "stencil-production"
                | "stencil-registration"
                | "stencil-registration.svg"
                | "stencil-sheet-map"
                | "stencil-sheet-map.svg"
                | "stencil-sheet.svg"
                | "stencil-sheet.dxf"
                | "stencil-dry-run"
                | "sketch.dxf"
                | "sketch-dxf.json"
                | "sketch.dwg"
                | "sketch-dwg.json"
                | "sketch-plot.json"
                | "sketch-plot.svg"
                | "sketch-plot.pdf"
                | "sketch-plot.png"
                | "export.txt"
                | "export.md"
                | "export.docx"
                | "export-index.docx"
                | "export.odt"
                | "export.rtf"
                | "slide-masters"
                | "slide-arrangement"
                | "slide-media"
                | "slide-links"
                | "slide-comments"
                | "slide-playback"
                | "slide-layer.png"
                | "slide-clip"
                | "slide-clip-poster"
                | "report"
                | "report-structure"
                | "read-aloud-script"
                | "publication-numbering"
                | "report-page.svg"
                | "report.pdf"
                | "pdf-pages"
                | "pdf-ocr"
                | "pdf-ocr-status"
                | "pdf-security-status"
                | "pdf-form"
                | "pdf-search"
                | "pdf-page.svg"
                | "pdf-export.pdf"
                | "pdf-extraction"
                | "pdf-extracted.pdf"
                | "pdf-redaction-review"
                | "pdf-redacted.pdf"
                | "export.xlsx"
                | "export.xlsm"
        ) {
            return Err(ApiError::not_found("Unknown route"));
        }
        let (info, path) = self.map_project(id)?;
        match endpoint {
            "" => Ok(response(StatusCode::OK, HTML, INDEX)),
            "setup" => {
                let is_demo = id.is_none() && self.demo;
                let mut out = json!({
                    "cli":self.executable.to_string_lossy(), "project":path.to_string_lossy(),
                    "id":info.id,"name":info.name,"filename":info.filename,"url":info.url,
                    "demo":is_demo, "wav_bounce":wav_bounce_capabilities(),
                    "shortcut_defaults":liris::preferences::shortcuts::bindings(&Default::default()),
                    "project_sync":self.sync_folder.is_some(),
                    "organizations":self.organizations.is_some(),
                    "aiff_bounce":crate::audio::aiff_help(),
                    "flac_bounce":crate::audio::flac_help(),
                    "bwf_bounce":crate::audio::bwf_help()
                });
                if let Some(port) = self.progress_port {
                    out["progress_url"] = json!(format!("http://localhost:{port}/"));
                }
                Ok(json_reply(StatusCode::OK, out))
            }
            "state" => self.state(&path, if_none_match),
            "pdf-security-status" if query.is_none() => {
                Ok(json_reply(StatusCode::OK, liris::pdf_security_status()))
            }
            "pdf-security-status" => Err(ApiError::invalid(
                "PDF security discovery takes no query options",
            )),
            "pdf-ocr-status" => {
                if query.is_some() {
                    return Err(ApiError::invalid(
                        "PDF OCR discovery takes no query options",
                    ));
                }
                let _slot = self.png_exports.try_acquire().map_err(|_| {
                    ApiError::unavailable("Studio is preparing other artwork. Try again.")
                })?;
                Ok(json_reply(StatusCode::OK, liris::pdf_ocr_status()))
            }
            "pdf-redaction-review" | "pdf-redacted.pdf" => {
                let (revision, mut fields) = revision_query_fields(query, "PDF redaction")?;
                let dpi = fields
                    .remove("dpi")
                    .map(|value| value.parse::<u32>())
                    .transpose()
                    .map_err(|_| ApiError::invalid("Redaction DPI must be an integer"))?
                    .unwrap_or(liris::PDF_REDACTION_DEFAULT_DPI);
                if !fields.is_empty() {
                    return Err(ApiError::invalid("Unexpected PDF redaction options"));
                }
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                if endpoint == "pdf-redaction-review" {
                    let mut data = snapshot
                        .document
                        .review_pdf_redaction(dpi)
                        .map_err(render_error)?;
                    data["revision"] = json!(revision);
                    return Ok(json_reply(StatusCode::OK, data));
                }
                let data = snapshot
                    .document
                    .export_redacted_pdf(dpi)
                    .map_err(render_error)?;
                attachment(
                    "application/pdf",
                    data,
                    &export_filename(&info.filename, None, "-redacted.pdf"),
                )
            }
            "slide-arrangement" => {
                let (revision, mut fields) = revision_query_fields(query, "Slide arrangement")?;
                let slide = fields
                    .remove("slide")
                    .ok_or_else(|| ApiError::invalid("Expected slide ID"))?;
                let ids = fields
                    .remove("objects")
                    .filter(|value| value.len() <= 4096)
                    .ok_or_else(|| ApiError::invalid("Expected an object ID list"))?;
                let target = fields
                    .remove("to")
                    .ok_or_else(|| ApiError::invalid("Expected a target"))?;
                let operation = match (fields.remove("align"), fields.remove("distribute")) {
                    (Some(edge), None) => json!({"kind":"align","edge":edge}),
                    (None, Some(axis)) => json!({"kind":"distribute","axis":axis}),
                    _ => return Err(ApiError::invalid("Specify alignment or distribution")),
                };
                if !fields.is_empty() {
                    return Err(ApiError::invalid("Unexpected slide arrangement fields"));
                }
                let operation = serde_json::from_value(operation)
                    .map_err(|_| ApiError::invalid("Unknown alignment or distribution option"))?;
                let target = serde_json::from_value(json!(target))
                    .map_err(|_| ApiError::invalid("Expected slide or selection target"))?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let ids: Vec<_> = ids.split(',').map(str::to_owned).collect();
                let plan = snapshot
                    .document
                    .preview_slide_arrangement(&slide, &ids, operation, target)
                    .map_err(render_error)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":revision,"plan":plan}),
                ))
            }
            "slide-media" | "slide-links" | "slide-playback" | "slide-layer.png" | "slide-clip"
            | "slide-clip-poster" => {
                let (revision, mut fields) = revision_query_fields(query, "Slide media")?;
                let slide = fields
                    .remove("slide")
                    .ok_or_else(|| ApiError::invalid("Expected slide ID"))?;
                let object = if endpoint == "slide-layer.png" {
                    fields.remove("object")
                } else {
                    None
                };
                let clip = if matches!(endpoint, "slide-clip" | "slide-clip-poster") {
                    fields.remove("clip")
                } else {
                    None
                };
                if !fields.is_empty() {
                    return Err(ApiError::invalid("Unexpected slide media query options"));
                }
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                if matches!(endpoint, "slide-clip" | "slide-clip-poster") {
                    let clip = clip.ok_or_else(|| ApiError::invalid("Expected clip ID"))?;
                    let (media, bytes) = if endpoint == "slide-clip-poster" {
                        snapshot.document.slide_clip_poster(&slide, &clip)
                    } else {
                        snapshot.document.slide_clip(&slide, &clip)
                    }
                    .map_err(render_error)?;
                    return Ok(response(StatusCode::OK, media, bytes));
                }
                if endpoint == "slide-layer.png" {
                    let bytes = snapshot
                        .document
                        .render_slide_playback_layer(&slide, object.as_deref())
                        .map_err(render_error)?;
                    return Ok(response(StatusCode::OK, PNG, bytes));
                }
                let mut data = if endpoint == "slide-playback" {
                    snapshot.document.read_slide_playback(&slide)
                } else if endpoint == "slide-links" {
                    snapshot.document.slide_web_links(&slide)
                } else {
                    snapshot.document.read_slide_media(&slide)
                }
                .map_err(render_error)?;
                data["revision"] = json!(revision);
                Ok(json_reply(StatusCode::OK, data))
            }
            "slide-comments" => {
                let (revision, mut fields) = revision_query_fields(query, "Slide comments")?;
                let slide = fields.remove("slide");
                if !fields.is_empty() {
                    return Err(ApiError::invalid("Unexpected slide comments query options"));
                }
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let mut read = snapshot
                    .document
                    .read_slide_comments(slide.as_deref(), None)
                    .map_err(render_error)?;
                read["revision"] = json!(revision);
                Ok(json_reply(StatusCode::OK, read))
            }
            "slide-masters" => {
                let (revision, mut fields) = revision_query_fields(query, "Slide masters")?;
                let slide = fields.remove("slide");
                if !fields.is_empty() {
                    return Err(ApiError::invalid("Unexpected slide master query options"));
                }
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let mut data = snapshot
                    .document
                    .read_slide_masters(slide.as_deref())
                    .map_err(render_error)?;
                data["revision"] = json!(revision);
                Ok(json_reply(StatusCode::OK, data))
            }
            "read-aloud-script" => {
                let (revision, mut fields) = revision_query_fields(query, "Reading script")?;
                let from = fields.remove("from");
                let through = fields.remove("through");
                let rate = fields
                    .remove("rate")
                    .as_deref()
                    .unwrap_or("1")
                    .parse()
                    .map_err(|_| ApiError::invalid("Invalid reading speed"))?;
                let include = match fields.remove("include_citations").as_deref() {
                    Some("true") => true,
                    None | Some("false") => false,
                    _ => return Err(ApiError::invalid("include_citations must be true or false")),
                };
                if !fields.is_empty() {
                    return Err(ApiError::invalid("Unexpected reading script query option"));
                }
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let script = snapshot
                    .document
                    .reading_script(from.as_deref(), through.as_deref(), rate, include)
                    .map_err(render_error)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":revision,"script":script}),
                ))
            }
            "report-structure" => {
                let (revision, mut fields) = revision_query_fields(query, "Report structure")?;
                let heading = fields.remove("heading");
                let action = fields.remove("action");
                if !fields.is_empty() || heading.is_some() != action.is_some() {
                    return Err(ApiError::invalid(
                        "Preview requires a heading and an action",
                    ));
                }
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let document = &snapshot.document;
                let data = if let (Some(heading), Some(action)) = (heading, action) {
                    let action = serde_json::from_value(json!(action))
                        .map_err(|_| ApiError::invalid("Unknown report structure action"))?;
                    let plan = document
                        .preview_report_structure(&heading, action)
                        .map_err(render_error)?;
                    json!({"revision":revision,"plan":plan})
                } else {
                    let blocks = document.read_report_structure().map_err(render_error)?;
                    json!({"revision":revision,"blocks":blocks})
                };
                Ok(json_reply(StatusCode::OK, data))
            }
            "publication-numbering" => {
                let (revision, mut fields) = revision_query_fields(query, "Publication numbering")?;
                let edit = fields.remove("edit");
                if !fields.is_empty() || edit.as_ref().is_some_and(|source| source.len() > 4096) {
                    return Err(ApiError::invalid("Unexpected publication numbering fields"));
                }
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let document = &snapshot.document;
                let numbering = if let Some(edit) = edit {
                    let edit = serde_json::from_str(&edit).map_err(|error| {
                        ApiError::invalid(format!("Invalid section edit: {error}"))
                    })?;
                    document.preview_publication_numbering(edit)
                } else {
                    document.read_publication_numbering()
                }
                .map_err(render_error)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":revision,"numbering":numbering}),
                ))
            }
            "report" | "report-page.svg" | "report.pdf" => {
                let (revision, mut fields) = revision_query_fields(query, "Report request")?;
                let page = fields
                    .remove("page")
                    .map(|value| value.parse::<usize>())
                    .transpose()
                    .map_err(|_| ApiError::invalid("Expected a one-based report page"))?;
                if !fields.is_empty() || (endpoint == "report.pdf" && page.is_some()) {
                    return Err(ApiError::invalid("Unexpected report query fields"));
                }
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let document = &snapshot.document;
                match endpoint {
                    "report" => {
                        let report = document.read_report(page).map_err(render_error)?;
                        let mut data = serde_json::to_value(report).expect("validated report data");
                        data["revision"] = json!(revision);
                        Ok(json_reply(StatusCode::OK, data))
                    }
                    "report-page.svg" => {
                        let page = page
                            .ok_or_else(|| ApiError::invalid("Expected a one-based report page"))?;
                        let svg = document.render_report_page(page).map_err(render_error)?;
                        Ok(response(StatusCode::OK, SVG, svg))
                    }
                    _ => {
                        let bytes = document.export_report_pdf().map_err(render_error)?;
                        attachment(
                            "application/pdf",
                            bytes,
                            &export_filename(&info.filename, None, "-report.pdf"),
                        )
                    }
                }
            }
            "pdf-extraction" | "pdf-extracted.pdf" => {
                let (revision, mut fields) = revision_query_fields(query, "PDF page extraction")?;
                let pages = fields
                    .remove("pages")
                    .ok_or_else(|| ApiError::invalid("Choose ordered stable PDF page IDs"))?;
                if !fields.is_empty() || pages.len() > 4096 {
                    return Err(ApiError::invalid(
                        "Unexpected PDF extraction options or page list limit exceeded",
                    ));
                }
                let ids: Vec<_> = pages.split(',').map(str::to_owned).collect();
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let _slot = self.png_exports.try_acquire().map_err(|_| {
                    ApiError::unavailable("Studio is preparing another export. Try again.")
                })?;
                if endpoint == "pdf-extraction" {
                    let mut report = snapshot
                        .document
                        .review_pdf_extraction(&ids)
                        .map_err(render_error)?;
                    report["revision"] = json!(revision);
                    return Ok(json_reply(StatusCode::OK, report));
                }
                let bytes = snapshot
                    .document
                    .extract_pdf_pages(&ids)
                    .map_err(render_error)?;
                attachment(
                    "application/pdf",
                    bytes,
                    &export_filename(&info.filename, None, "-selected-pages.pdf"),
                )
            }
            "pdf-pages" | "pdf-form" | "pdf-search" | "pdf-ocr" | "pdf-page.svg"
            | "pdf-export.pdf" => {
                let (revision, mut fields) = revision_query_fields(query, "PDF request")?;
                let page = fields.remove("page");
                let phrase = fields.remove("query");
                let allow_unredacted = if endpoint == "pdf-export.pdf" {
                    fields
                        .remove("allow_unredacted")
                        .map(|value| value.parse::<bool>())
                        .transpose()
                        .map_err(|_| ApiError::invalid("Expected allow_unredacted=true or false"))?
                        .unwrap_or(false)
                } else {
                    false
                };
                if !fields.is_empty()
                    || (endpoint != "pdf-search" && phrase.is_some())
                    || (endpoint == "pdf-search" && phrase.is_none())
                    || (endpoint == "pdf-export.pdf" && page.is_some())
                    || (matches!(endpoint, "pdf-page.svg" | "pdf-ocr") && page.is_none())
                {
                    return Err(ApiError::invalid("Unexpected PDF query fields"));
                }
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let document = &snapshot.document;
                match endpoint {
                    "pdf-pages" | "pdf-form" | "pdf-search" | "pdf-ocr" => {
                        let mut data = if let Some(phrase) = phrase {
                            document.search_pdf(&phrase, page.as_deref())
                        } else if endpoint == "pdf-ocr" {
                            document.read_pdf_ocr(page.as_deref().expect("checked OCR page"))
                        } else if endpoint == "pdf-form" {
                            document.read_pdf_form(page.as_deref())
                        } else {
                            document.read_pdf(page.as_deref())
                        }
                        .map_err(render_error)?;
                        data["revision"] = json!(revision);
                        Ok(json_reply(StatusCode::OK, data))
                    }
                    "pdf-page.svg" => {
                        let svg = document
                            .preview_pdf(page.as_deref().expect("checked PDF page"))
                            .map_err(render_error)?;
                        Ok(response(StatusCode::OK, SVG, svg))
                    }
                    _ => {
                        let bytes = document
                            .export_editable_pdf(allow_unredacted)
                            .map_err(render_error)?;
                        attachment(
                            "application/pdf",
                            bytes,
                            &export_filename(
                                &info.filename,
                                allow_unredacted.then_some("unredacted"),
                                ".pdf",
                            ),
                        )
                    }
                }
            }
            "stencil-sheet-map" | "stencil-sheet-map.svg" => {
                let (revision, mut fields) = revision_query_fields(query, "Stencil sheet map")?;
                let columns = fields
                    .remove("columns")
                    .map(|value| value.parse::<usize>())
                    .transpose()
                    .map_err(|_| ApiError::invalid("Choose the wrapping column count"))?
                    .unwrap_or(liris::STENCIL_MAP_DEFAULT_COLUMNS);
                if !fields.is_empty() {
                    return Err(ApiError::invalid("Unexpected sheet map option"));
                }
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                if endpoint == "stencil-sheet-map" {
                    let mut report = snapshot
                        .document
                        .read_stencil_sheet_map(columns)
                        .map_err(render_error)?;
                    report["revision"] = json!(revision);
                    return Ok(json_reply(StatusCode::OK, report));
                }
                let slot = Arc::clone(&self.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let svg = snapshot
                    .document
                    .export_stencil_sheet_map(columns)
                    .map_err(render_error)?;
                let body = Bytes::from_owner(SlottedBody {
                    bytes: svg.into_bytes(),
                    _slot: slot,
                });
                attachment(
                    SVG,
                    body,
                    &export_filename(&info.filename, None, "-sheet-map.svg"),
                )
            }
            "stencil-production" | "stencil-sheet.svg" | "stencil-sheet.dxf"
            | "stencil-dry-run" => {
                let (revision, mut fields) = revision_query_fields(query, "Stencil production")?;
                let sheet = fields
                    .remove("sheet")
                    .map(|value| value.parse::<usize>())
                    .transpose()
                    .map_err(|_| ApiError::invalid("Sheet must be a positive integer"))?;
                if sheet == Some(0)
                    || !fields.is_empty()
                    || (sheet.is_none() && endpoint != "stencil-production")
                {
                    return Err(ApiError::invalid(
                        "Expected a positive sheet number for stencil output",
                    ));
                }
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                if endpoint == "stencil-production" || endpoint == "stencil-dry-run" {
                    let mut data = if endpoint == "stencil-production" {
                        snapshot.document.read_stencil_production(sheet)
                    } else {
                        snapshot
                            .document
                            .dry_run_stencil(sheet.expect("checked output sheet"))
                    }
                    .map_err(render_error)?;
                    data["revision"] = json!(revision);
                    return Ok(json_reply(StatusCode::OK, data));
                }
                let sheet = sheet.expect("checked output sheet");
                let dxf = endpoint == "stencil-sheet.dxf";
                let suffix = if dxf { "dxf" } else { "svg" };
                let media = if dxf { "application/dxf" } else { SVG };
                let data = snapshot
                    .document
                    .export_stencil_sheet(sheet, dxf)
                    .map_err(render_error)?;
                attachment(
                    media,
                    data,
                    &export_filename(&info.filename, None, &format!("-sheet-{sheet}.{suffix}")),
                )
            }
            "stencil" | "stencil.svg" | "stencil-registration" | "stencil-registration.svg" => {
                let revision = required_revision(query, "Stencil")?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                if endpoint == "stencil-registration" {
                    let mut proof = snapshot
                        .document
                        .inspect_stencil_registration()
                        .map_err(render_error)?;
                    proof["revision"] = json!(revision);
                    return Ok(json_reply(StatusCode::OK, proof));
                }
                if endpoint == "stencil-registration.svg" {
                    return attachment(
                        SVG,
                        snapshot
                            .document
                            .export_stencil_registration()
                            .map_err(render_error)?,
                        &export_filename(&info.filename, None, "-manual-registration.svg"),
                    );
                }
                if endpoint == "stencil" {
                    let mut stencil = snapshot.document.read_stencil().map_err(render_error)?;
                    stencil["revision"] = json!(revision);
                    return Ok(json_reply(StatusCode::OK, stencil));
                }
                attachment(
                    SVG,
                    snapshot.document.stencil_svg().map_err(render_error)?,
                    &export_filename(&info.filename, None, "-stencil.svg"),
                )
            }
            "monitor-filter-plan" => {
                let (revision, mut fields) = revision_query_fields(query, "Monitor filter plan")?;
                let mut number = |key| {
                    fields
                        .remove(key)
                        .and_then(|value| value.parse::<u32>().ok())
                        .ok_or_else(|| ApiError::invalid(format!("Expected monitor filter {key}")))
                };
                let rate = number("sample-rate")?;
                let cutoff = number("cutoff-hz")?;
                if !fields.is_empty() {
                    return Err(ApiError::invalid("Unexpected monitor filter options"));
                }
                let plan =
                    liris::MonitorFilterPlan::low_pass(rate, cutoff).map_err(ApiError::invalid)?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                Ok(json_reply(StatusCode::OK, plan))
            }
            "mixer" | "mix-strip-preset" => {
                let (revision, mut fields) = revision_query_fields(query, "Audio mixer")?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let track = if endpoint == "mix-strip-preset" {
                    Some(
                        fields
                            .remove("track")
                            .ok_or_else(|| ApiError::invalid("Provide a mixer track ID"))?,
                    )
                } else {
                    None
                };
                if !fields.is_empty() {
                    return Err(ApiError::invalid("Unexpected Audio mixer query arguments"));
                }
                if let Some(track) = track {
                    let preset = snapshot
                        .document
                        .export_mix_strip(&track)
                        .map_err(render_error)?;
                    return Ok(json_reply(StatusCode::OK, preset));
                }
                let mut mixer = snapshot.document.read_mixer().map_err(render_error)?;
                mixer["revision"] = json!(revision);
                Ok(json_reply(StatusCode::OK, mixer))
            }
            "draw-scene-frame-time" => {
                let (revision, mut fields) = revision_query_fields(query, "Draw scene frame time")?;
                let id = fields
                    .remove("id")
                    .ok_or_else(|| ApiError::invalid("Provide a Draw scene ID"))?;
                let operation = fields
                    .remove("operation")
                    .ok_or_else(|| ApiError::invalid("Choose insert or remove"))?;
                let mut read_u32 = |name| {
                    fields
                        .remove(name)
                        .map(|value| value.parse::<u32>())
                        .transpose()
                        .map_err(|_| ApiError::invalid("Invalid local frame or count"))
                };
                let frame =
                    read_u32("frame")?.ok_or_else(|| ApiError::invalid("Provide a local frame"))?;
                let count =
                    read_u32("count")?.ok_or_else(|| ApiError::invalid("Provide a frame count"))?;
                let sample = read_u32("sample")?;
                if !fields.is_empty() {
                    return Err(ApiError::invalid(
                        "Unexpected scene frame time query option",
                    ));
                }
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if snapshot.revision != revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let mut result = snapshot
                    .document
                    .preview_draw_scene_frame_time(&id, &operation, frame, count, sample)
                    .map_err(render_error)?;
                result["revision"] = json!(revision);
                Ok(json_reply(StatusCode::OK, result))
            }
            "draw-scene-stretch" => {
                let (revision, mut fields) =
                    revision_query_fields(query, "Draw scene stretch request")?;
                let id = fields
                    .remove("id")
                    .ok_or_else(|| ApiError::invalid("Provide a Draw scene ID"))?;
                let frames = fields
                    .remove("frames")
                    .ok_or_else(|| ApiError::invalid("Provide a proposed frame count"))?
                    .parse::<u32>()
                    .map_err(|_| ApiError::invalid("Invalid proposed frame count"))?;
                let frame = fields
                    .remove("frame")
                    .map(|value| value.parse::<u32>())
                    .transpose()
                    .map_err(|_| ApiError::invalid("Invalid proposed local frame"))?;
                if !fields.is_empty() {
                    return Err(ApiError::invalid(
                        "Unexpected Draw scene stretch query arguments",
                    ));
                }
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                if let Some(frame) = frame {
                    let svg = snapshot
                        .document
                        .preview_draw_scene_stretch_svg(&id, frames, frame)
                        .map_err(render_error)?;
                    return Ok(response(StatusCode::OK, SVG, svg));
                }
                let mut result = snapshot
                    .document
                    .preview_draw_scene_stretch(&id, frames)
                    .map_err(render_error)?;
                result["revision"] = json!(revision);
                Ok(json_reply(StatusCode::OK, result))
            }
            "draw-detach-symbol" => {
                let (revision, mut fields) = revision_query_fields(query, "Draw detach preview")?;
                let id = fields
                    .remove("id")
                    .ok_or_else(|| ApiError::invalid("Choose a graphic symbol instance"))?;
                let png = fields.remove("png");
                if !fields.is_empty() || png.as_deref().is_some_and(|value| value != "true") {
                    return Err(ApiError::invalid("Unexpected Draw detach preview argument"));
                }
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if snapshot.revision != revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                if png.is_some() {
                    let (bytes, _) = snapshot
                        .document
                        .render_detach_symbol_preview(&id)
                        .map_err(render_error)?;
                    return Ok(response(StatusCode::OK, PNG, bytes));
                }
                let mut result = snapshot
                    .document
                    .preview_detach_symbol(&id)
                    .map_err(render_error)?;
                result["revision"] = json!(revision);
                Ok(json_reply(StatusCode::OK, result))
            }
            "draw-selection-sets" => {
                let (revision, mut fields) =
                    revision_query_fields(query, "Draw selection sets request")?;
                let name = fields.remove("name");
                if !fields.is_empty() {
                    return Err(ApiError::invalid("Unexpected Draw selection set argument"));
                }
                let result = ProjectFile::new(path)
                    .draw_selection_sets(name.as_deref(), revision)
                    .map_err(ApiError::edit)?;
                Ok(json_reply(StatusCode::OK, result))
            }
            "draw-find-similar" => {
                let (revision, mut fields) =
                    revision_query_fields(query, "Draw similarity request")?;
                let id = fields
                    .remove("id")
                    .ok_or_else(|| ApiError::invalid("Choose a reference layer ID"))?;
                let by = fields
                    .remove("by")
                    .ok_or_else(|| ApiError::invalid("Choose a similarity criterion"))?;
                if !fields.is_empty() {
                    return Err(ApiError::invalid("Unexpected Draw similarity argument"));
                }
                let result = ProjectFile::new(path)
                    .find_similar_draw_layers(&id, &by, revision)
                    .map_err(ApiError::edit)?;
                Ok(json_reply(StatusCode::OK, result))
            }
            "project-font-labels" => {
                let (revision, mut fields) = revision_query_fields(query, "Project font labels")?;
                let filter = fields.remove("filter");
                if !fields.is_empty() || filter.as_ref().is_some_and(|value| value.len() > 64) {
                    return Err(ApiError::invalid("Choose one saved font filter"));
                }
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if snapshot.revision != revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let mut report = snapshot
                    .document
                    .read_project_font_labels(filter.as_deref())
                    .map_err(render_error)?;
                report["revision"] = json!(revision);
                Ok(json_reply(StatusCode::OK, report))
            }
            "draw-scenes" => {
                let (revision, mut fields) = revision_query_fields(query, "Draw scene request")?;
                let id = fields.remove("id");
                let step = fields.remove("step");
                if !fields.is_empty() || (id.is_none() && step.is_some()) {
                    return Err(ApiError::invalid("Unexpected Draw scene query arguments"));
                }
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let mut result = match id {
                    Some(id) => snapshot.document.draw_scene_position(&id, step.as_deref()),
                    None => snapshot.document.draw_scene_sequence(),
                }
                .map_err(render_error)?;
                result["revision"] = json!(revision);
                Ok(json_reply(StatusCode::OK, result))
            }
            "compositions" | "composition" => {
                let (revision, mut fields) = revision_query_fields(query, "Composition request")?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let mut result = if endpoint == "composition" {
                    let id = fields
                        .remove("id")
                        .ok_or_else(|| ApiError::invalid("Provide a composition ID"))?;
                    snapshot
                        .document
                        .read_composition(&id)
                        .map_err(render_error)?
                } else {
                    snapshot.document.read_compositions()
                };
                if !fields.is_empty() {
                    return Err(ApiError::invalid("Unexpected composition query arguments"));
                }
                result["revision"] = json!(revision);
                Ok(json_reply(StatusCode::OK, result))
            }
            "symbols" | "symbol" | "symbols.svg" => {
                let (revision, mut fields) = revision_query_fields(query, "Symbol request")?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                if endpoint == "symbols.svg" {
                    let symbol = fields.remove("symbol");
                    let board = fields.remove("board");
                    let frame = fields
                        .remove("frame")
                        .map(|value| crate::video::frame_number(&value).map_err(ApiError::invalid))
                        .transpose()?;
                    if !fields.is_empty() || symbol.is_some() && board.is_some() {
                        return Err(ApiError::invalid("Unexpected symbol preview arguments"));
                    }
                    let svg = if let Some(symbol) = symbol {
                        snapshot.document.symbol_svg(&symbol, frame.unwrap_or(0))
                    } else {
                        let document = match frame {
                            Some(frame) => {
                                snapshot.document.at_frame(frame).map_err(render_error)?
                            }
                            None => snapshot.document,
                        };
                        match board {
                            Some(board) => document.svg_for_board(&board),
                            None => document.svg(),
                        }
                    }
                    .map_err(render_error)?;
                    return Ok(response(StatusCode::OK, SVG, svg));
                }
                let mut result = if endpoint == "symbol" {
                    let id = fields
                        .remove("id")
                        .ok_or_else(|| ApiError::invalid("Provide a symbol ID"))?;
                    snapshot.document.read_symbol(&id).map_err(render_error)?
                } else {
                    snapshot.document.read_symbols()
                };
                if !fields.is_empty() {
                    return Err(ApiError::invalid("Unexpected symbol read arguments"));
                }
                result["revision"] = json!(revision);
                Ok(json_reply(StatusCode::OK, result))
            }
            "captions" | "caption-overlay" | "export.srt" | "export.vtt" => {
                let (revision, mut fields) = revision_query_fields(query, "Caption request")?;
                let track = fields.remove("track");
                let board = fields.remove("board");
                let frame = fields.remove("frame");
                if !fields.is_empty()
                    || (endpoint == "captions" && track.is_some())
                    || (endpoint != "caption-overlay" && (board.is_some() || frame.is_some()))
                {
                    return Err(ApiError::invalid("Unexpected caption query options"));
                }
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                if endpoint == "captions" {
                    let mut captions = snapshot.document.read_captions().map_err(render_error)?;
                    captions["revision"] = json!(revision);
                    return Ok(json_reply(StatusCode::OK, captions));
                }
                let track = track
                    .as_deref()
                    .filter(|id| Artboard::is_valid_id(id))
                    .ok_or_else(|| ApiError::invalid("Provide a caption track ID"))?;
                if endpoint == "caption-overlay" {
                    if let Some(board) = board.as_deref() {
                        require_export_board(&snapshot.document, board)?;
                    }
                    let frame =
                        frame.ok_or_else(|| ApiError::invalid("Provide a caption frame"))?;
                    let frame = crate::video::frame_number(&frame).map_err(ApiError::invalid)?;
                    let layers = snapshot
                        .document
                        .caption_overlay(frame, board.as_deref(), track)
                        .map_err(render_error)?;
                    return Ok(json_reply(
                        StatusCode::OK,
                        json!({"revision":revision,"layers":layers}),
                    ));
                }
                let (format, media, extension) = if endpoint == "export.vtt" {
                    (liris::CaptionFormat::Vtt, "text/vtt; charset=utf-8", ".vtt")
                } else {
                    (
                        liris::CaptionFormat::Srt,
                        "application/x-subrip; charset=utf-8",
                        ".srt",
                    )
                };
                let text = snapshot
                    .document
                    .export_captions(track, format)
                    .map_err(render_error)?;
                attachment(
                    media,
                    text,
                    &export_filename(&info.filename, Some(track), extension),
                )
            }
            "video-label-presets" => {
                let (revision, fields) = revision_query_fields(query, "label presets")?;
                if !fields.is_empty() {
                    return Err(ApiError::invalid("Unexpected label presets query options"));
                }
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":revision,"library":snapshot.document.read_label_presets()}),
                ))
            }
            "video-clip-labels" => {
                let (revision, mut fields) = revision_query_fields(query, "Video clip labels")?;
                let label = fields.remove("label");
                let kind = fields.remove("kind");
                if !fields.is_empty() {
                    return Err(ApiError::invalid("Unexpected clip label filter"));
                }
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if snapshot.revision != revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let mut report = snapshot
                    .document
                    .read_clip_labels(label.as_deref(), kind.as_deref())
                    .map_err(render_error)?;
                report["revision"] = json!(revision);
                Ok(json_reply(StatusCode::OK, report))
            }
            "through-edits" => {
                let revision = required_revision(query, "Video through edits")?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if snapshot.revision != revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let mut report = snapshot
                    .document
                    .read_through_edits()
                    .map_err(render_error)?;
                report["revision"] = json!(revision);
                Ok(json_reply(StatusCode::OK, report))
            }
            "video-source-frame"
            | "video-source-frame.png"
            | "video-source-uses"
            | "video-duplicate-frames" => {
                let (revision, mut fields) = revision_query_fields(query, "Video source frames")?;
                let point = if endpoint == "video-duplicate-frames" {
                    None
                } else {
                    let clip = fields
                        .remove("clip")
                        .ok_or_else(|| ApiError::invalid("Expected clip ID"))?;
                    let frame = fields
                        .remove("frame")
                        .and_then(|value| value.parse::<u32>().ok())
                        .ok_or_else(|| ApiError::invalid("Expected a nonnegative frame number"))?;
                    Some((clip, frame))
                };
                if !fields.is_empty() {
                    return Err(ApiError::invalid(
                        "Unexpected video source frame query options",
                    ));
                }
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if snapshot.revision != revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let document = &snapshot.document;
                if let ("video-source-frame.png", Some((id, frame))) = (endpoint, point.as_ref()) {
                    let png = document
                        .source_frame_png(id, *frame)
                        .map_err(render_error)?;
                    return Ok(response(StatusCode::OK, PNG, Bytes::copy_from_slice(png)));
                }
                let mut data = match point {
                    Some((id, frame)) if endpoint == "video-source-uses" => {
                        document.reverse_match_source_frame(&id, frame as usize)
                    }
                    Some((id, frame)) => document.match_source_frame(&id, frame),
                    None => document.duplicate_source_frames(),
                }
                .map_err(render_error)?;
                data["revision"] = json!(revision);
                Ok(json_reply(StatusCode::OK, data))
            }
            "video-clip-picture-replacement" => {
                let (revision, mut fields) =
                    revision_query_fields(query, "Video picture replacement")?;
                let clip = fields
                    .remove("clip")
                    .ok_or_else(|| ApiError::invalid("Expected target clip ID"))?;
                let source = fields
                    .remove("source")
                    .ok_or_else(|| ApiError::invalid("Expected saved donor layer ID"))?;
                let source_frame = fields
                    .remove("source_frame")
                    .map(|raw| raw.parse::<u32>())
                    .transpose()
                    .map_err(|_| ApiError::invalid("Invalid donor source frame"))?;
                let view = fields
                    .remove("view")
                    .map(|name| crate::video::replace_picture::view(&name))
                    .transpose()
                    .map_err(ApiError::invalid)?;
                if !fields.is_empty() {
                    return Err(ApiError::invalid(
                        "Unexpected picture replacement query fields",
                    ));
                }
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let replacement = liris::PictureReplacement {
                    source,
                    source_frame,
                };
                if let Some(view) = view {
                    let png = snapshot
                        .document
                        .render_picture_replacement(&clip, &replacement, view)
                        .map_err(render_error)?;
                    return Ok(response(StatusCode::OK, PNG, Bytes::from(png)));
                }
                let review = snapshot
                    .document
                    .preview_picture_replacement(&clip, &replacement)
                    .map_err(render_error)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":revision,"review":review}),
                ))
            }
            "video-frame-hold" => {
                let (revision, mut fields) = revision_query_fields(query, "Video frame hold")?;
                let id = fields
                    .remove("id")
                    .ok_or_else(|| ApiError::invalid("Expected picture layer ID"))?;
                let hold = fields
                    .remove("hold")
                    .map(|raw| serde_json::from_str::<liris::VideoFrameHold>(&raw))
                    .transpose()
                    .map_err(|error| ApiError::invalid(format!("Invalid frame hold: {error}")))?;
                if !fields.is_empty() {
                    return Err(ApiError::invalid("Unexpected frame hold fields"));
                }
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let document = &snapshot.document;
                let review = match hold {
                    Some(hold) => document.preview_frame_hold(&id, hold),
                    None => document.read_frame_hold(&id),
                }
                .map_err(render_error)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":revision,"review":review}),
                ))
            }
            "video-gaps" => {
                let (revision, mut fields) = revision_query_fields(query, "Video gaps")?;
                let track = fields.remove("track");
                let start = fields
                    .remove("start")
                    .map(|raw| raw.parse::<u32>())
                    .transpose()
                    .map_err(|_| ApiError::invalid("Invalid gap start frame"))?;
                let end = fields
                    .remove("end")
                    .map(|raw| raw.parse::<u32>())
                    .transpose()
                    .map_err(|_| ApiError::invalid("Invalid gap end frame"))?;
                let scope = fields.remove("scope");
                let frame = fields
                    .remove("frame")
                    .map(|raw| raw.parse::<u32>())
                    .transpose()
                    .map_err(|_| ApiError::invalid("Invalid navigation frame"))?;
                if !fields.is_empty() {
                    return Err(ApiError::invalid("Unexpected gap query fields"));
                }
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let document = &snapshot.document;
                let data = match (start, end, scope, frame) {
                    (None, None, None, frame) => {
                        let report = document
                            .find_video_gaps(track.as_deref(), frame.unwrap_or(0))
                            .map_err(render_error)?;
                        json!({"revision":revision,"report":report})
                    }
                    (Some(start), Some(end), scope, None) => {
                        let scope =
                            serde_json::from_value(json!(scope.as_deref().unwrap_or("sync")))
                                .map_err(|_| {
                                    ApiError::invalid("Expected sync or track gap scope")
                                })?;
                        let track = track
                            .ok_or_else(|| ApiError::invalid("Expected a picture track ID"))?;
                        let plan = document
                            .preview_close_video_gap(&liris::CloseVideoGap {
                                track,
                                start,
                                end,
                                scope,
                            })
                            .map_err(render_error)?;
                        json!({"revision":revision,"plan":plan})
                    }
                    _ => {
                        return Err(ApiError::invalid(
                            "Provide both gap endpoints for a close preview",
                        ));
                    }
                };
                Ok(json_reply(StatusCode::OK, data))
            }
            "video-guides" => {
                let (revision, mut fields) =
                    revision_query_fields(query, "Video composition guides")?;
                let board = fields.remove("board");
                if !fields.is_empty() {
                    return Err(ApiError::invalid("Unexpected Video guide query option"));
                }
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if snapshot.revision != revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let view = snapshot
                    .document
                    .read_video_guides(board.as_deref())
                    .map_err(render_error)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":revision,"view":view}),
                ))
            }
            "video-lanes" => {
                let revision = query
                    .map(|query| required_revision(Some(query), "Video lanes"))
                    .transpose()?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision.is_some_and(|revision| revision != snapshot.revision) {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let lanes = crate::video::lanes(&snapshot).map_err(render_error)?;
                Ok(json_reply(StatusCode::OK, lanes))
            }
            "video-seek" => {
                let (revision, fields) = revision_query_fields(query, "Video seek")?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if snapshot.revision != revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let options = crate::video::navigation::parse(
                    fields
                        .iter()
                        .map(|(key, value)| (key.as_str(), value.as_str())),
                )
                .map_err(ApiError::invalid)?;
                let position =
                    crate::video::navigation::resolve(&snapshot, &options).map_err(render_error)?;
                Ok(json_reply(StatusCode::OK, position))
            }
            "export.txt" | "export.md" | "export.docx" | "export-index.docx" | "export.odt"
            | "export.rtf" | "export.xlsx" | "export.xlsm" => {
                let (revision, preserve_vba) = if endpoint == "export.xlsm" {
                    let (revision, mut fields) = revision_query_fields(query, "XLSM export")?;
                    let preserve = match fields.remove("preserve_vba").as_deref() {
                        None => false,
                        Some("true") => true,
                        _ => return Err(ApiError::invalid("Expected preserve_vba=true")),
                    };
                    if !fields.is_empty() {
                        return Err(ApiError::invalid("Unexpected XLSM export options"));
                    }
                    (revision, preserve)
                } else {
                    (required_revision(query, "Docs export")?, false)
                };
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let document = &snapshot.document;
                let (body, media, extension) = match endpoint {
                    "export.docx" | "export-index.docx" | "export.odt" | "export.rtf"
                    | "export.xlsx" | "export.xlsm" => {
                        let slot = docx_slot.ok_or_else(|| {
                            ApiError::unavailable("Document export slot unavailable")
                        })?;
                        let (bytes, media, extension) = match endpoint {
                            "export.xlsx" => (document.export_xlsx(), XLSX, ".xlsx"),
                            "export.xlsm" => (
                                document.export_xlsm(preserve_vba),
                                crate::workbook_cli::XLSM_MEDIA_TYPE,
                                ".xlsm",
                            ),
                            "export-index.docx" => {
                                (document.export_indexed_docx(), DOCX, "-index.docx")
                            }
                            "export.odt" => (
                                document.export_odt(),
                                crate::docs_cli::ODT_MEDIA_TYPE,
                                ".odt",
                            ),
                            "export.rtf" => (
                                document.export_rtf(),
                                crate::docs_cli::RTF_MEDIA_TYPE,
                                ".rtf",
                            ),
                            _ => (document.export_docx(), DOCX, ".docx"),
                        };
                        let bytes = bytes.map_err(render_error)?;
                        (
                            Bytes::from_owner(SlottedBody { bytes, _slot: slot }),
                            media,
                            extension,
                        )
                    }
                    "export.md" => (
                        document.export_md().map_err(render_error)?.into(),
                        MARKDOWN,
                        ".md",
                    ),
                    _ => (
                        document.export_txt().map_err(render_error)?.into(),
                        TXT_UTF8,
                        ".txt",
                    ),
                };
                let filename = export_filename(&info.filename, None, extension);
                attachment(media, body, &filename)
            }
            "sketch-plot.json" | "sketch-plot.svg" | "sketch-plot.pdf" | "sketch-plot.png" => {
                let revision = required_revision(query, "Sketch plot")?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                if endpoint == "sketch-plot.json" {
                    let info = snapshot.document.sketch_plot_info().map_err(render_error)?;
                    return Ok(json_reply(StatusCode::OK, info));
                }
                if endpoint == "sketch-plot.png" {
                    let bytes = snapshot
                        .document
                        .export_sketch_plot_png()
                        .map_err(render_error)?;
                    return attachment(
                        "image/png",
                        bytes,
                        &export_filename(&info.filename, None, "-plot.png"),
                    );
                }
                if endpoint == "sketch-plot.pdf" {
                    let bytes = snapshot
                        .document
                        .export_sketch_plot_pdf()
                        .map_err(render_error)?;
                    attachment(
                        "application/pdf",
                        bytes,
                        &export_filename(&info.filename, None, "-plot.pdf"),
                    )
                } else {
                    let svg = snapshot
                        .document
                        .export_sketch_plot_svg()
                        .map_err(render_error)?;
                    attachment(
                        SVG,
                        svg,
                        &export_filename(&info.filename, None, "-plot.svg"),
                    )
                }
            }
            "sketch.dxf" | "sketch-dxf.json" | "sketch.dwg" | "sketch-dwg.json" => {
                let dwg = matches!(endpoint, "sketch.dwg" | "sketch-dwg.json");
                let label = if dwg { "DWG exchange" } else { "DXF exchange" };
                let preflight = endpoint.ends_with(".json");
                let (revision, allow_loss) = dxf_query(query, !preflight, label)?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                if preflight {
                    let mut report = if dwg {
                        snapshot.document.sketch_dwg_report()
                    } else {
                        snapshot.document.sketch_dxf_report()
                    }
                    .map_err(render_error)?;
                    report["revision"] = json!(snapshot.revision);
                    return Ok(json_reply(StatusCode::OK, report));
                }
                let bytes = if dwg {
                    snapshot.document.export_sketch_dwg(allow_loss)
                } else {
                    snapshot.document.export_sketch_dxf(allow_loss)
                }
                .map_err(render_error)?;
                let ext = if dwg { "-sketch.dwg" } else { "-sketch.dxf" };
                attachment(
                    if dwg {
                        "application/acad"
                    } else {
                        "application/dxf"
                    },
                    bytes,
                    &export_filename(&info.filename, None, ext),
                )
            }
            "sketch.svg" => {
                let revision = required_revision(query, "Sketch SVG export")?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let svg = snapshot
                    .document
                    .export_sketch_svg()
                    .map_err(render_error)?;
                attachment(
                    SVG,
                    svg,
                    &export_filename(&info.filename, None, "-sketch.svg"),
                )
            }
            "export.svg" => {
                let (board, revision) = svg_export_options(query)?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision.is_some_and(|revision| revision != snapshot.revision) {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let document = &snapshot.document;
                let (svg, filename) = if let Some(board) = board {
                    require_export_board(document, &board)?;
                    (
                        document.svg_for_board(&board),
                        export_filename(&info.filename, Some(&board), ".svg"),
                    )
                } else {
                    (document.svg(), info.filename)
                };
                let mut reply = attachment(SVG, svg.map_err(ApiError::unavailable)?, &filename)?;
                if document.has_draw_compounds() {
                    reply.headers_mut().insert(
                        "x-liris-export-note",
                        HeaderValue::from_static("live-compounds-flattened"),
                    );
                }
                for loss in document.draw_appearance_svg_losses() {
                    reply
                        .headers_mut()
                        .append("x-liris-export-note", HeaderValue::from_static(loss));
                }
                Ok(reply)
            }
            _ => unreachable!(),
        }
    }

    fn state(&self, path: &Path, if_none_match: Option<&str>) -> ApiResult<Reply> {
        let before = project_etag(path);
        if let Some(tag) = &before
            && if_none_match.is_some_and(|candidate| candidate.as_bytes() == tag.as_bytes())
        {
            let mut reply = response(StatusCode::NOT_MODIFIED, JSON, Bytes::new());
            reply.headers_mut().insert(ETAG, tag.clone());
            return Ok(reply);
        }

        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        let mut document = snapshot.document.inspect();
        document["revision"] = json!(snapshot.revision);
        let mut reply = json_reply(StatusCode::OK, document);
        // Commits replace the project atomically. Publish a validator only
        // when the observed file remained the same throughout this read.
        if let Some(tag) = before
            && project_etag(path).as_ref() == Some(&tag)
        {
            reply.headers_mut().insert(ETAG, tag);
        }
        Ok(reply)
    }

    fn export_onion(
        &self,
        project: Option<&str>,
        query: Option<&str>,
        slot: OwnedSemaphorePermit,
        cancelled: &AtomicBool,
    ) -> ApiResult<Reply> {
        let (revision, fields) = revision_query_fields(query, "Onion rendering")?;
        let options = crate::video::onion::parse(
            fields
                .iter()
                .map(|(key, value)| (key.as_str(), value.as_str())),
        )
        .map_err(ApiError::invalid)?;
        let (info, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if revision != snapshot.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        if let Some(board) = options.board {
            require_export_board(&snapshot.document, board)?;
        }
        let board = options.board;
        let bytes = snapshot
            .document
            .render_onion_with_cancel(options, || cancelled.load(Ordering::Relaxed))
            .map_err(render_error)?;
        let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
        attachment(
            PNG,
            body,
            &export_filename(&info.filename, board, "-onion.png"),
        )
    }

    fn export_image(
        &self,
        project: Option<&str>,
        options: ImageOptions,
        slot: OwnedSemaphorePermit,
        cancelled: Option<&AtomicBool>,
    ) -> ApiResult<Reply> {
        let (info, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        let expected_revision = match options.source {
            ImageSource::Frame { revision, .. } => revision,
            ImageSource::Animation { revision, .. } => Some(revision),
        };
        if expected_revision.is_some_and(|revision| revision != snapshot.revision) {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        let board = options.board.as_deref();
        if let Some(board) = board {
            require_export_board(&snapshot.document, board)?;
        }
        let background = options.background.as_deref();
        let burn_captions = options.burn_captions.as_deref();
        let (media, extension, bytes) = match options.source {
            ImageSource::Frame {
                frame,
                jpeg_quality,
                ..
            } => {
                let document = match (frame, burn_captions) {
                    (Some(frame), Some(track)) => snapshot
                        .document
                        .at_frame_with_captions(frame, board, track)
                        .map_err(render_error)?,
                    (Some(frame), None) => {
                        snapshot.document.at_frame(frame).map_err(render_error)?
                    }
                    (None, _) => snapshot.document,
                };
                if let Some(quality) = jpeg_quality {
                    (
                        JPEG,
                        ".jpg",
                        document
                            .render_jpeg(board, options.scale, background, quality)
                            .map_err(render_error)?,
                    )
                } else {
                    (
                        PNG,
                        ".png",
                        document
                            .render_png(board, options.scale, background)
                            .map_err(render_error)?,
                    )
                }
            }
            ImageSource::Animation {
                render, from, to, ..
            } => {
                let animation = AnimationOptions {
                    board,
                    scale: options.scale,
                    background,
                    from,
                    to,
                };
                let cancelled = || cancelled.is_some_and(|flag| flag.load(Ordering::Relaxed));
                let document = &snapshot.document;
                match render {
                    AnimationRender::Apng(loops) => (
                        APNG,
                        ".png",
                        document
                            .render_apng_cancellable(animation, loops, cancelled)
                            .map_err(render_error)?,
                    ),
                    AnimationRender::Gif(loops) => (
                        GIF,
                        ".gif",
                        document
                            .render_gif_cancellable(animation, loops, cancelled)
                            .map_err(render_error)?,
                    ),
                    AnimationRender::Webp { loops, direction } => (
                        WEBP,
                        ".webp",
                        document
                            .render_webp_cancellable(animation, loops, direction, cancelled)
                            .map_err(render_error)?,
                    ),
                    AnimationRender::Lottie(mode) => (
                        JSON,
                        ".lottie.json",
                        document
                            .render_lottie_cancellable(animation, mode, cancelled)
                            .map_err(render_error)?,
                    ),
                    AnimationRender::SpriteSheet { columns, padding } => (
                        crate::video::INTERCHANGE_MEDIA_TYPE,
                        ".sprite-sheet.zip",
                        document
                            .render_sprite_sheet_zip_cancellable(
                                liris::SpriteSheetOptions {
                                    animation,
                                    columns,
                                    padding,
                                },
                                cancelled,
                            )
                            .map_err(render_error)?,
                    ),
                    AnimationRender::Mov {
                        quality,
                        include_audio,
                    } => (
                        MOV,
                        ".mov",
                        match burn_captions {
                            Some(track) => document.render_mov_with_captions_cancellable(
                                animation,
                                quality,
                                include_audio,
                                track,
                                cancelled,
                            ),
                            None => document.render_mov_cancellable(
                                animation,
                                quality,
                                include_audio,
                                cancelled,
                            ),
                        }
                        .map_err(render_error)?,
                    ),
                    AnimationRender::Mp4 {
                        quality,
                        include_audio,
                    } => (
                        MP4,
                        ".mp4",
                        liris::CodecTools::discover()
                            .and_then(|tools| {
                                tools.render_mp4(
                                    document,
                                    animation,
                                    quality,
                                    include_audio,
                                    burn_captions,
                                    cancelled,
                                )
                            })
                            .map_err(render_error)?
                            .0,
                    ),
                    AnimationRender::ProRes(export) => (
                        MOV,
                        ".mov",
                        liris::CodecTools::discover()
                            .and_then(|tools| {
                                tools.render_prores(
                                    document,
                                    animation,
                                    export,
                                    burn_captions,
                                    cancelled,
                                )
                            })
                            .map_err(render_error)?
                            .0,
                    ),
                }
            }
        };
        let filename = export_filename(&info.filename, board, extension);
        // Keep the slot through response transmission so slow clients cannot
        // accumulate rendered image buffers while another export renders.
        let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
        attachment(media, body, &filename)
    }

    fn merge_document(
        &self,
        project: Option<&str>,
        request: MergeQuery,
        slot: OwnedSemaphorePermit,
    ) -> ApiResult<Reply> {
        let (info, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if request.revision != snapshot.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        match request.output {
            MergeOutput::Preview { record } => {
                let mut preview = snapshot
                    .document
                    .preview_merge(&request.sheet, record)
                    .map_err(render_error)?;
                preview["revision"] = json!(snapshot.revision);
                let bytes = serde_json::to_vec(&preview).map_err(ApiError::unavailable)?;
                let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
                Ok(response(StatusCode::OK, JSON, body))
            }
            MergeOutput::File { format, from, to } => {
                let bytes = snapshot
                    .document
                    .export_merge(&request.sheet, from, to, format)
                    .map_err(render_error)?;
                let (media, extension) = match format {
                    MergeFormat::Docx => (DOCX, "-merge.docx"),
                    MergeFormat::Txt => (TXT_UTF8, "-merge.txt"),
                    MergeFormat::Md => (MARKDOWN, "-merge.md"),
                };
                let filename = export_filename(&info.filename, None, extension);
                let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
                attachment(media, body, &filename)
            }
        }
    }

    fn export_delimited(
        &self,
        project: Option<&str>,
        format: Delimiter,
        revision: u64,
        sheet: Option<&str>,
        slot: OwnedSemaphorePermit,
    ) -> ApiResult<Reply> {
        let (info, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if revision != snapshot.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        let (media, extension) = match format {
            Delimiter::Csv => (CSV_UTF8, ".csv"),
            Delimiter::Tsv => (TSV_UTF8, ".tsv"),
        };
        let bytes = snapshot
            .document
            .export_delimited(format, sheet)
            .map_err(render_error)?;
        // Query validation gives an ASCII sheet ID. Bound the suffix independently of its stored length.
        let sheet_suffix = sheet.map(|id| &id[..id.len().min(96)]);
        let filename = export_filename(&info.filename, sheet_suffix, extension);
        let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
        attachment(media, body, &filename)
    }

    fn render_chart(
        &self,
        project: Option<&str>,
        revision: u64,
        sheet: &str,
        chart: &str,
        slot: OwnedSemaphorePermit,
    ) -> ApiResult<Reply> {
        let (_, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if snapshot.revision != revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        let bytes = snapshot
            .document
            .export_sheet_chart(sheet, chart)
            .map_err(render_error)?;
        let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
        Ok(response(StatusCode::OK, SVG, body))
    }

    fn render_slide(
        &self,
        project: Option<&str>,
        options: SlideRender,
        format: liris::SlideImageFormat,
        slot: OwnedSemaphorePermit,
    ) -> ApiResult<Reply> {
        let (info, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if snapshot.revision != options.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        let (media, suffix) = match format {
            liris::SlideImageFormat::Png | liris::SlideImageFormat::TransparentPng => {
                (PNG, "-slide.png")
            }
            liris::SlideImageFormat::Jpeg => (JPEG, "-slide.jpg"),
        };
        let bytes = snapshot
            .document
            .render_slide(&options.id, options.scale, format)
            .map_err(render_error)?;
        let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
        attachment(media, body, &export_filename(&info.filename, None, suffix))
    }

    fn design_archive_export(
        &self,
        project: Option<&str>,
        revision: u64,
        allow_loss: Option<bool>,
        sketch: bool,
        slot: OwnedSemaphorePermit,
    ) -> ApiResult<Reply> {
        let (info, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        check_penpot_revision(snapshot.revision, revision)?;
        let doc = snapshot.document;
        let Some(allow_loss) = allow_loss else {
            let report = if sketch {
                json!(doc.sketch_design_report().map_err(render_error)?)
            } else {
                json!(doc.penpot_report().map_err(render_error)?)
            };
            return Ok(json_reply(
                StatusCode::OK,
                json!({"revision":revision,"report":report}),
            ));
        };
        let (bytes, media, extension) = if sketch {
            (
                doc.export_sketch_design(allow_loss)
                    .map_err(render_error)?
                    .0,
                SKETCH_DESIGN_MEDIA,
                ".sketch",
            )
        } else {
            (
                doc.export_penpot(allow_loss).map_err(render_error)?.0,
                PENPOT_MEDIA,
                ".penpot",
            )
        };
        let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
        attachment(
            media,
            body,
            &export_filename(&info.filename, None, extension),
        )
    }

    fn idml_export(
        &self,
        project: Option<&str>,
        revision: u64,
        allow_loss: Option<bool>,
        slot: OwnedSemaphorePermit,
    ) -> ApiResult<Reply> {
        let (info, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if snapshot.revision != revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        let Some(allow_loss) = allow_loss else {
            let report = snapshot
                .document
                .idml_export_report()
                .map_err(render_error)?;
            return Ok(json_reply(
                StatusCode::OK,
                json!({"revision": revision, "report": report}),
            ));
        };
        let (bytes, _) = snapshot
            .document
            .export_idml(allow_loss)
            .map_err(render_error)?;
        let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
        attachment(
            IDML_MEDIA,
            body,
            &export_filename(&info.filename, None, ".idml"),
        )
    }

    fn publication_export(
        &self,
        project: Option<&str>,
        request: PublicationRequest,
        slot: OwnedSemaphorePermit,
        cancelled: &AtomicBool,
    ) -> ApiResult<Reply> {
        let (info, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if snapshot.revision != request.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        match request.output {
            PublicationOutput::Svg { board, scope } => {
                let svg = match scope {
                    PublicationSvg::Parent => snapshot.document.publication_overlay_svg(&board),
                    PublicationSvg::Story => snapshot.document.publication_story_svg(&board),
                }
                .map_err(render_error)?;
                publication_preview_reply(&snapshot.document, &board, SVG, svg.into_bytes(), slot)
            }
            PublicationOutput::Page(board) => {
                let png = snapshot
                    .document
                    .publication_page_preview_png(&board)
                    .map_err(render_error)?;
                publication_preview_reply(&snapshot.document, &board, PNG, png, slot)
            }
            PublicationOutput::Booklet { options, download } => {
                if !download {
                    let report = snapshot
                        .document
                        .preview_publication_booklet(options)
                        .map_err(render_error)?;
                    return Ok(json_reply(
                        StatusCode::OK,
                        json!({"revision":request.revision,"report":report}),
                    ));
                }
                let (bytes, _) = snapshot
                    .document
                    .export_publication_booklet(options, || cancelled.load(Ordering::Relaxed))
                    .map_err(render_error)?;
                let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
                attachment(
                    "application/pdf",
                    body,
                    &export_filename(&info.filename, None, "-booklet.pdf"),
                )
            }
            PublicationOutput::Proof(options) => {
                let (bytes, _) = snapshot
                    .document
                    .publication_proof(options, || cancelled.load(Ordering::Relaxed))
                    .map_err(render_error)?;
                let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
                attachment(
                    "application/pdf",
                    body,
                    &export_filename(&info.filename, None, "-proof.pdf"),
                )
            }
            PublicationOutput::Edition { options, download } => {
                if !download {
                    let report = snapshot
                        .document
                        .publication_edition_report(&options)
                        .map_err(render_error)?;
                    return Ok(json_reply(
                        StatusCode::OK,
                        json!({"revision":request.revision, "report":report}),
                    ));
                }
                let (bytes, _) = snapshot
                    .document
                    .export_publication(&options, || cancelled.load(Ordering::Relaxed))
                    .map_err(render_error)?;
                let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
                attachment(
                    options.format.mime(),
                    body,
                    &export_filename(
                        &info.filename,
                        None,
                        &format!(".{}", options.format.extension()),
                    ),
                )
            }
        }
    }

    fn export_slides_pdf(
        &self,
        project: Option<&str>,
        request: SlidePdfRequest,
        slot: OwnedSemaphorePermit,
    ) -> ApiResult<Reply> {
        let (info, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if snapshot.revision != request.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        let options = liris::SlidePdfOptions {
            slides: request.slides.as_deref(),
            ..request.options
        };
        let bytes = snapshot
            .document
            .export_slides_pdf(options)
            .map_err(render_error)?;
        let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
        let suffix = match options.layout {
            liris::SlidePdfLayout::Slides => "-slides.pdf",
            liris::SlidePdfLayout::Handouts => "-handouts.pdf",
            liris::SlidePdfLayout::Notes => "-speaker-notes.pdf",
        };
        attachment(
            "application/pdf",
            body,
            &export_filename(&info.filename, None, suffix),
        )
    }

    fn export_slides_gif(
        &self,
        project: Option<&str>,
        request: SlideGifRequest,
        slot: OwnedSemaphorePermit,
    ) -> ApiResult<Reply> {
        let (info, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if snapshot.revision != request.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        let options = liris::SlideGifOptions {
            slides: request.slides.as_deref(),
            ..request.options
        };
        let bytes = snapshot
            .document
            .export_slides_gif(options)
            .map_err(render_error)?;
        let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
        attachment(
            "image/gif",
            body,
            &export_filename(&info.filename, None, "-slides.gif"),
        )
    }

    fn export_slides(
        &self,
        project: Option<&str>,
        revision: u64,
        visible: bool,
        selection: Option<&str>,
        extension: &str,
        slot: OwnedSemaphorePermit,
    ) -> ApiResult<Reply> {
        let (format, media) = crate::docs_cli::power_point_format(extension)
            .ok_or_else(|| ApiError::invalid("Invalid PowerPoint format"))?;
        let (info, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if snapshot.revision != revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        let (bytes, omitted) = snapshot
            .document
            .export_powerpoint_selection(visible, format, selection)
            .map_err(render_error)?;
        let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
        let suffix = if selection.is_some() {
            "selected-slides"
        } else if visible {
            "visible-slides"
        } else {
            "full-deck"
        };
        let mut reply = attachment(
            media,
            body,
            &export_filename(&info.filename, None, &format!("-{suffix}.{extension}")),
        )?;
        if omitted > 0 {
            reply.headers_mut().insert(
                "x-liris-omitted-slide-links",
                HeaderValue::from_str(&omitted.to_string()).map_err(ApiError::unavailable)?,
            );
        }
        Ok(reply)
    }

    fn export_colors(
        &self,
        project: Option<&str>,
        revision: u64,
        collection: Option<&str>,
        format: liris::ColorFormat,
        slot: OwnedSemaphorePermit,
    ) -> ApiResult<Reply> {
        let (info, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if snapshot.revision != revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        let (media, suffix) = match format {
            liris::ColorFormat::Dtcg => (JSON, "-colors.json"),
            liris::ColorFormat::Css => (CSS, "-colors.css"),
        };
        let bytes = snapshot
            .document
            .export_colors(
                format,
                collection.unwrap_or(crate::canvas::DEFAULT_COLLECTION),
            )
            .map_err(render_error)?;
        let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
        attachment(media, body, &export_filename(&info.filename, None, suffix))
    }

    fn export_prototype_html(
        &self,
        project: Option<&str>,
        revision: u64,
        start: Option<&str>,
        slot: OwnedSemaphorePermit,
    ) -> ApiResult<Reply> {
        let (info, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if snapshot.revision != revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        if let Some(start) = start {
            require_export_board(&snapshot.document, start)?;
        }
        let bytes = snapshot
            .document
            .export_prototype_html(start)
            .map_err(render_error)?;
        let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
        attachment(
            HTML,
            body,
            &export_filename(&info.filename, None, "-prototype.html"),
        )
    }

    fn export_interchange(
        &self,
        format: crate::video::InterchangeFormat,
        project: Option<&str>,
        revision: u64,
        slot: OwnedSemaphorePermit,
        cancelled: &AtomicBool,
    ) -> ApiResult<Reply> {
        let (info, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if revision != snapshot.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        let bytes = format
            .export_cancellable(&snapshot, || cancelled.load(Ordering::Relaxed))
            .map_err(render_error)?;
        let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
        attachment(
            crate::video::INTERCHANGE_MEDIA_TYPE,
            body,
            &export_filename(&info.filename, None, format.extension()),
        )
    }

    fn export_layered_photo(
        &self,
        format: LayeredFormat,
        project: Option<&str>,
        revision: u64,
        slot: OwnedSemaphorePermit,
        cancelled: &AtomicBool,
    ) -> ApiResult<Reply> {
        let check_cancelled = || {
            if cancelled.load(Ordering::Relaxed) {
                Err(ApiError::unavailable(format!(
                    "{} export cancelled",
                    format.label()
                )))
            } else {
                Ok(())
            }
        };
        check_cancelled()?;
        let (info, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if revision != snapshot.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        check_cancelled()?;
        let bytes = format
            .export(&snapshot.document, || cancelled.load(Ordering::Relaxed))
            .map_err(render_error)?;
        check_cancelled()?;
        let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
        let media = match format {
            LayeredFormat::Ora => ORA,
            LayeredFormat::Photoshop(_) => PHOTOSHOP_MEDIA,
        };
        attachment(
            media,
            body,
            &export_filename(&info.filename, None, format.extension()),
        )
    }

    fn mesh_map(
        &self,
        project: Option<&str>,
        request: MeshMapRequest,
        slot: OwnedSemaphorePermit,
    ) -> ApiResult<Reply> {
        let (info, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if snapshot.revision != request.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        let bytes = snapshot
            .document
            .mesh_map_png(&request.material, request.tile, request.map)
            .map_err(render_error)?;
        let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
        let material = filename_slug(&request.material, "material");
        let suffix = format!(
            "-{}-{}-{}.png",
            material,
            request.tile,
            request.map.as_str()
        );
        attachment(PNG, body, &export_filename(&info.filename, None, &suffix))
    }

    fn sculpt_bake(
        &self,
        project: Option<&str>,
        revision: u64,
        options: &liris::SculptBakeOptions,
        slot: OwnedSemaphorePermit,
        cancelled: &AtomicBool,
    ) -> ApiResult<Reply> {
        let (info, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if revision != snapshot.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        let (bytes, coverage) = snapshot
            .document
            .bake_mesh_with_coverage(options, || cancelled.load(Ordering::Relaxed))
            .map_err(render_error)?;
        let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
        let material = filename_slug(&options.material, "material");
        let extension = format!(
            "-{}-{}-{}.png",
            material,
            options.tile,
            options.map.as_str()
        );
        let mut reply = attachment(
            PNG,
            body,
            &export_filename(&info.filename, None, &extension),
        )?;
        if let Some(coverage) = coverage {
            let encoded = serde_json::to_string(&coverage).expect("numeric coverage");
            reply.headers_mut().insert(
                HeaderName::from_static("x-liris-bake-coverage"),
                HeaderValue::from_str(&encoded).expect("ASCII coverage"),
            );
        }
        Ok(reply)
    }

    fn sculpt_fit_camera(
        &self,
        project: Option<&str>,
        revision: u64,
        options: &SculptRenderOptions,
        margin: u32,
        object: Option<&str>,
    ) -> ApiResult<Reply> {
        let (_, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if revision != snapshot.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        let fit = snapshot
            .document
            .fit_sculpt_camera(options, margin, object)
            .map_err(render_error)?;
        Ok(json_reply(
            StatusCode::OK,
            json!({"revision":revision,"fit":fit}),
        ))
    }

    fn sculpt_png(
        &self,
        project: Option<&str>,
        revision: u64,
        options: &SculptRenderOptions,
        slot: OwnedSemaphorePermit,
    ) -> ApiResult<Reply> {
        let (info, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if revision != snapshot.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        let bytes = snapshot
            .document
            .render_mesh_png(options)
            .map_err(render_error)?;
        let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
        attachment(PNG, body, &export_filename(&info.filename, None, ".png"))
    }

    fn texture_scalar(
        &self,
        project: Option<&str>,
        request: TextureUpload,
        slot: OwnedSemaphorePermit,
    ) -> ApiResult<Reply> {
        let (info, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if snapshot.revision != request.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        let (bytes, suffix) = if let Some(channel) = request.channel.as_deref() {
            (
                snapshot
                    .document
                    .texture_channel_png(
                        &request.material,
                        request.tile,
                        channel,
                        request.layer.as_deref(),
                    )
                    .map_err(render_error)?,
                if channel == "roughness" {
                    "-roughness.png"
                } else {
                    "-metallic.png"
                },
            )
        } else {
            let layer = request
                .layer
                .as_deref()
                .ok_or_else(|| ApiError::invalid("Texture mask layer is required"))?;
            (
                snapshot
                    .document
                    .texture_mask_png(&request.material, request.tile, layer)
                    .map_err(render_error)?,
                "-texture-mask.png",
            )
        };
        let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
        attachment(PNG, body, &export_filename(&info.filename, None, suffix))
    }

    fn mesh(
        &self,
        project: Option<&str>,
        revision: u64,
        output: MeshOutput,
        slot: OwnedSemaphorePermit,
    ) -> ApiResult<Reply> {
        let (info, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if revision != snapshot.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        if let MeshOutput::AnimatedSceneGlb(range) = output {
            let export = snapshot
                .document
                .export_animated_scene_glb(range)
                .map_err(render_error)?;
            let body = Bytes::from_owner(SlottedBody {
                bytes: export.bytes,
                _slot: slot,
            });
            let mut reply = attachment(
                crate::sculpt_cli::GLB_MEDIA_TYPE,
                body,
                &export_filename(&info.filename, None, "-animated.glb"),
            )?;
            let summary = export.summary;
            for (header, value) in [
                ("x-liris-scene-objects", summary.scene.objects),
                ("x-liris-scene-hidden", summary.scene.hidden_objects),
                (
                    "x-liris-scene-omitted-maps",
                    summary.scene.omitted_mesh_maps,
                ),
                ("x-liris-animation-nodes", summary.animated_nodes),
                ("x-liris-animation-frames", summary.frames),
                ("x-liris-animation-omitted-cameras", summary.omitted_cameras),
            ] {
                reply.headers_mut().insert(
                    header,
                    HeaderValue::from_str(&value.to_string()).map_err(ApiError::unavailable)?,
                );
            }
            return Ok(reply);
        }
        if let MeshOutput::SceneGlb(frame) = output {
            let export = snapshot
                .document
                .export_scene_glb(frame)
                .map_err(render_error)?;
            let body = Bytes::from_owner(SlottedBody {
                bytes: export.bytes,
                _slot: slot,
            });
            let mut reply = attachment(
                crate::sculpt_cli::GLB_MEDIA_TYPE,
                body,
                &export_filename(&info.filename, None, "-scene.glb"),
            )?;
            let summary = export.summary;
            for (header, value) in [
                ("x-liris-scene-objects", summary.objects),
                ("x-liris-scene-hidden", summary.hidden_objects),
                ("x-liris-scene-omitted-maps", summary.omitted_mesh_maps),
            ] {
                reply.headers_mut().insert(
                    header,
                    HeaderValue::from_str(&value.to_string()).map_err(ApiError::unavailable)?,
                );
            }
            if summary.affine_transforms_baked {
                reply.headers_mut().insert(
                    "x-liris-scene-baked-affine",
                    HeaderValue::from_static("true"),
                );
            }
            return Ok(reply);
        }
        let bytes = match output {
            MeshOutput::Obj => snapshot
                .document
                .export_obj()
                .map_err(render_error)?
                .into_bytes(),
            MeshOutput::Glb => snapshot.document.export_glb().map_err(render_error)?,
            MeshOutput::SceneGlb(_) | MeshOutput::AnimatedSceneGlb(_) => unreachable!(),
            MeshOutput::Usdz => snapshot.document.export_usdz().map_err(render_error)?,
            MeshOutput::UsdZip => snapshot.document.export_usd_zip().map_err(render_error)?,
            MeshOutput::Json => {
                let mesh = snapshot.document.mesh_json().map_err(render_error)?;
                serde_json::to_vec(&mesh).map_err(|_| {
                    ApiError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "Could not encode the mesh",
                    )
                })?
            }
        };
        let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
        let (media, extension) = match output {
            MeshOutput::Obj => (OBJ, ".obj"),
            MeshOutput::Glb => (crate::sculpt_cli::GLB_MEDIA_TYPE, ".glb"),
            MeshOutput::SceneGlb(_) | MeshOutput::AnimatedSceneGlb(_) => unreachable!(),
            MeshOutput::Usdz => (crate::sculpt_cli::USDZ_MEDIA_TYPE, ".usdz"),
            MeshOutput::UsdZip => (crate::sculpt_cli::USD_ZIP_MEDIA_TYPE, "-usd.zip"),
            MeshOutput::Json => return Ok(response(StatusCode::OK, JSON, body)),
        };
        attachment(
            media,
            body,
            &export_filename(&info.filename, None, extension),
        )
    }

    fn smart_object(
        &self,
        project: Option<&str>,
        revision: u64,
        id: &str,
        download: bool,
        slot: OwnedSemaphorePermit,
    ) -> ApiResult<Reply> {
        let (info, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if revision != snapshot.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        if download {
            let bytes = snapshot
                .document
                .smart_object_project(id)
                .map_err(render_error)?
                .to_vec();
            let filename = export_filename(&info.filename, Some("smart-contents"), ".json");
            return attachment(
                JSON,
                Bytes::from_owner(SlottedBody { bytes, _slot: slot }),
                &filename,
            );
        }
        let mut inspection = snapshot
            .document
            .inspect_smart_object(id)
            .map_err(render_error)?;
        inspection["revision"] = json!(snapshot.revision);
        Ok(json_reply(StatusCode::OK, inspection))
    }

    fn smart_stack_preview(
        &self,
        project: Option<&str>,
        revision: u64,
        id: &str,
        mode: liris::SmartStackMode,
        slot: OwnedSemaphorePermit,
    ) -> ApiResult<Reply> {
        let (_, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if revision != snapshot.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        let bytes = snapshot
            .document
            .smart_stack_preview(id, mode)
            .map_err(render_error)?;
        Ok(response(
            StatusCode::OK,
            PNG,
            Bytes::from_owner(SlottedBody { bytes, _slot: slot }),
        ))
    }

    fn asset(
        &self,
        project: Option<&str>,
        id: &str,
        media: &'static str,
        slot: OwnedSemaphorePermit,
    ) -> ApiResult<Reply> {
        let (_, path) = self.map_project(project)?;
        let file = ProjectFile::new(path);
        let bytes = match media {
            PNG => {
                let mut cache = self
                    .png_asset_cache
                    .lock()
                    .map_err(|_| ApiError::unavailable("PNG asset cache is unavailable"))?;
                file.read_png_cached(id, &mut cache)
                    .map_err(ApiError::unavailable)?
                    .map(|bytes| bytes.as_ref().clone())
            }
            WAV => file
                .read()
                .map_err(ApiError::unavailable)?
                .document
                .asset_wav(id)
                .map(<[u8]>::to_vec),
            _ => None,
        }
        .ok_or_else(|| ApiError::not_found("Project asset not found"))?;
        let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
        Ok(response(StatusCode::OK, media, body))
    }

    fn multicam_flatten_preview(&self, project: Option<&str>, revision: u64) -> ApiResult<Reply> {
        let (_, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if revision != snapshot.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        let plan = snapshot
            .document
            .preview_multicam_flatten()
            .map_err(render_error)?;
        Ok(json_reply(
            StatusCode::OK,
            json!({"revision":revision,"plan":plan}),
        ))
    }

    fn multicam_preview(
        &self,
        project: Option<&str>,
        revision: u64,
        frame: u32,
        angle: Option<&str>,
        slot: OwnedSemaphorePermit,
    ) -> ApiResult<Reply> {
        let (_, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if revision != snapshot.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        let bytes = snapshot
            .document
            .multicam_png(frame, angle)
            .map_err(render_error)?;
        let body = Bytes::from_owner(SlottedBody {
            bytes: bytes.as_ref().clone(),
            _slot: slot,
        });
        Ok(response(StatusCode::OK, PNG, body))
    }

    fn motion(
        &self,
        project: Option<&str>,
        revision: u64,
        frame: Option<u32>,
        image_slot: Option<OwnedSemaphorePermit>,
        draft: Option<PreviewMaskStack>,
    ) -> ApiResult<Reply> {
        let (_, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if revision != snapshot.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        if let Some(slot) = image_slot {
            let frame = frame.ok_or_else(|| ApiError::invalid("Provide a motion frame"))?;
            let bytes = if let Some(draft) = draft {
                snapshot
                    .document
                    .preview_layer_masks(&draft.layer, draft.shapes, frame)
                    .map_err(render_error)?
            } else {
                snapshot
                    .document
                    .at_frame(frame)
                    .map_err(render_error)?
                    .render_png(None, 1, None)
                    .map_err(render_error)?
            };
            return Ok(response(
                StatusCode::OK,
                PNG,
                Bytes::from_owner(SlottedBody { bytes, _slot: slot }),
            ));
        }
        let motion = snapshot
            .document
            .inspect_motion(frame)
            .map_err(render_error)?;
        let mut data = json!({"revision":revision,"motion":motion});
        if let Some(frame) = frame {
            data["stage_camera"] = snapshot
                .document
                .read_draw_camera(frame)
                .map_err(render_error)?;
        }
        if snapshot.document.has_motion_controllers() {
            data["motion_controllers"] = snapshot
                .document
                .inspect_motion_controllers(frame)
                .map_err(render_error)?;
        }
        Ok(json_reply(StatusCode::OK, data))
    }

    fn export_beat(
        &self,
        project: Option<&str>,
        format: BeatExport,
        query: BeatQuery,
        slot: OwnedSemaphorePermit,
        cancelled: &AtomicBool,
    ) -> ApiResult<Reply> {
        let fields = query
            .fields
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let options = format.options(fields).map_err(ApiError::invalid)?;
        let (info, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if query.revision != snapshot.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        let bytes = options
            .render(&snapshot, || cancelled.load(Ordering::Relaxed))
            .map_err(render_error)?;
        let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
        attachment(
            format.media_type(),
            body,
            &export_filename(&info.filename, None, format.extension()),
        )
    }

    fn bounce_audio(
        &self,
        project: Option<&str>,
        options: AudioBounce,
        slot: OwnedSemaphorePermit,
        cancelled: &AtomicBool,
    ) -> ApiResult<Reply> {
        let (info, path) = self.map_project(project)?;
        let file = ProjectFile::new(path);
        let snapshot = file.read().map_err(ApiError::unavailable)?;
        if options.revision != snapshot.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        if let BounceRange::Audition { start, end } = options.range {
            let bytes = snapshot
                .document
                .render_mix_audition(start, end, || cancelled.load(Ordering::Relaxed))
                .map_err(render_error)?;
            let current = file.read().map_err(ApiError::unavailable)?.revision;
            if current != options.revision {
                return Err(ApiError::edit(ProjectError::Conflict {
                    current_revision: current,
                }));
            }
            let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
            return attachment(
                "audio/wav",
                body,
                &export_filename(&info.filename, None, "-audition.wav"),
            );
        }
        let (start, end, suffix) = match options.range {
            BounceRange::Audition { .. } => unreachable!("handled audition"),
            BounceRange::Samples { start, end } => (start, end, options.format.suffix()),
            BounceRange::Frames { from, to } => {
                let range = snapshot
                    .document
                    .video_audio_range(from, to)
                    .map_err(render_error)?;
                (Some(range.start), Some(range.end), "-video.wav")
            }
        };
        let bytes = if matches!(options.format, AudioFormat::M4a) {
            liris::CodecTools::discover().and_then(|tools| {
                tools.render_aac(&snapshot.document, start, end, || {
                    cancelled.load(Ordering::Relaxed)
                })
            })
        } else {
            options.format.render(
                &snapshot.document,
                start,
                end,
                options.depth,
                options.bwf_from.as_deref(),
            )
        }
        .map_err(render_error)?;
        let filename = export_filename(&info.filename, None, suffix);
        let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
        attachment(options.format.media_type(), body, &filename)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewProject {
    name: String,
    width: f64,
    height: f64,
    #[serde(default, deserialize_with = "present_string")]
    background: Option<String>,
}

impl NewProject {
    fn prepare(self) -> ApiResult<(String, Document)> {
        let name = checked_title(&self.name)?;
        let document = match self.background {
            Some(background) => {
                Document::new_photo(self.width, self.height, &background, crate::photo::BLANK_ID)
            }
            None => Document::new_sized(self.width, self.height),
        }
        .map_err(ApiError::invalid)?;
        Ok((name, document))
    }
}

fn present_string<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    String::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Apply {
    revision: u64,
    changes: Vec<Value>,
    #[serde(default, deserialize_with = "present_string")]
    capture_action: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Revision {
    revision: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewMaskStack {
    layer: String,
    shapes: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewDrawKeyShift {
    revision: u64,
    scene: Option<String>,
    edit: liris::DrawKeyShift,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewUnpackComposition {
    revision: u64,
    id: String,
    frame: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewEdit {
    revision: u64,
    change: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewRepair {
    revision: u64,
    change: Value,
    board: Option<String>,
    #[serde(default)]
    areas: bool,
    #[serde(default)]
    before: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PhotoPerspectivePreview {
    revision: u64,
    crop: liris::PhotoPerspectiveCrop,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PhotoLensPreview {
    revision: u64,
    lens: liris::PhotoRadialLens,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PrototypeRequest {
    revision: u64,
    start: Option<String>,
    #[serde(default, deserialize_with = "present_sequence")]
    clicks: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present_sequence")]
    events: Option<Vec<liris::PrototypeEvent>>,
    #[serde(default, deserialize_with = "present_sequence")]
    steps: Option<Vec<liris::PrototypeStep>>,
}

fn present_sequence<'de, T, D>(deserializer: D) -> Result<Option<Vec<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Vec::deserialize(deserializer).map(Some)
}

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct PhotoDevelopmentRequest {
    #[serde(skip_serializing)]
    revision: u64,
    id: String,
    #[serde(
        default,
        deserialize_with = "present_photo_value",
        skip_serializing_if = "Option::is_none"
    )]
    exposure: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present_photo_value",
        skip_serializing_if = "Option::is_none"
    )]
    temperature: Option<u32>,
    #[serde(
        default,
        deserialize_with = "present_photo_value",
        skip_serializing_if = "Option::is_none"
    )]
    tint: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present_photo_value",
        skip_serializing_if = "Option::is_none"
    )]
    light_enabled: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present_photo_value",
        skip_serializing_if = "Option::is_none"
    )]
    white_balance_enabled: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present_photo_value",
        skip_serializing_if = "Option::is_none"
    )]
    reset: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present_photo_value",
        skip_serializing_if = "Option::is_none"
    )]
    masks: Option<Vec<liris::PhotoLocalMask>>,
    #[serde(
        default,
        deserialize_with = "present_photo_value",
        skip_serializing_if = "Option::is_none"
    )]
    master_curve: Option<liris::PhotoToneCurve>,
    #[serde(
        default,
        deserialize_with = "present_photo_value",
        skip_serializing_if = "Option::is_none"
    )]
    optics: Option<liris::PhotoOpticsEdit>,
    #[serde(
        default,
        deserialize_with = "present_photo_value",
        skip_serializing_if = "Option::is_none"
    )]
    crop: Option<liris::PhotoCatalogCropEdit>,
}

impl PhotoDevelopmentRequest {
    fn into_edit(self) -> ApiResult<liris::PhotoDevelopmentEdit> {
        serde_json::to_value(self)
            .and_then(serde_json::from_value)
            .map_err(ApiError::invalid)
    }
}

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct PhotoXmpRequest {
    #[serde(skip_serializing)]
    revision: u64,
    ids: Vec<String>,
    xmp: String,
    #[serde(
        default,
        deserialize_with = "present_photo_value",
        skip_serializing_if = "Option::is_none"
    )]
    scope: Option<liris::PhotoXmpScope>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PhotoXmpExport {
    revision: u64,
    id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SlideImagesRequest {
    revision: u64,
    #[serde(default = "default_slide_image_format")]
    format: String,
    #[serde(default)]
    transparent: bool,
    #[serde(default = "default_slide_image_scale")]
    scale: u32,
    #[serde(default)]
    include_hidden: bool,
    #[serde(default, deserialize_with = "present_photo_value")]
    slides: Option<String>,
}

fn default_slide_image_format() -> String {
    "png".into()
}

fn default_slide_image_scale() -> u32 {
    1
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PhotoContactSheetRequest {
    revision: u64,
    options: liris::PhotoContactSheetOptions,
    #[serde(default, deserialize_with = "present_photo_value")]
    page: Option<usize>,
}

enum ContactOutput {
    Plan,
    Png,
    Pdf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PhotoSlidesRequest {
    revision: u64,
    #[serde(default, deserialize_with = "present_photo_value")]
    album: Option<String>,
    #[serde(default, deserialize_with = "present_photo_value")]
    filter: Option<String>,
    #[serde(default)]
    layout: liris::PhotoSlideLayout,
    #[serde(default)]
    captions: bool,
}

impl PhotoSlidesRequest {
    fn into_options(self) -> liris::PhotoSlidesOptions {
        liris::PhotoSlidesOptions {
            album: self.album,
            filter: self.filter,
            layout: self.layout,
            captions: self.captions,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PhotoMaskEffectRequest {
    revision: u64,
    request: liris::PhotoMaskEffectApply,
    image: Option<String>,
    #[serde(default)]
    before: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PhotoCollectionRequest {
    revision: u64,
    spec: liris::PhotoCollectionSpec,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PhotoExportRequest {
    revision: u64,
    id: String,
    #[serde(default = "default_photo_format")]
    format: liris::PhotoExportFormat,
    #[serde(default, deserialize_with = "present_photo_value")]
    quality: Option<u8>,
}

fn default_photo_format() -> liris::PhotoExportFormat {
    liris::PhotoExportFormat::Png
}

fn present_photo_value<'de, T, D>(deserializer: D) -> Result<Option<T>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    T::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PhotoList {
    revision: u64,
    #[serde(default, deserialize_with = "present_photo_query")]
    query: Option<liris::PhotoQuery>,
    #[serde(default, deserialize_with = "present_string")]
    filter: Option<String>,
}

fn present_photo_query<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<liris::PhotoQuery>, D::Error> {
    liris::PhotoQuery::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewColors {
    revision: u64,
    json: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewOutline {
    revision: u64,
    text: String,
    #[serde(default, deserialize_with = "present_string")]
    format: Option<String>,
    #[serde(default, deserialize_with = "present_string")]
    after: Option<String>,
}

fn decode<T: serde::de::DeserializeOwned>(body: &[u8], message: &str) -> ApiResult<T> {
    serde_json::from_slice(body).map_err(|error| ApiError::invalid(format!("{message}: {error}")))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PdfRecognition {
    revision: u64,
    page: String,
    language: String,
    dpi: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PdfProtect {
    revision: u64,
    #[serde(deserialize_with = "decode_pdf_password")]
    password: liris::PdfPassword,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PdfUnlock {
    revision: u64,
    #[serde(deserialize_with = "decode_pdf_password")]
    password: liris::PdfPassword,
    data: String,
    replace: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PdfSign {
    revision: u64,
    #[serde(deserialize_with = "decode_pdf_password")]
    password: liris::PdfPassword,
    identity: String,
}

fn decode_pdf_password<'de, D>(deserializer: D) -> std::result::Result<liris::PdfPassword, D::Error>
where
    D: serde::Deserializer<'de>,
{
    liris::PdfPassword::read(String::deserialize(deserializer)?).map_err(serde::de::Error::custom)
}

enum SelectionTransfer {
    Copy,
    ExportReview,
    Export,
    Preview,
    Paste,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CopySelectionRequest {
    revision: u64,
    #[serde(default)]
    ids: Vec<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PasteSelectionRequest {
    revision: u64,
    offset: [f64; 2],
    selection: Value,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SimplifyPathRequest {
    revision: u64,
    id: String,
    options: liris::SimplifyPathOptions,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StrokeOutlineRequest {
    revision: u64,
    id: String,
}

enum Post {
    InspectVideoSnapshot,
    CompareVideoSnapshot(
        Option<String>,
        video_snapshot::FrameQuery,
        liris::VideoSnapshotView,
    ),
    DocsCompare(Option<String>, bool),
    MergeRecipients(Option<String>, merge_recipients::Action),
    SlideTimingPreview(Option<String>),
    DocsFind(Option<String>, docs_find::Action),
    ArtworkFind(Option<String>, artwork_find::Action),
    GradientPresets(Option<String>),
    AssetLink(asset_links::Request),
    Recordings(Option<String>, u64),
    RecordingSlate(Option<String>, u64),
    RecordingPreview(Option<String>, u64),
    RecordingProxy(Option<String>, u64),
    Transcripts(Option<String>, u64),
    Episode(Option<String>, u64),
    EpisodeBrand(Option<String>, u64),
    EpisodeThumbnail(Option<String>, u64),
    SculptComponents(Option<String>, u64),
    SculptDense {
        project: Option<String>,
        revision: u64,
        memory: usize,
        import: Option<crate::sculpt_cli::density::ImportOptions>,
    },
    SculptRig(Option<String>, u64),
    SculptModifiers(Option<String>, u64),
    SculptDecal(Option<String>, u64),
    SculptTextureLayersAt(Option<String>),
    SculptTextureRay(Option<String>),
    SculptTextureStackPreview(Option<String>),
    SculptTextureMix(Option<String>, bool),
    SculptGeometry(Option<String>, u64),
    SculptOrganic(Option<String>, u64),
    EpisodeAudio(Option<String>, u64),
    EpisodePublication(Option<String>, u64),
    EpisodeGraphics(Option<String>, u64),
    ProductInsert(Option<String>, u64),
    Speech(Option<String>, u64),
    Preferences(preferences::Request),
    Extension(extensions::Request),
    PluginBounce(plugin_bounce::Import),
    PluginRender(plugin_render::Request),
    PluginAutomation(plugin_bounce::Automation),
    StripSilence(strip_silence::Request),
    PdfBates(bool),
    ProjectSync(project_sync::Request),
    Organizations(organizations::Request),
    PdfRecognize(Option<String>),
    ProjectHandoff(Option<String>),
    RevisionReview(Option<String>, bool),
    RevisionJump(Option<String>),
    FlattenMulticam(Option<String>),
    AudioWindowLink(Option<String>, bool),
    MeasureRoundtrip,
    InspectClapEditorReport,
    NamedVersion(Option<String>),
    SelectionTransfer(Option<String>, SelectionTransfer),
    SimplifyPath(Option<String>, bool),
    PreviewStrokeOutline(Option<String>),
    AudioKeys(Option<String>, bool),
    PointTrack(Option<String>, bool),
    SceneDetection(Option<String>, bool),
    PasteVideoAttributes(Option<String>, bool),
    PreviewClipGrade(Option<String>),
    ExportClipGrade(Option<String>),
    ReadClipGradePreset,
    LevelControls(Option<String>, bool),
    DrawPerspective(Option<String>, bool),
    ArtworkGuides(Option<String>, bool),
    ArtworkView(Option<String>),
    SketchCorner(Option<String>, bool),
    SketchOffset(Option<String>, bool),
    SketchBoundary(Option<String>, bool),
    SketchWindow(Option<String>, SketchWindowAction),
    ActionRecipe(action_recipes::Request),
    PhotoActions(Option<String>),
    PdfUnlock(Option<String>),
    PdfProtect(Option<String>),
    PdfSign(Option<String>),
    PdfVerify(Option<String>),
    PublicationPress {
        project: Option<String>,
        revision: u64,
        options: liris::PublicationPressOptions,
        download: bool,
    },
    RenderQueue(Option<String>),
    EpisodeRender(Option<String>),
    EpisodeDelivery(Option<String>),
    EpisodePackage(Option<String>, u64),
    Aaf(aaf::Request),
    AnimationExchange(animation_exchange::Request),
    New,
    Font {
        preview: bool,
        sample: String,
        axes: liris::FontAxes,
    },
    Inspection(inspection::Request),
    ImportSvg,
    VectorPdf(vector_pdf::Import),
    DrawAnimation(draw_animation::Request),
    InspectIdml(Option<u32>, bool),
    NativeIdmlStories(bool),
    NativeIdmlRendition(u32),
    InspectPenpot,
    SketchDesign(Option<bool>),
    ImportPenpot(bool),
    PlacePenpot(Option<String>, u64, bool, Option<bool>),
    RefreshPenpotLibrary(Option<String>, u64, Option<bool>),
    ImportIdml(bool, bool),
    PlaceIdml(Option<String>, u64, bool, bool),
    PasteToArtboardsPreview(Option<String>),
    PublicationDuplicatePreview(Option<String>),
    PublicationRelinkPreview(Option<String>, u64, String),
    PublicationRelinkBatch(Option<String>, u64, bool),
    FontSession(Option<String>, bool),
    PublicationCachedArtwork(Option<String>, u64, String, Option<String>),
    PublicationCachedArtworkBatch {
        project: Option<String>,
        revision: u64,
        ids: Vec<String>,
        plan: Option<String>,
        proof_page: Option<String>,
    },
    PublicationPackage(Option<String>, bool),
    ImportLayeredPhoto(LayeredFormat),
    ImportRaster(RasterInput),
    ImportDepthPhoto,
    PlaceRaster(RasterInput, Option<String>, PlaceOptions),
    PlaceSmartStack(Option<String>, PlaceOptions),
    SmartObject {
        project: Option<String>,
        id: String,
        revision: u64,
        origin: Option<(f64, f64)>,
    },
    PlaceSequence(Option<String>),
    PlaceMov(Option<String>, MovPlacement),
    PreviewEdit(Option<String>),
    PreviewUnpackComposition(Option<String>),
    PreviewDrawKeyShift(Option<String>),
    PositionVelocity(Option<String>, bool),
    PreviewDrawObjectBlend(Option<String>),
    PreviewRepair(Option<String>),
    PhotoPerspectivePreview(Option<String>),
    PhotoLensPreview(Option<String>),
    Prototype(Option<String>),
    Photos(Option<String>),
    PreviewDevelopment(Option<String>),
    PreviewPhotoMaskRefinement(Option<String>),
    PreviewPhotoMaskEffect(Option<String>),
    StencilPrintProof {
        project: Option<String>,
        png: bool,
    },
    PhotoCollection {
        project: Option<String>,
        export: bool,
    },
    PreviewCatalogSync(Option<String>),
    PreviewCatalogFields(Option<String>),
    ExportPhoto(Option<String>),
    PreviewXmp(Option<String>),
    ExportXmp(Option<String>),
    ExportSlideImages(Option<String>),
    ExportLayerComps(Option<String>),
    PhotoSlides {
        project: Option<String>,
        export: bool,
    },
    PhotoPrint {
        project: Option<String>,
        pdf: bool,
    },
    PhotoContactSheet {
        project: Option<String>,
        output: ContactOutput,
    },
    PreviewColors(Option<String>),
    PreviewOutline(Option<String>),
    ImportAudio(AudioFormat),
    ImportMidi(liris::MidiSplitMode),
    MidiInfo(liris::MidiSplitMode),
    PlaceMidi(Option<String>, MidiPlacement),
    SetBeatSample(Option<String>, BeatSampleRequest),
    RecordAudio(Option<String>, audio_recording::RecordingRequest),
    CorrectTakeTiming(Option<String>, bool),
    ImportMov,
    ImportMp4,
    ImportOtio,
    InspectTimeline,
    ImportTimeline(bool),
    ImportTxt,
    ImportDocx,
    ImportIndexedDocx,
    ImportOdt,
    ImportRtf,
    ImportLegacyDoc,
    ImportPptx,
    ImportPotx,
    ImportPpsx,
    ImportOds,
    ImportXlsm {
        without_charts: bool,
        without_tables: bool,
        preserve_vba: bool,
    },
    ImportXlsx {
        without_charts: bool,
        without_tables: bool,
    },
    ImportDelimited(Delimiter),
    ImportSheet(Delimiter, Option<String>, SheetImport),
    ImportMesh(MeshInput),
    ApplyMaterial(Option<String>),
    MaterialSbs {
        project: Option<String>,
        revision: u64,
        preview: bool,
        loss: bool,
    },
    SketchDxf {
        dwg: bool,
        project: Option<String>,
        revision: u64,
        preview: bool,
        allow_loss: bool,
    },
    PlaceMesh(MeshInput, Option<String>, u64),
    SculptDetailSource {
        project: Option<String>,
        revision: u64,
        name: Option<String>,
    },
    SetTexture(Option<String>, TextureUpload),
    SculptEnvironment(Option<String>, u64, String),
    SculptPath(Option<String>, u64),
    SculptPhysics(Option<String>, u64),
    SetMeshMap(Option<String>, MeshMapRequest),
    PlaceAudio(AudioFormat, Option<String>, WavPlacement),
    Edit(Option<String>, Edit),
}

enum Edit {
    Apply,
    Undo,
    Redo,
}

#[derive(Clone, Copy)]
enum SketchWindowAction {
    Read,
    PreviewMove,
    ApplyMove,
}

impl Post {
    fn from_path(path: &str, query: Option<&str>) -> ApiResult<Self> {
        let (project, endpoint) = project_route(path);
        if path == "/inspect-video-frame-snapshot" {
            if query.is_some() {
                return Err(ApiError::invalid("Supply one local snapshot JSON file"));
            }
            return Ok(Self::InspectVideoSnapshot);
        }
        if endpoint == "compare-video-frame-snapshot" {
            let (frame, view) = video_snapshot::FrameQuery::parse(query, true)?;
            return Ok(Self::CompareVideoSnapshot(
                project.map(str::to_owned),
                frame,
                view.expect("comparison view"),
            ));
        }
        if matches!(endpoint, "preview-take-timing" | "correct-take-timing") {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Take timing options belong in the request body",
                ));
            }
            return Ok(Self::CorrectTakeTiming(
                project.map(str::to_owned),
                endpoint == "correct-take-timing",
            ));
        }
        if path == "/inspect-clap-editor-report" {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Choose one local editor review JSON file",
                ));
            }
            return Ok(Self::InspectClapEditorReport);
        }
        if path == "/measure-roundtrip" {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Round-trip options belong in the request body",
                ));
            }
            return Ok(Self::MeasureRoundtrip);
        }
        if matches!(endpoint, "preview-pdf-bates" | "export-pdf-bates") {
            if project.is_some() || query.is_some() {
                return Err(ApiError::invalid("Bates sets take a global JSON request"));
            }
            return Ok(Self::PdfBates(endpoint == "export-pdf-bates"));
        }
        if let Some(action) = match endpoint {
            "find-artwork-text" => Some(artwork_find::Action::Find),
            "preview-artwork-replace" => Some(artwork_find::Action::Preview),
            "replace-artwork-text" => Some(artwork_find::Action::Replace),
            _ => None,
        } {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Artwork find and replace takes JSON options",
                ));
            }
            return Ok(Self::ArtworkFind(project.map(str::to_owned), action));
        }
        if let Some(action) = match endpoint {
            "find-report" => Some(docs_find::Action::Find),
            "preview-replace-report" => Some(docs_find::Action::Preview),
            "replace-report" => Some(docs_find::Action::Replace),
            _ => None,
        } {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Report find and replace takes JSON options",
                ));
            }
            return Ok(Self::DocsFind(project.map(str::to_owned), action));
        }
        if matches!(endpoint, "compare-docs" | "accept-docs-comparison") {
            if query.is_some() {
                return Err(ApiError::invalid("Document comparison takes JSON options"));
            }
            return Ok(Self::DocsCompare(
                project.map(str::to_owned),
                endpoint == "accept-docs-comparison",
            ));
        }
        if endpoint == "gradient-presets" {
            if query.is_some() {
                return Err(ApiError::invalid("Gradient preset edits take JSON options"));
            }
            return Ok(Self::GradientPresets(project.map(str::to_owned)));
        }
        if let Some(request) = organizations::Request::parse(project, endpoint, query) {
            return request.map(Self::Organizations);
        }
        if let Some(request) = project_sync::Request::parse(project, endpoint, query) {
            return request.map(Self::ProjectSync);
        }
        if let Some(request) = extensions::Request::parse(project, endpoint, query) {
            return request.map(Self::Extension);
        }
        if matches!(endpoint, "preview-strip-silence" | "strip-silence") {
            return strip_silence::Request::parse(project, endpoint, query).map(Self::StripSilence);
        }
        if matches!(
            endpoint,
            "plugin-automation-read"
                | "plugin-automation-export"
                | "plugin-automation-transfer-preview"
                | "plugin-automation-transfer"
        ) {
            return plugin_bounce::Automation::parse(project, endpoint, query)
                .map(Self::PluginAutomation);
        }
        if let Some(request) = plugin_render::Request::parse(project, endpoint, query) {
            return request.map(Self::PluginRender);
        }
        if matches!(
            endpoint,
            "plugin-bounce-preview" | "plugin-bounce-import" | "plugin-bounce-audition"
        ) {
            return plugin_bounce::Import::parse(project, endpoint, query).map(Self::PluginBounce);
        }
        if matches!(
            endpoint,
            "pdf-protect" | "pdf-unlock" | "pdf-sign" | "pdf-signatures"
        ) {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "PDF password operations take JSON and no query options",
                ));
            }
            let project = project.map(str::to_owned);
            return Ok(match endpoint {
                "pdf-protect" => Self::PdfProtect(project),
                "pdf-sign" => Self::PdfSign(project),
                "pdf-signatures" => Self::PdfVerify(project),
                _ => Self::PdfUnlock(project),
            });
        }
        if endpoint == "recording-proxy" {
            return Ok(Self::RecordingProxy(
                project.map(str::to_owned),
                required_revision(query, "Recording proxy")?,
            ));
        }
        if endpoint == "recording-slate" {
            return Ok(Self::RecordingSlate(
                project.map(str::to_owned),
                required_revision(query, "Recording slate")?,
            ));
        }
        if endpoint == "recordings" {
            return Ok(Self::Recordings(
                project.map(str::to_owned),
                required_revision(query, "Linked recordings")?,
            ));
        }
        if endpoint == "recording-preview" {
            return Ok(Self::RecordingPreview(
                project.map(str::to_owned),
                required_revision(query, "Recording preview")?,
            ));
        }
        if endpoint == "transcripts" {
            return Ok(Self::Transcripts(
                project.map(str::to_owned),
                required_revision(query, "Recording transcripts")?,
            ));
        }
        if endpoint == "episode-audio" {
            return Ok(Self::EpisodeAudio(
                project.map(str::to_owned),
                required_revision(query, "Episode audio")?,
            ));
        }
        if endpoint == "episode-thumbnail" {
            return Ok(Self::EpisodeThumbnail(
                project.map(str::to_owned),
                required_revision(query, "Episode thumbnail")?,
            ));
        }
        if endpoint == "sculpt-physics" {
            return Ok(Self::SculptPhysics(
                project.map(str::to_owned),
                required_revision(query, "Sculpt physics bake")?,
            ));
        }
        if endpoint == "sculpt-path" {
            return Ok(Self::SculptPath(
                project.map(str::to_owned),
                required_revision(query, "Sculpt path render")?,
            ));
        }
        if endpoint == "sculpt-environment" {
            let (revision, mut fields) = revision_query_fields(query, "Sculpt environment")?;
            let setup = fields
                .remove("setup")
                .ok_or_else(|| ApiError::invalid("Sculpt environment requires a setup ID"))?;
            if !fields.is_empty() {
                return Err(ApiError::invalid("Unknown Sculpt environment query field"));
            }
            return Ok(Self::SculptEnvironment(
                project.map(str::to_owned),
                revision,
                setup,
            ));
        }
        if endpoint == "sculpt-organic" {
            return Ok(Self::SculptOrganic(
                project.map(str::to_owned),
                required_revision(query, "Sculpt brush")?,
            ));
        }
        if endpoint == "sculpt-texture-ray" {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Projected texture lookup takes JSON options.",
                ));
            }
            return Ok(Self::SculptTextureRay(project.map(str::to_owned)));
        }
        if endpoint == "sculpt-texture-layers-at" {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Texture layer lookup takes JSON options.",
                ));
            }
            return Ok(Self::SculptTextureLayersAt(project.map(str::to_owned)));
        }
        if endpoint == "sculpt-decal" {
            return Ok(Self::SculptDecal(
                project.map(str::to_owned),
                required_revision(query, "Sculpt decal preview")?,
            ));
        }
        if endpoint == "sculpt-modifiers" {
            return Ok(Self::SculptModifiers(
                project.map(str::to_owned),
                required_revision(query, "Sculpt modifiers")?,
            ));
        }
        if matches!(
            endpoint,
            "sculpt-density-preflight" | "sculpt-density-import"
        ) {
            let (revision, mut fields) = revision_query_fields(query, "Dense Sculpt mesh")?;
            let invalid = || {
                ApiError::invalid(
                    "Expected dense mesh revision, optional memory, and reviewed import options",
                )
            };
            let memory = fields
                .remove("memory")
                .map(|value| value.parse::<usize>().map_err(|_| invalid()))
                .transpose()?
                .unwrap_or(liris::sculpt_density::DENSE_MEMORY_DEFAULT_MIB);
            let import = if endpoint == "sculpt-density-import" {
                Some(crate::sculpt_cli::density::ImportOptions {
                    id: fields.remove("id").ok_or_else(invalid)?,
                    name: fields.remove("name").ok_or_else(invalid)?,
                    sha256: fields.remove("sha256").ok_or_else(invalid)?,
                })
            } else {
                None
            };
            if !fields.is_empty() {
                return Err(invalid());
            }
            return Ok(Self::SculptDense {
                project: project.map(str::to_owned),
                revision,
                memory,
                import,
            });
        }
        if endpoint == "sculpt-components" {
            return Ok(Self::SculptComponents(
                project.map(str::to_owned),
                required_revision(query, "Sculpt components")?,
            ));
        }
        if endpoint == "sculpt-geometry" {
            return Ok(Self::SculptGeometry(
                project.map(str::to_owned),
                required_revision(query, "Sculpt geometry nodes")?,
            ));
        }
        if endpoint == "sculpt-rig" {
            return Ok(Self::SculptRig(
                project.map(str::to_owned),
                required_revision(query, "Sculpt rig")?,
            ));
        }
        if endpoint == "brand-kit" {
            return Ok(Self::EpisodeBrand(
                project.map(str::to_owned),
                required_revision(query, "Brand kit")?,
            ));
        }
        if endpoint == "episode" {
            return Ok(Self::Episode(
                project.map(str::to_owned),
                required_revision(query, "Episode review")?,
            ));
        }
        if endpoint == "episode-publication" {
            return Ok(Self::EpisodePublication(
                project.map(str::to_owned),
                required_revision(query, "Episode publication")?,
            ));
        }
        if endpoint == "episode-graphics" {
            return Ok(Self::EpisodeGraphics(
                project.map(str::to_owned),
                required_revision(query, "Episode graphics")?,
            ));
        }
        if endpoint == "product-insert" {
            return Ok(Self::ProductInsert(
                project.map(str::to_owned),
                required_revision(query, "Sculpt product insert")?,
            ));
        }
        if endpoint == "speech" {
            return Ok(Self::Speech(
                project.map(str::to_owned),
                required_revision(query, "Transcript selections")?,
            ));
        }
        if endpoint == "episode-render" {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Episode render operations take JSON options",
                ));
            }
            return Ok(Self::EpisodeRender(project.map(str::to_owned)));
        }
        if endpoint == "episode-delivery" {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Episode delivery verification takes JSON options",
                ));
            }
            return Ok(Self::EpisodeDelivery(project.map(str::to_owned)));
        }
        if endpoint == "episode-package" {
            return Ok(Self::EpisodePackage(
                project.map(str::to_owned),
                required_revision(query, "Episode package")?,
            ));
        }
        if let Some(request) = asset_links::Request::parse(project, endpoint, query) {
            return request.map(Self::AssetLink);
        }
        if let Some(request) = preferences::Request::new(project, endpoint, query) {
            return request.map(Self::Preferences);
        }
        if endpoint == "pdf-recognize" {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "PDF recognition takes JSON and no query options",
                ));
            }
            return Ok(Self::PdfRecognize(project.map(str::to_owned)));
        }
        if endpoint == "project-handoff" {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Handoff note edits take a guarded JSON body",
                ));
            }
            return Ok(Self::ProjectHandoff(project.map(str::to_owned)));
        }
        if let Some(action) = match endpoint {
            "read-sketch-window" => Some(SketchWindowAction::Read),
            "preview-sketch-window-move" => Some(SketchWindowAction::PreviewMove),
            "apply-sketch-window-move" => Some(SketchWindowAction::ApplyMove),
            _ => None,
        } {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Sketch window actions take a guarded JSON body",
                ));
            }
            return Ok(Self::SketchWindow(project.map(str::to_owned), action));
        }
        if matches!(
            endpoint,
            "preview-sketch-boundary" | "apply-sketch-boundary"
        ) {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Sketch boundary edits take a guarded JSON body",
                ));
            }
            return Ok(Self::SketchBoundary(
                project.map(str::to_owned),
                endpoint == "preview-sketch-boundary",
            ));
        }
        if matches!(endpoint, "preview-sketch-offset" | "apply-sketch-offset") {
            if query.is_some() {
                return Err(ApiError::invalid("Sketch offsets take a guarded JSON body"));
            }
            return Ok(Self::SketchOffset(
                project.map(str::to_owned),
                endpoint == "preview-sketch-offset",
            ));
        }
        if matches!(endpoint, "preview-sketch-corner" | "apply-sketch-corner") {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Sketch corner treatments take a guarded JSON body",
                ));
            }
            return Ok(Self::SketchCorner(
                project.map(str::to_owned),
                endpoint == "preview-sketch-corner",
            ));
        }
        if endpoint == "edit-artwork-view" {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Saved artwork view edits take a guarded JSON body",
                ));
            }
            return Ok(Self::ArtworkView(project.map(str::to_owned)));
        }
        if matches!(endpoint, "preview-guide-snap" | "edit-layout-guides") {
            if query.is_some() {
                return Err(ApiError::invalid("Layout guides take a guarded JSON body"));
            }
            return Ok(Self::ArtworkGuides(
                project.map(str::to_owned),
                endpoint == "preview-guide-snap",
            ));
        }
        if matches!(
            endpoint,
            "preview-draw-perspective" | "edit-draw-perspective"
        ) {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Draw perspective takes a guarded JSON body",
                ));
            }
            return Ok(Self::DrawPerspective(
                project.map(str::to_owned),
                endpoint == "preview-draw-perspective",
            ));
        }
        if matches!(endpoint, "preview-level-control" | "edit-level-controls") {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Audio level controls take a guarded JSON body",
                ));
            }
            return Ok(Self::LevelControls(
                project.map(str::to_owned),
                endpoint == "preview-level-control",
            ));
        }
        if endpoint == "export-clip-grade" && query.is_none() {
            return Ok(Self::ExportClipGrade(project.map(str::to_owned)));
        }
        if endpoint == "read-clip-grade-preset" && query.is_none() {
            return Ok(Self::ReadClipGradePreset);
        }
        if endpoint == "preview-clip-grade" && query.is_none() {
            return Ok(Self::PreviewClipGrade(project.map(str::to_owned)));
        }
        if matches!(endpoint, "preview-paste-attributes" | "paste-attributes") && query.is_none() {
            return Ok(Self::PasteVideoAttributes(
                project.map(str::to_owned),
                endpoint == "paste-attributes",
            ));
        }
        if matches!(
            endpoint,
            "preview-scene-detection" | "apply-scene-detection"
        ) {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Scene detection takes a guarded JSON body",
                ));
            }
            return Ok(Self::SceneDetection(
                project.map(str::to_owned),
                endpoint == "preview-scene-detection",
            ));
        }
        if matches!(
            endpoint,
            "preview-position-velocity" | "apply-position-velocity"
        ) {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Position velocity takes a revision-guarded JSON body",
                ));
            }
            return Ok(Self::PositionVelocity(
                project.map(str::to_owned),
                endpoint == "apply-position-velocity",
            ));
        }
        if matches!(endpoint, "preview-point-track" | "apply-point-track") {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Point tracking uses a revision-guarded JSON body",
                ));
            }
            return Ok(Self::PointTrack(
                project.map(str::to_owned),
                endpoint == "preview-point-track",
            ));
        }
        if matches!(endpoint, "preview-audio-keys" | "bake-audio-keys") {
            if query.is_some() {
                return Err(ApiError::invalid("Audio keys take a guarded JSON body"));
            }
            return Ok(Self::AudioKeys(
                project.map(str::to_owned),
                endpoint == "preview-audio-keys",
            ));
        }
        if endpoint == "preview-outline-stroke" {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Stroke outlines take a guarded JSON body",
                ));
            }
            return Ok(Self::PreviewStrokeOutline(project.map(str::to_owned)));
        }
        if matches!(endpoint, "preview-simplify-path" | "simplify-path") {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Path simplification takes a guarded JSON body",
                ));
            }
            return Ok(Self::SimplifyPath(
                project.map(str::to_owned),
                endpoint == "preview-simplify-path",
            ));
        }
        if let Some(action) = match endpoint {
            "copy-selection" => Some(SelectionTransfer::Copy),
            "preview-selection-export" => Some(SelectionTransfer::ExportReview),
            "export-selection" => Some(SelectionTransfer::Export),
            "preview-paste" => Some(SelectionTransfer::Preview),
            "paste-selection" => Some(SelectionTransfer::Paste),
            _ => None,
        } {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Selection transfer takes a guarded JSON body",
                ));
            }
            return Ok(Self::SelectionTransfer(project.map(str::to_owned), action));
        }
        if endpoint == "project-version" {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Named version edits take a guarded JSON body",
                ));
            }
            return Ok(Self::NamedVersion(project.map(str::to_owned)));
        }
        if matches!(endpoint, "preview-link-windows" | "link-windows") {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Linking recorder windows takes a guarded JSON body",
                ));
            }
            return Ok(Self::AudioWindowLink(
                project.map(str::to_owned),
                endpoint == "preview-link-windows",
            ));
        }
        if endpoint == "flatten-multicam" {
            if query.is_some() {
                return Err(ApiError::invalid(
                    "Flatten multicam takes a guarded JSON body",
                ));
            }
            return Ok(Self::FlattenMulticam(project.map(str::to_owned)));
        }
        if endpoint == "jump-revision" {
            if query.is_some() {
                return Err(ApiError::invalid("Revision jumps take a guarded JSON body"));
            }
            return Ok(Self::RevisionJump(project.map(str::to_owned)));
        }
        if matches!(endpoint, "revision-comment" | "revert-revision-layer") {
            if query.is_some() {
                return Err(ApiError::invalid("Revision edits take a guarded JSON body"));
            }
            return Ok(Self::RevisionReview(
                project.map(str::to_owned),
                endpoint == "revision-comment",
            ));
        }
        if endpoint == "photo-actions" {
            if query.is_some() {
                return Err(ApiError::invalid("Photo actions take a guarded JSON body"));
            }
            return Ok(Self::PhotoActions(project.map(str::to_owned)));
        }
        if let Some(request) = action_recipes::Request::parse(project, endpoint, query) {
            return request.map(Self::ActionRecipe);
        }
        if matches!(
            endpoint,
            "inspection-preflight"
                | "inspection-capture"
                | "inspection-verify"
                | "inspection-hypothesis"
        ) {
            return inspection::Request::parse(project, endpoint, query).map(Self::Inspection);
        }
        if endpoint == "render-queue" {
            if query.is_some() {
                return Err(ApiError::invalid("render queue actions take JSON"));
            }
            return Ok(Self::RenderQueue(project.map(str::to_owned)));
        }

        if let Some(request) = animation_exchange::Request::from_route(path, query) {
            return request.map(Self::AnimationExchange);
        }
        if let Some(request) = aaf::Request::global(path, query) {
            return request.map(Self::Aaf);
        }
        match path {
            "/new" => Ok(Self::New),
            "/inspect-font" | "/preview-font.svg" if query.is_none() => Ok(Self::Font {
                preview: path == "/preview-font.svg",
                sample: liris::FONT_DEFAULT_SAMPLE.to_owned(),
                axes: liris::FontAxes::default(),
            }),
            "/inspect-font" | "/preview-font.svg" => Err(ApiError::invalid(
                "Font endpoints take headers and no query options",
            )),
            "/import" => Ok(Self::ImportSvg),
            "/inspect-draw-animation" | "/import-draw-animation" => {
                draw_animation::Request::global(path, query).map(Self::DrawAnimation)
            }
            "/inspect-vector-pdf" | "/import-vector-pdf" => {
                vector_pdf::source(path, query).map(Self::VectorPdf)
            }
            "/inspect-sketch" if query.is_none() => Ok(Self::SketchDesign(None)),
            "/inspect-sketch" => Err(ApiError::invalid(
                "Sketch input preflight takes no query options",
            )),
            "/import-sketch" => match query {
                None | Some("allow_loss=false") => Ok(Self::SketchDesign(Some(false))),
                Some("allow_loss=true") => Ok(Self::SketchDesign(Some(true))),
                _ => Err(ApiError::invalid(
                    "Sketch import accepts only allow_loss=true or allow_loss=false",
                )),
            },
            "/inspect-penpot" if query.is_none() => Ok(Self::InspectPenpot),
            "/inspect-penpot" => Err(ApiError::invalid(
                "Penpot input preflight takes no query options",
            )),
            "/import-penpot" => {
                let allow_loss = match query {
                    None | Some("allow_loss=false") => false,
                    Some("allow_loss=true") => true,
                    _ => {
                        return Err(ApiError::invalid(
                            "Penpot import accepts only allow_loss=true or allow_loss=false",
                        ));
                    }
                };
                Ok(Self::ImportPenpot(allow_loss))
            }
            "/inspect-idml" => match query {
                None => Ok(Self::InspectIdml(None, false)),
                Some("recover=true") => Ok(Self::InspectIdml(None, true)),
                Some(query) => {
                    let page = query.strip_prefix("page=").ok_or_else(|| {
                        ApiError::invalid(
                            "InDesign inspection takes a single page=N or recover=true option",
                        )
                    })?;
                    let page =
                        crate::canvas::idml::preview_page(page).map_err(ApiError::invalid)?;
                    Ok(Self::InspectIdml(Some(page), false))
                }
            },
            "/export-indd-rendition" => {
                let graphic = query
                    .and_then(|query| query.strip_prefix("graphic="))
                    .ok_or_else(|| {
                        ApiError::invalid("Cached rendition export requires one graphic UID")
                    })?;
                let uid = crate::canvas::idml::graphic_uid(graphic).map_err(ApiError::invalid)?;
                Ok(Self::NativeIdmlRendition(uid))
            }
            "/inspect-indd-stories" if query.is_none() => Ok(Self::NativeIdmlStories(false)),
            "/import-indd-stories" if query == Some("allow_loss=true") => {
                Ok(Self::NativeIdmlStories(true))
            }
            "/inspect-indd-stories" | "/import-indd-stories" => Err(ApiError::invalid(
                "Native story inspection takes no options. Creating a new project requires allow_loss=true.",
            )),
            "/import-idml" => {
                let (allow_loss, recover) = idml_import_options(query)?;
                Ok(Self::ImportIdml(allow_loss, recover))
            }
            "/import-ora" | "/import-psd" | "/import-psb" => {
                let format = LayeredFormat::parse(&path["/import-".len()..])
                    .expect("known layered image format");
                if query.is_some() {
                    return Err(ApiError::invalid(format!(
                        "{} import does not take query options",
                        format.label()
                    )));
                }
                Ok(Self::ImportLayeredPhoto(format))
            }
            "/import-depth-photo" if query.is_none() => Ok(Self::ImportDepthPhoto),
            "/import-png" if query.is_none() => Ok(Self::ImportRaster(RasterInput::Png)),
            "/import-jpeg" if query.is_none() => Ok(Self::ImportRaster(RasterInput::Jpeg)),
            "/import-jpeg" => Err(ApiError::invalid("JPEG import does not take query options")),
            "/import-png" => Err(ApiError::invalid("PNG import does not take query options")),
            "/import-txt" if query.is_none() => Ok(Self::ImportTxt),
            "/import-txt" => Err(ApiError::invalid("TXT import does not take query options")),
            "/import-csv" if query.is_none() => Ok(Self::ImportDelimited(Delimiter::Csv)),
            "/import-tsv" if query.is_none() => Ok(Self::ImportDelimited(Delimiter::Tsv)),
            "/import-csv" | "/import-tsv" => Err(ApiError::invalid(
                "Delimited import does not take query options",
            )),
            "/import-ods" if query.is_none() => Ok(Self::ImportOds),
            "/import-ods" => Err(ApiError::invalid("ODS import does not take query options")),
            "/import-xlsx" | "/import-xlsm" => {
                let xlsm = path == "/import-xlsm";
                let mut preserve_vba = false;
                let mut without_charts = false;
                let mut without_tables = false;
                if let Some(query) = query {
                    for flag in query.split('&') {
                        match flag {
                            "without_charts=true" if !without_charts => without_charts = true,
                            "without_tables=true" if !without_tables => without_tables = true,
                            "preserve_vba=true" if xlsm && !preserve_vba => preserve_vba = true,
                            _ => {
                                return Err(ApiError::invalid(
                                    "Workbook import accepts without_charts=true and without_tables=true. Only XLSM accepts preserve_vba=true.",
                                ));
                            }
                        }
                    }
                }
                Ok(if xlsm {
                    Self::ImportXlsm {
                        without_charts,
                        without_tables,
                        preserve_vba,
                    }
                } else {
                    Self::ImportXlsx {
                        without_charts,
                        without_tables,
                    }
                })
            }
            "/import-pptx" if query.is_none() => Ok(Self::ImportPptx),
            "/import-potx" if query.is_none() => Ok(Self::ImportPotx),
            "/import-ppsx" if query.is_none() => Ok(Self::ImportPpsx),
            "/import-pptx" | "/import-potx" | "/import-ppsx" => Err(ApiError::invalid(
                "PowerPoint import does not take query options",
            )),
            "/import-docx" if query.is_none() => Ok(Self::ImportDocx),
            "/import-index-docx" if query.is_none() => Ok(Self::ImportIndexedDocx),
            "/import-odt" if query.is_none() => Ok(Self::ImportOdt),
            "/import-rtf" if query.is_none() => Ok(Self::ImportRtf),
            "/import-doc" if query.is_none() => Ok(Self::ImportLegacyDoc),
            "/import-docx" | "/import-odt" | "/import-rtf" | "/import-doc" => Err(
                ApiError::invalid("Document import does not take query options"),
            ),
            "/import-animated-scene-glb" => {
                let fps = query
                    .map(|query| {
                        let value = query
                            .strip_prefix("fps=")
                            .filter(|text| !text.contains('&'))
                            .ok_or_else(|| {
                                ApiError::invalid("Animated GLB import accepts only fps")
                            })?;
                        let text = decode_form_query_field(value, "animated GLB")?;
                        crate::sculpt_cli::animated_glb_import_rate(&text)
                            .map_err(ApiError::invalid)
                    })
                    .transpose()?;
                Ok(Self::ImportMesh(MeshInput::AnimatedSceneGlb(fps)))
            }
            "/import-scene-glb" if query.is_none() => Ok(Self::ImportMesh(MeshInput::SceneGlb)),
            "/import-scene-glb" => Err(ApiError::invalid(
                "Scene GLB import does not take query options",
            )),
            "/import-glb" if query.is_none() => Ok(Self::ImportMesh(MeshInput::Glb)),
            "/import-glb" => Err(ApiError::invalid("GLB import does not take query options")),
            "/import-obj" if query.is_none() => Ok(Self::ImportMesh(MeshInput::Obj)),
            "/import-obj" => Err(ApiError::invalid("OBJ import does not take query options")),
            "/import-midi" | "/midi-info" => {
                let mut fields = midi_query(query)?;
                let split = midi_split(&mut fields)?;
                if !fields.is_empty() {
                    return Err(ApiError::invalid(
                        "MIDI import and preview accept only split",
                    ));
                }
                Ok(if path == "/import-midi" {
                    Self::ImportMidi(split)
                } else {
                    Self::MidiInfo(split)
                })
            }
            "/import-wav" if query.is_none() => Ok(Self::ImportAudio(AudioFormat::Wav)),
            "/import-aiff" if query.is_none() => Ok(Self::ImportAudio(AudioFormat::Aiff)),
            "/import-flac" if query.is_none() => Ok(Self::ImportAudio(AudioFormat::Flac)),
            "/import-m4a" if query.is_none() => Ok(Self::ImportAudio(AudioFormat::M4a)),
            "/import-mov" if query.is_none() => Ok(Self::ImportMov),
            "/import-mp4" if query.is_none() => Ok(Self::ImportMp4),
            "/import-otio" if query.is_none() => Ok(Self::ImportOtio),
            "/read-timeline" if query.is_none() => Ok(Self::InspectTimeline),
            "/import-timeline" => match query {
                None => Ok(Self::ImportTimeline(false)),
                Some("allow_loss=true") => Ok(Self::ImportTimeline(true)),
                _ => Err(ApiError::invalid(
                    "Timeline import accepts only allow_loss=true",
                )),
            },
            "/import-wav" => Err(ApiError::invalid("WAV import does not take query options")),
            _ => {
                let (id, operation) = project_route(path);
                if matches!(operation, "publication-press" | "publication-press.pdf") {
                    let (revision, options) = parse_publication_press(query)?;
                    return Ok(Self::PublicationPress {
                        project: id.map(str::to_owned),
                        revision,
                        options,
                        download: operation == "publication-press.pdf",
                    });
                }
                if operation == "replace-draw-animation" {
                    return draw_animation::Request::replace(id, query).map(Self::DrawAnimation);
                }
                if operation == "place-vector-pdf" {
                    return vector_pdf::place(id, query).map(Self::VectorPdf);
                }
                if matches!(
                    operation,
                    "refresh-penpot-library" | "inspect-penpot-refresh"
                ) {
                    let (revision, fields) =
                        revision_query_fields(query, "Penpot library refresh")?;
                    let allow_loss = penpot_loss(fields, operation == "refresh-penpot-library")?;
                    return Ok(Self::RefreshPenpotLibrary(
                        id.map(str::to_owned),
                        revision,
                        allow_loss,
                    ));
                }
                if matches!(operation, "place-penpot" | "inspect-penpot-place") {
                    let (revision, mut fields) = revision_query_fields(query, "Penpot placement")?;
                    let library_only = penpot_flag(fields.remove("library_only"), "library_only")?;
                    let allow_loss = penpot_loss(fields, operation == "place-penpot")?;
                    return Ok(Self::PlacePenpot(
                        id.map(str::to_owned),
                        revision,
                        library_only,
                        allow_loss,
                    ));
                }
                if matches!(operation, "preview-font-session" | "export-font-session")
                    && query.is_none()
                {
                    return Ok(Self::FontSession(
                        id.map(str::to_owned),
                        operation == "export-font-session",
                    ));
                }
                if matches!(
                    operation,
                    "preview-publication-relink-batch" | "apply-publication-relink-batch"
                ) {
                    let revision = required_revision(query, "Artwork batch review")?;
                    return Ok(Self::PublicationRelinkBatch(
                        id.map(str::to_owned),
                        revision,
                        operation == "apply-publication-relink-batch",
                    ));
                }
                if matches!(
                    operation,
                    "preview-publication-package" | "export-publication-package"
                ) {
                    if query.is_some() {
                        return Err(ApiError::invalid(
                            "Publication package requests take JSON options",
                        ));
                    }
                    return Ok(Self::PublicationPackage(
                        id.map(str::to_owned),
                        operation == "export-publication-package",
                    ));
                }
                if matches!(
                    operation,
                    "preview-native-cached-batch" | "place-native-cached-batch"
                ) {
                    let (revision, mut fields) =
                        revision_query_fields(query, "Native artwork batch")?;
                    let ids = fields
                        .remove("slots")
                        .filter(|raw| !raw.is_empty() && raw.len() <= 1032)
                        .ok_or_else(|| ApiError::invalid("Supply explicit artwork slot IDs"))?
                        .split(',')
                        .map(str::to_owned)
                        .collect();
                    let plan = fields.remove("plan");
                    let proof_page = fields.remove("proof_page");
                    let apply = operation == "place-native-cached-batch";
                    let valid = if apply {
                        proof_page.is_none()
                            && plan.as_ref().is_some_and(|value| {
                                value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
                            })
                    } else {
                        plan.is_none()
                            && proof_page
                                .as_deref()
                                .is_none_or(liris::Artboard::is_valid_id)
                    };
                    if !valid || !fields.is_empty() {
                        return Err(ApiError::invalid(
                            "Review the slots before applying the same revision with its plan",
                        ));
                    }
                    return Ok(Self::PublicationCachedArtworkBatch {
                        project: id.map(str::to_owned),
                        revision,
                        ids,
                        plan,
                        proof_page,
                    });
                }
                if matches!(
                    operation,
                    "preview-native-cached-artwork" | "place-native-cached-artwork"
                ) {
                    let (revision, mut fields) =
                        revision_query_fields(query, "Native cached artwork")?;
                    let slot = fields
                        .remove("slot")
                        .filter(|value| !value.is_empty() && value.len() <= 96)
                        .ok_or_else(|| ApiError::invalid("Supply one verified artwork slot"))?;
                    let plan = fields.remove("plan");
                    let valid_plan = if operation == "place-native-cached-artwork" {
                        plan.as_ref().is_some_and(|token| {
                            token.len() == 64 && token.bytes().all(|c| c.is_ascii_hexdigit())
                        })
                    } else {
                        plan.is_none()
                    };
                    if !fields.is_empty() || !valid_plan {
                        return Err(ApiError::invalid(
                            "Supply revision, artwork slot and a reviewed plan only when placing",
                        ));
                    }
                    return Ok(Self::PublicationCachedArtwork(
                        id.map(str::to_owned),
                        revision,
                        slot,
                        plan,
                    ));
                }
                if operation == "publication-relink.png" {
                    let (revision, mut fields) =
                        revision_query_fields(query, "Publication artwork preview")?;
                    let slot = fields
                        .remove("slot")
                        .ok_or_else(|| ApiError::invalid("Missing artwork slot"))?;
                    if slot.len() > 96 || !fields.is_empty() {
                        return Err(ApiError::invalid(
                            "Publication artwork preview accepts one slot and revision",
                        ));
                    }
                    return Ok(Self::PublicationRelinkPreview(
                        id.map(str::to_owned),
                        revision,
                        slot,
                    ));
                }
                if operation == "place-idml" {
                    let (revision, mut fields) = revision_query_fields(query, "IDML placement")?;
                    let recover = idml_recovery(fields.remove("recover").as_deref())?;
                    return Ok(Self::PlaceIdml(
                        id.map(str::to_owned),
                        revision,
                        idml_loss_fields(fields)?,
                        recover,
                    ));
                }
                if matches!(
                    operation,
                    "record-pcm" | "record-midi" | "preview-record-midi"
                ) {
                    return Ok(Self::RecordAudio(
                        id.map(str::to_owned),
                        audio_recording::RecordingRequest::parse(operation, query)?,
                    ));
                }
                if matches!(
                    operation,
                    "preview-sketch.dxf"
                        | "import-sketch.dxf"
                        | "preview-sketch.dwg"
                        | "import-sketch.dwg"
                ) {
                    let dwg = operation.ends_with(".dwg");
                    let preview = operation.starts_with("preview-");
                    let label = if dwg { "DWG exchange" } else { "DXF exchange" };
                    let (revision, allow_loss) = dxf_query(query, !preview, label)?;
                    return Ok(Self::SketchDxf {
                        dwg,
                        project: id.map(str::to_owned),
                        revision,
                        preview,
                        allow_loss,
                    });
                }
                if matches!(operation, "preview-material.sbs" | "import-material.sbs") {
                    let preview = operation == "preview-material.sbs";
                    let (revision, loss) = sbs::query(query, !preview)?;
                    return Ok(Self::MaterialSbs {
                        project: id.map(str::to_owned),
                        revision,
                        preview,
                        loss,
                    });
                }
                if operation == "apply-material" {
                    if query.is_some() {
                        return Err(ApiError::invalid("Material application takes JSON options"));
                    }
                    return Ok(Self::ApplyMaterial(id.map(str::to_owned)));
                }
                if operation == "set-mesh-map" {
                    return Ok(Self::SetMeshMap(
                        id.map(str::to_owned),
                        parse_mesh_map_request(query)?,
                    ));
                }
                if operation == "set-texture" {
                    return Ok(Self::SetTexture(
                        id.map(str::to_owned),
                        parse_texture_query(query, TextureQueryKind::Upload)?,
                    ));
                }
                if matches!(operation, "set-detail-source" | "clear-detail-source") {
                    let (revision, mut fields) =
                        revision_query_fields(query, "Sculpt detail source")?;
                    let name = if operation == "set-detail-source" {
                        Some(fields.remove("name").ok_or_else(|| {
                            ApiError::invalid("Expected a detail source display name")
                        })?)
                    } else {
                        None
                    };
                    if !fields.is_empty() {
                        return Err(ApiError::invalid("Unexpected detail source options"));
                    }
                    return Ok(Self::SculptDetailSource {
                        project: id.map(str::to_owned),
                        revision,
                        name,
                    });
                }
                if let Some((format, label)) = match operation {
                    "place-obj" => Some((MeshInput::Obj, "OBJ placement")),
                    "place-glb" => Some((MeshInput::Glb, "GLB placement")),
                    _ => None,
                } {
                    return Ok(Self::PlaceMesh(
                        format,
                        id.map(str::to_owned),
                        required_revision(query, label)?,
                    ));
                }
                if operation == "place-smart-stack" {
                    return Ok(Self::PlaceSmartStack(
                        id.map(str::to_owned),
                        parse_place_query(query)?,
                    ));
                }
                if operation == "place-smart" {
                    let options = parse_place_query(query)?;
                    return Ok(Self::SmartObject {
                        project: id.map(str::to_owned),
                        id: options.id,
                        revision: options.revision,
                        origin: Some((options.x, options.y)),
                    });
                }
                if operation == "replace-smart" {
                    let (revision, layer) = smart_query(query)?;
                    return Ok(Self::SmartObject {
                        project: id.map(str::to_owned),
                        id: layer,
                        revision,
                        origin: None,
                    });
                }
                if let Some(format) = match operation {
                    "place-png" => Some(RasterInput::Png),
                    "place-jpeg" => Some(RasterInput::Jpeg),
                    _ => None,
                } {
                    return Ok(Self::PlaceRaster(
                        format,
                        id.map(str::to_owned),
                        parse_place_query(query)?,
                    ));
                }
                if let Some(format) = match operation {
                    "import-sheet.csv" => Some(Delimiter::Csv),
                    "import-sheet.tsv" => Some(Delimiter::Tsv),
                    _ => None,
                } {
                    return Ok(Self::ImportSheet(
                        format,
                        id.map(str::to_owned),
                        parse_import_sheet_query(query)?,
                    ));
                }
                if operation == "preview-outline" {
                    if query.is_some() {
                        return Err(ApiError::invalid(
                            "Slide outline preview takes JSON options",
                        ));
                    }
                    return Ok(Self::PreviewOutline(id.map(str::to_owned)));
                }
                if operation == "preview-mask-refinement" {
                    if query.is_some() {
                        return Err(ApiError::invalid(
                            "Unexpected mask refinement preview options",
                        ));
                    }
                    return Ok(Self::PreviewPhotoMaskRefinement(id.map(str::to_owned)));
                }
                if operation == "preview-mask-effect" {
                    if query.is_some() {
                        return Err(ApiError::invalid("Mask effect review takes JSON options"));
                    }
                    return Ok(Self::PreviewPhotoMaskEffect(id.map(str::to_owned)));
                }
                if matches!(
                    operation,
                    "read-texture-channel-mix" | "preview-texture-channel-mix"
                ) {
                    if query.is_some() {
                        return Err(ApiError::invalid("Texture channel mix takes JSON options"));
                    }
                    return Ok(Self::SculptTextureMix(
                        id.map(str::to_owned),
                        operation == "preview-texture-channel-mix",
                    ));
                }
                if operation == "preview-texture-stack" {
                    if query.is_some() {
                        return Err(ApiError::invalid("Texture stack review takes JSON options"));
                    }
                    return Ok(Self::SculptTextureStackPreview(id.map(str::to_owned)));
                }
                if let Some(action) = merge_recipients::Action::from_path(operation) {
                    if query.is_some() {
                        return Err(ApiError::invalid("Recipient review accepts JSON options"));
                    }
                    return Ok(Self::MergeRecipients(id.map(str::to_owned), action));
                }
                if operation == "preview-slide-timing" {
                    if query.is_some() {
                        return Err(ApiError::invalid(
                            "Slide timing preview accepts JSON options",
                        ));
                    }
                    return Ok(Self::SlideTimingPreview(id.map(str::to_owned)));
                }
                if operation == "preview-paste-to-artboards" {
                    if query.is_some() {
                        return Err(ApiError::invalid(
                            "Artboard paste review takes JSON options",
                        ));
                    }
                    return Ok(Self::PasteToArtboardsPreview(id.map(str::to_owned)));
                }
                if operation == "preview-publication-duplicate" {
                    if query.is_some() {
                        return Err(ApiError::invalid(
                            "Page duplication preview takes JSON options",
                        ));
                    }
                    return Ok(Self::PublicationDuplicatePreview(id.map(str::to_owned)));
                }
                if matches!(operation, "stencil-print-proof" | "stencil-print-proof.png") {
                    if query.is_some() {
                        return Err(ApiError::invalid("Stencil print proof takes JSON options"));
                    }
                    return Ok(Self::StencilPrintProof {
                        project: id.map(str::to_owned),
                        png: operation.ends_with(".png"),
                    });
                }
                if matches!(operation, "preview-collection-export" | "export-collection") {
                    if query.is_some() {
                        return Err(ApiError::invalid(
                            "Photo collection export takes JSON options",
                        ));
                    }
                    return Ok(Self::PhotoCollection {
                        project: id.map(str::to_owned),
                        export: operation == "export-collection",
                    });
                }
                if matches!(operation, "preview-development" | "export-photo") {
                    if query.is_some() {
                        return Err(ApiError::invalid(
                            "Photo development and export take JSON options",
                        ));
                    }
                    let id = id.map(str::to_owned);
                    return Ok(if operation == "preview-development" {
                        Self::PreviewDevelopment(id)
                    } else {
                        Self::ExportPhoto(id)
                    });
                }
                if operation == "preview-catalog-fields" {
                    if query.is_some() {
                        return Err(ApiError::invalid(
                            "Catalog field preview takes JSON options",
                        ));
                    }
                    return Ok(Self::PreviewCatalogFields(id.map(str::to_owned)));
                }
                if operation == "preview-catalog-sync" {
                    if query.is_some() {
                        return Err(ApiError::invalid(
                            "Photo catalog preview takes JSON options",
                        ));
                    }
                    return Ok(Self::PreviewCatalogSync(id.map(str::to_owned)));
                }
                if matches!(operation, "preview-xmp" | "export-xmp") {
                    if query.is_some() {
                        return Err(ApiError::invalid("Photo XMP requests take JSON options"));
                    }
                    let id = id.map(str::to_owned);
                    return Ok(if operation == "preview-xmp" {
                        Self::PreviewXmp(id)
                    } else {
                        Self::ExportXmp(id)
                    });
                }
                if operation == "export-slides-images" {
                    if query.is_some() {
                        return Err(ApiError::invalid("Slide image export takes JSON options"));
                    }
                    return Ok(Self::ExportSlideImages(id.map(str::to_owned)));
                }
                if operation == "export-layer-comps" {
                    if query.is_some() {
                        return Err(ApiError::invalid("Layer Comp export takes JSON options"));
                    }
                    return Ok(Self::ExportLayerComps(id.map(str::to_owned)));
                }
                if matches!(operation, "photo-print-page.png" | "photo-print.pdf") {
                    if query.is_some() {
                        return Err(ApiError::invalid(
                            "Photo print rendering takes JSON options",
                        ));
                    }
                    return Ok(Self::PhotoPrint {
                        project: id.map(str::to_owned),
                        pdf: operation == "photo-print.pdf",
                    });
                }
                let contact_output = match operation {
                    "preview-photo-contact-sheet" => Some(ContactOutput::Plan),
                    "render-photo-contact-sheet" => Some(ContactOutput::Png),
                    "export-photo-contact-sheet" => Some(ContactOutput::Pdf),
                    _ => None,
                };
                if let Some(output) = contact_output {
                    if query.is_some() {
                        return Err(ApiError::invalid(
                            "Contact sheet requests take JSON options",
                        ));
                    }
                    return Ok(Self::PhotoContactSheet {
                        project: id.map(str::to_owned),
                        output,
                    });
                }
                if matches!(operation, "preview-photo-slides" | "export-photo-slides") {
                    if query.is_some() {
                        return Err(ApiError::invalid(
                            "Photo slideshow requests take JSON options",
                        ));
                    }
                    return Ok(Self::PhotoSlides {
                        project: id.map(str::to_owned),
                        export: operation == "export-photo-slides",
                    });
                }
                if operation == "photos" {
                    if query.is_some() {
                        return Err(ApiError::invalid("Photo queries take JSON options"));
                    }
                    return Ok(Self::Photos(id.map(str::to_owned)));
                }
                if operation == "preview-colors" {
                    if query.is_some() {
                        return Err(ApiError::invalid("Color import preview takes JSON options"));
                    }
                    return Ok(Self::PreviewColors(id.map(str::to_owned)));
                }
                if operation == "prototype" {
                    if query.is_some() {
                        return Err(ApiError::invalid("Prototype preview takes JSON options"));
                    }
                    return Ok(Self::Prototype(id.map(str::to_owned)));
                }
                if operation == "preview-repair" {
                    if query.is_some() {
                        return Err(ApiError::invalid("Repair preview takes JSON options"));
                    }
                    return Ok(Self::PreviewRepair(id.map(str::to_owned)));
                }
                if operation == "photo-perspective-preview.png" {
                    if query.is_some() {
                        return Err(ApiError::invalid("Perspective preview takes JSON options"));
                    }
                    return Ok(Self::PhotoPerspectivePreview(id.map(str::to_owned)));
                }
                if operation == "photo-lens-preview.png" {
                    if query.is_some() {
                        return Err(ApiError::invalid("Lens preview takes JSON options"));
                    }
                    return Ok(Self::PhotoLensPreview(id.map(str::to_owned)));
                }
                if operation == "preview-shift-keys" {
                    if query.is_some() {
                        return Err(ApiError::invalid(
                            "Draw key shift preview takes JSON options",
                        ));
                    }
                    return Ok(Self::PreviewDrawKeyShift(id.map(str::to_owned)));
                }
                if operation == "preview-draw-object-blend" {
                    if query.is_some() {
                        return Err(ApiError::invalid(
                            "Draw object blend preview takes JSON options",
                        ));
                    }
                    return Ok(Self::PreviewDrawObjectBlend(id.map(str::to_owned)));
                }
                if operation == "preview-unpack-composition" {
                    if query.is_some() {
                        return Err(ApiError::invalid(
                            "Composition unpack preview takes JSON options",
                        ));
                    }
                    return Ok(Self::PreviewUnpackComposition(id.map(str::to_owned)));
                }
                if operation == "preview-edit" {
                    if query.is_some() {
                        return Err(ApiError::invalid("Edit preview takes JSON options"));
                    }
                    return Ok(Self::PreviewEdit(id.map(str::to_owned)));
                }
                if matches!(operation, "place-mov" | "place-mp4") {
                    return Ok(Self::PlaceMov(
                        id.map(str::to_owned),
                        parse_mov_placement(query, operation == "place-mp4")?,
                    ));
                }
                if operation == "place-sequence" {
                    if query.is_some() {
                        return Err(ApiError::invalid("Sequence placement takes JSON options"));
                    }
                    return Ok(Self::PlaceSequence(id.map(str::to_owned)));
                }
                if operation == "beat-sample" {
                    return Ok(Self::SetBeatSample(
                        id.map(str::to_owned),
                        BeatSampleRequest::parse(query)?,
                    ));
                }
                if operation == "place-aaf" {
                    return aaf::Request::place(id, query).map(Self::Aaf);
                }
                if operation == "place-midi" {
                    let mut fields = midi_query(query)?;
                    let split = midi_split(&mut fields)?;
                    let id_field = fields.remove("id").filter(|id| !id.is_empty());
                    let start = fields
                        .remove("start")
                        .map(|start| midi_import::tick(&start))
                        .transpose()
                        .map_err(ApiError::invalid)?;
                    let revision = fields.remove("revision").and_then(|value| {
                        value
                            .bytes()
                            .all(|byte| byte.is_ascii_digit())
                            .then(|| value.parse().ok())
                            .flatten()
                    });
                    let (Some(prefix), Some(start), Some(revision)) = (id_field, start, revision)
                    else {
                        return Err(ApiError::invalid(
                            "MIDI placement requires id, start and revision",
                        ));
                    };
                    if !fields.is_empty() {
                        return Err(ApiError::invalid("Unknown MIDI placement query option"));
                    }
                    return Ok(Self::PlaceMidi(
                        id.map(str::to_owned),
                        MidiPlacement {
                            id: prefix,
                            start,
                            revision,
                            split,
                        },
                    ));
                }
                if matches!(
                    operation,
                    "place-wav" | "place-aiff" | "place-flac" | "place-m4a"
                ) {
                    let format = match operation {
                        "place-flac" => AudioFormat::Flac,
                        "place-aiff" => AudioFormat::Aiff,
                        "place-m4a" => AudioFormat::M4a,
                        _ => AudioFormat::Wav,
                    };
                    let options = parse_audio_query(query, WavOperation::Place, format)?;
                    let (Some(clip_id), Some(start)) = (options.id, options.start) else {
                        return Err(ApiError::invalid("Audio placement requires id and start"));
                    };
                    return Ok(Self::PlaceAudio(
                        format,
                        id.map(str::to_owned),
                        WavPlacement {
                            id: clip_id,
                            start,
                            revision: options.revision,
                        },
                    ));
                }
                let edit = match operation {
                    "apply" => Edit::Apply,
                    "undo" => Edit::Undo,
                    "redo" => Edit::Redo,
                    _ => return Err(ApiError::not_found("Unknown route")),
                };
                Ok(Self::Edit(id.map(str::to_owned), edit))
            }
        }
    }
}

struct MovPlacement {
    revision: u64,
    id: String,
    start: u32,
    from: u32,
    to: Option<u32>,
    silent: bool,
    compressed: bool,
}

fn parse_mov_placement(query: Option<&str>, compressed: bool) -> ApiResult<MovPlacement> {
    let missing = || ApiError::invalid("MOV placement requires revision and id");
    let mut revision = None;
    let mut id = None;
    let mut start = None;
    let mut from = None;
    let mut to = None;
    let mut silent = false;
    let frame = |value: &str| crate::video::frame_number(value).map_err(ApiError::invalid);
    for pair in query.ok_or_else(missing)?.split('&') {
        let (key, value) = pair.split_once('=').ok_or_else(missing)?;
        let key = percent_decode_str(key)
            .decode_utf8()
            .map_err(|_| ApiError::invalid("Invalid MOV placement query key"))?;
        let value = percent_decode_str(value)
            .decode_utf8()
            .map_err(|_| ApiError::invalid("Invalid MOV placement query value"))?;
        match key.as_ref() {
            "revision" if revision.is_none() && value.bytes().all(|byte| byte.is_ascii_digit()) => {
                revision = Some(
                    value
                        .parse()
                        .map_err(|_| ApiError::invalid("Invalid revision"))?,
                );
            }
            "id" if id.is_none() && !value.is_empty() => id = Some(value.into_owned()),
            "start" if start.is_none() => start = Some(frame(&value)?),
            "from" if from.is_none() => from = Some(frame(&value)?),
            "to" if to.is_none() => to = Some(frame(&value)?),
            "silent" if !silent && value == "true" => silent = true,
            _ => {
                return Err(ApiError::invalid(format!(
                    "Unknown, repeated, or invalid MOV placement query key {key:?}"
                )));
            }
        }
    }
    Ok(MovPlacement {
        revision: revision.ok_or_else(missing)?,
        id: id.ok_or_else(missing)?,
        start: start.unwrap_or(0),
        from: from.unwrap_or(0),
        to,
        silent,
        compressed,
    })
}

struct BeatSampleRequest {
    revision: u64,
    voice: String,
    options: liris::BeatSampleOptions,
}

impl BeatSampleRequest {
    fn parse(query: Option<&str>) -> ApiResult<Self> {
        let (revision, mut fields) = revision_query_fields(query, "Beat sample")?;
        let invalid =
            || ApiError::invalid("Beat sample requires voice, name, root_key and playback");
        let voice = fields.remove("voice").ok_or_else(invalid)?;
        let name = fields.remove("name").ok_or_else(invalid)?;
        let root_key = fields
            .remove("root_key")
            .and_then(|value| value.parse::<u8>().ok())
            .ok_or_else(invalid)?;
        let playback = fields.remove("playback").ok_or_else(invalid)?;
        if !fields.is_empty() {
            return Err(invalid());
        }
        let options =
            serde_json::from_value(json!({"name":name,"root_key":root_key,"playback":playback}))
                .map_err(|error| ApiError::invalid(error.to_string()))?;
        Ok(Self {
            revision,
            voice,
            options,
        })
    }
}

struct MidiPlacement {
    id: String,
    start: u32,
    revision: u64,
    split: liris::MidiSplitMode,
}

fn midi_query(query: Option<&str>) -> ApiResult<BTreeMap<String, String>> {
    let mut fields = BTreeMap::new();
    for pair in query.into_iter().flat_map(|query| query.split('&')) {
        let (key, value) = pair
            .split_once('=')
            .ok_or_else(|| ApiError::invalid("Expected MIDI query keys and values"))?;
        let key = decode_form_query_field(key, "MIDI")?;
        let value = decode_form_query_field(value, "MIDI")?;
        if fields.insert(key, value).is_some() {
            return Err(ApiError::invalid("Duplicate MIDI query option"));
        }
    }
    Ok(fields)
}

fn midi_split(fields: &mut BTreeMap<String, String>) -> ApiResult<liris::MidiSplitMode> {
    fields
        .remove("split")
        .map(|value| midi_import::split_mode(&value))
        .transpose()
        .map(Option::unwrap_or_default)
        .map_err(ApiError::invalid)
}

struct WavPlacement {
    id: String,
    start: u32,
    revision: u64,
}

struct BeatQuery {
    revision: u64,
    fields: BTreeMap<String, String>,
}

struct SlideRender {
    revision: u64,
    id: String,
    scale: u32,
    transparent: bool,
}

struct SlideGifRequest {
    revision: u64,
    options: liris::SlideGifOptions<'static>,
    slides: Option<String>,
}

fn revision_query_fields(
    query: Option<&str>,
    operation: &str,
) -> ApiResult<(u64, BTreeMap<String, String>)> {
    let invalid = || {
        ApiError::invalid(format!(
            "{operation} requires revision=N and recognized optional arguments"
        ))
    };
    let mut fields = BTreeMap::new();
    for pair in query.ok_or_else(invalid)?.split('&') {
        let (key, value) = pair.split_once('=').ok_or_else(invalid)?;
        let key = decode_form_query_field(key, operation)?;
        let value = decode_form_query_field(value, operation)?;
        if fields.insert(key, value).is_some() {
            return Err(ApiError::invalid(format!(
                "Duplicate {operation} query option"
            )));
        }
    }
    let revision = fields
        .remove("revision")
        .filter(|raw| raw.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|raw| raw.parse().ok())
        .ok_or_else(invalid)?;
    Ok((revision, fields))
}

const PENPOT_MEDIA: &str = crate::canvas::penpot::MEDIA;
const SKETCH_DESIGN_MEDIA: &str = crate::canvas::sketch_design::MEDIA;

fn check_penpot_revision(current: u64, requested: u64) -> ApiResult<()> {
    if current != requested {
        return Err(ApiError::edit(ProjectError::Conflict {
            current_revision: current,
        }));
    }
    Ok(())
}

fn penpot_flag(value: Option<String>, key: &str) -> ApiResult<bool> {
    match value.as_deref() {
        None | Some("false") => Ok(false),
        Some("true") => Ok(true),
        _ => Err(ApiError::invalid(format!(
            "Penpot {key} must be true or false"
        ))),
    }
}

fn penpot_loss(
    mut fields: BTreeMap<String, String>,
    allow_option: bool,
) -> ApiResult<Option<bool>> {
    let allow_loss = if allow_option {
        Some(penpot_flag(fields.remove("allow_loss"), "allow_loss")?)
    } else {
        None
    };
    if !fields.is_empty() {
        return Err(ApiError::invalid("Unrecognized Penpot query option"));
    }
    Ok(allow_loss)
}

const IDML_MEDIA: &str = crate::canvas::idml::MEDIA;

fn idml_recovery(value: Option<&str>) -> ApiResult<bool> {
    crate::canvas::idml::recovery_option(value).map_err(ApiError::invalid)
}

fn idml_import_options(query: Option<&str>) -> ApiResult<(bool, bool)> {
    let mut fields = BTreeMap::new();
    if let Some(query) = query {
        for item in query.split('&') {
            let (key, value) = item
                .split_once('=')
                .ok_or_else(|| ApiError::invalid("Invalid IDML import option"))?;
            if fields.insert(key.to_owned(), value.to_owned()).is_some() {
                return Err(ApiError::invalid("Duplicate IDML import option"));
            }
        }
    }
    let recover = idml_recovery(fields.remove("recover").as_deref())?;
    Ok((idml_loss_fields(fields)?, recover))
}

fn idml_loss_fields(mut fields: BTreeMap<String, String>) -> ApiResult<bool> {
    let allow = fields.remove("allow_loss");
    if !fields.is_empty() {
        return Err(ApiError::invalid("Unrecognized IDML query option"));
    }
    match allow.as_deref() {
        None | Some("false") => Ok(false),
        Some("true") => Ok(true),
        _ => Err(ApiError::invalid("IDML allow_loss must be true or false")),
    }
}

fn stack_upload(mut body: &[u8]) -> ApiResult<Vec<&[u8]>> {
    let invalid = || ApiError::invalid("Expected 2 to 12 length-prefixed PNG or JPEG exposures");
    let mut images = Vec::new();
    while !body.is_empty() {
        let (length, payload) = body.split_first_chunk::<4>().ok_or_else(invalid)?;
        let length = u32::from_le_bytes(*length) as usize;
        if length == 0 || images.len() == 12 {
            return Err(invalid());
        }
        let (image, rest) = payload.split_at_checked(length).ok_or_else(invalid)?;
        images.push(image);
        body = rest;
    }
    if images.len() < 2 {
        return Err(invalid());
    }
    Ok(images)
}

fn smart_stack_query(query: Option<&str>) -> ApiResult<(u64, String, liris::SmartStackMode)> {
    let (revision, mut fields) = revision_query_fields(query, "Smart Object stack preview")?;
    let invalid = || ApiError::invalid("Smart Object stack preview requires revision, id and mode");
    let id = fields
        .remove("id")
        .filter(|id| !id.is_empty())
        .ok_or_else(invalid)?;
    let mode = liris::SmartStackMode::parse(&fields.remove("mode").ok_or_else(invalid)?)
        .map_err(ApiError::invalid)?;
    if !fields.is_empty() {
        return Err(invalid());
    }
    Ok((revision, id, mode))
}

fn smart_query(query: Option<&str>) -> ApiResult<(u64, String)> {
    let (revision, mut fields) = revision_query_fields(query, "Smart Object request")?;
    let invalid =
        || ApiError::invalid("Smart Object requests require exactly revision=N and id=ID");
    let id = fields
        .remove("id")
        .filter(|id| !id.is_empty())
        .ok_or_else(invalid)?;
    if !fields.is_empty() {
        return Err(invalid());
    }
    Ok((revision, id))
}

fn parse_slide_gif(query: Option<&str>) -> ApiResult<SlideGifRequest> {
    let (revision, mut fields) = revision_query_fields(query, "Slide GIF")?;
    let slides = fields.remove("slides");
    let mut options = liris::SlideGifOptions::default();
    for (key, value) in fields {
        match key.as_str() {
            "width" => {
                options.width =
                    crate::docs_cli::slide_gif_width(&value).map_err(ApiError::invalid)?
            }
            "seconds_per_slide" => {
                options.seconds_per_slide =
                    crate::docs_cli::slide_gif_seconds(&value).map_err(ApiError::invalid)?
            }
            "sample_fps" => {
                options.sample_fps =
                    Some(crate::docs_cli::slide_sample_fps(&value).map_err(ApiError::invalid)?);
            }
            "once" => {
                options.once = value
                    .parse()
                    .map_err(|_| ApiError::invalid("once requires true or false"))?
            }
            "include_hidden" => {
                options.include_hidden = value
                    .parse()
                    .map_err(|_| ApiError::invalid("include_hidden requires true or false"))?
            }
            _ => return Err(ApiError::invalid(format!("Unknown Slide GIF option {key}"))),
        }
    }
    Ok(SlideGifRequest {
        revision,
        options,
        slides,
    })
}

struct SlidePdfRequest {
    revision: u64,
    options: liris::SlidePdfOptions<'static>,
    slides: Option<String>,
}

enum PublicationSvg {
    Parent,
    Story,
}

enum PublicationOutput {
    Svg {
        board: String,
        scope: PublicationSvg,
    },
    Page(String),
    Proof(liris::PublicationProofOptions),
    Booklet {
        options: liris::PublicationBookletOptions,
        download: bool,
    },
    Edition {
        options: liris::PublicationEditionOptions,
        download: bool,
    },
}

struct PublicationRequest {
    revision: u64,
    output: PublicationOutput,
}

fn publication_query(query: Option<&str>, endpoint: &str) -> ApiResult<PublicationRequest> {
    let (revision, mut fields) = revision_query_fields(query, "Publication export")?;
    let invalid = || ApiError::invalid("invalid publication export options");
    let output = if matches!(endpoint, "publication-booklet" | "publication-booklet.pdf") {
        let mut options = liris::PublicationBookletOptions::default();
        if let Some(kind) = fields.remove("type") {
            options.kind = serde_json::from_value(json!(kind)).map_err(|_| invalid())?;
        }
        if let Some(space) = fields.remove("space_between") {
            options.space_between_pt = space.parse().map_err(|_| invalid())?;
        }
        if let Some(scale) = fields.remove("scale") {
            options.scale = scale.parse().map_err(|_| invalid())?;
        }
        if let Some(allow) = fields.remove("allow_overset") {
            options.allow_overset = allow.parse().map_err(|_| invalid())?;
        }
        PublicationOutput::Booklet {
            options,
            download: endpoint.ends_with(".pdf"),
        }
    } else if endpoint.starts_with("publication-edition") {
        let download = endpoint != "publication-edition";
        let format = liris::PublicationEditionFormat::parse(
            fields.remove("format").as_deref().unwrap_or("epub"),
        )
        .map_err(ApiError::invalid)?;
        if download
            && endpoint.rsplit_once('.').map(|(_, extension)| extension) != Some(format.extension())
        {
            return Err(ApiError::invalid(
                "publication format does not match the route",
            ));
        }
        let allow_loss = match fields.remove("allow_loss").as_deref() {
            None | Some("false") => false,
            Some("true") if download => true,
            _ => return Err(invalid()),
        };
        PublicationOutput::Edition {
            options: liris::PublicationEditionOptions {
                format,
                title: fields
                    .remove("title")
                    .unwrap_or_else(|| "Publication".into()),
                author: fields.remove("author").unwrap_or_default(),
                language: fields.remove("language").unwrap_or_else(|| "en".into()),
                pages: fields.remove("pages"),
                allow_loss,
            },
            download,
        }
    } else if endpoint != "publication-proof.pdf" {
        let board = fields
            .remove("board")
            .filter(|value| Artboard::is_valid_id(value))
            .ok_or_else(invalid)?;
        match endpoint {
            "publication-page.png" => PublicationOutput::Page(board),
            _ => PublicationOutput::Svg {
                board,
                scope: if endpoint == "publication-story.svg" {
                    PublicationSvg::Story
                } else {
                    PublicationSvg::Parent
                },
            },
        }
    } else {
        let spreads = match fields.remove("layout").as_deref() {
            None | Some("pages") => false,
            Some("spreads") => true,
            _ => return Err(invalid()),
        };
        let scale = match fields.remove("scale").as_deref() {
            Some("1") => 1,
            None | Some("2") => 2,
            Some("3") => 3,
            _ => return Err(invalid()),
        };
        let allow_overset = match fields.remove("allow_overset").as_deref() {
            Some("true") => true,
            None | Some("false") => false,
            _ => return Err(invalid()),
        };
        PublicationOutput::Proof(liris::PublicationProofOptions {
            spreads,
            scale,
            allow_overset,
        })
    };
    if !fields.is_empty() {
        return Err(invalid());
    }
    Ok(PublicationRequest { revision, output })
}

fn parse_publication_press(
    query: Option<&str>,
) -> ApiResult<(u64, liris::PublicationPressOptions)> {
    let (revision, mut fields) = revision_query_fields(query, "Publication press export")?;
    let boolean = |value: Option<String>| match value.as_deref() {
        None | Some("false") => Ok(false),
        Some("true") => Ok(true),
        _ => Err(ApiError::invalid(
            "press marks and consent require true or false",
        )),
    };
    let scale = fields
        .remove("scale")
        .map_or(Ok(3), |value| value.parse::<u32>())
        .map_err(|_| ApiError::invalid("press scale must be 1, 2 or 3"))?;
    let options = liris::PublicationPressOptions {
        title: fields
            .remove("title")
            .unwrap_or_else(|| "Publication".into()),
        condition: fields.remove("condition").unwrap_or_default(),
        bleed_mm: liris::PublicationPressOptions::parse_bleed(
            fields.remove("bleed_mm").as_deref().unwrap_or("0"),
        )
        .map_err(ApiError::invalid)?,
        scale,
        crop_marks: boolean(fields.remove("crop_marks"))?,
        bleed_marks: boolean(fields.remove("bleed_marks"))?,
        allow_overset: boolean(fields.remove("allow_overset"))?,
    };
    if !fields.is_empty() {
        return Err(ApiError::invalid("unexpected publication press option"));
    }
    Ok((revision, options))
}

fn parse_slide_pdf(query: Option<&str>) -> ApiResult<SlidePdfRequest> {
    let (revision, mut fields) = revision_query_fields(query, "Slide PDF")?;
    let slides = fields.remove("slides");
    let paper_options = ["paper", "orientation", "frame"]
        .iter()
        .any(|key| fields.contains_key(*key));
    let per_page = fields.contains_key("per_page");
    let mut options = liris::SlidePdfOptions::default();
    for (key, value) in fields {
        if key == "include_hidden" {
            options.include_hidden = value
                .parse()
                .map_err(|_| ApiError::invalid("include_hidden requires true or false"))?;
        } else {
            crate::docs_cli::slide_pdf_option(&mut options, &key, &value)
                .map_err(ApiError::invalid)?;
        }
    }
    crate::docs_cli::check_slide_pdf_options(&options.layout, paper_options, per_page)
        .map_err(ApiError::invalid)?;
    Ok(SlidePdfRequest {
        revision,
        options,
        slides,
    })
}

fn parse_slide_render(query: Option<&str>, png: bool) -> ApiResult<SlideRender> {
    let invalid =
        || ApiError::invalid("Slide render requires revision=N and id=ID with optional scale=N");
    let mut revision = None;
    let mut id = None;
    let mut scale = None;
    let mut transparent = None;
    for pair in query.ok_or_else(invalid)?.split('&') {
        let (key, value) = pair.split_once('=').ok_or_else(invalid)?;
        let key = decode_form_query_field(key, "slide render")?;
        let value = decode_form_query_field(value, "slide render")?;
        match key.as_str() {
            "revision" if revision.is_none() && value.bytes().all(|byte| byte.is_ascii_digit()) => {
                revision = Some(value.parse().map_err(|_| invalid())?);
            }
            "id" if id.is_none() && !value.is_empty() => id = Some(value),
            "scale" if scale.is_none() => {
                scale = Some(crate::docs_cli::slide_scale(&value).map_err(ApiError::invalid)?)
            }
            "transparent" if png && transparent.is_none() => {
                transparent =
                    Some(value.parse::<bool>().map_err(|_| {
                        ApiError::invalid("Slide transparency must be true or false")
                    })?);
            }
            _ => return Err(invalid()),
        }
    }
    Ok(SlideRender {
        revision: revision.ok_or_else(invalid)?,
        id: id.ok_or_else(invalid)?,
        scale: scale.unwrap_or(1),
        transparent: transparent.unwrap_or(false),
    })
}

fn parse_named_export(
    query: Option<&str>,
    operation: &str,
    option: &str,
) -> ApiResult<(u64, Option<String>)> {
    let invalid = || {
        ApiError::invalid(format!(
            "{operation} requires revision=N and accepts optional {option}"
        ))
    };
    let mut revision = None;
    let mut named = None;
    for pair in query.ok_or_else(invalid)?.split('&') {
        let (key, value) = pair.split_once('=').ok_or_else(invalid)?;
        let key = decode_form_query_field(key, operation)?;
        let value = decode_form_query_field(value, operation)?;
        match key.as_str() {
            "revision" if revision.is_none() && value.bytes().all(|byte| byte.is_ascii_digit()) => {
                revision = Some(value.parse().map_err(|_| invalid())?);
            }
            key if key == option && named.is_none() && !value.is_empty() => named = Some(value),
            _ => return Err(invalid()),
        }
    }
    Ok((revision.ok_or_else(invalid)?, named))
}

fn parse_beat_query(query: Option<&str>) -> ApiResult<BeatQuery> {
    let mut fields = BTreeMap::new();
    for pair in query.into_iter().flat_map(|query| query.split('&')) {
        let (key, value) = pair
            .split_once('=')
            .ok_or_else(|| ApiError::invalid("Expected audio export query keys and values"))?;
        let key = decode_form_query_field(key, "audio export")?;
        let value = decode_form_query_field(value, "audio export")?;
        if fields.insert(key, value).is_some() {
            return Err(ApiError::invalid("Duplicate audio export option"));
        }
    }
    let revision = fields
        .remove("revision")
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| ApiError::invalid("Expected a revision for audio export"))?;
    Ok(BeatQuery { revision, fields })
}

struct AudioBounce {
    bwf_from: Option<String>,
    format: AudioFormat,
    range: BounceRange,
    revision: u64,
    depth: WavDepth,
}

enum BounceRange {
    Audition {
        start: u32,
        end: u32,
    },
    Samples {
        start: Option<u32>,
        end: Option<u32>,
    },
    Frames {
        from: Option<u32>,
        to: Option<u32>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WavOperation {
    Place,
    Bounce,
    Video,
}

struct WavQuery {
    bwf_from: Option<String>,
    id: Option<String>,
    start: Option<u32>,
    end: Option<u32>,
    revision: u64,
    depth: WavDepth,
}

fn parse_audio_query(
    query: Option<&str>,
    operation: WavOperation,
    format: AudioFormat,
) -> ApiResult<WavQuery> {
    let kind = match format {
        AudioFormat::Wav => "WAV",
        AudioFormat::Aiff => "AIFF",
        AudioFormat::Flac => "FLAC",
        AudioFormat::Bwf => "BWF",
        AudioFormat::M4a => "M4A",
    };
    let placing = operation == WavOperation::Place;
    let (first, last) = match operation {
        WavOperation::Place => ("start", None),
        WavOperation::Bounce => ("start", Some("end")),
        WavOperation::Video => ("from", Some("to")),
    };
    let mut id = None;
    let mut start = None;
    let mut end = None;
    let mut revision = None;
    let mut depth = None;
    let mut bwf_from = None;
    for pair in query.into_iter().flat_map(|query| query.split('&')) {
        let (key, value) = pair
            .split_once('=')
            .ok_or_else(|| ApiError::invalid(format!("Expected {kind} query keys and values")))?;
        let key = percent_decode_str(key)
            .decode_utf8()
            .map_err(|_| ApiError::invalid(format!("Invalid {kind} query key")))?;
        let value = percent_decode_str(value)
            .decode_utf8()
            .map_err(|_| ApiError::invalid(format!("Invalid {kind} query value")))?;
        match key.as_ref() {
            "id" if placing && id.is_none() => {
                if value.is_empty() {
                    return Err(ApiError::invalid("Expected a clip ID"));
                }
                id = Some(value.into_owned());
            }
            key if key == first && start.is_none() => {
                start = Some(wav_boundary(&value, operation)?);
            }
            key if Some(key) == last && end.is_none() => {
                end = Some(wav_boundary(&value, operation)?);
            }
            "bwf_from"
                if operation == WavOperation::Bounce && matches!(format, AudioFormat::Bwf) =>
            {
                if value.is_empty() || bwf_from.is_some() {
                    return Err(ApiError::invalid(
                        "Specify one nonempty clip ID with bwf_from",
                    ));
                }
                bwf_from = Some(value.into_owned());
            }
            "bit_depth" if !placing && depth.is_none() => {
                depth = Some(WavDepth::parse(&value).map_err(ApiError::invalid)?);
            }
            "revision" if revision.is_none() => {
                revision = Some(
                    value
                        .parse::<u64>()
                        .ok()
                        .filter(|_| value.bytes().all(|byte| byte.is_ascii_digit()))
                        .ok_or_else(|| {
                            ApiError::invalid("Expected a nonnegative integer revision")
                        })?,
                );
            }
            key if key == "revision"
                || key == first
                || Some(key) == last
                || (key == "id" && placing)
                || (key == "bit_depth" && !placing) =>
            {
                return Err(ApiError::invalid(format!(
                    "Repeated {kind} query key {key:?}"
                )));
            }
            _ => {
                return Err(ApiError::invalid(format!(
                    "Unknown {kind} query key {key:?}"
                )));
            }
        }
    }
    let depth = depth.unwrap_or(WavDepth::Pcm16);
    format.validate_depth(depth).map_err(ApiError::invalid)?;
    Ok(WavQuery {
        bwf_from,
        id,
        start,
        end,
        depth,
        revision: revision
            .ok_or_else(|| ApiError::invalid(format!("{kind} requests require revision")))?,
    })
}

fn wav_boundary(value: &str, operation: WavOperation) -> ApiResult<u32> {
    if operation == WavOperation::Video {
        value
            .parse::<u32>()
            .ok()
            .filter(|_| value.bytes().all(|byte| byte.is_ascii_digit()))
            .ok_or_else(|| ApiError::invalid("Expected a nonnegative integer frame"))
    } else {
        crate::audio::sample_frame(value).map_err(ApiError::invalid)
    }
}

struct PlaceOptions {
    id: String,
    revision: u64,
    x: f64,
    y: f64,
}

fn parse_place_query(query: Option<&str>) -> ApiResult<PlaceOptions> {
    let missing = || ApiError::invalid("Image placement requires id, revision, x, and y");
    let mut id = None;
    let mut revision = None;
    let mut x = None;
    let mut y = None;
    for pair in query.ok_or_else(missing)?.split('&') {
        let (key, value) = pair.split_once('=').ok_or_else(missing)?;
        let key = percent_decode_str(key)
            .decode_utf8()
            .map_err(|_| ApiError::invalid("Invalid Image placement query key"))?;
        let value = percent_decode_str(value)
            .decode_utf8()
            .map_err(|_| ApiError::invalid("Invalid Image placement query value"))?;
        match key.as_ref() {
            "id" if id.is_none() => {
                if value.is_empty() {
                    return Err(ApiError::invalid("Expected a layer ID"));
                }
                id = Some(value.into_owned());
            }
            "revision" if revision.is_none() => {
                revision = Some(
                    value
                        .parse::<u64>()
                        .ok()
                        .filter(|_| value.bytes().all(|byte| byte.is_ascii_digit()))
                        .ok_or_else(|| ApiError::invalid("Invalid revision"))?,
                );
            }
            "x" if x.is_none() => x = Some(placement_coordinate(&value, "x")?),
            "y" if y.is_none() => y = Some(placement_coordinate(&value, "y")?),
            "id" | "revision" | "x" | "y" => {
                return Err(ApiError::invalid(format!(
                    "Repeated Image placement query key {key:?}"
                )));
            }
            _ => {
                return Err(ApiError::invalid(format!(
                    "Unknown Image placement query key {key:?}"
                )));
            }
        }
    }
    let (Some(id), Some(revision), Some(x), Some(y)) = (id, revision, x, y) else {
        return Err(missing());
    };
    Ok(PlaceOptions { id, revision, x, y })
}

fn placement_coordinate(value: &str, coordinate: &str) -> ApiResult<f64> {
    value
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
        .ok_or_else(|| ApiError::invalid(format!("Expected a finite {coordinate} coordinate")))
}

#[cfg(unix)]
fn project_etag(path: &Path) -> Option<HeaderValue> {
    use std::os::unix::fs::MetadataExt;

    let file = path.symlink_metadata().ok()?;
    if !file.is_file() {
        return None;
    }
    HeaderValue::from_str(&format!(
        r#"W/"{:x}-{:x}-{:x}-{:x}-{:x}-{:x}-{:x}""#,
        file.dev(),
        file.ino(),
        file.len(),
        file.ctime(),
        file.ctime_nsec(),
        file.mtime(),
        file.mtime_nsec(),
    ))
    .ok()
}

#[cfg(not(unix))]
fn project_etag(_: &Path) -> Option<HeaderValue> {
    None
}

fn asset_request(name: &str) -> ApiResult<(&str, &'static str)> {
    let asset = name
        .strip_suffix(".png")
        .map(|hash| (hash, PNG))
        .or_else(|| name.strip_suffix(".wav").map(|hash| (hash, WAV)));
    asset
        .filter(|(hash, _)| {
            hash.len() == 64
                && hash
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        .ok_or_else(|| ApiError::not_found("Project asset not found"))
}

fn dxf_query(query: Option<&str>, accepts_loss: bool, label: &str) -> ApiResult<(u64, bool)> {
    if !accepts_loss {
        return required_revision(query, label).map(|revision| (revision, false));
    }
    let invalid = || {
        ApiError::invalid(format!(
            "{label} requires revision=N and accepts allow_loss=true|false"
        ))
    };
    let mut revision = None;
    let mut allow_loss = None;
    for pair in query.ok_or_else(invalid)?.split('&') {
        let (key, value) = pair.split_once('=').ok_or_else(invalid)?;
        let key = decode_form_query_field(key, label)?;
        let value = decode_form_query_field(value, label)?;
        match key.as_str() {
            "revision" if revision.is_none() && value.bytes().all(|byte| byte.is_ascii_digit()) => {
                revision = Some(value.parse::<u64>().map_err(|_| invalid())?);
            }
            "allow_loss" if allow_loss.is_none() => {
                allow_loss = Some(value.parse::<bool>().map_err(|_| invalid())?)
            }
            _ => return Err(invalid()),
        }
    }
    Ok((revision.ok_or_else(invalid)?, allow_loss.unwrap_or(false)))
}

fn scene_detection_worker() -> ApiResult<std::sync::MutexGuard<'static, ()>> {
    static WORKER: std::sync::Mutex<()> = std::sync::Mutex::new(());
    WORKER
        .try_lock()
        .map_err(|_| ApiError::unavailable("Studio is already analysing scene cuts. Try again."))
}

fn point_track_worker() -> ApiResult<std::sync::MutexGuard<'static, ()>> {
    static WORKER: std::sync::Mutex<()> = std::sync::Mutex::new(());
    WORKER
        .try_lock()
        .map_err(|_| ApiError::invalid("Studio is already rendering a point track. Try again."))
}

fn required_revision(query: Option<&str>, operation: &str) -> ApiResult<u64> {
    let invalid = || {
        ApiError::invalid(format!(
            "{operation} requires exactly one nonnegative revision=N"
        ))
    };
    let (key, value) = query
        .and_then(|query| query.split_once('='))
        .ok_or_else(invalid)?;
    let key = percent_decode_str(key)
        .decode_utf8()
        .map_err(|_| invalid())?;
    let value = percent_decode_str(value)
        .decode_utf8()
        .map_err(|_| invalid())?;
    if key != "revision" || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid());
    }
    value.parse().map_err(|_| invalid())
}

enum MergeOutput {
    Preview {
        record: usize,
    },
    File {
        format: MergeFormat,
        from: Option<usize>,
        to: Option<usize>,
    },
}

struct MergeQuery {
    revision: u64,
    sheet: String,
    output: MergeOutput,
}

fn merge_query(query: Option<&str>, format: Option<MergeFormat>) -> ApiResult<MergeQuery> {
    let invalid = || {
        ApiError::invalid(
            "Expected unique mail merge query options including revision=N and sheet=ID",
        )
    };
    let mut revision = None;
    let mut sheet = None;
    let mut record = None;
    let mut from = None;
    let mut to = None;
    for pair in query.ok_or_else(invalid)?.split('&') {
        let (key, value) = pair.split_once('=').ok_or_else(invalid)?;
        let key = percent_decode_str(key)
            .decode_utf8()
            .map_err(|_| invalid())?;
        let value = percent_decode_str(value)
            .decode_utf8()
            .map_err(|_| invalid())?;
        let number = || crate::docs_cli::record_number(&value).map_err(ApiError::invalid);
        match key.as_ref() {
            "revision" if revision.is_none() && value.bytes().all(|byte| byte.is_ascii_digit()) => {
                revision = Some(value.parse().map_err(|_| invalid())?);
            }
            "sheet" if sheet.is_none() => {
                let mut bytes = value.bytes();
                if !bytes
                    .next()
                    .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
                    || !bytes.all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')
                    })
                {
                    return Err(invalid());
                }
                sheet = Some(value.into_owned());
            }
            "record" if format.is_none() && record.is_none() => record = Some(number()?),
            "from" if format.is_some() && from.is_none() => from = Some(number()?),
            "to" if format.is_some() && to.is_none() => to = Some(number()?),
            _ => return Err(invalid()),
        }
    }
    let output = match format {
        Some(format) => MergeOutput::File { format, from, to },
        None => MergeOutput::Preview {
            record: record.unwrap_or(1),
        },
    };
    Ok(MergeQuery {
        revision: revision.ok_or_else(invalid)?,
        sheet: sheet.ok_or_else(invalid)?,
        output,
    })
}

fn delimited_query(query: Option<&str>) -> ApiResult<(u64, Option<String>)> {
    let invalid = || ApiError::invalid("Expected revision=N and an optional sheet=ID");
    let mut revision = None;
    let mut sheet = None;
    for pair in query.ok_or_else(invalid)?.split('&') {
        let (key, value) = pair.split_once('=').ok_or_else(invalid)?;
        let key = percent_decode_str(key)
            .decode_utf8()
            .map_err(|_| invalid())?;
        let value = percent_decode_str(value)
            .decode_utf8()
            .map_err(|_| invalid())?;
        match key.as_ref() {
            "revision" if revision.is_none() && value.bytes().all(|byte| byte.is_ascii_digit()) => {
                revision = Some(value.parse().map_err(|_| invalid())?);
            }
            "sheet" if sheet.is_none() => {
                let mut bytes = value.bytes();
                if !bytes
                    .next()
                    .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
                    || !bytes.all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')
                    })
                {
                    return Err(invalid());
                }
                sheet = Some(value.into_owned());
            }
            _ => return Err(invalid()),
        }
    }
    Ok((revision.ok_or_else(invalid)?, sheet))
}

fn svg_export_options(query: Option<&str>) -> ApiResult<(Option<Cow<'_, str>>, Option<u64>)> {
    if !query.is_some_and(|value| value.split('&').any(|term| term.starts_with("revision="))) {
        return Ok((requested_board(query)?, None));
    }
    let (revision, mut fields) = revision_query_fields(query, "SVG export")?;
    let board = fields.remove("board");
    if !fields.is_empty() || board.as_ref().is_some_and(|id| !Artboard::is_valid_id(id)) {
        return Err(ApiError::invalid(
            "SVG export accepts revision and a valid board ID",
        ));
    }
    Ok((board.map(Cow::Owned), Some(revision)))
}

fn requested_board(query: Option<&str>) -> ApiResult<Option<Cow<'_, str>>> {
    let Some(query) = query else { return Ok(None) };
    let value = query
        .strip_prefix("board=")
        .ok_or_else(|| ApiError::invalid("Expected one board=ID query parameter"))?;
    let id = percent_decode_str(value)
        .decode_utf8()
        .map_err(|_| ApiError::invalid("Invalid artboard ID"))?;
    if !Artboard::is_valid_id(&id) {
        return Err(ApiError::invalid("Invalid artboard ID"));
    }
    Ok(Some(id))
}

struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

enum MeshOutput {
    Json,
    Obj,
    Glb,
    SceneGlb(Option<u32>),
    AnimatedSceneGlb(liris::AnimatedGlbRange),
    Usdz,
    UsdZip,
}

struct SlottedBody {
    bytes: Vec<u8>,
    _slot: OwnedSemaphorePermit,
}

impl AsRef<[u8]> for SlottedBody {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AnimatedImage {
    Apng,
    Gif,
    Webp,
    Mov,
    Mp4,
    ProRes,
    SpriteSheet,
    Lottie,
}

impl AnimatedImage {
    fn name(self) -> &'static str {
        match self {
            Self::Apng => "APNG",
            Self::Gif => "GIF",
            Self::Webp => "WebP",
            Self::Mov => "QuickTime",
            Self::Mp4 => "H.264 MP4",
            Self::ProRes => "ProRes",
            Self::SpriteSheet => "Sprite sheet",
            Self::Lottie => "Lottie",
        }
    }
}

enum AnimationRender {
    Apng(u32),
    Gif(u32),
    Webp {
        loops: u32,
        direction: liris::WebpDirection,
    },
    SpriteSheet {
        columns: Option<u32>,
        padding: u32,
    },
    Lottie(liris::LottieMode),
    Mov {
        quality: u8,
        include_audio: bool,
    },
    Mp4 {
        quality: u8,
        include_audio: bool,
    },
    ProRes(liris::ProResOptions),
}

enum ImageSource {
    Frame {
        frame: Option<u32>,
        revision: Option<u64>,
        jpeg_quality: Option<u8>,
    },
    Animation {
        render: AnimationRender,
        revision: u64,
        from: Option<u32>,
        to: Option<u32>,
    },
}

struct ImageOptions {
    board: Option<String>,
    source: ImageSource,
    burn_captions: Option<String>,
    scale: u32,
    background: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TextureQueryKind {
    Upload,
    Mask,
    Channel,
}

struct TextureUpload {
    revision: u64,
    material: String,
    tile: u32,
    layer: Option<String>,
    channel: Option<String>,
}

struct SheetImport {
    id: String,
    revision: u64,
    name: Option<String>,
    as_text: bool,
}

fn parse_import_sheet_query(query: Option<&str>) -> ApiResult<SheetImport> {
    let invalid = || {
        ApiError::invalid(
            "Sheet import requires id=ID and revision=N, with optional name and as_text=true|false",
        )
    };
    let mut id = None;
    let mut revision = None;
    let mut name = None;
    let mut as_text = None;
    for pair in query.ok_or_else(invalid)?.split('&') {
        let (key, value) = pair.split_once('=').ok_or_else(invalid)?;
        let key = decode_form_query_field(key, "sheet import")?;
        let value = decode_form_query_field(value, "sheet import")?;
        match key.as_str() {
            "id" if id.is_none() => {
                let mut chars = value.bytes();
                if !chars
                    .next()
                    .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
                    || !chars.all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')
                    })
                {
                    return Err(invalid());
                }
                id = Some(value);
            }
            "revision" if revision.is_none() && value.bytes().all(|byte| byte.is_ascii_digit()) => {
                revision = Some(value.parse().map_err(|_| invalid())?);
            }
            "name" if name.is_none() => name = Some(value),
            "as_text" if as_text.is_none() => {
                as_text = Some(value.parse().map_err(|_| invalid())?);
            }
            _ => return Err(invalid()),
        }
    }
    Ok(SheetImport {
        id: id.ok_or_else(invalid)?,
        revision: revision.ok_or_else(invalid)?,
        name,
        as_text: as_text.unwrap_or(false),
    })
}

fn command_search(query: Option<&str>) -> ApiResult<Reply> {
    let query = query.unwrap_or_default();
    if query.len() > 1024 {
        return Err(ApiError::invalid("Command search query is too long"));
    }
    let mut fields = std::collections::BTreeMap::new();
    for field in query.split('&').filter(|field| !field.is_empty()) {
        let (key, value) = field
            .split_once('=')
            .ok_or_else(|| ApiError::invalid("Expected command search query fields"))?;
        if !matches!(key, "workspace" | "query" | "offset")
            || fields
                .insert(key, decode_form_query_field(value, "command search")?)
                .is_some()
        {
            return Err(ApiError::invalid(
                "Unexpected or duplicate command search field",
            ));
        }
    }
    let get = |key| fields.get(key).map(String::as_str);
    let rows = crate::discovery_cli::studio_search(get("workspace"), get("query"), get("offset"))
        .map_err(ApiError::invalid)?;
    Ok(json_reply(StatusCode::OK, rows))
}

fn decode_form_query_field(field: &str, context: &str) -> ApiResult<String> {
    if field.split('%').skip(1).any(|escape| {
        !escape
            .as_bytes()
            .get(..2)
            .is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit))
    }) {
        return Err(ApiError::invalid(format!(
            "Invalid percent escape in {context} query"
        )));
    }
    let encoded = field.replace('+', " ");
    percent_decode_str(&encoded)
        .decode_utf8()
        .map(Cow::into_owned)
        .map_err(|_| ApiError::invalid(format!("Expected UTF-8 {context} query parameters")))
}

struct MeshMapRequest {
    revision: u64,
    material: String,
    tile: u32,
    map: liris::SculptMeshMap,
}

fn parse_mesh_map_request(query: Option<&str>) -> ApiResult<MeshMapRequest> {
    let (revision, fields) = revision_query_fields(query, "Mesh map")?;
    let slot = crate::sculpt_cli::MeshMapSlot::parse(
        fields
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str())),
    )
    .map_err(ApiError::invalid)?;
    Ok(MeshMapRequest {
        revision,
        material: slot.material.to_owned(),
        tile: slot.tile,
        map: slot.map,
    })
}

fn parse_texture_query(query: Option<&str>, kind: TextureQueryKind) -> ApiResult<TextureUpload> {
    let required = || {
        ApiError::invalid(match kind {
            TextureQueryKind::Upload => "Texture upload requires revision, material and tile",
            TextureQueryKind::Mask => {
                "Texture mask export requires revision, material, tile and layer"
            }
            TextureQueryKind::Channel => {
                "Texture channel export requires revision, material, tile and channel"
            }
        })
    };
    let mut revision = None;
    let mut material = None;
    let mut tile = None;
    let mut layer = None;
    let mut channel = None;
    for pair in query.ok_or_else(required)?.split('&') {
        let (name, value) = pair.split_once('=').ok_or_else(required)?;
        let name = decode_form_query_field(name, "texture")?;
        let value = decode_form_query_field(value, "texture")?;
        match name.as_str() {
            "revision" if revision.is_none() => {
                revision = Some(
                    value
                        .parse::<u64>()
                        .ok()
                        .filter(|_| value.bytes().all(|byte| byte.is_ascii_digit()))
                        .ok_or_else(|| {
                            ApiError::invalid("Expected a nonnegative integer revision")
                        })?,
                );
            }
            "material" if material.is_none() => {
                if !liris::is_valid_sculpt_material_name(&value) {
                    return Err(ApiError::invalid("Invalid Sculpt material name"));
                }
                material = Some(value);
            }
            "tile" if tile.is_none() => {
                tile = Some(crate::sculpt_cli::texture_tile(&value).map_err(ApiError::invalid)?);
            }
            "layer" if kind != TextureQueryKind::Upload && layer.is_none() && !value.is_empty() => {
                layer = Some(value)
            }
            "channel" if kind == TextureQueryKind::Channel && channel.is_none() => {
                channel = Some(
                    crate::sculpt_cli::texture_channel(&value)
                        .map_err(ApiError::invalid)?
                        .to_owned(),
                );
            }
            _ => {
                return Err(ApiError::invalid(format!(
                    "Unknown or repeated texture query parameter {name}"
                )));
            }
        }
    }
    if (kind == TextureQueryKind::Mask && layer.is_none())
        || (kind == TextureQueryKind::Channel && channel.is_none())
    {
        return Err(required());
    }
    Ok(TextureUpload {
        revision: revision.ok_or_else(required)?,
        material: material.ok_or_else(required)?,
        tile: tile.ok_or_else(required)?,
        layer,
        channel,
    })
}

type SculptCameraQuery<'a> = (u64, Vec<(std::borrow::Cow<'a, str>, String)>);

fn sculpt_camera_query<'a>(
    query: Option<&'a str>,
    action: &str,
) -> ApiResult<SculptCameraQuery<'a>> {
    let mut revision = None;
    let mut options = Vec::new();
    let query = query.ok_or_else(|| ApiError::invalid(format!("{action} requires revision=N")))?;
    for pair in query.split('&') {
        let (key, value) = pair
            .split_once('=')
            .ok_or_else(|| ApiError::invalid(format!("Expected {action} query keys and values")))?;
        let key = percent_decode_str(key)
            .decode_utf8()
            .map_err(|_| ApiError::invalid(format!("Invalid {action} query key")))?;
        let value = value.replace('+', " ");
        let value = percent_decode_str(&value)
            .decode_utf8()
            .map_err(|_| ApiError::invalid(format!("Invalid {action} query value")))?
            .into_owned();
        if key == "revision" {
            if revision.is_some() {
                return Err(ApiError::invalid(format!("Repeated {action} revision")));
            }
            revision = Some(
                value
                    .parse::<u64>()
                    .ok()
                    .filter(|_| value.bytes().all(|byte| byte.is_ascii_digit()))
                    .ok_or_else(|| ApiError::invalid("Expected a nonnegative integer revision"))?,
            );
        } else {
            options.push((key, value));
        }
    }
    let revision =
        revision.ok_or_else(|| ApiError::invalid(format!("{action} requires revision=N")))?;
    Ok((revision, options))
}

fn parse_sculpt_png_query(query: Option<&str>) -> ApiResult<(u64, SculptRenderOptions)> {
    let (revision, options) = sculpt_camera_query(query, "Sculpt PNG")?;
    let options = crate::sculpt_cli::render_options(
        options
            .iter()
            .map(|(key, value)| (key.as_ref(), value.as_ref())),
    )
    .map_err(ApiError::invalid)?;
    Ok((revision, options))
}

fn parse_image_query(
    query: Option<&str>,
    animation: Option<AnimatedImage>,
    jpeg: bool,
) -> ApiResult<ImageOptions> {
    let animated = animation.is_some();
    let webp = animation == Some(AnimatedImage::Webp);
    let quality_movie = matches!(animation, Some(AnimatedImage::Mov | AnimatedImage::Mp4));
    let prores = animation == Some(AnimatedImage::ProRes);
    let mov = quality_movie || prores;
    let sprite_sheet = animation == Some(AnimatedImage::SpriteSheet);
    let lottie = animation == Some(AnimatedImage::Lottie);
    let media = if jpeg {
        "JPEG"
    } else {
        animation.map_or("PNG", AnimatedImage::name)
    };
    let mut board = None;
    let mut burn_captions = None;
    let mut frame = None;
    let mut scale = None;
    let mut background = None;
    let mut revision = None;
    let mut from = None;
    let mut to = None;
    let mut loops = None;
    let mut direction = None;
    let mut quality = None;
    let mut include_audio = None;
    let mut profile = None;
    let mut alpha = None;
    let mut columns = None;
    let mut padding = None;
    let mut lottie_mode = None;
    if let Some(query) = query {
        for pair in query.split('&') {
            let (key, value) = pair.split_once('=').ok_or_else(|| {
                ApiError::invalid(format!("Expected {media} query keys and values"))
            })?;
            let key = percent_decode_str(key)
                .decode_utf8()
                .map_err(|_| ApiError::invalid(format!("Invalid {media} query key")))?;
            let value = percent_decode_str(value)
                .decode_utf8()
                .map_err(|_| ApiError::invalid(format!("Invalid {media} query value")))?;
            match key.as_ref() {
                "board" if board.is_none() => {
                    if !Artboard::is_valid_id(&value) {
                        return Err(ApiError::invalid("Invalid artboard ID"));
                    }
                    board = Some(value.into_owned());
                }
                "burn_captions" if burn_captions.is_none() && (!animated || mov) => {
                    if !Artboard::is_valid_id(&value) {
                        return Err(ApiError::invalid("Invalid caption track ID"));
                    }
                    burn_captions = Some(value.into_owned());
                }
                "scale" if scale.is_none() => {
                    scale = value.parse::<u32>().ok().filter(|parsed| {
                        value.bytes().all(|byte| byte.is_ascii_digit())
                            && (1..=PNG_MAX_SCALE).contains(parsed)
                    });
                    if scale.is_none() {
                        return Err(ApiError::invalid(format!(
                            "{media} scale must be an integer from 1 to {PNG_MAX_SCALE}"
                        )));
                    }
                }
                "background" if background.is_none() => {
                    if !value.strip_prefix('#').is_some_and(|hex| {
                        hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
                    }) {
                        return Err(ApiError::invalid(format!(
                            "{media} background must use #RRGGBB"
                        )));
                    }
                    background = Some(value.into_owned());
                }
                "frame" if !animated && frame.is_none() => {
                    frame = Some(crate::video::frame_number(&value).map_err(ApiError::invalid)?);
                }
                "revision" if revision.is_none() => {
                    revision = Some(
                        value
                            .parse::<u64>()
                            .ok()
                            .filter(|_| value.bytes().all(|byte| byte.is_ascii_digit()))
                            .ok_or_else(|| {
                                ApiError::invalid("Expected a nonnegative integer revision")
                            })?,
                    );
                }
                "quality" if (jpeg || quality_movie) && quality.is_none() => {
                    quality = Some(crate::jpeg_cli::quality(&value).map_err(ApiError::invalid)?);
                }
                "audio" if mov && include_audio.is_none() => {
                    include_audio =
                        Some(crate::video::quicktime::audio(&value).map_err(ApiError::invalid)?);
                }
                "profile" if prores && profile.is_none() => {
                    profile = Some(liris::ProResProfile::parse(&value).map_err(ApiError::invalid)?);
                }
                "alpha" if prores && alpha.is_none() => {
                    alpha =
                        Some(value.parse::<bool>().map_err(|_| {
                            ApiError::invalid("ProRes alpha must be true or false")
                        })?);
                }
                "profile" | "alpha" if prores => {
                    return Err(ApiError::invalid(format!(
                        "Repeated ProRes query key {key:?}"
                    )));
                }
                "lottie_mode" if lottie && lottie_mode.is_none() => {
                    lottie_mode =
                        Some(crate::video::lottie::mode(&value).map_err(ApiError::invalid)?);
                }
                "lottie_mode" if lottie => {
                    return Err(ApiError::invalid("Repeated Lottie query key lottie_mode"));
                }
                "loop" if mov || sprite_sheet || lottie => {
                    return Err(ApiError::invalid(format!(
                        "{media} export does not accept loop"
                    )));
                }
                "columns" if sprite_sheet && columns.is_none() => {
                    columns = Some(
                        crate::video::sprite_sheet::columns(&value).map_err(ApiError::invalid)?,
                    );
                }
                "padding" if sprite_sheet && padding.is_none() => {
                    padding = Some(
                        crate::video::sprite_sheet::padding(&value).map_err(ApiError::invalid)?,
                    );
                }
                "columns" | "padding" if sprite_sheet => {
                    return Err(ApiError::invalid(format!(
                        "Repeated {media} query key {key:?}"
                    )));
                }
                "revision" | "quality" if key == "revision" || jpeg || quality_movie => {
                    return Err(ApiError::invalid(format!(
                        "Repeated {media} query key {key:?}"
                    )));
                }
                "audio" if mov => {
                    return Err(ApiError::invalid("Repeated QuickTime query key audio"));
                }
                "from" if animated && from.is_none() => {
                    from = Some(crate::video::frame_number(&value).map_err(ApiError::invalid)?);
                }
                "to" if animated && to.is_none() => {
                    to = Some(crate::video::frame_number(&value).map_err(ApiError::invalid)?);
                }
                "loop" if animated && loops.is_none() => {
                    loops = Some(crate::video::loop_count(&value).map_err(ApiError::invalid)?);
                }
                "direction" if webp && direction.is_none() => {
                    direction = Some(
                        value
                            .parse::<liris::WebpDirection>()
                            .map_err(ApiError::invalid)?,
                    );
                }
                "direction" if webp => {
                    return Err(ApiError::invalid("Repeated WebP query key direction"));
                }
                "frame" if animated => {
                    return Err(ApiError::invalid(format!(
                        "{media} exports use from and to instead of frame",
                    )));
                }
                "board" | "scale" | "background" | "frame" => {
                    return Err(ApiError::invalid(format!(
                        "Repeated {media} query key {key:?}"
                    )));
                }
                "revision" | "from" | "to" | "loop" if animated => {
                    return Err(ApiError::invalid(format!(
                        "Repeated {media} query key {key:?}"
                    )));
                }
                _ => {
                    return Err(ApiError::invalid(format!(
                        "Unknown {media} query key {key:?}"
                    )));
                }
            }
        }
    }
    let require_revision =
        || revision.ok_or_else(|| ApiError::invalid(format!("{media} export requires revision")));
    if burn_captions.is_some() && (revision.is_none() || !mov && frame.is_none()) {
        return Err(ApiError::invalid(
            "Caption burn-in requires revision and a still frame or movie export",
        ));
    }
    let source = if let Some(format) = animation {
        let render = match format {
            AnimatedImage::Apng => AnimationRender::Apng(loops.unwrap_or(0)),
            AnimatedImage::Gif => AnimationRender::Gif(
                crate::video::gif_loop_count(loops.unwrap_or(0)).map_err(ApiError::invalid)?,
            ),
            AnimatedImage::Webp => {
                let loops = loops.unwrap_or(0);
                if loops > liris::WEBP_MAX_LOOPS {
                    return Err(ApiError::invalid(format!(
                        "WebP plays must be between 0 and {}",
                        liris::WEBP_MAX_LOOPS
                    )));
                }
                AnimationRender::Webp {
                    loops,
                    direction: direction.unwrap_or_default(),
                }
            }
            AnimatedImage::SpriteSheet => AnimationRender::SpriteSheet {
                columns,
                padding: padding.unwrap_or(0),
            },
            AnimatedImage::Lottie => AnimationRender::Lottie(lottie_mode.unwrap_or_default()),
            AnimatedImage::Mov => AnimationRender::Mov {
                quality: quality.unwrap_or(liris::JPEG_DEFAULT_QUALITY),
                include_audio: include_audio.unwrap_or(true),
            },
            AnimatedImage::Mp4 => AnimationRender::Mp4 {
                quality: quality.unwrap_or(liris::JPEG_DEFAULT_QUALITY),
                include_audio: include_audio.unwrap_or(true),
            },
            AnimatedImage::ProRes => {
                let export = liris::ProResOptions {
                    profile: profile.unwrap_or_default(),
                    alpha: alpha.unwrap_or(false),
                    include_audio: include_audio.unwrap_or(true),
                };
                export
                    .validate(background.as_deref())
                    .map_err(ApiError::invalid)?;
                AnimationRender::ProRes(export)
            }
        };
        ImageSource::Animation {
            render,
            revision: require_revision()?,
            from,
            to,
        }
    } else {
        ImageSource::Frame {
            frame,
            revision: if jpeg {
                Some(require_revision()?)
            } else {
                revision
            },
            jpeg_quality: jpeg.then(|| quality.unwrap_or(liris::JPEG_DEFAULT_QUALITY)),
        }
    };
    Ok(ImageOptions {
        board,
        source,
        burn_captions,
        scale: scale.unwrap_or(1),
        background,
    })
}

fn publication_preview_reply(
    document: &Document,
    board: &str,
    media: &'static str,
    bytes: Vec<u8>,
    slot: OwnedSemaphorePermit,
) -> ApiResult<Reply> {
    let mut reply = response(
        StatusCode::OK,
        media,
        Bytes::from_owner(SlottedBody { bytes, _slot: slot }),
    );
    if let Some((_, characters)) = document
        .publication_page_overset(board)
        .map_err(render_error)?
    {
        reply.headers_mut().insert(
            HeaderName::from_static("x-liris-overset-characters"),
            HeaderValue::from_str(&characters.to_string()).expect("decimal character count"),
        );
    }
    Ok(reply)
}

fn render_error(error: String) -> ApiError {
    ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, error)
}

fn require_export_board(document: &Document, board: &str) -> ApiResult<()> {
    if document
        .artboards()
        .iter()
        .any(|candidate| candidate.id == board)
    {
        Ok(())
    } else {
        Err(ApiError::not_found(format!("unknown artboard {board:?}")))
    }
}

fn export_filename(project_filename: &str, board: Option<&str>, extension: &str) -> String {
    // ProjectInfo supplies an ASCII slug and Artboard validates optional IDs.
    let stem = project_filename
        .strip_suffix(".svg")
        .expect("project SVG filename");
    let available = MAX_FILENAME_BYTES - extension.len() - board.map_or(0, |id| 1 + id.len());
    let stem = stem[..stem.len().min(available)].trim_end_matches('-');
    match board {
        Some(board) => format!("{stem}-{board}{extension}"),
        None => format!("{stem}{extension}"),
    }
}

fn attachment(media: &'static str, bytes: impl Into<Bytes>, filename: &str) -> ApiResult<Reply> {
    let mut reply = response(StatusCode::OK, media, bytes);
    let header = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
        .map_err(ApiError::unavailable)?;
    reply.headers_mut().insert(CONTENT_DISPOSITION, header);
    Ok(reply)
}

fn project_route(path: &str) -> (Option<&str>, &str) {
    if let Some(path) = path.strip_prefix("/projects/") {
        let (id, endpoint) = path.split_once('/').unwrap_or((path, ""));
        (Some(id), endpoint)
    } else {
        (None, path.trim_start_matches('/'))
    }
}

fn asset(path: &str) -> Option<(&'static [u8], &'static str)> {
    Some(match path {
        "/" => (INDEX, HTML),
        "/sheet-sparklines.js" => (
            include_bytes!("../studio/sheet-sparklines.js"),
            "text/javascript; charset=utf-8",
        ),
        "/sheet-views.js" => (
            include_bytes!("../studio/sheet-views.js"),
            "text/javascript; charset=utf-8",
        ),
        "/preferences.js" => (
            include_bytes!("../studio/preferences.js"),
            "text/javascript; charset=utf-8",
        ),
        "/project-handoff.js" => (
            include_bytes!("../studio/project-handoff.js"),
            "text/javascript; charset=utf-8",
        ),
        "/revision-review.js" => (
            include_bytes!("../studio/revision-review.js"),
            "text/javascript; charset=utf-8",
        ),
        "/photo-collection-export.js" => (
            include_bytes!("../studio/photo-collection-export.js"),
            "text/javascript; charset=utf-8",
        ),
        "/photo-trash.js" => (
            include_bytes!("../studio/photo-trash.js"),
            "text/javascript; charset=utf-8",
        ),
        "/photo-stacks.js" => (
            include_bytes!("../studio/photo-stacks.js"),
            "text/javascript; charset=utf-8",
        ),
        "/photo-smart-albums.js" => (
            include_bytes!("../studio/photo-smart-albums.js"),
            "text/javascript; charset=utf-8",
        ),
        "/photo-mask-refine.js" => (
            include_bytes!("../studio/photo-mask-refine.js"),
            "text/javascript; charset=utf-8",
        ),
        "/photo-mask-effects.js" => (
            include_bytes!("../studio/photo-mask-effects.js"),
            "text/javascript; charset=utf-8",
        ),
        "/photo-develop-variants.js" => (
            include_bytes!("../studio/photo-develop-variants.js"),
            "text/javascript; charset=utf-8",
        ),
        "/photo-import-choices.js" => (
            include_bytes!("../studio/photo-import-choices.js"),
            "text/javascript; charset=utf-8",
        ),
        "/photo-catalog-fields.js" => (
            include_bytes!("../studio/photo-catalog-fields.js"),
            "text/javascript; charset=utf-8",
        ),
        "/photo-catalog-sync.js" => (
            include_bytes!("../studio/photo-catalog-sync.js"),
            "text/javascript; charset=utf-8",
        ),
        "/photo-actions.js" => (
            include_bytes!("../studio/photo-actions.js"),
            "text/javascript; charset=utf-8",
        ),
        "/action-recipes.js" => (
            include_bytes!("../studio/action-recipes.js"),
            "text/javascript; charset=utf-8",
        ),
        "/asset-links.js" => (
            include_bytes!("../studio/asset-links.js"),
            "text/javascript; charset=utf-8",
        ),
        "/organizations.js" => (
            include_bytes!("../studio/organizations.js"),
            "text/javascript; charset=utf-8",
        ),
        "/project-sync.js" => (
            include_bytes!("../studio/project-sync.js"),
            "text/javascript; charset=utf-8",
        ),
        "/extensions.js" => (
            include_bytes!("../studio/extensions.js"),
            "text/javascript; charset=utf-8",
        ),
        "/draw-grid-split.js" => (
            include_bytes!("../studio/draw-grid-split.js"),
            "text/javascript; charset=utf-8",
        ),
        "/sculpt-texture-ray.js" => (
            include_bytes!("../studio/sculpt-texture-ray.js"),
            "text/javascript; charset=utf-8",
        ),
        "/sculpt-texture-picks.js" => (
            include_bytes!("../studio/sculpt-texture-picks.js"),
            "text/javascript; charset=utf-8",
        ),
        "/app.js" => (
            include_bytes!("../studio/app.js"),
            "text/javascript; charset=utf-8",
        ),
        "/audio-beats.js" => (
            include_bytes!("../studio/audio-beats.js"),
            "text/javascript; charset=utf-8",
        ),
        "/animation-exchange.js" => (
            include_bytes!("../studio/animation-exchange.js"),
            "text/javascript; charset=utf-8",
        ),
        "/aaf.js" => (
            include_bytes!("../studio/aaf.js"),
            "text/javascript; charset=utf-8",
        ),
        "/audio-recording.js" => (
            include_bytes!("../studio/audio-recording.js"),
            "text/javascript; charset=utf-8",
        ),
        "/sample-browser.js" => (
            include_bytes!("../studio/sample-browser.js"),
            "text/javascript; charset=utf-8",
        ),
        "/audio-punch.js" => (
            include_bytes!("../studio/audio-punch.js"),
            "text/javascript; charset=utf-8",
        ),
        "/audio-editor-report.js" => (
            include_bytes!("../studio/audio-editor-report.js"),
            "text/javascript; charset=utf-8",
        ),
        "/audio-stereo-review.js" => (
            include_bytes!("../studio/audio-stereo-review.js"),
            "text/javascript; charset=utf-8",
        ),
        "/audio-roundtrip.js" => (
            include_bytes!("../studio/audio-roundtrip.js"),
            "text/javascript; charset=utf-8",
        ),
        "/audio-transients.js" => (
            include_bytes!("../studio/audio-transients.js"),
            "text/javascript; charset=utf-8",
        ),
        "/audio-mixer.js" => (
            include_bytes!("../studio/audio-mixer.js"),
            "text/javascript; charset=utf-8",
        ),
        "/audio-monitor-worklet.js" => (
            include_bytes!("../studio/audio-monitor-worklet.js"),
            "text/javascript; charset=utf-8",
        ),
        "/audio-capture-worklet.js" => (
            include_bytes!("../studio/audio-capture-worklet.js"),
            "text/javascript; charset=utf-8",
        ),
        "/publication-booklet.js" => (
            include_bytes!("../studio/publication-booklet.js"),
            "text/javascript; charset=utf-8",
        ),
        "/paste-boards.js" => (
            include_bytes!("../studio/paste-boards.js"),
            "text/javascript; charset=utf-8",
        ),
        "/publication-duplicate.js" => (
            include_bytes!("../studio/publication-duplicate.js"),
            "text/javascript; charset=utf-8",
        ),
        "/publication-numbering.js" => (
            include_bytes!("../studio/publication-numbering.js"),
            "text/javascript; charset=utf-8",
        ),
        "/publication-package.js" => (
            include_bytes!("../studio/publication-package.js"),
            "text/javascript; charset=utf-8",
        ),
        "/publication-native-batch.js" => (
            include_bytes!("../studio/publication-native-batch.js"),
            "text/javascript; charset=utf-8",
        ),
        "/publication-artwork-batch.js" => (
            include_bytes!("../studio/publication-artwork-batch.js"),
            "text/javascript; charset=utf-8",
        ),
        "/draw-selection-sets.js" => (
            include_bytes!("../studio/draw-selection-sets.js"),
            "text/javascript; charset=utf-8",
        ),
        "/draw-color-edits.js" => (
            include_bytes!("../studio/draw-color-edits.js"),
            "text/javascript; charset=utf-8",
        ),
        "/draw-object-blend.js" => (
            include_bytes!("../studio/draw-object-blend.js"),
            "text/javascript; charset=utf-8",
        ),
        "/draw-shift-keys.js" => (
            include_bytes!("../studio/draw-shift-keys.js"),
            "text/javascript; charset=utf-8",
        ),
        "/font-session.js" => (
            include_bytes!("../studio/font-session.js"),
            "text/javascript; charset=utf-8",
        ),
        "/font-labels.js" => (
            include_bytes!("../studio/font-labels.js"),
            "text/javascript; charset=utf-8",
        ),
        "/draw-scenes.js" => (
            include_bytes!("../studio/draw-scenes.js"),
            "text/javascript; charset=utf-8",
        ),
        "/compositions.js" => (
            include_bytes!("../studio/compositions.js"),
            "text/javascript; charset=utf-8",
        ),

        "/inspection.js" => (
            include_bytes!("../studio/inspection.js"),
            "text/javascript; charset=utf-8",
        ),
        "/strip-silence.js" => (
            include_bytes!("../studio/strip-silence.js"),
            "text/javascript; charset=utf-8",
        ),
        "/gradient-presets.js" => (
            include_bytes!("../studio/gradient-presets.js"),
            "text/javascript; charset=utf-8",
        ),
        "/plugin-bounce.js" => (
            include_bytes!("../studio/plugin-bounce.js"),
            "text/javascript; charset=utf-8",
        ),
        "/penpot.js" => (
            include_bytes!("../studio/penpot.js"),
            "text/javascript; charset=utf-8",
        ),
        "/draw-animation-import.js" => (
            include_bytes!("../studio/draw-animation-import.js"),
            "text/javascript; charset=utf-8",
        ),
        "/vector-pdf.js" => (
            include_bytes!("../studio/vector-pdf.js"),
            "text/javascript; charset=utf-8",
        ),
        "/draw-appearance.js" => (
            include_bytes!("../studio/draw-appearance.js"),
            "text/javascript; charset=utf-8",
        ),
        "/compounds.js" => (
            include_bytes!("../studio/compounds.js"),
            "text/javascript; charset=utf-8",
        ),
        "/components.js" => (
            include_bytes!("../studio/components.js"),
            "text/javascript; charset=utf-8",
        ),
        "/symbols.js" => (
            include_bytes!("../studio/symbols.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-proxies.js" => (
            include_bytes!("../studio/video-proxies.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-recording-slate.js" => (
            include_bytes!("../studio/video-recording-slate.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-recordings.js" => (
            include_bytes!("../studio/video-recordings.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-recording-preview.js" => (
            include_bytes!("../studio/video-recording-preview.js"),
            "application/javascript; charset=utf-8",
        ),
        "/video-episode-audio.js" => (
            include_bytes!("../studio/video-episode-audio.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-caption-editor.js" => (
            include_bytes!("../studio/video-caption-editor.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-episode-publication.js" => (
            include_bytes!("../studio/video-episode-publication.js"),
            "text/javascript; charset=utf-8",
        ),
        "/sculpt-physics.js" => (
            include_bytes!("../studio/sculpt-physics.js"),
            "text/javascript; charset=utf-8",
        ),
        "/sculpt-motion-review.js" => (
            include_bytes!("../studio/sculpt-motion-review.js"),
            "text/javascript; charset=utf-8",
        ),
        "/sculpt-animation.js" => (
            include_bytes!("../studio/sculpt-animation.js"),
            "text/javascript; charset=utf-8",
        ),
        "/sculpt-scene.js" => (
            include_bytes!("../studio/sculpt-scene.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-episode-graphics.js" => (
            include_bytes!("../studio/video-episode-graphics.js"),
            "text/javascript; charset=utf-8",
        ),
        "/episode-thumbnail.js" => (
            include_bytes!("../studio/episode-thumbnail.js"),
            "text/javascript; charset=utf-8",
        ),
        "/sculpt-lighting.js" => (
            include_bytes!("../studio/sculpt-lighting.js"),
            "text/javascript; charset=utf-8",
        ),
        "/sculpt-density.js" => (
            include_bytes!("../studio/sculpt-density.js"),
            "text/javascript; charset=utf-8",
        ),
        "/sculpt-organic.js" => (
            include_bytes!("../studio/sculpt-organic.js"),
            "text/javascript; charset=utf-8",
        ),
        "/sculpt-modifiers.js" => (
            include_bytes!("../studio/sculpt-modifiers.js"),
            "text/javascript; charset=utf-8",
        ),
        "/sculpt-components.js" => (
            include_bytes!("../studio/sculpt-components.js"),
            "text/javascript; charset=utf-8",
        ),
        "/sculpt-texture-mix.js" => (
            include_bytes!("../studio/sculpt-texture-mix.js"),
            "text/javascript; charset=utf-8",
        ),
        "/docs-merge-recipients.js" => (
            include_bytes!("../studio/docs-merge-recipients.js"),
            "text/javascript; charset=utf-8",
        ),
        "/sculpt-texture-stack.js" => (
            include_bytes!("../studio/sculpt-texture-stack.js"),
            "text/javascript; charset=utf-8",
        ),
        "/sculpt-decal.js" => (
            include_bytes!("../studio/sculpt-decal.js"),
            "text/javascript; charset=utf-8",
        ),
        "/sculpt-geometry.js" => (
            include_bytes!("../studio/sculpt-geometry.js"),
            "text/javascript; charset=utf-8",
        ),
        "/sculpt-rig.js" => (
            include_bytes!("../studio/sculpt-rig.js"),
            "text/javascript; charset=utf-8",
        ),
        "/brand-kit.js" => (
            include_bytes!("../studio/brand-kit.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-product-insert.js" => (
            include_bytes!("../studio/video-product-insert.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-episode.js" => (
            include_bytes!("../studio/video-episode.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-episode-render.js" => (
            include_bytes!("../studio/video-episode-render.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-paste-keys.js" => (
            include_bytes!("../studio/video-paste-keys.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-label-presets.js" => (
            include_bytes!("../studio/video-label-presets.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-reverse-keys.js" => (
            include_bytes!("../studio/video-reverse-keys.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-through-edits.js" => (
            include_bytes!("../studio/video-through-edits.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-source-frames.js" => (
            include_bytes!("../studio/video-source-frames.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-caption-gestures.js" => (
            include_bytes!("../studio/video-caption-gestures.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-captions.js" => (
            include_bytes!("../studio/video-captions.js"),
            "text/javascript; charset=utf-8",
        ),
        "/photo-sampler-points.js" => (
            include_bytes!("../studio/photo-sampler-points.js"),
            "text/javascript; charset=utf-8",
        ),
        "/photo-dimensions.js" => (
            include_bytes!("../studio/photo-dimensions.js"),
            "text/javascript; charset=utf-8",
        ),
        "/photo-lens.js" => (
            include_bytes!("../studio/photo-lens.js"),
            "text/javascript; charset=utf-8",
        ),
        "/photo-perspective.js" => (
            include_bytes!("../studio/photo-perspective.js"),
            "text/javascript; charset=utf-8",
        ),
        "/photo-layer-comps.js" => (
            include_bytes!("../studio/photo-layer-comps.js"),
            "text/javascript; charset=utf-8",
        ),
        "/photo-print.js" => (
            include_bytes!("../studio/photo-print.js"),
            "text/javascript; charset=utf-8",
        ),
        "/photo-depth.js" => (
            include_bytes!("../studio/photo-depth.js"),
            "text/javascript; charset=utf-8",
        ),
        "/texture-mask-bitmap.js" => (
            include_bytes!("../studio/texture-mask-bitmap.js"),
            "text/javascript; charset=utf-8",
        ),
        "/stencil-placement.js" => (
            include_bytes!("../studio/stencil-placement.js"),
            "text/javascript; charset=utf-8",
        ),
        "/stencil-print-proof.js" => (
            include_bytes!("../studio/stencil-print-proof.js"),
            "text/javascript; charset=utf-8",
        ),
        "/stencil-registration.js" => (
            include_bytes!("../studio/stencil-registration.js"),
            "text/javascript; charset=utf-8",
        ),
        "/stencil-production.js" => (
            include_bytes!("../studio/stencil-production.js"),
            "text/javascript; charset=utf-8",
        ),
        "/stencil.js" => (
            include_bytes!("../studio/stencil.js"),
            "text/javascript; charset=utf-8",
        ),
        "/slide-comments.js" => (
            include_bytes!("../studio/slide-comments.js"),
            "text/javascript; charset=utf-8",
        ),
        "/slide-links.js" => (
            include_bytes!("../studio/slide-links.js"),
            "text/javascript; charset=utf-8",
        ),
        "/slide-previews.js" => (
            include_bytes!("../studio/slide-previews.js"),
            "text/javascript; charset=utf-8",
        ),
        "/slide-timing.js" => (
            include_bytes!("../studio/slide-timing.js"),
            "text/javascript; charset=utf-8",
        ),
        "/slide-playback.js" => (
            include_bytes!("../studio/slide-playback.js"),
            "text/javascript; charset=utf-8",
        ),
        "/slide-arrange.js" => (
            include_bytes!("../studio/slide-arrange.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-range-edit.js" => (
            include_bytes!("../studio/video-range-edit.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-gaps.js" => (
            include_bytes!("../studio/video-gaps.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-frame-snapshots.js" => (
            include_bytes!("../studio/video-frame-snapshots.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-frame-monitor.js" => (
            include_bytes!("../studio/video-frame-monitor.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-guides.js" => (
            include_bytes!("../studio/video-guides.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-scopes.js" => (
            include_bytes!("../studio/video-scopes.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-clip-grade.js" => (
            include_bytes!("../studio/video-clip-grade.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-paste-attributes.js" => (
            include_bytes!("../studio/video-paste-attributes.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-replace-picture.js" => (
            include_bytes!("../studio/video-replace-picture.js"),
            "text/javascript; charset=utf-8",
        ),
        "/video-frame-hold.js" => (
            include_bytes!("../studio/video-frame-hold.js"),
            "text/javascript; charset=utf-8",
        ),
        "/slide-media.js" => (
            include_bytes!("../studio/slide-media.js"),
            "text/javascript; charset=utf-8",
        ),
        "/slide-masters.js" => (
            include_bytes!("../studio/slide-masters.js"),
            "text/javascript; charset=utf-8",
        ),
        "/artwork-find.js" => (
            include_bytes!("../studio/artwork-find.js"),
            "text/javascript; charset=utf-8",
        ),
        "/docs-find.js" => (
            include_bytes!("../studio/docs-find.js"),
            "text/javascript; charset=utf-8",
        ),
        "/docs-compare.js" => (
            include_bytes!("../studio/docs-compare.js"),
            "text/javascript; charset=utf-8",
        ),
        "/docs-text-fragment.js" => (
            include_bytes!("../studio/docs-text-fragment.js"),
            "text/javascript; charset=utf-8",
        ),
        "/beat-arrangements.js" => (
            include_bytes!("../studio/beat-arrangements.js"),
            "text/javascript; charset=utf-8",
        ),
        "/docs-format-painter.js" => (
            include_bytes!("../studio/docs-format-painter.js"),
            "text/javascript; charset=utf-8",
        ),
        "/docs-report-structure.js" => (
            include_bytes!("../studio/docs-report-structure.js"),
            "text/javascript; charset=utf-8",
        ),
        "/docs-report-sources.js" => (
            include_bytes!("../studio/docs-report-sources.js"),
            "text/javascript; charset=utf-8",
        ),
        "/docs-read-aloud.js" => (
            include_bytes!("../studio/docs-read-aloud.js"),
            "text/javascript; charset=utf-8",
        ),
        "/docs-report.js" => (
            include_bytes!("../studio/docs-report.js"),
            "text/javascript; charset=utf-8",
        ),
        "/pdf-editor.js" => (
            include_bytes!("../studio/pdf-editor.js"),
            "text/javascript; charset=utf-8",
        ),
        "/multicam.js" => (
            include_bytes!("../studio/multicam.js"),
            "text/javascript; charset=utf-8",
        ),
        "/expression-studio.js" => (
            include_bytes!("../studio/expression-studio.js"),
            "text/javascript; charset=utf-8",
        ),
        "/prototype-input.js" => (
            include_bytes!("../studio/prototype-input.js"),
            "text/javascript; charset=utf-8",
        ),
        "/motion-mask-stack.js" => (
            include_bytes!("../studio/motion-mask-stack.js"),
            "text/javascript; charset=utf-8",
        ),
        "/draw-scene-camera.js" => (
            include_bytes!("../studio/draw-scene-camera.js"),
            "text/javascript; charset=utf-8",
        ),
        "/motion-scene.js" => (
            include_bytes!("../studio/motion-scene.js"),
            "text/javascript; charset=utf-8",
        ),
        "/cad-layer-states.js" => (
            include_bytes!("../studio/cad-layer-states.js"),
            "text/javascript; charset=utf-8",
        ),
        "/cad-arcs.js" => (
            include_bytes!("../studio/cad-arcs.js"),
            "text/javascript; charset=utf-8",
        ),
        "/cad.js" => (
            include_bytes!("../studio/cad.js"),
            "text/javascript; charset=utf-8",
        ),
        "/material-sbs.js" => (
            include_bytes!("../studio/material-sbs.js"),
            "text/javascript; charset=utf-8",
        ),
        "/material-layout.js" => (
            include_bytes!("../studio/material-layout.js"),
            "text/javascript; charset=utf-8",
        ),
        "/material-duplicate.js" => (
            include_bytes!("../studio/material-duplicate.js"),
            "text/javascript; charset=utf-8",
        ),
        "/material-transfer.js" => (
            include_bytes!("../studio/material-transfer.js"),
            "text/javascript; charset=utf-8",
        ),
        "/material-comments.js" => (
            include_bytes!("../studio/material-comments.js"),
            "text/javascript; charset=utf-8",
        ),
        "/material.js" => (
            include_bytes!("../studio/material.js"),
            "text/javascript; charset=utf-8",
        ),
        "/material.css" => (
            include_bytes!("../studio/material.css"),
            "text/css; charset=utf-8",
        ),
        "/cad_dxf.js" => (
            include_bytes!("../studio/cad_dxf.js"),
            "text/javascript; charset=utf-8",
        ),
        "/cad_details.js" => (
            include_bytes!("../studio/cad_details.js"),
            "text/javascript; charset=utf-8",
        ),
        "/cad.css" => (include_bytes!("../studio/cad.css"), CSS),
        "/style.css" => (include_bytes!("../studio/style.css"), CSS),
        "/icons.svg" => (include_bytes!("../studio/icons.svg"), SVG),
        "/inter.woff2" => (include_bytes!("../studio/inter.woff2"), "font/woff2"),
        "/mono.woff2" => (include_bytes!("../studio/mono.woff2"), "font/woff2"),
        "/licenses" => (
            include_bytes!("../studio/NOTICE"),
            "text/plain; charset=utf-8",
        ),
        _ => return None,
    })
}

fn response(status: StatusCode, media: &'static str, bytes: impl Into<Bytes>) -> Reply {
    let mut reply = Response::new(
        Full::new(bytes.into())
            .map_err(|never| match never {})
            .boxed_unsync(),
    );
    *reply.status_mut() = status;
    let headers = reply.headers_mut();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(media));
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    headers.insert("content-security-policy", HeaderValue::from_static(
        "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob:; object-src 'none'; base-uri 'none'; frame-ancestors 'none'",
    ));
    reply
}

fn json_reply(status: StatusCode, value: impl serde::Serialize) -> Reply {
    match serde_json::to_vec(&value) {
        Ok(bytes) => response(status, JSON, bytes),
        Err(_) => response(
            StatusCode::INTERNAL_SERVER_ERROR,
            JSON,
            r#"{"error":"Could not encode Studio response"}"#,
        ),
    }
}

fn single_header(headers: &HeaderMap, name: HeaderName) -> Result<Option<&str>, ()> {
    let mut values = headers.get_all(name).iter();
    let first = values
        .next()
        .map(HeaderValue::to_str)
        .transpose()
        .map_err(|_| ())?;
    if values.next().is_some() {
        return Err(());
    }
    Ok(first)
}

fn permitted(studio: &Studio, headers: &HeaderMap, mutates: bool) -> bool {
    let Ok(Some(host)) = single_header(headers, HOST) else {
        return false;
    };
    if host != studio.authority && host != studio.localhost {
        return false;
    }
    match single_header(headers, ORIGIN) {
        Ok(None) => !mutates,
        Ok(Some(origin)) => origin.strip_prefix("http://") == Some(host),
        Err(()) => false,
    }
}

fn decode_font_header<'a>(
    headers: &'a HeaderMap,
    name: &'static str,
    encoded_limit: usize,
) -> ApiResult<Option<Cow<'a, str>>> {
    let invalid = || {
        ApiError::invalid(format!(
            "{name} must be a single percent-encoded UTF-8 header"
        ))
    };
    let Some(value) =
        single_header(headers, HeaderName::from_static(name)).map_err(|_| invalid())?
    else {
        return Ok(None);
    };
    if value.len() > encoded_limit
        || value.split('%').skip(1).any(|escape| {
            !escape
                .as_bytes()
                .get(..2)
                .is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit))
        })
    {
        return Err(invalid());
    }
    percent_decode_str(value)
        .decode_utf8()
        .map(Some)
        .map_err(|_| invalid())
}

fn font_sample_header(headers: &HeaderMap) -> ApiResult<String> {
    let sample = decode_font_header(headers, "x-liris-sample", liris::FONT_SAMPLE_MAX_CHARS * 12)?
        .unwrap_or(Cow::Borrowed(liris::FONT_DEFAULT_SAMPLE));
    liris::validate_font_sample(&sample).map_err(ApiError::invalid)?;
    Ok(sample.into_owned())
}

fn font_axes_header(headers: &HeaderMap) -> ApiResult<liris::FontAxes> {
    let encoded_limit = crate::typography_cli::AXES_JSON_MAX_BYTES * 3;
    decode_font_header(headers, "x-liris-axes", encoded_limit)?
        .map(|value| crate::typography_cli::parse_axes(&value).map_err(ApiError::invalid))
        .transpose()
        .map(Option::unwrap_or_default)
}

async fn bounded_body<B>(action: &Post, headers: &HeaderMap, body: B) -> ApiResult<Bytes>
where
    B: Body<Data = Bytes>,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    // Empty text and delimited files produce an empty paragraph or sheet.
    let minimum = usize::from(!matches!(
        action,
        Post::ImportTxt | Post::ImportDelimited(_) | Post::ImportSheet(..)
    ));
    let (media, limit, error) = match action {
        Post::InspectVideoSnapshot | Post::CompareVideoSnapshot(..) => (
            JSON,
            liris::VIDEO_SNAPSHOT_MAX_BYTES,
            "Choose a bounded Video snapshot JSON file",
        ),
        Post::StripSilence(_) => (
            JSON,
            strip_silence::MAX_BODY,
            "Expected strip silence options and revision",
        ),
        Post::PdfBates(_) => (
            JSON,
            pdf_bates::MAX_BODY,
            "Expected a bounded Bates set request",
        ),
        Post::ArtworkFind(..) => (
            JSON,
            artwork_find::MAX_BODY,
            "Expected bounded artwork find and replace options",
        ),
        Post::DocsFind(..) => (
            JSON,
            docs_find::MAX_BODY,
            "Expected bounded report find options",
        ),
        Post::DocsCompare(..) => (
            JSON,
            docs_compare::LIMIT,
            "Choose a revised document of at most 16 MiB",
        ),
        Post::GradientPresets(_) => (
            JSON,
            gradient_presets::MAX_BODY,
            "Expected a bounded gradient preset edit",
        ),
        Post::PluginAutomation(request) => (
            JSON,
            request.body_limit(),
            "Expected a bounded plug-in automation request",
        ),
        Post::PluginRender(request) => (
            JSON,
            request.body_limit(),
            "Expected a bounded offline plug-in job request",
        ),
        Post::PluginBounce(_) => (
            JSON,
            plugin_bounce::MAX_BODY,
            "Expected an external bounce request package and returned WAV in JSON",
        ),
        Post::Inspection(request) if request.is_hypothesis() => (
            JSON,
            liris::inspection::MAX_EDIT_BYTES,
            "Expected bounded hypothesis edit JSON of at most 16 KiB",
        ),
        Post::Inspection(_) => (
            JSON,
            liris::inspection::MAX_INPUT_BYTES,
            "Expected inspection evidence JSON of at most 4 MiB",
        ),
        Post::Preferences(_) => (
            JSON,
            preferences::MAX_BODY,
            "Preferences require a JSON body of at most 8 KiB",
        ),
        Post::PublicationPress { .. } => (
            "application/octet-stream",
            liris::PRESS_PROFILE_MAX_BYTES,
            "Choose a CMYK printer ICC profile of at most 4 MiB",
        ),
        Post::New => (JSON, NEW_LIMIT, "Expected new project details"),
        Post::RenderQueue(_) => (JSON, 4096, "Expected a render queue action"),
        Post::EpisodeRender(_) => (JSON, 4096, "Expected an episode render action"),
        Post::EpisodeDelivery(_) => (
            JSON,
            crate::video::episode_delivery::MAX_CAPTION_BYTES,
            "Expected bounded episode delivery options",
        ),
        Post::EpisodePackage(..) => (JSON, 4096, "Expected bounded episode package options"),
        Post::Recordings(..) => (JSON, 8192, "Expected a recording browser operation"),
        Post::RecordingSlate(..) => (JSON, 32 * 1024, "Expected a recording slate operation"),
        Post::RecordingPreview(..) => (JSON, 4096, "Expected bounded recording preview options"),
        Post::RecordingProxy(..) => (JSON, 2048, "Expected a recording proxy operation"),
        Post::Transcripts(..) => (
            JSON,
            liris::recordings::transcript::MAX_TRANSCRIPT_INPUT + 4096,
            "Expected a bounded recording transcript operation",
        ),
        Post::EpisodeAudio(..) => (
            JSON,
            crate::video::episode_audio::MAX_BODY as usize,
            "Expected bounded episode audio settings or preview options",
        ),
        Post::EpisodeThumbnail(..) => (JSON, 4096, "Expected bounded thumbnail options"),
        Post::SculptOrganic(..) => (JSON, 32 * 1024, "Expected a bounded Sculpt brush request"),
        Post::SculptModifiers(..) => (JSON, 8192, "Expected a bounded Sculpt modifier request"),
        Post::SculptTextureRay(..) => (
            JSON,
            crate::sculpt_cli::texture_ray::MAX_BODY,
            "Expected a projected texture lookup",
        ),
        Post::SculptTextureLayersAt(..) => (
            JSON,
            crate::sculpt_cli::texture_picks::MAX_BODY,
            "Expected a texture layer point query",
        ),
        Post::SculptTextureMix(..) => (
            JSON,
            crate::sculpt_cli::texture_mix::MAX_BYTES,
            "Expected texture channel mix JSON of at most 8 KiB",
        ),
        Post::MergeRecipients(..) => (
            JSON,
            crate::docs_cli::merge_recipients::MAX_BODY,
            "Expected recipient query JSON of at most 32 KiB",
        ),
        Post::SlideTimingPreview(..) => (
            JSON,
            crate::docs_cli::deck_timing::MAX_BODY,
            "Expected slide timing review JSON of at most 8 KiB",
        ),
        Post::PasteToArtboardsPreview(..) => (
            JSON,
            crate::paste_boards_cli::MAX_BODY,
            "Expected a bounded artboard paste review",
        ),
        Post::PublicationDuplicatePreview(..) => (
            JSON,
            crate::canvas::duplicate::MAX_BODY,
            "Expected publication copy review JSON of at most 4 KiB",
        ),
        Post::SculptTextureStackPreview(..) => (
            JSON,
            crate::sculpt_cli::texture_stack::MAX_BYTES,
            "Expected texture stack JSON of at most 8 KiB",
        ),
        Post::SculptDecal(..) => (
            JSON,
            liris::DECAL_SOURCE_MAX_BYTES.div_ceil(3) * 4 + 8192,
            "Expected a bounded Sculpt decal preview and an optional PNG up to 8 MiB",
        ),
        Post::SculptPhysics(..) => (JSON, 32, "Expected an empty Sculpt physics bake request"),
        Post::SculptPath(..) => (JSON, 8192, "Expected bounded Sculpt path render settings"),
        Post::SculptDense { .. } => (
            TXT,
            liris::sculpt_density::DENSE_OBJ_MAX_BYTES,
            "Choose a dense OBJ file of at most 24 MiB",
        ),
        Post::SculptComponents(..) => (JSON, 8192, "Expected a bounded Sculpt component request"),
        Post::SculptGeometry(..) => (
            JSON,
            crate::sculpt_cli::geometry::MAX_BODY,
            "Expected a bounded Sculpt geometry request",
        ),
        Post::SculptRig(..) => (
            JSON,
            crate::sculpt_cli::rigging::MAX_BODY,
            "Expected a bounded Sculpt rig request",
        ),
        Post::EpisodeBrand(..) => (
            JSON,
            liris::episode::brand::BRAND_KIT_MAX_BYTES + 128 * 1024,
            "Expected a bounded portable brand kit or style operation",
        ),
        Post::Episode(..) => (
            JSON,
            crate::video::episode::MAX_BODY as usize,
            "Expected bounded episode review JSON",
        ),
        Post::EpisodePublication(..) => (
            JSON,
            crate::video::episode_publication::MAX_BODY,
            "Expected a bounded episode publication operation",
        ),
        Post::EpisodeGraphics(..) => (
            JSON,
            crate::video::episode_graphics::MAX_BODY,
            "Expected bounded episode graphic settings",
        ),
        Post::ProductInsert(..) => (
            JSON,
            crate::video::product_insert::MAX_BODY,
            "Expected a bounded product insert request",
        ),
        Post::Speech(..) => (
            JSON,
            crate::video::speech::MAX_BODY,
            "Expected a bounded transcript selection request",
        ),
        Post::PdfRecognize(_) => (JSON, 4096, "Expected PDF recognition details"),
        Post::PdfProtect(_) => (JSON, 4096, "Expected PDF protection details"),
        Post::PdfSign(_) => (
            JSON,
            liris::PDF_IDENTITY_MAX_BYTES.div_ceil(3) * 4 + 4096,
            "Choose a local PKCS#12 identity of at most 1 MiB",
        ),
        Post::PdfVerify(_) => (
            "application/pdf",
            liris::PDF_SIGNATURE_INPUT_MAX_BYTES,
            "Choose a local PDF of at most 16 MiB",
        ),
        Post::PdfUnlock(_) => (
            JSON,
            liris::PDF_IMPORT_MAX_BYTES.div_ceil(3) * 4 + 4096,
            "Choose a local encrypted PDF of at most 8 MiB",
        ),

        Post::MaterialSbs { .. } => (
            sbs::MEDIA,
            liris::MAX_SBS_BYTES,
            "Choose a standalone XML .sbs file of at most 4 MiB",
        ),
        Post::ApplyMaterial(..) => (JSON, 4096, "Expected material application JSON"),
        Post::FontSession(..) => (JSON, 4096, "Provide a bounded font session review request"),
        Post::Font { .. } => (
            "application/octet-stream",
            liris::FONT_MAX_BYTES,
            "Choose a font file of at most 4 MiB as application/octet-stream",
        ),
        Post::ImportSvg => (SVG, IMPORT_LIMIT, "Choose an SVG file of at most 4 MiB"),
        Post::DrawAnimation(request) => request.media(),
        Post::VectorPdf(..) => (
            "application/pdf",
            liris::PDF_IMPORT_MAX_BYTES,
            "Choose an editable PDF or PDF-compatible AI file of at most 8 MiB",
        ),
        Post::SketchDesign(_) => (
            SKETCH_DESIGN_MEDIA,
            liris::SKETCH_DESIGN_MAX_BYTES,
            "Choose a Sketch package of at most 16 MiB",
        ),
        Post::InspectPenpot
        | Post::ImportPenpot(_)
        | Post::PlacePenpot(..)
        | Post::RefreshPenpotLibrary(..) => (
            PENPOT_MEDIA,
            liris::PENPOT_MAX_BYTES,
            "Choose a Penpot package of at most 16 MiB",
        ),
        Post::PublicationPackage(..) => (
            JSON,
            2048,
            "Expected publication package JSON of at most 2 KiB",
        ),
        Post::PublicationRelinkBatch(..) => (
            JSON,
            liris::ARTWORK_BATCH_MAX_BYTES.div_ceil(3) * 4 + 32 * 1024,
            "Choose up to 12 local artwork files totaling 8 MiB",
        ),
        Post::PublicationCachedArtwork(..) | Post::PublicationCachedArtworkBatch { .. } => (
            "application/octet-stream",
            liris::IDML_MAX_BYTES,
            "Choose the original local INDD or INDT file of at most 16 MiB",
        ),
        Post::PublicationRelinkPreview(..) => (
            "application/octet-stream",
            liris::PUBLICATION_ARTWORK_SOURCE_MAX_BYTES,
            "Choose a local PNG or JPEG of at most 8 MiB",
        ),
        Post::InspectIdml(..)
        | Post::ImportIdml(..)
        | Post::PlaceIdml(..)
        | Post::NativeIdmlStories(_)
        | Post::NativeIdmlRendition(_) => (
            IDML_MEDIA,
            liris::IDML_MAX_BYTES,
            "Choose an IDML package of at most 16 MiB",
        ),
        Post::ImportTxt => (
            TXT,
            TXT_IMPORT_MAX_BYTES,
            "Choose a UTF-8 TXT file of at most 1 MiB",
        ),
        Post::ImportDelimited(format) | Post::ImportSheet(format, ..) => (
            if *format == Delimiter::Csv { CSV } else { TSV },
            DELIMITED_IMPORT_MAX_BYTES,
            "Choose a UTF-8 CSV or TSV file of at most 4 MiB",
        ),
        Post::SketchDxf { dwg, .. } => (
            if *dwg {
                "application/acad"
            } else {
                "application/dxf"
            },
            liris::MAX_DXF_BYTES,
            "Choose a DWG or text DXF drawing of at most 8 MiB",
        ),
        Post::SculptDetailSource { name: None, .. } => (
            JSON,
            64,
            "Clearing the detail source requires an empty JSON object",
        ),
        Post::SculptDetailSource { name: Some(_), .. }
        | Post::ImportMesh(MeshInput::Obj)
        | Post::PlaceMesh(MeshInput::Obj, ..) => (
            TXT,
            OBJ_IMPORT_MAX_BYTES,
            "Choose an OBJ file of at most 8 MiB",
        ),
        Post::ImportMesh(MeshInput::Glb | MeshInput::SceneGlb | MeshInput::AnimatedSceneGlb(_))
        | Post::PlaceMesh(
            MeshInput::Glb | MeshInput::SceneGlb | MeshInput::AnimatedSceneGlb(_),
            ..,
        ) => (
            crate::sculpt_cli::GLB_MEDIA_TYPE,
            MeshInput::Glb.maximum(),
            "Choose a GLB file of at most 32 MiB",
        ),
        Post::ImportPotx => (
            crate::docs_cli::POTX_MEDIA_TYPE,
            liris::PPTX_IMPORT_MAX_BYTES,
            "Choose a POTX file of at most 32 MiB",
        ),
        Post::ImportPpsx => (
            crate::docs_cli::PPSX_MEDIA_TYPE,
            liris::PPTX_IMPORT_MAX_BYTES,
            "Choose a PPSX file of at most 32 MiB",
        ),
        Post::ImportPptx => (
            crate::docs_cli::PPTX_MEDIA_TYPE,
            liris::PPTX_IMPORT_MAX_BYTES,
            "Choose a PPTX file of at most 32 MiB",
        ),
        Post::ImportOdt => (
            crate::docs_cli::ODT_MEDIA_TYPE,
            DOCX_IMPORT_MAX_BYTES,
            "Choose an ODT file of at most 16 MiB",
        ),
        Post::ImportRtf => (
            crate::docs_cli::RTF_MEDIA_TYPE,
            DOCX_IMPORT_MAX_BYTES,
            "Choose an RTF file of at most 16 MiB",
        ),
        Post::ImportLegacyDoc => (
            crate::docs_cli::DOC_MEDIA_TYPE,
            DOCX_IMPORT_MAX_BYTES,
            "Choose a binary DOC file of at most 16 MiB",
        ),
        Post::ImportDocx | Post::ImportIndexedDocx => (
            DOCX,
            DOCX_IMPORT_MAX_BYTES,
            "Choose a DOCX file of at most 16 MiB",
        ),
        Post::ImportOds => (
            liris::ODS_MEDIA_TYPE,
            XLSX_IMPORT_MAX_BYTES,
            "Choose an ODS file of at most 16 MiB",
        ),
        Post::ImportXlsm { .. } => (
            crate::workbook_cli::XLSM_MEDIA_TYPE,
            XLSX_IMPORT_MAX_BYTES,
            "Choose an XLSM file of at most 16 MiB",
        ),
        Post::ImportXlsx { .. } => (
            XLSX,
            XLSX_IMPORT_MAX_BYTES,
            "Choose an XLSX file of at most 16 MiB",
        ),
        Post::ImportLayeredPhoto(LayeredFormat::Ora) => (
            ORA,
            ORA_MAX_BYTES,
            "Choose an OpenRaster file of at most 32 MiB",
        ),
        Post::ImportLayeredPhoto(LayeredFormat::Photoshop(_)) => (
            PHOTOSHOP_MEDIA,
            liris::PHOTOSHOP_MAX_BYTES,
            "Choose a PSD or PSB file of at most 32 MiB",
        ),
        Post::ImportDepthPhoto => (
            "application/octet-stream",
            liris::PHOTO_DEPTH_MAX_BYTES,
            "Choose a PNG, TIFF, JPEG or RGBE file of at most 16 MiB",
        ),
        Post::ImportRaster(RasterInput::Jpeg) | Post::PlaceRaster(RasterInput::Jpeg, ..) => (
            JPEG,
            JPEG_IMPORT_MAX_BYTES,
            "Choose a valid JPEG upload within the input byte limit",
        ),
        Post::PlaceSmartStack(..) => (
            SMART_UPLOAD,
            liris::SMART_SOURCE_MAX_BYTES + 12 * 4,
            "Choose 2 to 12 PNG or JPEG stack exposures totaling at most 8 MiB",
        ),
        Post::SmartObject { .. } => (
            SMART_UPLOAD,
            liris::SMART_SOURCE_MAX_BYTES,
            "Choose a Smart Object source of at most 8 MiB",
        ),
        Post::SetMeshMap(..) => (
            PNG,
            liris::SCULPT_MESH_MAP_MAX_BYTES,
            "Choose a valid mesh map PNG within the input byte limit",
        ),
        Post::ImportRaster(RasterInput::Png)
        | Post::PlaceRaster(RasterInput::Png, ..)
        | Post::SetTexture(..)
        | Post::SculptEnvironment(..) => (
            PNG,
            PNG_IMPORT_MAX_BYTES,
            "Choose a valid PNG upload within the input byte limit",
        ),
        Post::InspectTimeline | Post::ImportTimeline(_) => (
            crate::video::INTERCHANGE_MEDIA_TYPE,
            liris::INTERCHANGE_MAX_BYTES,
            "Choose a timeline ZIP package of at most 64 MiB",
        ),
        Post::ImportOtio => (
            crate::video::INTERCHANGE_MEDIA_TYPE,
            liris::OTIO_MAX_BYTES,
            "Choose an OpenTimelineIO ZIP package of at most 64 MiB",
        ),
        Post::ImportMp4
        | Post::PlaceMov(
            _,
            MovPlacement {
                compressed: true, ..
            },
        ) => (
            MP4,
            liris::CODEC_INPUT_MAX_BYTES,
            "Choose an MP4 or compressed QuickTime file of at most 32 MiB",
        ),
        Post::ImportMov | Post::PlaceMov(..) => (
            crate::video::movie_import::MEDIA_TYPE,
            liris::MOV_IMPORT_MAX_BYTES,
            "Choose a QuickTime file of at most 32 MiB",
        ),
        Post::SetBeatSample(..) => (
            "application/octet-stream",
            liris::BEAT_SAMPLE_MAX_BYTES,
            "Choose a local WAV, AIFF or FLAC sample of at most 4 MiB",
        ),
        Post::Aaf(request) => request.media_limit(),
        Post::AnimationExchange(_) => animation_exchange::Request::media_limit(),
        Post::ImportMidi(..) | Post::MidiInfo(..) | Post::PlaceMidi(..) => (
            midi_import::MIME,
            liris::MIDI_IMPORT_MAX_BYTES,
            "Choose a Standard MIDI file of at most 8 MiB",
        ),
        Post::CorrectTakeTiming(..) => (
            SMART_UPLOAD,
            roundtrip::MAX_CORRECTION_BODY_BYTES,
            "Expected bounded take timing settings and calibration WAV",
        ),
        Post::InspectClapEditorReport => (
            JSON,
            crate::audio::editor_report::MAX_INPUT,
            "Choose an editor review JSON file of at most 6 MiB",
        ),
        Post::MeasureRoundtrip => (
            SMART_UPLOAD,
            roundtrip::MAX_BODY_BYTES,
            "Expected bounded round-trip WAV input",
        ),
        Post::RecordAudio(_, recording) => recording.media(),
        Post::ImportAudio(format) | Post::PlaceAudio(format, ..) => (
            format.media_type(),
            match format {
                AudioFormat::Wav | AudioFormat::Bwf => WAV_IMPORT_MAX_BYTES,
                AudioFormat::Aiff => liris::AIFF_IMPORT_MAX_BYTES,
                AudioFormat::Flac => liris::FLAC_IMPORT_MAX_BYTES,
                AudioFormat::M4a => liris::CODEC_INPUT_MAX_BYTES,
            },
            match format {
                AudioFormat::Wav | AudioFormat::Bwf => {
                    "Choose a valid WAV upload within the input byte limit"
                }
                AudioFormat::Aiff => "Choose a valid AIFF upload within the input byte limit",
                AudioFormat::Flac => "Choose a valid FLAC upload within the input byte limit",
                AudioFormat::M4a => "Choose an AAC M4A upload of at most 32 MiB",
            },
        ),
        Post::PlaceSequence(..) => (
            JSON,
            crate::video::sequence::UPLOAD_MAX_BYTES,
            "Expected PNG sequence JSON of at most 24 MiB",
        ),
        Post::PreviewDevelopment(..) => (
            JSON,
            PHOTO_DEVELOPMENT_LIMIT,
            "Expected photo development preview JSON of at most 72 KiB",
        ),
        Post::PreviewCatalogFields(..) => (
            JSON,
            crate::photo::catalog_fields::MAX_BODY,
            "Expected photo catalog fields preview JSON of at most 24 KiB",
        ),
        Post::PreviewXmp(..) => (
            JSON,
            PHOTO_XMP_PREVIEW_LIMIT,
            "Expected photo XMP preview JSON within the request byte limit",
        ),
        Post::StencilPrintProof { .. } => (
            JSON,
            crate::stencil_cli::print_proof::MAX_SPEC_BYTES,
            "Expected stencil print proof JSON of at most 128 KiB",
        ),
        Post::PreviewPhotoMaskRefinement(..) => (
            JSON,
            4096,
            "Expected a bounded mask refinement JSON request",
        ),
        Post::PreviewPhotoMaskEffect(..)
        | Post::PhotoCollection { .. }
        | Post::Photos(..)
        | Post::PreviewCatalogSync(..)
        | Post::ExportPhoto(..)
        | Post::ExportXmp(..)
        | Post::PhotoSlides { .. } => (
            JSON,
            PHOTO_LIST_LIMIT,
            "Expected photo request JSON of at most 8 KiB",
        ),
        Post::ExportLayerComps(..) => (
            JSON,
            4096,
            "Expected Layer Comp export JSON of at most 4 KiB",
        ),
        Post::PhotoPrint { .. } => (JSON, 4096, "Expected Photo print JSON of at most 4 KiB"),
        Post::PhotoContactSheet { .. } => (
            JSON,
            64 * 1024,
            "Expected contact sheet JSON of at most 64 KiB",
        ),
        Post::ExportSlideImages(..) => (
            JSON,
            PHOTO_LIST_LIMIT,
            "Expected slide image options of at most 8 KiB",
        ),
        Post::AssetLink(request) => request.limits(),
        Post::ProjectHandoff(..) => (
            JSON,
            6 * liris::PROJECT_HANDOFF_MAX_BYTES + 256,
            "Expected a bounded handoff note request",
        ),
        Post::SelectionTransfer(
            _,
            SelectionTransfer::Copy | SelectionTransfer::ExportReview | SelectionTransfer::Export,
        ) => (JSON, 64 * 1024, "Expected bounded selection IDs"),
        Post::SelectionTransfer(..) => (
            JSON,
            liris::MAX_SELECTION_BYTES + 1024,
            "Expected an 8 MiB Liris selection",
        ),
        Post::DrawPerspective(..) => (JSON, 4096, "Expected bounded Draw perspective options"),
        Post::ArtworkView(..) => (JSON, 4096, "Expected a bounded saved artwork view edit"),
        Post::ArtworkGuides(..) => (JSON, 4096, "Expected bounded layout guide options"),
        Post::SketchWindow(..) => (JSON, 4096, "Expected bounded sketch window specification"),
        Post::SketchBoundary(..) => (JSON, 4096, "Expected bounded sketch boundary specification"),
        Post::SketchOffset(..) => (JSON, 4096, "Expected bounded sketch offset specification"),
        Post::SketchCorner(..) => (JSON, 4096, "Expected bounded sketch corner specification"),
        Post::LevelControls(..) => (JSON, 4096, "Expected bounded audio level control options"),
        Post::AudioKeys(..) => (JSON, 4096, "Expected bounded audio key options"),
        Post::ExportClipGrade(..) | Post::ReadClipGradePreset => (
            JSON,
            liris::GRADE_PRESET_MAX_BYTES,
            "Expected bounded clip grade preset JSON",
        ),
        Post::PreviewClipGrade(..) => (JSON, 4096, "Expected bounded picture grade JSON"),
        Post::PasteVideoAttributes(..) => {
            (JSON, 16 * 1024, "Expected bounded picture attribute JSON")
        }
        Post::SceneDetection(..) => (JSON, 4096, "Expected bounded scene detection options"),
        Post::PointTrack(..) => (JSON, 4096, "Expected bounded point tracking options"),
        Post::PreviewStrokeOutline(..) => (JSON, 4096, "Expected a guarded stroke outline request"),
        Post::SimplifyPath(..) => (JSON, 4096, "Expected bounded path simplification options"),
        Post::RevisionReview(..)
        | Post::RevisionJump(..)
        | Post::FlattenMulticam(..)
        | Post::AudioWindowLink(..)
        | Post::NamedVersion(..) => (
            JSON,
            8 * 1024,
            "Expected a revision edit JSON body of at most 8 KiB",
        ),
        Post::Extension(request) => (JSON, request.max_bytes(), "Expected bounded extension JSON"),
        Post::ProjectSync(_) => (JSON, 4096, "Expected bounded sync JSON"),
        Post::Organizations(_) => (JSON, 4096, "Expected bounded organization JSON"),
        Post::PhotoActions(..) => (
            JSON,
            crate::photo::actions::MAX_BODY,
            "Expected bounded Photo action JSON",
        ),
        Post::ActionRecipe(..) => (
            JSON,
            liris::ACTION_MAX_BYTES + 16 * 1024,
            "Expected a bounded action recipe JSON request",
        ),
        Post::PreviewDrawObjectBlend(..) => (
            JSON,
            4096,
            "Expected bounded Draw object blend preview options",
        ),
        Post::PositionVelocity(..) => (
            JSON,
            crate::position_velocity_cli::MAX_REQUEST,
            "Expected bounded position velocity JSON",
        ),
        Post::PreviewDrawKeyShift(..) => (
            JSON,
            crate::draw_shift_keys_cli::MAX_REQUEST_BYTES,
            "Expected bounded Draw key shift options",
        ),
        Post::PreviewUnpackComposition(..) => {
            (JSON, 4096, "Expected bounded composition unpack options")
        }
        Post::PhotoLensPreview(..) => (
            JSON,
            1024,
            "Expected a lens preview JSON body of at most 1 KiB",
        ),
        Post::PhotoPerspectivePreview(..) => (
            JSON,
            8 * 1024,
            "Expected a perspective preview JSON body of at most 8 KiB",
        ),
        Post::PreviewOutline(..)
        | Post::PreviewColors(..)
        | Post::Prototype(..)
        | Post::PreviewEdit(..)
        | Post::PreviewRepair(..)
        | Post::Edit(..) => (JSON, EDIT_LIMIT, "Expected a JSON body of at most 32 MiB"),
    };
    let content_type = single_header(headers, CONTENT_TYPE)
        .ok()
        .flatten()
        .map(|value| value.split(';').next().unwrap_or("").trim());
    let length = single_header(headers, CONTENT_LENGTH)
        .ok()
        .flatten()
        .filter(|value| value.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|length| (minimum..=limit).contains(length));
    let Some(length) = length else {
        return Err(ApiError::invalid(error));
    };
    if headers.contains_key(TRANSFER_ENCODING)
        || !content_type.is_some_and(|value| value.eq_ignore_ascii_case(media))
    {
        return Err(ApiError::invalid(error));
    }
    let collected = timeout(IO_TIMEOUT, Limited::new(body, length).collect())
        .await
        .map_err(|_| ApiError::new(StatusCode::REQUEST_TIMEOUT, "Request body timed out"))?
        .map_err(|_| ApiError::invalid("Request body was incomplete"))?;
    let bytes = collected.to_bytes();
    if bytes.len() != length {
        return Err(ApiError::invalid("Request body was incomplete"));
    }
    Ok(bytes)
}

#[derive(Clone, Copy)]
enum Transport {
    Loopback,
    Desktop,
}

async fn dispatch<B>(
    studio: Arc<Studio>,
    request: Request<B>,
    transport: Transport,
) -> ApiResult<Reply>
where
    B: Body<Data = Bytes>,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    let (parts, body) = request.into_parts();
    let is_post = parts.method == Method::POST;
    let allowed = match transport {
        Transport::Loopback => permitted(&studio, &parts.headers, is_post),
        Transport::Desktop => desktop::permitted(&parts.headers, is_post),
    };
    if !allowed {
        let message = match transport {
            Transport::Loopback => format!("Open Studio at http://{}", studio.authority),
            Transport::Desktop => "Open Studio in the packaged editor".into(),
        };
        return Err(ApiError::new(StatusCode::FORBIDDEN, message));
    }
    let path = parts.uri.path();
    if parts.uri.authority().is_some()
        || parts.uri.scheme().is_some()
        || !path.starts_with('/')
        || path.starts_with("//")
    {
        return Err(ApiError::invalid("Invalid request target"));
    }
    let (_, endpoint) = project_route(path);
    if parts.method == Method::GET && path == plugin_render::STATUS {
        if matches!(transport, Transport::Desktop) || parts.uri.query().is_some() {
            return Err(ApiError::not_found(
                "The local offline plug-in status is unavailable.",
            ));
        }
        return Ok(plugin_render::status(&studio));
    }
    if organizations::matches(endpoint) {
        if matches!(transport, Transport::Loopback) || studio.organizations.is_none() {
            return Err(ApiError::not_found(
                "Organization access is available only in the configured desktop editor",
            ));
        }
        if parts.method == Method::GET && endpoint == "organizations" {
            let query = parts.uri.query().map(str::to_owned);
            return blocking(move || organizations::list(&studio, query.as_deref())).await;
        }
    }
    match parts.method {
        Method::GET => {
            if matches!(path, "/return-test" | "/return-test.wav") {
                let query = parts.uri.query().map(str::to_owned);
                let wav = path.ends_with(".wav");
                let slot = Arc::clone(&studio.wav_bounces)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable(
                            "Studio is rendering another audio request. Try again.",
                        )
                    })?;
                return blocking(move || roundtrip::prepare(query.as_deref(), wav, slot)).await;
            }
            if let Some((bytes, media)) = asset(path) {
                return Ok(response(StatusCode::OK, media, bytes));
            }
            let (project, endpoint) = project_route(path);
            if let Some(id) = endpoint.strip_prefix("episode-delivery/") {
                if parts.uri.query().is_some() {
                    return Err(ApiError::invalid(
                        "Episode downloads do not take query options",
                    ));
                }
                let slot = studio
                    .render_jobs
                    .clone()
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is already processing a render or download")
                    })?;
                let id = id.to_owned();
                let project = project.map(str::to_owned);
                return blocking(move || {
                    let (_, path) = studio.map_project(project.as_deref())?;
                    let queue = liris::render_queue::episode::EpisodeRenderQueue::new(&path)
                        .map_err(render_error)?;
                    let file = queue.delivery_download(&id).map_err(render_error)?;
                    download_episode(file, slot)
                })
                .await;
            }
            if matches!(
                endpoint,
                "inspection-image-comparison" | "inspection-image-difference.png"
            ) {
                let png = endpoint == "inspection-image-difference.png";
                let project = project.map(str::to_owned);
                let query = parts.uri.query().map(str::to_owned);
                let slot = Arc::clone(&studio.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is preparing another image. Try again.")
                    })?;
                return blocking(move || {
                    inspection::compare(&studio, project.as_deref(), query.as_deref(), png, slot)
                })
                .await;
            }
            if matches!(
                endpoint,
                "inspection" | "inspection-sample.json" | "inspection-handoff.zip"
            ) || endpoint.starts_with("inspection-screenshot/")
            {
                let endpoint = endpoint.to_owned();
                let project = project.map(str::to_owned);
                let query = parts.uri.query().map(str::to_owned);
                return blocking(move || {
                    inspection::read(&studio, project.as_deref(), &endpoint, query.as_deref())
                })
                .await;
            }
            if endpoint == "render-queue" || endpoint.starts_with("render-output/") {
                if parts.uri.query().is_some() {
                    return Err(ApiError::invalid("unexpected render queue query"));
                }
                let id = endpoint.strip_prefix("render-output/").map(str::to_owned);
                let project = project.map(str::to_owned);
                return blocking(move || {
                    let (_, path) = studio.map_project(project.as_deref())?;
                    let queue =
                        liris::render_queue::RenderQueue::new(&path).map_err(render_error)?;
                    if let Some(id) = id {
                        let data = queue.output(&id).map_err(render_error)?;
                        return attachment(PNG, Bytes::from(data), &format!("render-{id}.png"));
                    }
                    Ok(json_reply(
                        StatusCode::OK,
                        json!({"jobs":queue.list().map_err(render_error)?}),
                    ))
                })
                .await;
            }

            if endpoint == "material-branch" {
                let (revision, mut fields) =
                    revision_query_fields(parts.uri.query(), "Material branch")?;
                let ids = fields
                    .remove("nodes")
                    .ok_or_else(|| ApiError::invalid("Supply selected material node IDs"))?;
                if !fields.is_empty() || ids.len() > 64 * 49 {
                    return Err(ApiError::invalid("Invalid material branch query"));
                }
                let ids = ids.split(',').map(str::to_owned).collect::<Vec<_>>();
                let project = project.map(str::to_owned);
                return blocking(move || {
                    let (_, path) = studio.map_project(project.as_deref())?;
                    let snapshot = ProjectFile::new(&path).read().map_err(ApiError::edit)?;
                    if snapshot.revision != revision {
                        return Err(ApiError::edit(ProjectError::Conflict {
                            current_revision: snapshot.revision,
                        }));
                    }
                    let branch = snapshot
                        .document
                        .export_material_branch(&ids)
                        .map_err(ApiError::invalid)?;
                    Ok(json_reply(
                        StatusCode::OK,
                        json!({"revision":revision,"branch":branch}),
                    ))
                })
                .await;
            }

            if matches!(endpoint, "material.sbs" | "material-sbs.json") {
                let preview = endpoint == "material-sbs.json";
                let (revision, loss) = sbs::query(parts.uri.query(), !preview)?;
                let project = project.map(str::to_owned);
                return blocking(move || {
                    studio.read_sbs(project.as_deref(), revision, preview, loss)
                })
                .await;
            }
            if matches!(
                endpoint,
                "material-graph.json" | "material-map.png" | "material-preview.png"
            ) {
                let (revision, format, preset) =
                    material::Read::parse(endpoint, parts.uri.query())?;
                let slot = timeout(
                    TEXTURE_READ_WAIT,
                    Arc::clone(&studio.mesh_reads).acquire_owned(),
                )
                .await
                .map_err(|_| {
                    ApiError::unavailable(
                        "Studio is evaluating another material or mesh. Try again.",
                    )
                })?
                .map_err(ApiError::unavailable)?;
                let project = project.map(str::to_owned);
                return blocking(move || {
                    studio.material_read(
                        project.as_deref(),
                        revision,
                        format,
                        preset.as_deref(),
                        slot,
                    )
                })
                .await;
            }
            if endpoint == "mesh-map.png" {
                let request = parse_mesh_map_request(parts.uri.query())?;
                let slot = timeout(
                    TEXTURE_READ_WAIT,
                    Arc::clone(&studio.mesh_reads).acquire_owned(),
                )
                .await
                .map_err(|_| ApiError::unavailable("Studio is serving another mesh. Try again."))?
                .map_err(ApiError::unavailable)?;
                let project = project.map(str::to_owned);
                return blocking(move || studio.mesh_map(project.as_deref(), request, slot)).await;
            }
            if matches!(endpoint, "texture-mask.png" | "texture-channel.png") {
                let kind = if endpoint == "texture-mask.png" {
                    TextureQueryKind::Mask
                } else {
                    TextureQueryKind::Channel
                };
                let request = parse_texture_query(parts.uri.query(), kind)?;
                let slot = timeout(
                    TEXTURE_READ_WAIT,
                    Arc::clone(&studio.mesh_reads).acquire_owned(),
                )
                .await
                .map_err(|_| ApiError::unavailable("Studio is serving another mesh. Try again."))?
                .map_err(ApiError::unavailable)?;
                let project = project.map(str::to_owned);
                return blocking(move || studio.texture_scalar(project.as_deref(), request, slot))
                    .await;
            }
            if endpoint == "sculpt-physics" {
                let revision = required_revision(parts.uri.query(), "Sculpt physics status")?;
                let project = project.map(str::to_owned);
                return blocking(move || {
                    studio.sculpt_physics_status(project.as_deref(), revision)
                })
                .await;
            }
            if endpoint == "sculpt-motion-sheet" {
                let (revision, mut fields) =
                    revision_query_fields(parts.uri.query(), "Sculpt motion review")?;
                let mut values = json!({});
                for name in ["from", "to", "samples", "columns", "width", "height"] {
                    let number = fields
                        .remove(name)
                        .and_then(|value| value.parse::<u32>().ok())
                        .ok_or_else(|| {
                            ApiError::invalid(format!(
                                "Sculpt motion review requires integer {name}"
                            ))
                        })?;
                    values[name] = json!(number);
                }
                values["camera"] = json!(
                    fields
                        .remove("camera")
                        .ok_or_else(|| ApiError::invalid("Choose a saved Sculpt camera"))?
                );
                if let Some(view) = fields.remove("view") {
                    values["view"] = json!(view);
                }
                if !fields.is_empty() {
                    return Err(ApiError::invalid(
                        "Unknown Sculpt motion review query option",
                    ));
                }
                let options = serde_json::from_value::<liris::SculptMotionReviewOptions>(values)
                    .map_err(|error| ApiError::invalid(error.to_string()))?;
                let project = project.map(str::to_owned);
                let slot = Arc::clone(&studio.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is preparing another image. Try again.")
                    })?;
                let cancelled = Arc::new(AtomicBool::new(false));
                let _cancel_on_drop = CancelOnDrop(Arc::clone(&cancelled));
                return blocking(move || {
                    use base64::{Engine, engine::general_purpose::STANDARD};
                    let (_, path) = studio.map_project(project.as_deref())?;
                    let snapshot = ProjectFile::new(path)
                        .read()
                        .map_err(ApiError::unavailable)?;
                    if snapshot.revision != revision {
                        return Err(ApiError::edit(ProjectError::Conflict {
                            current_revision: snapshot.revision,
                        }));
                    }
                    let review = snapshot
                        .sculpt_motion_review(&options, || cancelled.load(Ordering::Relaxed))
                        .map_err(render_error)?;
                    let packed = json!({"report":review.report, "png":STANDARD.encode(review.png)});
                    let bytes = serde_json::to_vec(&packed)
                        .map_err(|error| render_error(error.to_string()))?;
                    Ok(response(
                        StatusCode::OK,
                        JSON,
                        Bytes::from_owner(SlottedBody { bytes, _slot: slot }),
                    ))
                })
                .await;
            }
            if endpoint == "sculpt-animation" {
                let (revision, mut fields) =
                    revision_query_fields(parts.uri.query(), "Sculpt animation sample")?;
                let frame = fields
                    .remove("frame")
                    .ok_or_else(|| {
                        ApiError::invalid("Sculpt animation sample requires an exact frame")
                    })?
                    .parse::<u32>()
                    .map_err(|_| ApiError::invalid("Invalid Sculpt animation sample frame"))?;
                if !fields.is_empty() {
                    return Err(ApiError::invalid("Unknown Sculpt animation sample switch"));
                }
                let project = project.map(str::to_owned);
                return blocking(move || {
                    let (_, path) = studio.map_project(project.as_deref())?;
                    let snapshot = ProjectFile::new(path)
                        .read()
                        .map_err(ApiError::unavailable)?;
                    if snapshot.revision != revision {
                        return Err(ApiError::edit(ProjectError::Conflict {
                            current_revision: snapshot.revision,
                        }));
                    }
                    let mut sampled = snapshot
                        .document
                        .sample_sculpt_animation(frame)
                        .map_err(render_error)?;
                    sampled["revision"] = json!(revision);
                    Ok(json_reply(StatusCode::OK, sampled))
                })
                .await;
            }
            let mesh_read = match endpoint {
                "mesh.json" => Some(MeshOutput::Json),
                "export.obj" => Some(MeshOutput::Obj),
                "export.glb" => Some(MeshOutput::Glb),
                "export.usdz" => Some(MeshOutput::Usdz),
                "export.usd.zip" => Some(MeshOutput::UsdZip),
                _ => None,
            };
            let mesh_read = if endpoint == "export-animated-scene.glb" {
                let (revision, mut fields) =
                    revision_query_fields(parts.uri.query(), "Sculpt animated GLB export")?;
                let mut frame = |field| {
                    fields
                        .remove(field)
                        .ok_or_else(|| ApiError::invalid(format!("Missing {field} frame")))?
                        .parse::<u32>()
                        .map_err(|_| ApiError::invalid(format!("Invalid {field} frame")))
                };
                let range = liris::AnimatedGlbRange {
                    start: frame("start")?,
                    end: frame("end")?,
                };
                if !fields.is_empty() {
                    return Err(ApiError::invalid("Unknown Sculpt animated GLB option"));
                }
                Some((revision, MeshOutput::AnimatedSceneGlb(range)))
            } else if endpoint == "export-scene.glb" {
                let (revision, mut fields) =
                    revision_query_fields(parts.uri.query(), "Sculpt scene GLB export")?;
                let frame = fields
                    .remove("frame")
                    .map(|frame| {
                        frame
                            .parse::<u32>()
                            .map_err(|_| ApiError::invalid("Invalid Sculpt scene frame"))
                    })
                    .transpose()?;
                if !fields.is_empty() {
                    return Err(ApiError::invalid("Unknown Sculpt scene GLB option"));
                }
                Some((revision, MeshOutput::SceneGlb(frame)))
            } else {
                mesh_read
                    .map(|output| {
                        required_revision(parts.uri.query(), "Mesh read")
                            .map(|revision| (revision, output))
                    })
                    .transpose()?
            };
            if let Some((revision, output)) = mesh_read {
                let project = project.map(str::to_owned);
                let slot = Arc::clone(&studio.mesh_reads)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is serving another mesh. Try again.")
                    })?;
                return blocking(move || studio.mesh(project.as_deref(), revision, output, slot))
                    .await;
            }
            if endpoint == "preview-group-subtotals" {
                let (revision, mut fields) =
                    revision_query_fields(parts.uri.query(), "Subtotal report preview")?;
                let invalid = || {
                    ApiError::invalid("Subtotal preview requires revision=N and definition=JSON")
                };
                let input = fields
                    .remove("definition")
                    .filter(|input| input.len() <= 4096)
                    .ok_or_else(invalid)?;
                if !fields.is_empty() {
                    return Err(invalid());
                }
                let request = serde_json::from_str::<Value>(&input).map_err(|_| invalid())?;
                let project = project.map(str::to_owned);
                return blocking(move || {
                    let (_, path) = studio.map_project(project.as_deref())?;
                    let snapshot = ProjectFile::new(path)
                        .read()
                        .map_err(ApiError::unavailable)?;
                    if snapshot.revision != revision {
                        return Err(ApiError::edit(ProjectError::Conflict {
                            current_revision: snapshot.revision,
                        }));
                    }
                    let mut report = snapshot
                        .document
                        .preview_group_subtotals(request)
                        .map_err(render_error)?;
                    report["revision"] = json!(revision);
                    Ok(json_reply(StatusCode::OK, report))
                })
                .await;
            }
            if matches!(endpoint, "preview-sort-range" | "preview-distinct-rows") {
                let distinct = endpoint == "preview-distinct-rows";
                let (revision, mut fields) =
                    revision_query_fields(parts.uri.query(), "Worksheet row preview")?;
                let invalid = || {
                    ApiError::invalid(
                        "Worksheet row preview requires revision=N, sheet=ID, range=A1:B3, header=true or false and keys=JSON",
                    )
                };
                let sheet = fields.remove("sheet").ok_or_else(invalid)?;
                let range = fields.remove("range").ok_or_else(invalid)?;
                let header = fields
                    .remove("header")
                    .map(|value| value.parse::<bool>())
                    .transpose()
                    .map_err(|_| invalid())?
                    .unwrap_or(false);
                let keys = fields
                    .remove("keys")
                    .filter(|value| value.len() <= 512)
                    .ok_or_else(invalid)?;
                let keys: Value = serde_json::from_str(&keys).map_err(|_| invalid())?;
                if !fields.is_empty() {
                    return Err(invalid());
                }
                let project = project.map(str::to_owned);
                return blocking(move || {
                    let (_, path) = studio.map_project(project.as_deref())?;
                    let snapshot = ProjectFile::new(path)
                        .read()
                        .map_err(ApiError::unavailable)?;
                    if snapshot.revision != revision {
                        return Err(ApiError::edit(ProjectError::Conflict {
                            current_revision: snapshot.revision,
                        }));
                    }
                    let request = json!({"sheet":sheet,"range":range,"header":header,"keys":keys});
                    let mut preview = if distinct {
                        snapshot.document.preview_distinct_rows(request)
                    } else {
                        snapshot.document.preview_sort_range(request)
                    }
                    .map_err(render_error)?;
                    preview["revision"] = json!(revision);
                    Ok(json_reply(StatusCode::OK, preview))
                })
                .await;
            }
            if endpoint == "preview-fill-down" {
                let (revision, mut fields) =
                    revision_query_fields(parts.uri.query(), "Fill Down preview")?;
                let invalid = || {
                    ApiError::invalid(
                        "Fill Down preview requires revision=N, sheet=ID, range=A1:A2 and overwrite=true or false",
                    )
                };
                let sheet = fields.remove("sheet").ok_or_else(invalid)?;
                let range = fields.remove("range").ok_or_else(invalid)?;
                let overwrite = fields
                    .remove("overwrite")
                    .map(|value| value.parse::<bool>())
                    .transpose()
                    .map_err(|_| invalid())?
                    .unwrap_or(false);
                if !fields.is_empty() {
                    return Err(invalid());
                }
                let project = project.map(str::to_owned);
                return blocking(move || {
                    let (_, path) = studio.map_project(project.as_deref())?;
                    let snapshot = ProjectFile::new(path)
                        .read()
                        .map_err(ApiError::unavailable)?;
                    if snapshot.revision != revision {
                        return Err(ApiError::edit(ProjectError::Conflict {
                            current_revision: snapshot.revision,
                        }));
                    }
                    let mut preview = snapshot
                        .document
                        .preview_fill_down(&sheet, &range, overwrite)
                        .map_err(render_error)?;
                    preview["revision"] = json!(revision);
                    Ok(json_reply(StatusCode::OK, preview))
                })
                .await;
            }
            if endpoint == "preview-split-column" {
                let (revision, mut fields) =
                    revision_query_fields(parts.uri.query(), "Column split preview")?;
                let invalid = || {
                    ApiError::invalid(
                        "Split preview requires revision=N, sheet=ID, range=A1:A2 and separator=CHAR",
                    )
                };
                let sheet = fields.remove("sheet").ok_or_else(invalid)?;
                let range = fields.remove("range").ok_or_else(invalid)?;
                let separator = fields
                    .remove("separator")
                    .ok_or_else(invalid)?
                    .parse::<char>()
                    .map_err(|_| invalid())?;
                let destination = fields.remove("destination");
                if !fields.is_empty() {
                    return Err(invalid());
                }
                let project = project.map(str::to_owned);
                return blocking(move || {
                    let (_, path) = studio.map_project(project.as_deref())?;
                    let snapshot = ProjectFile::new(path)
                        .read()
                        .map_err(ApiError::unavailable)?;
                    if snapshot.revision != revision {
                        return Err(ApiError::edit(ProjectError::Conflict {
                            current_revision: snapshot.revision,
                        }));
                    }
                    let mut preview = snapshot
                        .document
                        .preview_column_split(&sheet, &range, separator, destination)
                        .map_err(render_error)?;
                    preview["revision"] = json!(revision);
                    Ok(json_reply(StatusCode::OK, preview))
                })
                .await;
            }
            if endpoint == "list-validation-options" {
                let (revision, mut fields) =
                    revision_query_fields(parts.uri.query(), "List validation options")?;
                let invalid =
                    || ApiError::invalid("List options require revision=N, sheet=ID and cell=A1");
                let sheet = fields
                    .remove("sheet")
                    .filter(|value| !value.is_empty())
                    .ok_or_else(invalid)?;
                let cell = fields
                    .remove("cell")
                    .filter(|value| !value.is_empty())
                    .ok_or_else(invalid)?;
                if !fields.is_empty() {
                    return Err(invalid());
                }
                let project = project.map(str::to_owned);
                return blocking(move || {
                    let (_, path) = studio.map_project(project.as_deref())?;
                    let snapshot = ProjectFile::new(path)
                        .read()
                        .map_err(ApiError::unavailable)?;
                    if snapshot.revision != revision {
                        return Err(ApiError::edit(ProjectError::Conflict {
                            current_revision: snapshot.revision,
                        }));
                    }
                    let mut options = snapshot
                        .document
                        .list_validation_choices(&sheet, &cell)
                        .map_err(render_error)?;
                    options["revision"] = json!(revision);
                    Ok(json_reply(StatusCode::OK, options))
                })
                .await;
            }
            if endpoint == "chart.svg" {
                let (revision, mut fields) =
                    revision_query_fields(parts.uri.query(), "Chart preview")?;
                let invalid = || {
                    ApiError::invalid("Chart preview requires revision=N, sheet=ID and chart=ID")
                };
                let sheet = fields
                    .remove("sheet")
                    .filter(|id| !id.is_empty())
                    .ok_or_else(invalid)?;
                let chart = fields
                    .remove("chart")
                    .filter(|id| !id.is_empty())
                    .ok_or_else(invalid)?;
                if !fields.is_empty() {
                    return Err(invalid());
                }
                let slot = Arc::clone(&studio.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let project = project.map(str::to_owned);
                return blocking(move || {
                    studio.render_chart(project.as_deref(), revision, &sheet, &chart, slot)
                })
                .await;
            }
            if let Some(format) = match endpoint {
                "slide.png" => Some(liris::SlideImageFormat::Png),
                "slide.jpg" => Some(liris::SlideImageFormat::Jpeg),
                _ => None,
            } {
                let options = parse_slide_render(parts.uri.query(), endpoint == "slide.png")?;
                let format = if options.transparent {
                    liris::SlideImageFormat::TransparentPng
                } else {
                    format
                };
                let slot = Arc::clone(&studio.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let project = project.map(str::to_owned);
                return blocking(move || {
                    studio.render_slide(project.as_deref(), options, format, slot)
                })
                .await;
            }
            if matches!(
                endpoint,
                "vector-pdf-info" | "export-vector.pdf" | "export-vector.ai"
            ) {
                let request = vector_pdf::export_request(endpoint, parts.uri.query())?;
                let slot = Arc::clone(&studio.docs_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is exporting another drawing. Try again.")
                    })?;
                let project = project.map(str::to_owned);
                return blocking(move || {
                    vector_pdf::export(&studio, project.as_deref(), request, slot)
                })
                .await;
            }
            if matches!(
                endpoint,
                "penpot-info" | "export.penpot" | "sketch-info" | "export.sketch"
            ) {
                let sketch = matches!(endpoint, "sketch-info" | "export.sketch");
                let label = if sketch {
                    "Sketch export"
                } else {
                    "Penpot export"
                };
                let (revision, mut fields) = revision_query_fields(parts.uri.query(), label)?;
                let allow_loss = if sketch {
                    let allow_loss = if endpoint == "export.sketch" {
                        Some(match fields.remove("allow_loss").as_deref() {
                            None | Some("false") => false,
                            Some("true") => true,
                            _ => {
                                return Err(ApiError::invalid(
                                    "Sketch allow_loss must be true or false",
                                ));
                            }
                        })
                    } else {
                        None
                    };
                    if !fields.is_empty() {
                        return Err(ApiError::invalid("Unrecognized Sketch query option"));
                    }
                    allow_loss
                } else {
                    penpot_loss(fields, endpoint == "export.penpot")?
                };
                let slot = Arc::clone(&studio.docs_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is exporting another document. Try again.")
                    })?;
                let project = project.map(str::to_owned);
                return blocking(move || {
                    studio.design_archive_export(
                        project.as_deref(),
                        revision,
                        allow_loss,
                        sketch,
                        slot,
                    )
                })
                .await;
            }
            if matches!(endpoint, "idml-info" | "export.idml") {
                let (revision, fields) = revision_query_fields(parts.uri.query(), "IDML export")?;
                let allow_loss = if endpoint == "export.idml" {
                    Some(idml_loss_fields(fields)?)
                } else {
                    if !fields.is_empty() {
                        return Err(ApiError::invalid(
                            "IDML export preflight takes only revision",
                        ));
                    }
                    None
                };
                let slot = Arc::clone(&studio.docs_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is exporting another document. Try again.")
                    })?;
                let project = project.map(str::to_owned);
                return blocking(move || {
                    studio.idml_export(project.as_deref(), revision, allow_loss, slot)
                })
                .await;
            }
            if matches!(
                endpoint,
                "publication-overlay.svg"
                    | "publication-story.svg"
                    | "publication-page.png"
                    | "publication-proof.pdf"
                    | "publication-booklet"
                    | "publication-booklet.pdf"
                    | "publication-edition"
                    | "publication-edition.epub"
                    | "publication-edition.pptx"
            ) {
                let overlay = !matches!(
                    endpoint,
                    "publication-proof.pdf"
                        | "publication-booklet.pdf"
                        | "publication-edition.epub"
                        | "publication-edition.pptx"
                );
                let request = publication_query(parts.uri.query(), endpoint)?;
                let semaphore = if overlay {
                    &studio.asset_reads
                } else {
                    &studio.png_exports
                };
                let slot = Arc::clone(semaphore).try_acquire_owned().map_err(|_| {
                    ApiError::unavailable("Studio is preparing other artwork. Try again.")
                })?;
                let project = project.map(str::to_owned);
                let cancelled = Arc::new(AtomicBool::new(false));
                let _cancel_on_drop = CancelOnDrop(Arc::clone(&cancelled));
                return blocking(move || {
                    studio.publication_export(project.as_deref(), request, slot, &cancelled)
                })
                .await;
            }
            if endpoint == "slides.pdf" {
                let request = parse_slide_pdf(parts.uri.query())?;
                let slot = Arc::clone(&studio.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let project = project.map(str::to_owned);
                return blocking(move || {
                    studio.export_slides_pdf(project.as_deref(), request, slot)
                })
                .await;
            }
            if endpoint == "slides.gif" {
                let request = parse_slide_gif(parts.uri.query())?;
                let slot = Arc::clone(&studio.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let project = project.map(str::to_owned);
                return blocking(move || {
                    studio.export_slides_gif(project.as_deref(), request, slot)
                })
                .await;
            }
            if matches!(endpoint, "slides.pptx" | "slides.potx" | "slides.ppsx") {
                let extension = endpoint.trim_start_matches("slides.").to_owned();
                let (revision, mut fields) =
                    revision_query_fields(parts.uri.query(), "Slide export")?;
                let visible = fields.remove("visible");
                let selection = fields.remove("slides");
                if !fields.is_empty() {
                    return Err(ApiError::invalid("Unexpected PowerPoint export options"));
                }
                let visible = match visible.as_deref() {
                    Some("true") => true,
                    Some("false") => false,
                    _ => {
                        return Err(ApiError::invalid(
                            "Slide export requires visible=true or false",
                        ));
                    }
                };
                let slot = Arc::clone(&studio.docs_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is exporting another document. Try again.")
                    })?;
                let project = project.map(str::to_owned);
                return blocking(move || {
                    studio.export_slides(
                        project.as_deref(),
                        revision,
                        visible,
                        selection.as_deref(),
                        &extension,
                        slot,
                    )
                })
                .await;
            }
            if let Some(format) = match endpoint {
                "colors.json" => Some(liris::ColorFormat::Dtcg),
                "colors.css" => Some(liris::ColorFormat::Css),
                _ => None,
            } {
                let (revision, collection) =
                    parse_named_export(parts.uri.query(), "Color export", "collection")?;
                let slot = Arc::clone(&studio.docs_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is exporting another document. Try again.")
                    })?;
                let project = project.map(str::to_owned);
                return blocking(move || {
                    studio.export_colors(
                        project.as_deref(),
                        revision,
                        collection.as_deref(),
                        format,
                        slot,
                    )
                })
                .await;
            }
            if endpoint == "prototype.html" {
                let (revision, start) =
                    parse_named_export(parts.uri.query(), "Prototype export", "start")?;
                let slot = Arc::clone(&studio.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let project = project.map(str::to_owned);
                return blocking(move || {
                    studio.export_prototype_html(
                        project.as_deref(),
                        revision,
                        start.as_deref(),
                        slot,
                    )
                })
                .await;
            }
            if matches!(endpoint, "read-aaf-export" | "export-aaf") {
                let download = endpoint == "export-aaf";
                let request = aaf::ExportRequest::parse(parts.uri.query(), download)?;
                let project = project.map(str::to_owned);
                if !download {
                    return blocking(move || request.handle(&studio, project.as_deref(), None))
                        .await;
                }
                let slot = Arc::clone(&studio.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let cancelled = Arc::new(AtomicBool::new(false));
                let _cancel_on_drop = CancelOnDrop(Arc::clone(&cancelled));
                return blocking(move || {
                    request.handle(&studio, project.as_deref(), Some((slot, &cancelled)))
                })
                .await;
            }
            if let Some((format, operation)) = match endpoint {
                "export.otio.zip" => Some((
                    crate::video::InterchangeFormat::Otio,
                    "OpenTimelineIO export",
                )),
                "export.fcpxml.zip" => {
                    Some((crate::video::InterchangeFormat::Fcpxml, "FCPXML export"))
                }
                _ => None,
            } {
                let revision = required_revision(parts.uri.query(), operation)?;
                let slot = Arc::clone(&studio.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let project = project.map(str::to_owned);
                let cancelled = Arc::new(AtomicBool::new(false));
                let _cancel_on_drop = CancelOnDrop(Arc::clone(&cancelled));
                return blocking(move || {
                    studio.export_interchange(
                        format,
                        project.as_deref(),
                        revision,
                        slot,
                        &cancelled,
                    )
                })
                .await;
            }
            if let Some(format) = endpoint
                .strip_prefix("export.")
                .and_then(LayeredFormat::parse)
            {
                let revision =
                    required_revision(parts.uri.query(), &format!("{} export", format.label()))?;
                let slot = Arc::clone(&studio.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another image. Try again.")
                    })?;
                let project = project.map(str::to_owned);
                let cancelled = Arc::new(AtomicBool::new(false));
                let _cancel_on_drop = CancelOnDrop(Arc::clone(&cancelled));
                return blocking(move || {
                    studio.export_layered_photo(
                        format,
                        project.as_deref(),
                        revision,
                        slot,
                        &cancelled,
                    )
                })
                .await;
            }
            if endpoint == "onion.png" {
                let slot = Arc::clone(&studio.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another PNG. Try again.")
                    })?;
                let project = project.map(str::to_owned);
                let query = parts.uri.query().map(str::to_owned);
                let cancelled = Arc::new(AtomicBool::new(false));
                let _cancel_on_drop = CancelOnDrop(Arc::clone(&cancelled));
                return blocking(move || {
                    studio.export_onion(project.as_deref(), query.as_deref(), slot, &cancelled)
                })
                .await;
            }
            if endpoint == "sculpt-bake.png" {
                let (revision, fields) = revision_query_fields(parts.uri.query(), "Sculpt bake")?;
                let options = crate::sculpt_cli::bake_options(
                    fields
                        .iter()
                        .map(|(key, value)| (key.as_str(), value.as_str())),
                )
                .map_err(ApiError::invalid)?;
                let slot = Arc::clone(&studio.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let project = project.map(str::to_owned);
                let cancelled = Arc::new(AtomicBool::new(false));
                let _cancel_on_drop = CancelOnDrop(Arc::clone(&cancelled));
                return blocking(move || {
                    studio.sculpt_bake(project.as_deref(), revision, &options, slot, &cancelled)
                })
                .await;
            }
            if endpoint == "sculpt-fit-camera" {
                let (revision, pairs) =
                    sculpt_camera_query(parts.uri.query(), "Sculpt camera fit")?;
                let (options, margin, object) = crate::sculpt_cli::fit_camera_options(
                    pairs
                        .iter()
                        .map(|(key, value)| (key.as_ref(), value.as_str())),
                )
                .map_err(ApiError::invalid)?;
                let object = object.map(str::to_owned);
                let project = project.map(str::to_owned);
                let slot = Arc::clone(&studio.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another PNG. Try again.")
                    })?;
                return blocking(move || {
                    let _slot = slot;
                    studio.sculpt_fit_camera(
                        project.as_deref(),
                        revision,
                        &options,
                        margin,
                        object.as_deref(),
                    )
                })
                .await;
            }
            if endpoint == "sculpt.png" {
                let (revision, options) = parse_sculpt_png_query(parts.uri.query())?;
                let slot = Arc::clone(&studio.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another PNG. Try again.")
                    })?;
                let project = project.map(str::to_owned);
                return blocking(move || {
                    studio.sculpt_png(project.as_deref(), revision, &options, slot)
                })
                .await;
            }
            if matches!(
                endpoint,
                "export.png"
                    | "export.apng"
                    | "export.gif"
                    | "export.webp"
                    | "export.jpg"
                    | "export.mov"
                    | "export.mp4"
                    | "export.prores.mov"
                    | "export.sprite-sheet.zip"
                    | "export.lottie.json"
            ) {
                let animation = match endpoint {
                    "export.apng" => Some(AnimatedImage::Apng),
                    "export.gif" => Some(AnimatedImage::Gif),
                    "export.webp" => Some(AnimatedImage::Webp),
                    "export.mov" => Some(AnimatedImage::Mov),
                    "export.mp4" => Some(AnimatedImage::Mp4),
                    "export.prores.mov" => Some(AnimatedImage::ProRes),
                    "export.sprite-sheet.zip" => Some(AnimatedImage::SpriteSheet),
                    "export.lottie.json" => Some(AnimatedImage::Lottie),
                    _ => None,
                };
                let options =
                    parse_image_query(parts.uri.query(), animation, endpoint == "export.jpg")?;
                let slot = Arc::clone(&studio.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another PNG. Try again.")
                    })?;
                let project = project.map(str::to_owned);
                let cancelled = animation.map(|_| Arc::new(AtomicBool::new(false)));
                // Dropping the HTTP handler does not stop a running blocking
                // task. Signal the renderer to stop at its next frame boundary.
                let _cancel_on_drop = cancelled
                    .as_ref()
                    .map(|flag| CancelOnDrop(Arc::clone(flag)));
                return blocking(move || {
                    studio.export_image(project.as_deref(), options, slot, cancelled.as_deref())
                })
                .await;
            }
            if let Some(format) = match endpoint {
                "export.mid" => Some(BeatExport::Midi),
                "stems.zip" => Some(BeatExport::Stems),
                _ => None,
            } {
                let query = parse_beat_query(parts.uri.query())?;
                let project = project.map(str::to_owned);
                let slot = Arc::clone(&studio.wav_bounces)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable(
                            "Studio is rendering another audio export. Try again.",
                        )
                    })?;
                let cancelled = Arc::new(AtomicBool::new(false));
                let _cancel_on_drop = CancelOnDrop(Arc::clone(&cancelled));
                return blocking(move || {
                    studio.export_beat(project.as_deref(), format, query, slot, &cancelled)
                })
                .await;
            }
            if endpoint == "punch-audition.wav" {
                let audition = punch::Request::parse(parts.uri.query())?;
                let project = project.map(str::to_owned);
                let slot = Arc::clone(&studio.wav_bounces)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable(
                            "Studio is rendering another audio export. Try again.",
                        )
                    })?;
                let cancelled = Arc::new(AtomicBool::new(false));
                let _cancel_on_drop = CancelOnDrop(Arc::clone(&cancelled));
                return blocking(move || {
                    audition.run(&studio, project.as_deref(), slot, &cancelled)
                })
                .await;
            }
            if matches!(endpoint, "stereo-mix-review" | "stereo-mix-review.wav") {
                let review =
                    stereo_review::Request::parse(parts.uri.query(), endpoint.ends_with(".wav"))?;
                let project = project.map(str::to_owned);
                let slot = Arc::clone(&studio.wav_bounces)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another mix. Try again.")
                    })?;
                let cancelled = Arc::new(AtomicBool::new(false));
                let _cancel_on_drop = CancelOnDrop(Arc::clone(&cancelled));
                return blocking(move || review.run(&studio, project.as_deref(), slot, &cancelled))
                    .await;
            }
            if endpoint == "mix-audition.wav" {
                let (revision, mut fields) =
                    revision_query_fields(parts.uri.query(), "Mixer audition")?;
                let start = fields
                    .remove("start")
                    .ok_or_else(|| ApiError::invalid("Provide audition start"))?;
                let end = fields
                    .remove("end")
                    .ok_or_else(|| ApiError::invalid("Provide audition end"))?;
                if !fields.is_empty() {
                    return Err(ApiError::invalid(
                        "Unexpected mixer audition query arguments",
                    ));
                }
                let range = BounceRange::Audition {
                    start: wav_boundary(&start, WavOperation::Bounce)?,
                    end: wav_boundary(&end, WavOperation::Bounce)?,
                };
                let options = AudioBounce {
                    bwf_from: None,
                    format: AudioFormat::Wav,
                    range,
                    revision,
                    depth: WavDepth::Float32,
                };
                let project = project.map(str::to_owned);
                let slot = Arc::clone(&studio.wav_bounces)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another mix. Try again.")
                    })?;
                let cancelled = Arc::new(AtomicBool::new(false));
                let _cancel_on_drop = CancelOnDrop(Arc::clone(&cancelled));
                return blocking(move || {
                    studio.bounce_audio(project.as_deref(), options, slot, &cancelled)
                })
                .await;
            }
            if matches!(
                endpoint,
                "bounce.wav"
                    | "bounce.aiff"
                    | "bounce.flac"
                    | "bounce.bwf"
                    | "bounce.m4a"
                    | "video.wav"
            ) {
                let operation = if endpoint == "video.wav" {
                    WavOperation::Video
                } else {
                    WavOperation::Bounce
                };
                let format = match endpoint {
                    "bounce.flac" => AudioFormat::Flac,
                    "bounce.bwf" => AudioFormat::Bwf,
                    "bounce.aiff" => AudioFormat::Aiff,
                    "bounce.m4a" => AudioFormat::M4a,
                    _ => AudioFormat::Wav,
                };
                let options = parse_audio_query(parts.uri.query(), operation, format)?;
                let project = project.map(str::to_owned);
                let slot = Arc::clone(&studio.wav_bounces)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is bouncing another mix. Try again.")
                    })?;
                let bounce = AudioBounce {
                    bwf_from: options.bwf_from,
                    format,
                    range: if operation == WavOperation::Video {
                        BounceRange::Frames {
                            from: options.start,
                            to: options.end,
                        }
                    } else {
                        BounceRange::Samples {
                            start: options.start,
                            end: options.end,
                        }
                    },
                    revision: options.revision,
                    depth: options.depth,
                };
                let cancelled = Arc::new(AtomicBool::new(false));
                let _cancel_on_drop = CancelOnDrop(Arc::clone(&cancelled));
                return blocking(move || {
                    studio.bounce_audio(project.as_deref(), bounce, slot, &cancelled)
                })
                .await;
            }
            if endpoint == "video-frame-snapshot" {
                let (query, _) = video_snapshot::FrameQuery::parse(parts.uri.query(), false)?;
                let project = project.map(str::to_owned);
                return blocking(move || {
                    video_snapshot::capture(&studio, project.as_deref(), query)
                })
                .await;
            }
            if endpoint == "video-frame-monitor" {
                let (revision, mut fields) =
                    revision_query_fields(parts.uri.query(), "Video frame monitor")?;
                let frame = fields
                    .remove("frame")
                    .ok_or_else(|| ApiError::invalid("Supply a monitor frame"))?;
                let frame = crate::video::frame_number(&frame).map_err(ApiError::invalid)?;
                let board = fields.remove("board");
                let view = crate::video::monitor::channel(
                    fields.remove("view").as_deref().unwrap_or("rgb"),
                )
                .map_err(ApiError::invalid)?;
                let exposure = fields
                    .remove("exposure")
                    .as_deref()
                    .unwrap_or("0")
                    .parse()
                    .map_err(|_| ApiError::invalid("Invalid monitor exposure"))?;
                let colorized = fields
                    .remove("colorized")
                    .as_deref()
                    .unwrap_or("false")
                    .parse()
                    .map_err(|_| ApiError::invalid("Invalid monitor colorized flag"))?;
                let point = fields
                    .remove("point")
                    .as_deref()
                    .map(crate::video::monitor::point)
                    .transpose()
                    .map_err(ApiError::invalid)?;
                if !fields.is_empty() {
                    return Err(ApiError::invalid("Unexpected video monitor option"));
                }
                let project = project.map(str::to_owned);
                let slot = timeout(IO_TIMEOUT, Arc::clone(&studio.png_exports).acquire_owned())
                    .await
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another frame. Try again.")
                    })?
                    .map_err(ApiError::unavailable)?;
                return blocking(move || {
                    let _slot = slot;
                    let (_, path) = studio.map_project(project.as_deref())?;
                    let saved = ProjectFile::new(path)
                        .read()
                        .map_err(ApiError::unavailable)?;
                    if saved.revision != revision {
                        return Err(ApiError::edit(ProjectError::Conflict {
                            current_revision: saved.revision,
                        }));
                    }
                    let options = liris::VideoMonitorOptions {
                        view,
                        exposure,
                        colorized,
                    };
                    let (report, png) = saved
                        .document
                        .video_monitor(frame, board.as_deref(), options, point, true)
                        .map_err(render_error)?;
                    let png =
                        png.ok_or_else(|| ApiError::unavailable("Monitor PNG is unavailable"))?;
                    use base64::{Engine, engine::general_purpose::STANDARD};
                    Ok(json_reply(
                        StatusCode::OK,
                        json!({"revision":revision,"monitor":report,"png":STANDARD.encode(png)}),
                    ))
                })
                .await;
            }
            if endpoint == "video-scopes" {
                let (revision, mut fields) =
                    revision_query_fields(parts.uri.query(), "Video scopes")?;
                let frame = fields
                    .remove("frame")
                    .ok_or_else(|| ApiError::invalid("Supply a video scopes frame"))?;
                let frame = crate::video::frame_number(&frame).map_err(ApiError::invalid)?;
                let board = fields.remove("board");
                let columns = fields
                    .remove("columns")
                    .as_deref()
                    .unwrap_or("64")
                    .parse::<usize>()
                    .map_err(|_| ApiError::invalid("Invalid waveform columns"))?;
                let coverage = crate::video::scopes::alpha(
                    fields.remove("alpha").as_deref().unwrap_or("visible"),
                )
                .map_err(ApiError::invalid)?;
                if !fields.is_empty() {
                    return Err(ApiError::invalid("Unexpected video scopes option"));
                }
                let project = project.map(str::to_owned);
                let slot = timeout(IO_TIMEOUT, Arc::clone(&studio.png_exports).acquire_owned())
                    .await
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another frame. Try again.")
                    })?
                    .map_err(ApiError::unavailable)?;
                return blocking(move || {
                    let _slot = slot;
                    let (_, path) = studio.map_project(project.as_deref())?;
                    let saved = ProjectFile::new(path)
                        .read()
                        .map_err(ApiError::unavailable)?;
                    if saved.revision != revision {
                        return Err(ApiError::edit(ProjectError::Conflict {
                            current_revision: saved.revision,
                        }));
                    }
                    let scopes = saved
                        .document
                        .read_video_scopes(frame, board.as_deref(), columns, coverage)
                        .map_err(render_error)?;
                    Ok(json_reply(
                        StatusCode::OK,
                        json!({"revision":revision,"scopes":scopes}),
                    ))
                })
                .await;
            }
            if matches!(endpoint, "motion" | "motion.png") {
                let (revision, mut fields) =
                    revision_query_fields(parts.uri.query(), "Motion read")?;
                let frame = fields
                    .remove("frame")
                    .map(|value| crate::video::frame_number(&value).map_err(ApiError::invalid))
                    .transpose()?;
                let image = endpoint == "motion.png";
                let draft = fields
                    .remove("mask_draft")
                    .map(|value| {
                        if !image || value.len() > 8192 {
                            return Err(ApiError::invalid(
                                "Provide a bounded mask draft for a PNG preview",
                            ));
                        }
                        serde_json::from_str(&value)
                            .map_err(|_| ApiError::invalid("Invalid layer mask draft"))
                    })
                    .transpose()?;
                if !fields.is_empty() || image && frame.is_none() {
                    return Err(ApiError::invalid(
                        "Provide the expected motion revision and frame",
                    ));
                }
                let project = project.map(str::to_owned);
                let slot = if image {
                    Some(
                        timeout(IO_TIMEOUT, Arc::clone(&studio.png_exports).acquire_owned())
                            .await
                            .map_err(|_| {
                                ApiError::unavailable(
                                    "Studio is rendering another frame. Try again.",
                                )
                            })?
                            .map_err(ApiError::unavailable)?,
                    )
                } else {
                    None
                };
                return blocking(move || {
                    studio.motion(project.as_deref(), revision, frame, slot, draft)
                })
                .await;
            }
            if endpoint == "preview-flatten-multicam" {
                let (revision, fields) =
                    revision_query_fields(parts.uri.query(), "Multicam flatten preview")?;
                if !fields.is_empty() {
                    return Err(ApiError::invalid(
                        "Unexpected multicam flatten preview arguments",
                    ));
                }
                let project = project.map(str::to_owned);
                return blocking(move || {
                    studio.multicam_flatten_preview(project.as_deref(), revision)
                })
                .await;
            }
            if endpoint == "multicam.png" {
                let (revision, mut fields) =
                    revision_query_fields(parts.uri.query(), "Multicam preview")?;
                let frame = fields
                    .remove("frame")
                    .ok_or_else(|| ApiError::invalid("Provide a multicam frame"))?;
                let frame = crate::video::frame_number(&frame).map_err(ApiError::invalid)?;
                let angle = fields.remove("angle");
                if !fields.is_empty()
                    || angle
                        .as_deref()
                        .is_some_and(|value| !Artboard::is_valid_id(value))
                {
                    return Err(ApiError::invalid("Unexpected multicam preview arguments"));
                }
                let project = project.map(str::to_owned);
                let slot = timeout(IO_TIMEOUT, Arc::clone(&studio.asset_reads).acquire_owned())
                    .await
                    .map_err(|_| {
                        ApiError::unavailable("Studio is serving other assets. Try again.")
                    })?
                    .map_err(ApiError::unavailable)?;
                return blocking(move || {
                    studio.multicam_preview(
                        project.as_deref(),
                        revision,
                        frame,
                        angle.as_deref(),
                        slot,
                    )
                })
                .await;
            }
            if matches!(
                endpoint,
                "layer-comps" | "layer-comp-preview.json" | "layer-comp-preview.png"
            ) {
                return layer_comps::Request::parse(project, endpoint, parts.uri.query())?
                    .serve(studio)
                    .await;
            }
            if endpoint == "smart-stack-preview.png" {
                let (revision, id, mode) = smart_stack_query(parts.uri.query())?;
                let project = project.map(str::to_owned);
                let slot = Arc::clone(&studio.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                return blocking(move || {
                    studio.smart_stack_preview(project.as_deref(), revision, &id, mode, slot)
                })
                .await;
            }
            if matches!(endpoint, "smart.json" | "smart-project.json") {
                let (revision, id) = smart_query(parts.uri.query())?;
                let download = endpoint == "smart-project.json";
                let project = project.map(str::to_owned);
                let slot = Arc::clone(&studio.asset_reads)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is serving other assets. Try again.")
                    })?;
                return blocking(move || {
                    studio.smart_object(project.as_deref(), revision, &id, download, slot)
                })
                .await;
            }
            if let Some(name) = endpoint.strip_prefix("assets/") {
                let (hash, media) = asset_request(name)?;
                let hash = hash.to_owned();
                let project = project.map(str::to_owned);
                let slot = timeout(IO_TIMEOUT, Arc::clone(&studio.asset_reads).acquire_owned())
                    .await
                    .map_err(|_| {
                        ApiError::unavailable("Studio is serving other assets. Try again.")
                    })?
                    .map_err(ApiError::unavailable)?;
                return blocking(move || studio.asset(project.as_deref(), &hash, media, slot))
                    .await;
            }
            if let Some(suffix) = endpoint.strip_prefix("merge.")
                && matches!(suffix, "json" | "docx" | "txt" | "md")
            {
                let format = (suffix != "json")
                    .then(|| MergeFormat::parse(suffix))
                    .transpose()
                    .map_err(ApiError::invalid)?;
                let request = merge_query(parts.uri.query(), format)?;
                let project = project.map(str::to_owned);
                let slot = Arc::clone(&studio.docs_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is exporting another document. Try again.")
                    })?;
                return blocking(move || studio.merge_document(project.as_deref(), request, slot))
                    .await;
            }
            if matches!(endpoint, "export.csv" | "export.tsv") {
                let format = if endpoint == "export.csv" {
                    Delimiter::Csv
                } else {
                    Delimiter::Tsv
                };
                let (revision, sheet) = delimited_query(parts.uri.query())?;
                let project = project.map(str::to_owned);
                let slot = Arc::clone(&studio.docs_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is exporting another document. Try again.")
                    })?;
                return blocking(move || {
                    studio.export_delimited(
                        project.as_deref(),
                        format,
                        revision,
                        sheet.as_deref(),
                        slot,
                    )
                })
                .await;
            }
            let docx_slot = if matches!(
                endpoint,
                "export.docx"
                    | "export-index.docx"
                    | "export.odt"
                    | "export.rtf"
                    | "export.xlsx"
                    | "export.xlsm"
            ) {
                Some(
                    Arc::clone(&studio.docs_exports)
                        .try_acquire_owned()
                        .map_err(|_| {
                            ApiError::unavailable(
                                "Studio is exporting another document. Try again.",
                            )
                        })?,
                )
            } else {
                None
            };
            let path = path.to_owned();
            let query = parts.uri.query().map(str::to_owned);
            let if_none_match = single_header(&parts.headers, IF_NONE_MATCH)
                .ok()
                .flatten()
                .map(str::to_owned);
            blocking(move || {
                studio.get(&path, query.as_deref(), if_none_match.as_deref(), docx_slot)
            })
            .await
        }
        Method::POST => {
            let mut action = Post::from_path(path, parts.uri.query())?;
            if let Post::PluginRender(request) = &action {
                if matches!(transport, Transport::Desktop) || studio.approved_plugin.is_none() {
                    return Err(ApiError::not_found(
                        "This local Studio instance has no approved offline effect.",
                    ));
                }
                if request.is_cancel() {
                    let bytes = bounded_body(&action, &parts.headers, body).await?;
                    return request.cancel(&studio, &bytes);
                }
            }
            if let Post::Font {
                preview,
                sample,
                axes,
            } = &mut action
            {
                *sample = font_sample_header(&parts.headers)?;
                if *preview {
                    *axes = font_axes_header(&parts.headers)?;
                } else if parts.headers.contains_key("x-liris-axes") {
                    return Err(ApiError::invalid("X-Liris-Axes is for font preview only"));
                }
            }
            let filename =
                single_header(&parts.headers, HeaderName::from_static("x-liris-filename"))
                    .map_err(|_| ApiError::invalid("Invalid filename header"))?
                    .unwrap_or_default()
                    .to_owned();
            let upload = Arc::clone(&studio.uploads)
                .try_acquire_owned()
                .map_err(|_| ApiError::unavailable("Studio is handling other edits. Try again."))?;
            let body = bounded_body(&action, &parts.headers, body).await?;
            let cancelled = Arc::new(AtomicBool::new(false));
            let _cancel_on_drop = CancelOnDrop(Arc::clone(&cancelled));
            blocking(move || {
                let _upload = upload;
                studio.post(action, body, &filename, &cancelled)
            })
            .await
        }
        _ => Err(ApiError::new(
            StatusCode::METHOD_NOT_ALLOWED,
            "Use GET or POST",
        )),
    }
}

async fn blocking(
    operation: impl FnOnce() -> ApiResult<Reply> + Send + 'static,
) -> ApiResult<Reply> {
    spawn_blocking(operation)
        .await
        .map_err(ApiError::unavailable)?
}

async fn serve(mut studio: Studio, port: u16) -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
    let port = listener.local_addr()?.port();
    studio.authority = format!("127.0.0.1:{port}");
    studio.localhost = format!("localhost:{port}");
    {
        let mut stdout = io::stdout().lock();
        writeln!(
            stdout,
            "{}",
            json!({
                "url":format!("http://{}/", studio.authority),
                "project":studio.project.to_string_lossy(),
                "library":studio.library.path().to_string_lossy()
            })
        )?;
        stdout.flush()?;
    }
    let studio = Arc::new(studio);
    let connections = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    loop {
        let permit = Arc::clone(&connections)
            .acquire_owned()
            .await
            .map_err(io::Error::other)?;
        let (stream, _) = listener.accept().await?;
        let studio = Arc::clone(&studio);
        tokio::spawn(async move {
            let service = service_fn(move |request| {
                let studio = Arc::clone(&studio);
                async move {
                    let reply = dispatch(studio, request, Transport::Loopback)
                        .await
                        .unwrap_or_else(ApiError::into_reply);
                    Ok::<_, Infallible>(reply)
                }
            });
            let _ = http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(IO_TIMEOUT)
                .keep_alive(false)
                .serve_connection(TokioIo::new(stream), service)
                .await;
            drop(permit);
        });
    }
}
