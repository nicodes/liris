pub(crate) mod actions;
pub(crate) mod catalog_fields;
pub(crate) mod catalog_sync;
pub(crate) mod collection_export;
pub(crate) mod contact_sheet;
pub(crate) mod corner_suggestion;
pub(crate) mod depth;
pub(crate) mod develop_variants;
pub(crate) mod development;
pub(crate) mod dimensions;
pub(crate) mod export_presets;
pub(crate) mod import_choices;
pub(crate) mod layer_comps;
pub(crate) mod library;
pub(crate) mod mask_effects;
pub(crate) mod mask_refine;
pub(crate) mod print_layout;
pub(crate) mod sampler_points;
pub(crate) mod sidecar;
pub(crate) mod slides;
pub(crate) mod smart_albums;
pub(crate) mod stack_modes;
pub(crate) mod stacks;
pub(crate) mod thumbnail;
pub(crate) mod trash;

use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

use liris::{
    Document, EditBatch, JPEG_IMPORT_MAX_BYTES, ORA_MAX_BYTES, PHOTO_REPAIR_CONTEXT_MAX,
    PHOTO_REPAIR_CONTEXT_MIN, PHOTO_REPAIR_METHODS, PHOTOSHOP_MAX_BYTES, PNG_IMPORT_MAX_BYTES,
    PhotoshopFormat, ProjectEdit, ProjectFile, SMART_SOURCE_MAX_BYTES, Snapshot,
};
use serde_json::{Value, json};

use crate::{Result, finite_number, numbers, only_options, props};

pub(super) const VERBS: &[&str] = &[
    "list-photo-export-presets",
    "read-photo-export-preset",
    "save-photo-export-preset",
    "rename-photo-export-preset",
    "delete-photo-export-preset",
    "list-mask-effects",
    "save-mask-effect",
    "rename-mask-effect",
    "delete-mask-effect",
    "read-sampler-points",
    "add-sampler-point",
    "move-sampler-point",
    "delete-sampler-point",
    "clear-sampler-points",
    "preview-mask-refinement",
    "refine-mask",
    "preview-mask-effect",
    "apply-mask-effect",
    "preview-collection-export",
    "export-collection",
    "list-actions",
    "read-action",
    "save-action",
    "remove-action",
    "preview-action",
    "replay-action",
    "preview-thumbnail",
    "create-thumbnail",
    "read-thumbnail",
    "set-thumbnail-crop",
    "check-thumbnail",
    "read-dimensions",
    "set-density",
    "crop",
    "resize",
    "preview-perspective-crop",
    "perspective-crop",
    "lens-correction",
    "preview-lens-correction",
    "read-depth-source",
    "import-depth",
    "read-depth",
    "set-depth",
    "convert-depth-to-eight",
    "preview-depth-export",
    "export-depth",
    "new",
    "import",
    "place",
    "place-smart",
    "layer-comps",
    "edit-layer-comps",
    "preview-layer-comp",
    "plan-layer-comp-export",
    "export-layer-comps",
    "place-smart-stack",
    "preview-smart-stack",
    "set-smart-stack-mode",
    "replace-smart",
    "read-smart",
    "edit-smart",
    "export-smart",
    "rasterize-smart",
    "photos",
    "add-photo",
    "create-virtual-copy",
    "detach-virtual-copy",
    "add-photos",
    "preview-import-photos",
    "import-photos",
    "set-photo",
    "remove-photo",
    "place-photo",
    "develop",
    "preview-development",
    "read-photo-trash",
    "preview-photo-trash",
    "edit-photo-trash",
    "read-photo-stacks",
    "preview-photo-stack",
    "edit-photo-stack",
    "read-smart-albums",
    "preview-smart-album",
    "edit-smart-album",
    "list-develop-variants",
    "save-develop-variant",
    "preview-develop-variant",
    "restore-develop-variant",
    "rename-develop-variant",
    "remove-develop-variant",
    "preview-catalog-fields",
    "edit-catalog-fields",
    "preview-catalog-sync",
    "sync-catalog",
    "export-photo",
    "preview-xmp",
    "import-xmp",
    "export-xmp",
    "preview-slides",
    "export-slides",
    "preview-contact-sheet",
    "export-contact-sheet",
    "read-print-layout",
    "edit-print-layout",
    "render-print-page",
    "export-print-layout",
    "export-print-template",
    "import-print-template",
    "add-album",
    "set-album",
    "remove-album",
    "include-photo",
    "exclude-photo",
    "save-filter",
    "remove-filter",
    "add-layer",
    "add-mask",
    "set-mask",
    "remove-mask",
    "apply-mask",
    "adjust",
    "paint",
    "clone",
    "heal",
    "repair",
    "preview-repair",
    "suggest-repair-corner",
    "inspect",
    "bounds",
    "select",
    "selection",
    "move",
    "set",
    "transform",
    "duplicate",
    "delete",
    "reorder",
    "group",
    "ungroup",
    "apply",
    "undo",
    "redo",
    "render",
    "export",
    "describe",
    "help",
];

pub(super) const ADJUST_FLAGS: &[&str] = &[
    "--exposure",
    "--posterize",
    "--threshold",
    "--desaturate",
    "--invert",
    "--reset",
];
pub(super) const MAX_EXPOSURE_STOPS: f64 = 20.0;
pub(super) const MIN_POSTERIZE_LEVELS: u32 = 2;
pub(super) const MAX_POSTERIZE_LEVELS: u32 = 255;
pub(super) const MIN_THRESHOLD_LEVEL: u32 = 1;
pub(super) const MAX_THRESHOLD_LEVEL: u32 = 255;

pub(super) const DEFAULT_ID: &str = "image-1";
pub(super) const BATCH_EXAMPLE: &str =
    r#"[{"op":"move","id":"image-1","x":4,"y":6},{"op":"set","id":"image-1","opacity":0.8}]"#;

pub(super) const JPEG_SCOPE: &str = "Imports 8-bit grayscale and three-channel baseline or progressive JPEG, applying EXIF orientations 1–8. Layers store normalized PNG pixels. CMYK, YCCK and embedded ICC profiles are unsupported. Source metadata is discarded.";

#[derive(Clone, Copy)]
pub(super) enum RasterInput {
    Png,
    Jpeg,
}

impl RasterInput {
    pub(super) fn document(self, bytes: &[u8], id: &str) -> Result<Document> {
        match self {
            Self::Png => Document::from_png(bytes, id),
            Self::Jpeg => Document::from_jpeg(bytes, id),
        }
    }

    pub(super) fn edit(
        self,
        bytes: &[u8],
        id: &str,
        x: f64,
        y: f64,
    ) -> std::result::Result<ProjectEdit, liris::ProjectError> {
        match self {
            Self::Png => ProjectEdit::place_png(bytes, id, x, y),
            Self::Jpeg => ProjectEdit::place_jpeg(bytes, id, x, y),
        }
    }

    fn read(self, source: &str) -> Result<Vec<u8>> {
        match self {
            Self::Png => read_png(source),
            Self::Jpeg => read_input(source, JPEG_IMPORT_MAX_BYTES, "JPEG"),
        }
    }
}

pub(super) const ORA_SCOPE: &str = "OpenRaster preserves supported raster layers and groups with integer offsets, names, opacity, visibility, and blend modes. Export requires native-size raster layers and a single origin-zero artboard with whole-pixel dimensions. Masks, group transforms, and affine raster transforms other than integer translation are outside the export scope.";

pub(super) const PHOTOSHOP_MEDIA: &str = "image/vnd.adobe.photoshop";
pub(super) const PHOTOSHOP_SCOPE: &str = "PSD and PSB exchange top-level 8-bit RGB raster layers with alpha, integer offsets, Unicode names, opacity, visibility, full edit locks, compatible blends and basic pixel masks. Channels use Raw or PackBits RLE. Groups, vector and text layers, clipping, effects, color profiles, adjustments, transformed artwork and masks with density or feather are unsupported.";

#[derive(Clone, Copy)]
pub(super) enum LayeredFormat {
    Ora,
    Photoshop(PhotoshopFormat),
}

impl LayeredFormat {
    pub(super) fn parse(name: &str) -> Option<Self> {
        match name {
            "ora" => Some(Self::Ora),
            "psd" => Some(Self::Photoshop(PhotoshopFormat::Psd)),
            "psb" => Some(Self::Photoshop(PhotoshopFormat::Psb)),
            _ => None,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Ora => "OpenRaster",
            Self::Photoshop(PhotoshopFormat::Psd) => "PSD",
            Self::Photoshop(PhotoshopFormat::Psb) => "PSB",
        }
    }

    pub(super) fn extension(self) -> &'static str {
        match self {
            Self::Ora => ".ora",
            Self::Photoshop(PhotoshopFormat::Psd) => ".psd",
            Self::Photoshop(PhotoshopFormat::Psb) => ".psb",
        }
    }

    pub(super) fn max_bytes(self) -> usize {
        match self {
            Self::Ora => ORA_MAX_BYTES,
            Self::Photoshop(_) => PHOTOSHOP_MAX_BYTES,
        }
    }

    pub(super) fn document(self, bytes: &[u8]) -> Result<Document> {
        match self {
            Self::Ora => Document::from_ora(bytes),
            Self::Photoshop(format) => Document::from_photoshop(bytes, format),
        }
    }

    pub(super) fn export(
        self,
        document: &Document,
        cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>> {
        match self {
            Self::Ora => document.export_ora(),
            Self::Photoshop(format) => document.export_photoshop_cancellable(format, cancelled),
        }
    }

    fn write(self, snapshot: &Snapshot, path: &Path) -> Result<usize> {
        match self {
            Self::Ora => snapshot.write_ora(path),
            Self::Photoshop(format) => snapshot.write_photoshop(path, format),
        }
        .map_err(|error| error.to_string())
    }
}

enum PhotoInput {
    Raster(RasterInput),
    Layered(LayeredFormat),
}

pub(super) fn import(project: &ProjectFile, args: &[String]) -> Result<Document> {
    let [source, flags @ ..] = args else {
        return Err(
            "Expected liris photo import PROJECT INPUT|- [--format png|jpeg|jpg|ora|psd|psb] [--id ID]"
                .into(),
        );
    };
    let (format, rest) = extract_format(flags)?;
    let input = input_format(source, format.as_deref(), true)?;
    project
        .check_new_destination()
        .map_err(|error| error.to_string())?;
    let input = match input {
        PhotoInput::Raster(input) => input,
        PhotoInput::Layered(format) => {
            if !rest.is_empty() {
                return Err(format!(
                    "--id and other single-image import options are unavailable for {}",
                    format.label()
                ));
            }
            return format.document(&read_input(source, format.max_bytes(), format.label())?);
        }
    };
    let id = match rest.as_slice() {
        [] => DEFAULT_ID,
        [flag, id] if flag == "--id" => id,
        _ => {
            return Err(
                "Expected liris photo import PROJECT IMAGE|- [--format png|jpeg|jpg] [--id ID]"
                    .into(),
            );
        }
    };
    input.document(&input.read(source)?, id)
}

pub(super) fn export(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let [target, flags @ ..] = args else {
        return Err(
            "Expected liris photo export PROJECT OUTPUT|- [--format svg|ora|psd|psb]".into(),
        );
    };
    let (format, rest) = extract_format(flags)?;
    if crate::jpeg_cli::has_jpeg_extension(target)
        || matches!(format.as_deref(), Some("jpeg" | "jpg"))
    {
        return Err("Use liris photo render for JPEG output".into());
    }
    let Some(format) = layered_output(target, format.as_deref())? else {
        let mut svg_args = vec![target.clone()];
        svg_args.extend(rest);
        return crate::canvas::export(snapshot, &svg_args);
    };
    if !rest.is_empty() {
        return Err(format!(
            "--board, --range and other SVG export options are unavailable for {}",
            format.label()
        ));
    }
    if target == "-" {
        return crate::write_binary_stdout(&format.export(&snapshot.document, || false)?);
    }
    let bytes = format.write(snapshot, Path::new(target))?;
    Ok(Some(json!({
        "revision":snapshot.revision,
        "output":target,
        "format": &format.extension()[1..],
        "bytes":bytes
    })))
}

fn extract_format(flags: &[String]) -> Result<(Option<String>, Vec<String>)> {
    if !flags.len().is_multiple_of(2) {
        return Err("Expected a value for each Photo option".into());
    }
    let mut format = None;
    let mut rest = Vec::new();
    for pair in flags.chunks_exact(2) {
        if pair[0] == "--format" {
            if format.replace(pair[1].clone()).is_some() {
                return Err("Repeated --format".into());
            }
        } else {
            rest.extend_from_slice(pair);
        }
    }
    Ok((format, rest))
}

fn known_extension<'a>(path: &str, formats: &'a [&str]) -> Option<&'a str> {
    let ext = Path::new(path).extension()?;
    formats
        .iter()
        .copied()
        .find(|name| ext.eq_ignore_ascii_case(name))
}

fn layered_output(path: &str, format: Option<&str>) -> Result<Option<LayeredFormat>> {
    let extension = known_extension(path, &["ora", "psd", "psb", "png", "svg"]);
    if let Some(format) = format {
        if format != "svg" && LayeredFormat::parse(format).is_none() {
            return Err("Expected --format svg, ora, psd, or psb".into());
        }
        if let Some(extension) = extension
            && extension != format
        {
            return Err(format!(
                "--format {format} conflicts with .{extension} extension"
            ));
        }
    }
    Ok(format.or(extension).and_then(LayeredFormat::parse))
}

fn input_format(path: &str, format: Option<&str>, allow_layered: bool) -> Result<PhotoInput> {
    let extension = known_extension(path, &["ora", "psd", "psb", "png", "jpg", "jpeg", "svg"]);
    let canonical = |name| if name == "jpg" { "jpeg" } else { name };
    let format = format.map(canonical);
    let extension = extension.map(canonical);
    if let (Some(format), Some(extension)) = (format, extension)
        && format != extension
    {
        return Err(format!(
            "--format {format} conflicts with .{extension} extension"
        ));
    }
    match format
        .or(extension.filter(|extension| *extension != "svg"))
        .unwrap_or("png")
    {
        "png" => Ok(PhotoInput::Raster(RasterInput::Png)),
        "jpeg" => Ok(PhotoInput::Raster(RasterInput::Jpeg)),
        value if allow_layered => LayeredFormat::parse(value)
            .map(PhotoInput::Layered)
            .ok_or_else(|| "Expected --format png, jpeg, jpg, ora, psd, or psb".into()),
        _ => Err("Expected --format png, jpeg, or jpg".into()),
    }
}

pub(super) fn place(args: &[String]) -> Result<ProjectEdit> {
    let [id, source, flags @ ..] = args else {
        return Err(
            "Expected liris photo place PROJECT ID IMAGE|- --x X --y Y [--width W] [--height H] [--format png|jpeg|jpg]"
                .into(),
        );
    };
    let (format, coordinates) = extract_format(flags)?;
    let PhotoInput::Raster(input) = input_format(source, format.as_deref(), false)? else {
        return Err("Expected a PNG or JPEG image".into());
    };
    let fields = props(&coordinates)?;
    only_options(&fields, &["x", "y", "width", "height"])?;
    if fields.get("x").is_none() || fields.get("y").is_none() {
        return Err("Provide --x and --y for image placement".into());
    }
    let x = fields["x"].as_f64().ok_or("Expected a number for --x")?;
    let y = fields["y"].as_f64().ok_or("Expected a number for --y")?;
    let bytes = input.read(source)?;
    if fields.get("width").is_none() && fields.get("height").is_none() {
        return input
            .edit(&bytes, id, x, y)
            .map_err(|error| error.to_string());
    }
    // A size is that of `place_image` in a batch: one side keeps the shape of the picture.
    let mut change = json!({"op":"place_image","id":id,"source":source,"x":x,"y":y});
    for side in ["width", "height"] {
        if let Some(size) = fields.get(side) {
            change[side] = size.clone();
        }
    }
    EditBatch::with_files(vec![change], &mut |_, _| Ok(bytes.clone()))
        .map(ProjectEdit::Batch)
        .map_err(|error| error.to_string())
}

pub(super) fn smart_help() -> Value {
    json!({
        "source_formats":["png","jpeg","ora","psd","psb","liris-project"],
        "maximum_source_bytes":SMART_SOURCE_MAX_BYTES,
        "behavior":"A bounded still project is embedded with editable source layers and a rendered preview. Duplicate creates a linked instance. Editing or replacing contents updates all linked instances in one revision. Each instance keeps its transform and mask. A masked instance requires replacement contents with the same native dimensions. Rasterize detaches only that instance. Nested objects and external links are unsupported.",
        "edits":["edit_smart","rasterize_smart","set_smart_stack_mode"],
        "stack_commands":["place-smart-stack","preview-smart-stack","set-smart-stack-mode"],
        "stack_modes":liris::SmartStackMode::ALL,
        "edit_example":{"op":"edit_smart","id":"art","changes":[{"op":"set","id":"source","opacity":0.75}]},
        "editability":"Native projects retain embedded editability. SVG, ORA, PSD and PSB export require explicit rasterization. PNG/JPEG render the composite."
    })
}

pub(super) fn smart_placement(op: &str, args: &[String]) -> Result<ProjectEdit> {
    let [id, source, flags @ ..] = args else {
        return Err(format!("Expected liris photo {op} PROJECT ID SOURCE|-"));
    };
    if op == "replace-smart" {
        if !flags.is_empty() {
            return Err("Expected liris photo replace-smart PROJECT ID SOURCE|-".into());
        }
        return ProjectEdit::replace_smart(
            &read_input(source, SMART_SOURCE_MAX_BYTES, "Smart Object")?,
            id,
        )
        .map_err(|error| error.to_string());
    }
    let fields = props(flags)?;
    only_options(&fields, &["x", "y"])?;
    if flags.len() != 4 {
        return Err("Provide --x and --y for Smart Object placement".into());
    }
    let x = fields["x"].as_f64().ok_or("Expected a number for --x")?;
    let y = fields["y"].as_f64().ok_or("Expected a number for --y")?;
    ProjectEdit::place_smart(
        &read_input(source, SMART_SOURCE_MAX_BYTES, "Smart Object")?,
        id,
        x,
        y,
    )
    .map_err(|error| error.to_string())
}

pub(super) fn read_smart(snapshot: &Snapshot, op: &str, args: &[String]) -> Result<Option<Value>> {
    match (op, args) {
        ("read-smart", [id]) => {
            let mut value = snapshot.document.inspect_smart_object(id)?;
            value["revision"] = json!(snapshot.revision);
            Ok(Some(value))
        }
        ("export-smart", [id, target]) if target == "-" => {
            crate::write_binary_stdout(snapshot.document.smart_object_project(id)?)
        }
        ("export-smart", [id, target]) => {
            let bytes = snapshot
                .write_smart_object(id, Path::new(target))
                .map_err(|error| error.to_string())?;
            Ok(Some(
                json!({"revision":snapshot.revision,"output":target,"bytes":bytes}),
            ))
        }
        ("read-smart", _) => Err("Expected liris photo read-smart PROJECT ID".into()),
        _ => Err("Expected liris photo export-smart PROJECT ID OUTPUT.json|-".into()),
    }
}

pub(super) const BLANK_ID: &str = "image";
pub(super) const RASTER_LAYER_DEFAULTS: &str = "Creates a selected raster layer. The target defaults to the first artboard. Dimensions default to its size rounded to the nearest pixel, with halves rounded up. Position defaults to the artboard origin and the background defaults to transparent.";

fn raster_options(flags: &[String], new_project: bool) -> Result<Value> {
    if !flags.len().is_multiple_of(2) {
        return Err("Expected a value for each raster layer option".into());
    }
    let mut options = json!({});
    for pair in flags.chunks_exact(2) {
        let flag = pair[0].as_str();
        let value = &pair[1];
        let parsed = match flag {
            "--width" | "--height" if new_project => json!(finite_number(value, flag)?),
            "--width" | "--height" => json!(
                value
                    .parse::<u32>()
                    .ok()
                    .filter(|number| *number > 0 && value.bytes().all(|byte| byte.is_ascii_digit()))
                    .ok_or_else(|| format!("{flag} requires a positive integer"))?
            ),
            "--x" | "--y" if !new_project => json!(finite_number(value, flag)?),
            "--background" => json!(value),
            "--id" if new_project => json!(value),
            "--board" if !new_project => json!(value),
            _ => return Err(format!("Unknown raster layer option {flag}")),
        };
        let key = &flag[2..];
        if options.get(key).is_some() {
            return Err(format!("Repeated {flag}"));
        }
        options[key] = parsed;
    }
    Ok(options)
}

pub(super) fn new_document(project: &ProjectFile, flags: &[String]) -> Result<Document> {
    let options = raster_options(flags, true)?;
    let size = |key: &str| {
        options[key]
            .as_f64()
            .ok_or_else(|| format!("Provide --{key}"))
    };
    let (width, height) = (size("width")?, size("height")?);
    if let Some(background) = options["background"].as_str() {
        project
            .check_new_destination()
            .map_err(|error| error.to_string())?;
        Document::new_photo(
            width,
            height,
            background,
            options["id"].as_str().unwrap_or(BLANK_ID),
        )
    } else if options.get("id").is_none() {
        Document::new_sized(width, height)
    } else {
        Err("--id requires --background for photo new".into())
    }
}

pub(super) fn add_layer(id: &str, flags: &[String]) -> Result<Value> {
    let mut options = raster_options(flags, false)?;
    options["op"] = json!("add_raster");
    options["id"] = json!(id);
    Ok(options)
}

pub(super) const MASK_FROM: &[&str] = &["reveal", "hide", "alpha"];

pub(super) fn mask_help() -> Value {
    json!({
        "layer":"An unlocked still raster can have one mask. The raster.mask object reports asset, enabled, density, feather, and feather_asset when feather is positive.",
        "paint":"Use paint --target mask to modify the mask in source-image pixels. Erase reveals with white. Paint and other raster tools edit underlying pixels by default.",
        "add_mask":{"op":"add_mask","id":"@selection","from":"alpha"},
        "set_mask":{"op":"set_mask","id":"@selection","enabled":true,"density":0.5,"feather":2.5},
        "feather":{"minimum":0,"maximum":liris::MASK_FEATHER_MAX,"default":0,"unit":"source pixels",
            "behavior":"Softens mask edges while retaining the editable original mask asset. Painting updates the feathered preview. Disabling preserves settings. Applying an enabled mask bakes feather and density, and removal discards the mask and its feather."},
        "paint_mask":{"op":"paint","id":"@selection","target":"mask","points":[[18.5,20.5,0.7]],"size":12,"pressure":"opacity"},
        "remove_mask":{"op":"remove_mask","id":"@selection"},
        "apply_mask":{"op":"apply_mask","id":"@selection"},
        "alpha":"Alpha initializes the mask from the underlying alpha, sets underlying alpha to opaque, and preserves original RGB including hidden colors.",
        "export":"SVG and native projects retain hidden pixel data. OpenRaster export requires masks to be applied or removed first.",
        "reset":"Alpha extraction and applying an enabled mask set a new baseline for Reset to original. Editing, removing or applying a disabled mask keeps the previous baseline. Undo restores the earlier state."
    })
}

pub(super) fn mask_edit(verb: &str, id: &str, flags: &[String]) -> Result<Value> {
    let mut change = json!({"id":id});
    match (verb, flags) {
        ("add-mask", []) | ("remove-mask" | "apply-mask", []) => (),
        ("add-mask", [flag, value]) if flag == "--from" && MASK_FROM.contains(&value.as_str()) => {
            change["from"] = json!(value);
        }
        ("add-mask", _) => return Err("Expected add-mask ID [--from reveal|hide|alpha]".into()),
        ("set-mask", flags) if !flags.is_empty() && flags.len().is_multiple_of(2) => {
            for pair in flags.chunks_exact(2) {
                let flag = pair[0].as_str();
                let value = &pair[1];
                match flag {
                    "--enabled" if change.get("enabled").is_none() => {
                        change["enabled"] = json!(
                            value
                                .parse::<bool>()
                                .map_err(|_| "Mask enabled must be true or false")?
                        );
                    }
                    "--density" if change.get("density").is_none() => {
                        let density = finite_number(value, flag)?;
                        if !(0.0..=1.0).contains(&density) {
                            return Err("Mask density must be between 0 and 1".into());
                        }
                        change["density"] = json!(density);
                    }
                    "--feather" if change.get("feather").is_none() => {
                        let feather = finite_number(value, flag)?;
                        if !(0.0..=liris::MASK_FEATHER_MAX).contains(&feather) {
                            return Err(format!(
                                "Mask feather must be between 0 and {} source pixels",
                                liris::MASK_FEATHER_MAX
                            ));
                        }
                        change["feather"] = json!(feather);
                    }
                    "--enabled" | "--density" | "--feather" => {
                        return Err(format!("Repeated mask option {flag}"));
                    }
                    _ => return Err(format!("Unknown mask option {flag}")),
                }
            }
        }
        ("set-mask", _) => {
            return Err("Specify --enabled true|false, --density N, or --feather N".into());
        }
        _ => return Err(format!("Expected {verb} ID")),
    }
    Ok(change)
}

pub(super) fn stamp_options(verb: &str) -> Vec<Value> {
    let mut options = vec![
        json!({"name":"--points","type":"json-array","required":true,"minimum_items":1,"maximum_items":8192,
         "item":"[x,y] or [x,y,pressure]","pressure_minimum":0,"pressure_maximum":1,"pressure_default":1}),
        json!({"name":"--size","required":false,"type":"number","minimum":0.5,"maximum":5000,"default":20}),
        json!({"name":"--hardness","required":false,"type":"number","minimum":0,"maximum":1,"default":1}),
        json!({"name":"--opacity","required":false,"type":"number","minimum":0,"maximum":1,"default":1}),
        json!({"name":"--flow","required":false,"type":"number","minimum":0,"maximum":1,"default":1}),
        json!({"name":"--spacing","required":false,"type":"number","minimum":0,"maximum":10,"default":0.1}),
    ];
    if matches!(verb, "clone" | "heal") {
        options.extend([
            json!({"name":"--source","type":"comma-separated-number-pair","required":false}),
            json!({"name":"--offset","type":"comma-separated-number-pair","required":false}),
            json!({"name":"--source-layer","type":"raster-layer-id","required":false,"default":"target layer"}),
        ]);
    } else if matches!(verb, "repair" | "preview-repair") {
        options.push(json!({"name":"--method","required":false,"type":"enum","values":PHOTO_REPAIR_METHODS,"default":PHOTO_REPAIR_METHODS[0]}));
        options.push(json!({"name":"--preserve-edges","required":false,"type":"boolean","default":false,"requires":{"--method":"texture"}}));
        options.push(json!({"name":"--edge-points","required":false,"type":"three source-coordinate pairs",
            "batch_field":"edge_points","methods":["guided-arc","guided-corner"],
            "description":"Guided arc uses three clean points on one circular edge. Guided corner uses [vertex, first edge point, second edge point]. Clean guides stay outside the single small dab. Both methods require the reviewed revision."}));
        options.push(json!({"name":"--protect-rects","required":false,"type":"JSON array of [x,y,width,height] integer rectangles",
            "maximum_rectangles":liris::MAX_PHOTO_REPAIR_PROTECTED_AREAS,"batch_field":"protected_rects",
            "description":"Keep the original RGBA within source-pixel rectangles. Review the effective brush with --view areas. Guided corner and Edge repair exclude protected pixels from their evidence, so protection can change or prevent the proposal. Applying protected repair requires the reviewed revision."}));
        options.push(json!({"name":"--context-padding","required":false,"type":"integer",
            "minimum":PHOTO_REPAIR_CONTEXT_MIN,"maximum":PHOTO_REPAIR_CONTEXT_MAX,
            "unit":"source pixels","batch_field":"context_padding","methods":["texture","guided-arc","guided-corner","edge-repair"],
            "description":"Limit inference to the sampled brush bounding rectangle plus this margin, clipped to the layer's image bounds. Only the brush can change pixels. Preserve the layer alpha channel."}));
    } else if matches!(
        verb,
        "paint" | "paint-texture" | "paint-texture-mask" | "paint-texture-channel"
    ) {
        if verb == "paint" {
            options.push(json!({"name":"--target","required":false,"type":"enum","values":["pixels","mask"],"default":"pixels"}));
        }
        if matches!(verb, "paint" | "paint-texture") {
            options.push(
                json!({"name":"--color","required":false,"type":"hex-rgb","default":"#000000"}),
            );
        }
        options.push(
            json!({"name":"--mode","required":false,"type":"enum","values":["normal","erase"],"default":"normal"}),
        );
    }
    if matches!(verb, "clone" | "heal" | "repair" | "preview-repair") {
        options.push(json!({"name":"--stroke-smoothing","required":false,"type":"number","minimum":0,"maximum":100,
            "default":0,"unit":"percent","batch_field":"stroke_smoothing",
            "description":"Smooth the path before placing dabs. At 0, follow every supplied coordinate. Levels from 95 through 100 use maximum smoothing. Pressure values are preserved."}));
    }
    options.push(json!({"name":"--pressure","required":false,"type":"enum","values":["none","size","opacity","both"],"default":"none"}));
    options
}

pub(super) fn paint_example() -> Value {
    json!({"op":"paint","id":"@selection","points":[[10.5,12.5],[24.5,20.5,0.6]],"size":12,
           "hardness":0.8,"color":"#224477","pressure":"both"})
}

pub(super) const REPAIR_BEHAVIOR: &str = "Automatically repairs blemishes using nearby clean texture and structure from the active raster layer. Use @selection for the active target. The target must be unlocked. Each stroke is one undoable edit.";

pub(super) fn repair_example() -> Value {
    json!({"op":"repair","id":"@selection","points":[[20.5,20.5]],"size":12,"method":"content-aware"})
}

pub(super) fn repair_edge_option() -> Value {
    json!({
        "scope":"Create texture only. Preserve edges uses supported transitions in the surrounding pixels when no suitable texture patch is available.",
        "default":false,
        "batch_example":{"op":"repair","id":"@selection","points":[[20.5,20.5]],"size":12,"method":"texture","preserve_edges":true},
        "preview":"liris photo preview-repair PROJECT ID OUTPUT.png --points JSON --method texture --preserve-edges true --if-revision N"
    })
}

pub(super) fn repair_preview(snapshot: &mut Snapshot, change: Value) -> Result<()> {
    if change["op"] != "repair" {
        return Err("Expected one repair stroke".into());
    }
    snapshot.document.edit(&[change])
}

pub(super) fn preview_repair(mut snapshot: Snapshot, args: &[String]) -> Result<Option<Value>> {
    let [id, output, flags @ ..] = args else {
        return Err(
            "Expected liris photo preview-repair PROJECT ID OUTPUT.png|- and stroke options".into(),
        );
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Expected a value for each preview-repair option".into());
    }
    let mut board = None;
    let mut view = None;
    let mut repair_flags = Vec::new();
    for pair in flags.chunks_exact(2) {
        if pair[0] == "--board" {
            if board.replace(pair[1].as_str()).is_some() {
                return Err("Repeated preview-repair option --board".into());
            }
        } else if pair[0] == "--view" {
            if view.replace(pair[1].as_str()).is_some() {
                return Err("Repeated preview-repair option --view".into());
            }
        } else {
            repair_flags.extend_from_slice(pair);
        }
    }
    let mut change = stamp("repair", id, &repair_flags)?;
    change["op"] = json!("repair");
    match view {
        Some(view @ ("areas" | "source-before" | "source-result")) => {
            if board.is_some() {
                return Err("A repair preview in source pixels cannot take --board".into());
            }
            if view == "source-result" {
                repair_preview(&mut snapshot, change.clone())?;
            }
            let areas = if view == "areas" {
                snapshot.document.preview_photo_repair_details(change)?
            } else {
                snapshot.document.preview_photo_repair_crop(change)?
            };
            if output == "-" {
                return crate::write_binary_stdout(&areas.png);
            }
            crate::jpeg_cli::check_extension(output, false)?;
            snapshot
                .write_photo_repair_areas(Path::new(output), &areas.png)
                .map_err(|err| err.to_string())?;
            let mut report = json!({"revision":snapshot.revision,"id":id,"output":output,"format":"png",
                "view":view,"context_rect":areas.context_rect,"affected_rect":areas.affected_rect,"bytes":areas.png.len()});
            if let Some(protection) = areas.protection {
                report["protection"] = json!(protection);
            }
            return Ok(Some(report));
        }
        None | Some("result") => repair_preview(&mut snapshot, change)?,
        Some("before") => {}
        Some(_) => {
            return Err(
                "--view requires before, result, areas, source-before, or source-result".into(),
            );
        }
    }
    if output == "-" {
        return crate::write_binary_stdout(&snapshot.document.render_png(board, 1, None)?);
    }
    crate::jpeg_cli::check_extension(output, false)?;
    let bytes = snapshot
        .write_png(Path::new(output), board, 1, None)
        .map_err(|err| err.to_string())?;
    Ok(Some(
        json!({"revision":snapshot.revision,"id":id,"output":output,"format":"png","bytes":bytes}),
    ))
}

pub(super) fn repair_methods() -> Value {
    json!({
        "default":"content-aware",
        "content-aware":"Follows nearby edges and repeated detail.",
        "proximity":"Matches a single dab to nearby pixels and follows surrounding detail during a drag.",
        "texture":"Rebuilds detail from the texture of nearby clean pixels.",
        "guided-arc":"Fits a circle through three user-supplied source edge points and fills one small dab between verified guide samples. The default context padding is 32 pixels. Requires opaque support and refuses ambiguous or unsupported guides.",
        "guided-corner":"Continues two straight rays through an intended vertex around a single dab no wider than 32 source pixels. Requires opaque two-color support and coherent, distinct clean guide points on both edges. Default context is 32 source pixels. Only the unprotected brush area can change.",
        "edge-repair":"Continues an interrupted straight edge or corner from clean pixels outside a single marked dab, 4–32 source pixels in diameter. Review the proposed result and apply with the same revision. Curves, weak edges, and competing detail can require a tighter dab, protection, guided repair, or sampled Heal."
    })
}

pub(super) fn sampled_stamp_example(verb: &str) -> Value {
    json!({"op":verb,"id":"retouch","points":[[25.5,30.5],[39.5,30.5]],"source":[15.5,30.5],
        "source_layer":"scan","size":12})
}

pub(super) const HEAL_BEHAVIOR: &str = "Samples a source raster and blends sampled detail toward the surrounding tones of an unlocked target. A source or offset is required. The source defaults to the target and may be locked for reading. Use @selection for the active target. Each stroke is one undoable edit.";

pub(super) const PAINT_COORDINATES: &str = "Use continuous source-image pixel coordinates, independent of the layer position, scale and rotation. Pixel centers are at half coordinates. Brush size is a diameter in source pixels, and spacing is a fraction of the diameter. Point pressure defaults to 1.";

pub(super) fn stamp(verb: &str, id: &str, flags: &[String]) -> Result<Value> {
    if !flags.len().is_multiple_of(2) {
        return Err(format!("Expected a value for each {verb} option"));
    }
    let mut change = stamp_fields(
        verb,
        flags
            .chunks_exact(2)
            .map(|pair| (pair[0].as_str(), pair[1].as_str())),
    )?;
    change["id"] = json!(id);
    Ok(change)
}

pub(super) fn stamp_fields<'a>(
    verb: &str,
    flags: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<Value> {
    let sampled = matches!(verb, "clone" | "heal");
    let mut change = json!({});
    for (flag, value) in flags {
        let parsed = match flag {
            "--points" => {
                let points: Value = serde_json::from_str(value)
                    .map_err(|error| format!("Invalid --points JSON: {error}"))?;
                if !points.is_array() {
                    return Err("--points requires a JSON array of [x,y] or [x,y,pressure]".into());
                }
                points
            }
            "--size" | "--hardness" | "--opacity" | "--flow" | "--spacing" => {
                json!(finite_number(value, flag)?)
            }
            "--pressure" => json!(value),
            "--method" if verb == "repair" => {
                if !PHOTO_REPAIR_METHODS.contains(&value) {
                    return Err(format!(
                        "Repair method must be {}",
                        PHOTO_REPAIR_METHODS.join(", ")
                    ));
                }
                json!(value)
            }
            "--edge-points" if verb == "repair" => serde_json::from_str::<Value>(value)
                .map_err(|_| "Expected JSON with three edge point pairs")?,
            "--preserve-edges" if verb == "repair" => json!(
                value
                    .parse::<bool>()
                    .map_err(|_| "--preserve-edges requires true or false")?
            ),
            "--protect-rects" if verb == "repair" => {
                if value.len() > 4096 {
                    return Err("--protect-rects exceeds 4 KiB".into());
                }
                json!(
                    serde_json::from_str::<Vec<[u32; 4]>>(value)
                        .map_err(|_| "Expected JSON with [x,y,width,height] integer rectangles")?
                )
            }
            "--context-padding" if verb == "repair" => json!(
                value
                    .parse::<u32>()
                    .map_err(|_| "--context-padding requires a whole number of source pixels")?
            ),
            "--stroke-smoothing" if sampled || verb == "repair" => {
                json!(finite_number(value, flag)?)
            }
            "--color" if matches!(verb, "paint" | "paint-texture") => json!(value),
            "--mode"
                if matches!(
                    verb,
                    "paint" | "paint-texture" | "paint-texture-mask" | "paint-texture-channel"
                ) =>
            {
                json!(value)
            }
            "--target" if verb == "paint" => {
                if !matches!(value, "pixels" | "mask") {
                    return Err("Paint target must be pixels or mask".into());
                }
                json!(value)
            }
            "--source" | "--offset" if sampled => json!(numbers::<2>(value, flag)?),
            "--source-layer" if sampled => json!(value),
            _ => return Err(format!("Unknown {verb} option {flag}")),
        };
        let key = if flag == "--source-layer" {
            "source_layer"
        } else if flag == "--edge-points" {
            "edge_points"
        } else if flag == "--preserve-edges" {
            "preserve_edges"
        } else if flag == "--protect-rects" {
            "protected_rects"
        } else if flag == "--context-padding" {
            "context_padding"
        } else if flag == "--stroke-smoothing" {
            "stroke_smoothing"
        } else {
            &flag[2..]
        };
        if change.get(key).is_some() {
            return Err(format!("Repeated {verb} option {flag}"));
        }
        change[key] = parsed;
    }
    if change.get("points").is_none() {
        return Err("Specify --points with a JSON array of [x,y] or [x,y,pressure]".into());
    }
    if sampled && (change.get("source").is_some() == change.get("offset").is_some()) {
        return Err("Specify exactly one of --source X,Y or --offset DX,DY".into());
    }
    Ok(change)
}

pub(super) fn adjustment(flags: &[String]) -> Result<Value> {
    match flags {
        [flag] if matches!(flag.as_str(), "--desaturate" | "--invert" | "--reset") => {
            Ok(json!({"kind": &flag[2..]}))
        }
        [flag, value] if flag == "--exposure" => {
            let stops = finite_number(value, flag)?;
            if !(-MAX_EXPOSURE_STOPS..=MAX_EXPOSURE_STOPS).contains(&stops) {
                return Err(format!(
                    "Exposure stops must be from -{MAX_EXPOSURE_STOPS} to {MAX_EXPOSURE_STOPS}"
                ));
            }
            Ok(json!({"kind":"exposure","stops":stops}))
        }
        [flag, value] if flag == "--posterize" => {
            let levels =
                adjustment_integer(value, MIN_POSTERIZE_LEVELS, MAX_POSTERIZE_LEVELS, flag)?;
            Ok(json!({"kind":"posterize","levels":levels}))
        }
        [flag, value] if flag == "--threshold" => {
            let level = adjustment_integer(value, MIN_THRESHOLD_LEVEL, MAX_THRESHOLD_LEVEL, flag)?;
            Ok(json!({"kind":"threshold","level":level}))
        }
        _ => Err(format!(
            "Provide exactly one of {}",
            ADJUST_FLAGS.join(", ")
        )),
    }
}

fn adjustment_integer(value: &str, min: u32, max: u32, flag: &str) -> Result<u32> {
    value
        .parse::<u32>()
        .ok()
        .filter(|number| {
            value.bytes().all(|byte| byte.is_ascii_digit()) && (min..=max).contains(number)
        })
        .ok_or_else(|| format!("{flag} requires an integer from {min} to {max}"))
}

pub(super) fn read_png(source: &str) -> Result<Vec<u8>> {
    read_input(source, PNG_IMPORT_MAX_BYTES, "PNG")
}

pub(super) fn read_input(source: &str, limit: usize, kind: &str) -> Result<Vec<u8>> {
    fn read(source: impl Read, limit: usize, kind: &str) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        source
            .take((limit + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        if bytes.len() > limit {
            return Err(format!(
                "{kind} input exceeds {} MiB",
                limit / (1024 * 1024)
            ));
        }
        Ok(bytes)
    }

    if source == "-" {
        read(io::stdin().lock(), limit, kind)
    } else {
        let file = File::open(source).map_err(|error| format!("Cannot open {source}: {error}"))?;
        read(file, limit, kind)
    }
}
