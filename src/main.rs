mod aaf_cli;
mod action_cli;
mod appearance_cli;
mod arrange_cli;
mod artwork_find_cli;
mod artwork_guides_cli;
mod artwork_views_cli;
mod asset_links_cli;
mod audio_cli;
mod audio_keys_cli;
mod batch_cli;
mod canvas;
mod command_search;
mod compound_cli;
mod discovery_cli;
mod docs_cli;
mod draw_animation_import_cli;
mod draw_camera_cli;
mod draw_color_edits_cli;
mod draw_detach_cli;
mod draw_grid_cli;
mod draw_perspective_cli;
mod draw_scenes_cli;
mod draw_selection_sets_cli;
mod draw_shift_keys_cli;
mod draw_similar_cli;
mod envelope_cli;
mod extensions_cli;
mod fonts_cli;
mod gradient_presets_cli;
mod handoff_cli;
mod help_cli;
mod inspection_cli;
mod jpeg_cli;
mod level_controls_cli;
mod markers_cli;
mod master_cli;
mod material_cli;
mod material_comments_cli;
mod material_sbs_cli;
mod material_transfer_cli;
mod object_blend_cli;
mod org_cli;
mod output_name;
mod paste_boards_cli;
mod path_cli;
mod pdf_cli;
mod photo;
mod point_track_cli;
mod position_velocity_cli;
mod preferences_cli;
mod report_cli;
mod revision_cli;
mod revision_guard;
mod scene_detection_cli;
mod sculpt_cli;
mod selection_cli;
mod sketch_arc_cli;
mod sketch_cli;
mod sketch_dxf_cli;
mod slide_comments_cli;
mod slide_links_cli;
mod slide_media_cli;
mod stencil_cli;
mod studio;
mod sync_cli;
mod typography_cli;
mod vector_pdf_cli;
mod versions_cli;
mod video;
mod workbook_cli;

use audio_cli as audio;
use audio_cli::beat_export::Format as BeatExport;

use liris::{
    ANIMATION_MAX_FRAMES, ANIMATION_MAX_PIXELS, APNG_MAX_BYTES, AUDIO_MAX_CLIPS, AUDIO_MAX_END,
    AUDIO_MAX_GAIN_DB, AUDIO_MIN_GAIN_DB, AnimationOptions, BLEND_MODES, DOCX_IMPORT_MAX_BYTES,
    Document, EditBatch, MAX_DISPLAY_NAME_BYTES, MAX_FILE_BYTES, OBJ_IMPORT_MAX_BYTES,
    ORA_MAX_BYTES, PNG_IMPORT_MAX_BYTES, PNG_MAX_DIMENSION, PNG_MAX_PIXELS, PNG_MAX_SCALE,
    PNG_MAX_SURFACE_BYTES, ProjectEdit, ProjectFile, SCULPT_PNG_MAX_DIMENSION,
    SCULPT_PNG_MAX_PIXELS, Snapshot, TXT_IMPORT_MAX_BYTES, WAV_IMPORT_MAX_BYTES,
};
use serde_json::{Value, json};
use std::{
    env,
    fs::File,
    io::{self, Read, Write},
    path::Path,
    process::ExitCode,
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

type Result<T> = std::result::Result<T, String>;

const DRAW_VERBS: &[&str] = &[
    "read-symbols",
    "read-symbol",
    "render-symbol",
    "add-symbol",
    "set-symbol",
    "remove-symbol",
    "place-symbol",
    "set-symbol-instance",
    "edit-symbol",
    "new",
    "import",
    "create",
    "select",
    "selection",
    "inspect",
    "copy-selection",
    "preview-selection-export",
    "export-selection",
    "preview-paste",
    "paste-selection",
    "bounds",
    "view-bounds",
    "move",
    "points",
    "move-point",
    "preview-simplify-path",
    "preview-outline-stroke",
    "outline-stroke",
    "preview-path-endpoints",
    "preview-insert-path-anchors",
    "insert-path-anchors",
    "edit-path-endpoints",
    "preview-split-grid",
    "split-grid",
    "read-perspective",
    "preview-perspective",
    "edit-perspective",
    "simplify-path",
    "set",
    "duplicate",
    "delete",
    "reorder",
    "group",
    "ungroup",
    "transform",
    "clip",
    "unclip",
    "combine",
    "add-text",
    "text-on-path",
    "set-text",
    "outline-text",
    "align",
    "distribute",
    "set-timeline",
    "set-onion",
    "set-keep-area",
    "onion",
    "set-key",
    "set-span",
    "clear-span",
    "move-span",
    "split-layer",
    "remove-key",
    "add-hint",
    "move-hint",
    "remove-hint",
    "clear-hints",
    "set-motion-path",
    "clear-motion-path",
    "set-guide",
    "detach-motion-guide",
    "sample",
    "apply",
    "undo",
    "redo",
    "export",
    "render",
    "describe",
    "help",
];
#[derive(Clone, Copy, PartialEq, Eq)]
enum Workspace {
    Draw,
    Canvas,
    Photo,
    Video,
    Audio,
    Docs,
    Sculpt,
}

impl Workspace {
    fn name(self) -> &'static str {
        match self {
            Self::Draw => "draw",
            Self::Canvas => "canvas",
            Self::Photo => "photo",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Docs => "docs",
            Self::Sculpt => "sculpt",
        }
    }

    fn verbs(self) -> &'static [&'static str] {
        match self {
            Self::Draw => DRAW_VERBS,
            Self::Canvas => canvas::VERBS,
            Self::Photo => photo::VERBS,
            Self::Video => video::VERBS,
            Self::Audio => audio::VERBS,
            Self::Docs => docs_cli::VERBS,
            Self::Sculpt => sculpt_cli::VERBS,
        }
    }

    fn supports_timeline(self) -> bool {
        matches!(self, Self::Draw | Self::Video)
    }

    fn unknown_verb(self, verb: &str) -> String {
        let name = self.name();
        let title = match self {
            Self::Draw => "Draw",
            Self::Canvas => "Canvas",
            Self::Photo => "Photo",
            Self::Video => "Video",
            Self::Audio => "Audio",
            Self::Docs => "Docs",
            Self::Sculpt => "Sculpt",
        };
        let hint = discovery_cli::suggest(Some(self), verb);
        format!("Unknown {title} verb {verb}. {hint}. Run liris {name} help for all names")
    }
}

const BOOLEAN_MODES: &[&str] = &[
    "union",
    "intersect",
    "exclude",
    "subtract",
    "reverse-subtract",
];

const BATCH_EXAMPLE: &str = r##"[{"op":"create","kind":"path","id":"mark","x":4,"y":6,"width":12,"height":10,"d":"M 0 0 L 12 0 Q 10 8 0 10 Z","fill":"none","stroke":"#aa2244","stroke_width":2},{"op":"set","id":"mark","stroke":"#003344","stroke_width":3},{"op":"move_point","id":"mark","segment":1,"point":0,"x":5,"y":6}]"##;

fn argument(name: &str, kind: &str, required: bool) -> Value {
    json!({"name": name, "type": kind, "required": required})
}

fn option(name: &str, kind: &str, required: bool) -> Value {
    argument(&format!("--{name}"), kind, required)
}

fn gradient_help() -> Value {
    json!({
        "linear":{"kind":"linear","x1":0,"y1":0,"x2":1,"y2":0,
            "stops":[{"offset":0,"color":"#012345"},{"offset":1,"color":"#ffffff","opacity":0.75}]},
        "radial":{"kind":"radial","cx":0.5,"cy":0.5,"r":0.5,"fx":0.5,"fy":0.5,
            "stops":[{"offset":0,"color":"#ffffff"},{"offset":1,"color":"#012345"}]},
        "units":{"values":["objectBoundingBox","userSpaceOnUse"],"default":"objectBoundingBox"},
        "spread":{"values":["pad","repeat","reflect"],"default":"pad"},
        "repeats":{"minimum":1,"maximum":liris::MAX_GRADIENT_REPEATS,"default":1,"applies_to":["repeat","reflect"]},
        "transform":{"type":"svg-matrix","length":6},
        "radial_focal_point":"Omitted fx and fy default to cx and cy.",
        "stops":{"minimum_count":2,"maximum_count":liris::MAX_GRADIENT_STOPS,"offset_interval":[0,1],
            "order":"nondecreasing with equal offsets allowed","color":"#RGB or #RRGGBB",
            "opacity_interval":[0,1],"default_opacity":1,
            "midpoint":{"interval":[0.13,0.87],"position":"relative to the following stop; omit on the last stop"}},
    })
}

fn points_help() -> Value {
    json!({
        "form":"x,y places separated by spaces. The path is a smooth curve through all of them.",
        "corner":"* after a point makes a sharp corner. The path is straight between two corners.",
        "width":"@N after a point sets the stroke width there as a part of --stroke-width. With the standard stroke width of 1, N is in pixels. Widths between points change smoothly. @0 at an end makes a sharp point.",
        "contours":"z closes the contour. ; ends an open one. More points start the next contour, for example a hole.",
        "examples":["10,60@0 80,20 150,40@1.4 220,60@0","0,0* 40,0* 40,30* 0,30* z","50,10 90,50 50,90 10,50 z"],
        "behavior":"The project keeps the written points. move-point moves one and keeps the curve smooth. An edit of the path data or of a curve handle turns the layer into an ordinary path.",
    })
}

fn stroke_style_help() -> Value {
    json!({
        "example":{"cap":"round","join":"bevel","miter_limit":4,"dashes":[5,3],"dash_offset":-2},
        "cap":{"values":["butt","round","square"],"default":"butt"},
        "join":{"values":["miter","round","bevel"],"default":"miter"},
        "miter_limit":{"type":"number","minimum":1,"default":4},
        "dashes":{"type":"array","items":{"type":"number","minimum":0},"default":[],
            "maximum_normalized_count":liris::MAX_STROKE_DASHES,"normalization":"Repeat an odd list once. A nonempty list must contain a positive entry."},
        "dash_offset":{"type":"number","default":0},
        "profile":{"type":"taper|taper-start|taper-end or [[position,width],...]","default":null,"example":[[0,0],[0.4,1],[1,0]],
            "behavior":"Changes the width along each contour. Position is a part of the length from 0 to 1. Width is a part of the stroke width. Taper ends in a point on both sides."},
        "pressure":{"type":"number","minimum":0,"maximum":1,"default":0,"behavior":"Adds a slow, irregular change of the width, like a hand. Try 0.15. Seed selects another pattern."},
        "seed":{"type":"nonnegative-integer","default":0},
        "light":{"type":"object","default":null,"example":{"from":[-1,-1],"amount":0.4},
            "behavior":"Makes an outline thinner where it faces the light and thicker on the other side. From points to the light."},
        "edge":{"type":"object","default":null,"example":{"color":"#ffb84d","width":6,"from":[-1,-0.3],"offset":3},
            "behavior":"Draws a second line over the outline, only where the outline faces the light. It ends in points and follows each change of the shape. From points to the light. Without it, the edge takes the direction of light. Offset moves the edge to the outside, in pixels from the middle of the outline."},
        "ink":"Profile, pressure, light, edge and widths in --points work with caps and joins. They exclude dashes and need scaling transform.",
        "scaling":{"type":"string","default":"transform","values":["transform","fixed","uniform"],"behavior":"Transform scales the stroke with artwork. Fixed keeps width, dash lengths, and dash offset in document pixels. Uniform scales those measurements by the square root of the absolute determinant of the artwork transform, including reflections. Use Lottie frames mode for painted fixed or uniform strokes."},
    })
}

/// Everything about one command. Every description starts from the same
/// summary and full syntax that search and help use.
fn describe(workspace: Workspace, verb: &str) -> Result<Value> {
    let mut description = describe_with_batch(workspace, verb)?;
    if let Some(verb) = command_verbs(workspace).find(|name| *name == verb) {
        if writes_file(&description) {
            let options = &mut description["options"];
            if !options.is_array() {
                *options = json!([]);
            }
            options
                .as_array_mut()
                .expect("a list of options")
                .push(json!({"name":"--overwrite","type":"boolean","default":false,"required":false,
                    "behavior":"Replace an existing file. The new file is complete before it replaces the old one. A project, a file that the same command reads, and a recording or a picture that the project links to are never replaced."}));
        }
        description["summary"] = json!(discovery_cli::summary(workspace, verb).text);
        description["syntax"] = json!(discovery_cli::full_syntax(workspace, verb, &description));
        revision_guard::describe_as_optional(&mut description);
    }
    Ok(description)
}

/// The details of a command, with the operation that does the same in a batch.
fn describe_with_batch(workspace: Workspace, verb: &str) -> Result<Value> {
    let mut description = describe_details(workspace, verb)?;
    if ADDS_OBJECT.contains(&verb)
        && let Some(options) = description["options"].as_array_mut()
    {
        options.extend(order_options());
    }
    let shows = |name| description.get(name).is_some();
    if shows("batch_example") || shows("batch_examples") || shows("batch") {
        return Ok(description);
    }
    let example = description["examples"][0].as_str().unwrap_or_default();
    let operation = verb.replace('-', "_");
    if let Some(batch) = batch_form(workspace, verb, example, &description) {
        description["batch_example"] = json!(batch);
    } else if verb != "apply"
        && describe_details(Workspace::Draw, "apply")?["operations"]
            .as_array()
            .is_some_and(|known| known.contains(&json!(operation)))
    {
        description["batch"] = json!(format!(
            "In a batch, use the operation {operation:?}. It takes the arguments and options of this command by name, with underscores."
        ));
    } else if !description.to_string().contains("\"batch") {
        description["batch"] =
            json!("This command has no batch form. Run it as a separate command.");
    }
    Ok(description)
}

/// The operations of an example command line, if a batch accepts them.
fn batch_form(
    workspace: Workspace,
    verb: &str,
    example: &str,
    description: &Value,
) -> Option<Vec<Value>> {
    let mut words = shell_words(example)
        .into_iter()
        .skip_while(|word| word != verb)
        .skip(2)
        .collect::<Vec<_>>();
    if let Some(index) = words.iter().position(|word| word == "--if-revision") {
        words.drain(index..words.len().min(index + 2));
    }
    // A description never reads files or standard input.
    let reads = |word: &String| {
        word == "-"
            || word.ends_with("-file")
            || std::path::Path::new(word)
                .extension()
                .is_some_and(|extension| {
                    extension.len() >= 3
                        && extension
                            .to_string_lossy()
                            .chars()
                            .all(char::is_alphanumeric)
                        && word.parse::<f64>().is_err()
                })
                && !word.contains(['{', '[', ' ', ','])
    };
    if words.iter().any(reads) {
        return None;
    }
    if let Some(change) = batch_cli::example(workspace, description, &words) {
        return Some(vec![change]);
    }
    let changes = steps(workspace, verb, &words).ok()?;
    EditBatch::try_from(changes.clone()).ok()?;
    Some(changes)
}

/// Splits an example of our own, with plain, single quoted and double quoted words.
fn shell_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    let mut characters = line.chars();
    while let Some(character) = characters.next() {
        match (quote, character) {
            (Some(open), _) if character == open => quote = None,
            (None, '\'' | '"') => {
                quote = Some(character);
                word.get_or_insert_default();
            }
            (None, _) if character.is_whitespace() => words.extend(word.take()),
            (None | Some('"'), '\\') => word.get_or_insert_default().extend(characters.next()),
            _ => word.get_or_insert_default().push(character),
        }
    }
    words.extend(word);
    words
}

/// Whether a command writes a new file, which `--overwrite true` can replace.
fn writes_file(description: &Value) -> bool {
    let has = |text: &Value, words: &[&str]| {
        text.as_str()
            .is_some_and(|text| words.iter().any(|word| text.contains(word)))
    };
    let list = |name: &str| description[name].as_array().into_iter().flatten();
    if list("options").any(|option| option["name"] == "--overwrite") {
        return false;
    }
    ["queue-episode-render", "render-episode"].contains(&description["verb"].as_str().unwrap_or(""))
        || list("arguments")
            .any(|item| has(&item["name"], &["output"]) && !has(&item["type"], &["material"]))
        || list("options").any(|item| {
            has(&item["type"], &["new-", "native-png-file"])
                && has(&item["type"], &["file", "path", "zip"])
        })
}

/// Takes `--overwrite` out of a command that writes a file. Returns its value.
fn take_overwrite(workspace: Workspace, input: &mut Vec<String>) -> Result<bool> {
    let Some(index) = input.iter().skip(1).position(|arg| arg == "--overwrite") else {
        return Ok(false);
    };
    if !describe_details(workspace, &input[0]).is_ok_and(|description| writes_file(&description)) {
        return Ok(false);
    }
    let allowed = match input.get(index + 2).map(String::as_str) {
        Some("true") => true,
        Some("false") => false,
        _ => return Err("--overwrite expects true or false".into()),
    };
    input.drain(index + 1..index + 3);
    Ok(allowed)
}

fn describe_details(workspace: Workspace, verb: &str) -> Result<Value> {
    if workspace == Workspace::Docs
        && let Some(description) = docs_cli::merge_recipients::describe(verb)
    {
        return Ok(description);
    }
    if workspace == Workspace::Docs
        && let Some(description) = docs_cli::deck_timing::describe(verb)
    {
        return Ok(description);
    }
    if workspace == Workspace::Photo && photo::sampler_points::VERBS.contains(&verb) {
        return Ok(photo::sampler_points::describe(verb));
    }
    if workspace == Workspace::Photo && verb == photo::corner_suggestion::VERB {
        return Ok(photo::corner_suggestion::describe());
    }
    if workspace == Workspace::Photo && photo::export_presets::VERBS.contains(&verb) {
        return Ok(photo::export_presets::describe(verb));
    }
    if workspace == Workspace::Photo && photo::mask_refine::VERBS.contains(&verb) {
        return Ok(photo::mask_refine::describe(verb));
    }
    if workspace == Workspace::Photo && photo::mask_effects::VERBS.contains(&verb) {
        return Ok(photo::mask_effects::describe(verb));
    }
    if workspace == Workspace::Photo && photo::collection_export::VERBS.contains(&verb) {
        return Ok(photo::collection_export::describe(verb));
    }
    if matches!(workspace, Workspace::Draw | Workspace::Video)
        && let Some(description) = position_velocity_cli::describe(workspace.name(), verb)
    {
        return Ok(description);
    }
    if matches!(workspace, Workspace::Draw | Workspace::Canvas)
        && let Some(description) = artwork_views_cli::describe(workspace.name(), verb)
    {
        return Ok(description);
    }
    if matches!(workspace, Workspace::Draw | Workspace::Canvas)
        && let Some(description) = artwork_guides_cli::describe(workspace.name(), verb)
    {
        return Ok(description);
    }
    if workspace == Workspace::Draw
        && let Some(description) = draw_perspective_cli::describe(verb)
    {
        return Ok(description);
    }
    if workspace == Workspace::Draw && draw_detach_cli::VERBS.contains(&verb) {
        return Ok(draw_detach_cli::describe(verb));
    }
    if workspace == Workspace::Draw && draw_selection_sets_cli::VERBS.contains(&verb) {
        return Ok(draw_selection_sets_cli::describe(verb));
    }
    if workspace == Workspace::Draw && draw_color_edits_cli::VERBS.contains(&verb) {
        return Ok(draw_color_edits_cli::describe(verb));
    }
    if matches!(workspace, Workspace::Draw | Workspace::Canvas)
        && paste_boards_cli::VERBS.contains(&verb)
    {
        return Ok(paste_boards_cli::describe(workspace.name(), verb));
    }
    if workspace == Workspace::Draw && draw_similar_cli::VERBS.contains(&verb) {
        return Ok(draw_similar_cli::describe());
    }
    if workspace == Workspace::Draw
        && let Some(description) = draw_grid_cli::describe(verb)
    {
        return Ok(description);
    }
    if workspace == Workspace::Draw
        && let Some(description) = path_cli::describe(verb)
    {
        return Ok(description);
    }
    if workspace == Workspace::Audio && verb == audio::editor_report::VERB {
        return Ok(audio::editor_report::describe());
    }
    if workspace == Workspace::Audio && audio::arrangements::VERBS.contains(&verb) {
        return Ok(audio::arrangements::describe(verb));
    }
    if workspace == Workspace::Audio && verb == audio::transients::VERB {
        return Ok(audio::transients::describe());
    }
    if workspace == Workspace::Audio && verb == audio::note::VERB {
        return Ok(audio::note::describe());
    }
    if workspace == Workspace::Audio && verb == audio::analyze::VERB {
        return Ok(audio::analyze::describe());
    }
    if workspace == Workspace::Audio && verb == audio::stereo_review::VERB {
        return Ok(audio::stereo_review::describe());
    }
    if workspace == Workspace::Audio && verb == audio::range_audition::VERB {
        return Ok(audio::range_audition::describe());
    }
    if workspace == Workspace::Audio && verb == audio::approved_stream::VERB {
        return Ok(audio::approved_stream::describe());
    }
    if workspace == Workspace::Audio && verb == audio::monitor::VERB {
        return Ok(audio::monitor::describe());
    }
    if workspace == Workspace::Audio && audio::unique_pattern::VERBS.contains(&verb) {
        return Ok(audio::unique_pattern::describe(verb));
    }
    if workspace == Workspace::Audio && verb == audio::return_test::VERB {
        return Ok(audio::return_test::describe());
    }
    if workspace == Workspace::Audio && verb == audio::roundtrip::VERB {
        return Ok(audio::roundtrip::describe());
    }
    if workspace == Workspace::Audio && audio::waveform_sync::VERBS.contains(&verb) {
        return Ok(audio::waveform_sync::describe(verb));
    }
    if workspace == Workspace::Audio && audio::consolidate::VERBS.contains(&verb) {
        return Ok(audio::consolidate::describe(verb));
    }
    if workspace == Workspace::Audio
        && let Some(description) = audio::strip_silence::describe(verb)
            .or_else(|| audio::strip_preset::describe(verb))
            .or_else(|| audio::track_print::describe(verb))
            .or_else(|| audio::split_mono::describe(verb))
            .or_else(|| audio::take_timing::describe(verb))
            .or_else(|| audio::mix_range::describe(verb))
            .or_else(|| audio::mix_transfer::describe(verb))
            .or_else(|| audio::clip_gain::describe(verb))
            .or_else(|| audio::repeat::describe(verb))
            .or_else(|| audio::punch::describe(verb))
            .or_else(|| audio::heal::describe(verb))
            .or_else(|| audio::plugin_bounce::describe(verb))
            .or_else(|| audio::vst3::describe(verb))
            .or_else(|| audio::sample_browser::describe(verb))
    {
        return Ok(description);
    }
    if matches!(workspace, Workspace::Draw | Workspace::Canvas)
        && let Some(description) = selection_cli::describe(workspace.name(), verb)
    {
        return Ok(description);
    }
    if workspace == Workspace::Video
        && let Some(description) = audio_keys_cli::describe(verb)
            .or_else(|| level_controls_cli::describe(verb))
            .or_else(|| point_track_cli::describe(verb))
            .or_else(|| scene_detection_cli::describe(verb))
    {
        return Ok(description);
    }
    if workspace == Workspace::Video
        && let Some(description) = markers_cli::describe(verb)
    {
        return Ok(description);
    }
    if let Some(description) = sync_cli::describe(workspace.name(), verb) {
        return Ok(description);
    }
    if matches!(workspace, Workspace::Draw | Workspace::Canvas)
        && let Some(description) = extensions_cli::describe(workspace.name(), verb)
    {
        return Ok(description);
    }
    if matches!(workspace, Workspace::Draw | Workspace::Canvas)
        && let Some(description) = action_cli::describe(workspace.name(), verb)
    {
        return Ok(description);
    }
    if matches!(
        workspace,
        Workspace::Draw | Workspace::Canvas | Workspace::Photo
    ) && let Some(description) = asset_links_cli::describe(workspace.name(), verb)
    {
        return Ok(description);
    }
    if workspace == Workspace::Audio && verb == "read-mix-effects" {
        return Ok(json!({
            "verb":"read-mix-effects","syntax":"liris audio read-mix-effects",
            "arguments":[],"options":[],"examples":["liris audio read-mix-effects"],
            "catalog":liris::mixer_effect_catalog(),
        }));
    }
    if let Some(description) = handoff_cli::describe(workspace.name(), verb) {
        return Ok(description);
    }
    if let Some(description) = revision_cli::describe(workspace.name(), verb) {
        return Ok(description);
    }
    if let Some(description) = versions_cli::describe(workspace.name(), verb) {
        return Ok(description);
    }
    if workspace == Workspace::Docs
        && let Some(value) = docs_cli::compare::describe(verb)
            .or_else(|| docs_cli::find::describe(verb))
            .or_else(|| docs_cli::freeze::describe(verb))
            .or_else(|| docs_cli::views::describe(verb))
            .or_else(|| docs_cli::sparklines::describe(verb))
            .or_else(|| docs_cli::filter::describe(verb))
            .or_else(|| docs_cli::fill::describe(verb))
            .or_else(|| docs_cli::sort::describe(verb))
            .or_else(|| docs_cli::distinct::describe(verb))
            .or_else(|| docs_cli::arrange::describe(verb))
            .or_else(|| docs_cli::structure::describe(verb))
            .or_else(|| docs_cli::format_painter::describe(verb))
            .or_else(|| docs_cli::text_fragment::describe(verb))
            .or_else(|| docs_cli::subtotals::describe(verb))
            .or_else(|| pdf_cli::describe(verb))
            .or_else(|| report_cli::describe(verb))
            .or_else(|| workbook_cli::describe(verb))
            .or_else(|| master_cli::describe(verb))
            .or_else(|| slide_media_cli::describe(verb))
            .or_else(|| slide_links_cli::describe(verb))
            .or_else(|| slide_comments_cli::describe(verb))
    {
        return Ok(value);
    }
    if matches!(workspace, Workspace::Draw | Workspace::Canvas)
        && let Some(description) = artwork_find_cli::describe(workspace.name(), verb)
            .or_else(|| gradient_presets_cli::describe(workspace.name(), verb))
    {
        return Ok(description);
    }
    if workspace == Workspace::Canvas
        && let Some(description) =
            fonts_cli::labels::describe(verb).or_else(|| fonts_cli::activation::describe(verb))
    {
        return Ok(description);
    }
    if workspace == Workspace::Draw
        && let Some(description) = object_blend_cli::describe(verb)
            .or_else(|| compound_cli::describe(verb))
            .or_else(|| envelope_cli::describe(verb))
            .or_else(|| appearance_cli::describe(verb))
            .or_else(|| vector_pdf_cli::describe(verb))
            .or_else(|| draw_animation_import_cli::describe(verb))
            .or_else(|| draw_scenes_cli::describe(verb))
            .or_else(|| draw_camera_cli::describe(verb))
            .or_else(|| draw_shift_keys_cli::describe(verb))
    {
        return Ok(description);
    }

    if workspace == Workspace::Sculpt
        && let Some(description) = sculpt_cli::motion_review::describe(verb)
    {
        return Ok(description);
    }
    if workspace == Workspace::Sculpt
        && let Some(description) = sculpt_cli::describe_detail(verb)
            .or_else(|| sculpt_cli::components::describe(verb))
            .or_else(|| sculpt_cli::density::describe(verb))
            .or_else(|| sculpt_cli::decal::describe(verb))
            .or_else(|| sculpt_cli::texture_picks::describe(verb))
            .or_else(|| sculpt_cli::texture_ray::describe(verb))
            .or_else(|| sculpt_cli::texture_stack::describe(verb))
            .or_else(|| sculpt_cli::texture_mix::describe(verb))
            .or_else(|| sculpt_cli::rigging::describe(verb))
            .or_else(|| sculpt_cli::character::describe(verb))
            .or_else(|| sculpt_cli::modifiers::describe(verb))
            .or_else(|| sculpt_cli::geometry::describe(verb))
            .or_else(|| sculpt_cli::organic::describe(verb))
    {
        return Ok(description);
    }
    if workspace == Workspace::Canvas
        && let Some(description) = canvas::brand::describe(verb)
    {
        return Ok(description);
    }
    if workspace == Workspace::Canvas
        && let Some(description) = canvas::duplicate::describe(verb)
    {
        return Ok(description);
    }
    if workspace == Workspace::Canvas
        && let Some(description) = canvas::publication::describe(verb)
    {
        return Ok(description);
    }
    if workspace == Workspace::Photo
        && let Some(description) = photo::thumbnail::describe(verb)
    {
        return Ok(description);
    }
    if !workspace.verbs().contains(&verb) {
        return Err(workspace.unknown_verb(verb));
    }
    if workspace == Workspace::Audio
        && let Some(description) = audio::instruments::describe(verb)
    {
        return Ok(description);
    }
    if matches!(workspace, Workspace::Audio | Workspace::Video)
        && let Some(description) = aaf_cli::describe(workspace.name(), verb)
    {
        return Ok(description);
    }
    if workspace == Workspace::Video && verb == "read-timeline" {
        return Ok(video::movie_import::timeline_read_help());
    }
    if workspace == Workspace::Video && verb == "codec-status" {
        return Ok(
            json!({"verb":"codec-status","syntax":"liris video codec-status","examples":["liris video codec-status"],"arguments":[],"options":[],"behavior":"Reports whether local ffmpeg and ffprobe executables can be located without running them."}),
        );
    }
    if workspace == Workspace::Video
        && let Some(description) = video::recordings::describe(verb)
            .or_else(|| video::footage::describe(verb))
            .or_else(|| video::recording_slate::describe(verb))
            .or_else(|| (verb == "preview-recording").then(video::recording_preview::describe))
            .or_else(|| video::proxy::describe(verb))
            .or_else(|| video::transcripts::describe(verb))
            .or_else(|| video::episode::describe(verb))
            .or_else(|| video::clip_labels::describe(verb))
            .or_else(|| video::label_presets::describe(verb))
            .or_else(|| video::gaps::describe(verb))
            .or_else(|| video::guides::describe(verb))
            .or_else(|| video::range_edit::describe(verb))
            .or_else(|| video::frame_hold::describe(verb))
            .or_else(|| video::replace_picture::describe(verb))
            .or_else(|| video::episode_audio::describe(verb))
            .or_else(|| video::speech::describe(verb))
            .or_else(|| video::episode_render::describe(verb))
            .or_else(|| video::episode_publication::describe(verb))
            .or_else(|| video::episode_delivery::describe(verb))
            .or_else(|| video::episode_package::describe(verb))
            .or_else(|| video::episode_plan::describe(verb))
            .or_else(|| video::episode_graphics::describe(verb))
            .or_else(|| video::product_insert::describe(verb))
    {
        return Ok(description);
    }
    if workspace == Workspace::Video
        && let Some(description) = video::adjustment::describe(verb)
            .or_else(|| video::multicam::describe(verb))
            .or_else(|| video::window_link::describe(verb))
            .or_else(|| video::reverse_keys::describe(verb))
            .or_else(|| video::paste_keys::describe(verb))
            .or_else(|| video::paste_attributes::describe(verb))
            .or_else(|| video::clip_grade::describe(verb))
            .or_else(|| video::scopes::describe(verb))
            .or_else(|| video::monitor::describe(verb))
            .or_else(|| video::snapshots::describe(verb))
            .or_else(|| video::caption_gestures::describe(verb))
            .or_else(|| video::source_frames::describe(verb))
            .or_else(|| video::through_edits::describe(verb))
            .or_else(|| video::motion_scene::describe(verb))
            .or_else(|| video::title_holds::describe(verb))
            .or_else(|| video::controller::describe(verb))
            .or_else(|| video::mask_stack::describe(verb))
            .or_else(|| video::expression::describe(verb))
            .or_else(|| video::animation_exchange::describe(verb))
    {
        return Ok(description);
    }
    if workspace == Workspace::Sculpt
        && let Some(description) = sketch_cli::describe(verb)
            .or_else(|| sketch_arc_cli::describe(verb))
            .or_else(|| sketch_dxf_cli::describe(verb))
            .or_else(|| stencil_cli::describe(verb))
            .or_else(|| material_comments_cli::describe(verb))
            .or_else(|| material_cli::describe(verb))
            .or_else(|| material_sbs_cli::describe(verb))
            .or_else(|| material_transfer_cli::describe(verb))
    {
        return Ok(description);
    }
    if workspace == Workspace::Photo
        && let Some(description) = photo::dimensions::describe(verb)
            .or_else(|| photo::depth::describe(verb))
            .or_else(|| photo::stack_modes::describe(verb))
            .or_else(|| photo::layer_comps::describe(verb))
            .or_else(|| photo::develop_variants::describe(verb))
            .or_else(|| photo::import_choices::describe(verb))
            .or_else(|| photo::actions::describe(verb))
    {
        return Ok(description);
    }
    let namespace = workspace.name();
    let paragraph = || argument("id", "paragraph-id", true);
    let style =
        || json!({"name":"--style","type":"enum","values":docs_cli::STYLES,"required":false});
    let layer = || argument("id", "layer-id", true);
    let board = || argument("id", "board-id", true);
    let group = || argument("group_id", "group-id", true);
    let clip = || argument("id", "clip-id", true);
    let sample = |name, required| option(name, "sample-frame", required);
    let frame = |required| option("frame", "zero-based-frame", required);
    let x = || option("x", "number", true);
    let y = || option("y", "number", true);
    let appearance = || {
        vec![
            option("fill", "paint", false),
            option("gradient", "gradient-json-object", false),
            json!({"name":"--fill-rule","type":"enum","values":["nonzero","evenodd"],"required":false}),
            option("stroke", "paint", false),
            option("stroke-width", "positive-number", false),
            option("stroke-style", "stroke-style-json-object", false),
            option("opacity", "unit-interval", false),
            option("visible", "boolean", false),
            option("locked", "boolean", false),
        ]
    };
    let dimension = |name: &str, required| json!({"name":format!("--{name}"),"type":"number","required":required,"minimum":1,"maximum":u32::MAX});
    let board_options = |required| {
        vec![
            option("name", "string", required),
            option("x", "number", required),
            option("y", "number", required),
            dimension("width", required),
            dimension("height", required),
        ]
    };
    let path_data = || json!({"name":"--d", "type":"svg-path-data", "required":false, "allowed_for":{"kind":"path"}});
    let path_points = || json!({"name":"--points", "type":"path-points", "required":false, "allowed_for":{"kind":"path"}});
    let (arguments, mut options, syntax, example) = match verb {
        verb if video::compositions::positions(verb).is_some() => video::compositions::describe(verb),
        verb if video::symbols::positions(verb).is_some() => video::symbols::describe(verb),
        verb if workspace == Workspace::Video && video::captions::positions(verb).is_some() => video::captions::describe(verb),
        "import" | "place" if workspace == Workspace::Sculpt => (
            vec![argument("source", "obj-glb-file-or-stdin", true)],
            vec![],
            "SOURCE.obj|SOURCE.glb|-",
            "scene.json fold.obj".into(),
        ),
        "create-texture" | "paint-texture" => {
            let mut options = vec![option("material","exact-material-name",true),option("tile","udim-integer",true)];
            if verb == "create-texture" {
                options.extend([
                    json!({"name":"--width","type":"integer","minimum":1,"maximum":liris::SCULPT_TEXTURE_MAX_DIMENSION,"required":true}),
                    json!({"name":"--height","type":"integer","minimum":1,"maximum":liris::SCULPT_TEXTURE_MAX_DIMENSION,"required":true}),
                    json!({"name":"--background","type":"transparent-or-hex-rgb","default":"transparent","required":false}),
                ]);
                (vec![], options, "--material NAME --tile UDIM --width W --height H [--background #RRGGBB|transparent]",
                    "scene.json --material Stone --tile 1001 --width 64 --height 64".into())
            } else {
                options.extend(photo::stamp_options(verb));
                options.push(option("layer","texture-layer-id",false));
                (vec![], options, "--material NAME --tile UDIM --points JSON [--layer ID] [--size D] [--hardness N] [--opacity N] [--flow N] [--spacing N] [--color #RRGGBB] [--mode normal|erase] [--pressure none|size|opacity|both]",
                    "scene.json --material Stone --tile 1001 --points '[[12.5,20.5]]' --size 8".into())
            }
        }
        "add-texture-layer" | "set-texture-layer" | "duplicate-texture-layer" | "remove-texture-layer" | "flatten-texture" => {
            let mut options = vec![option("material","exact-material-name",true),option("tile","udim-integer",true)];
            if verb != "flatten-texture" { options.push(option("layer","texture-layer-id",true)); }
            let syntax = match verb {
                "add-texture-layer" => {
                    options.extend([option("name","string",false),option("background","transparent-or-hex-rgb",false)]);
                    "--material NAME --tile UDIM --layer ID [--name NAME] [--background COLOR]"
                }
                "set-texture-layer" => {
                    options.extend([option("name","string",false),option("visible","true|false",false),option("opacity","number-0-through-1",false),option("blend","normal|multiply|screen|add",false),option("index","zero-based-final-index",false)]);
                    "--material NAME --tile UDIM --layer ID [--name NAME] [--visible BOOL] [--opacity N] [--blend MODE] [--index N]"
                }
                "duplicate-texture-layer" => {
                    options.extend([option("new-layer","new-texture-layer-id",true),option("name","string",false)]);
                    "--material NAME --tile UDIM --layer ID --new-layer NEW_ID [--name NAME]"
                }
                "remove-texture-layer" => "--material NAME --tile UDIM --layer ID",
                _ => "--material NAME --tile UDIM",
            };
            let example = match verb {
                "set-texture-layer" => " --layer ink --opacity 0.5",
                "duplicate-texture-layer" => " --layer ink --new-layer copy",
                "flatten-texture" => "",
                _ => " --layer ink",
            };
            (vec![], options, syntax, format!("scene.json --material Stone --tile 1001{example}"))
        }
        "fill-texture-channel" | "paint-texture-channel" | "remove-texture-channel" | "export-texture-channel" => {
            let export=verb=="export-texture-channel";
            let mut options=vec![option("material","exact-material-name",true),option("tile","udim-integer",true),option("layer","texture-layer-id",!export),option("channel","roughness|metallic",true)];
            let (syntax, example)=match verb {
                "fill-texture-channel" => {
                    options.push(option("value","number-0-through-1",true));
                    ("--material NAME --tile UDIM --layer ID --channel NAME --value N"," --layer base --value 0.3")
                }
                "paint-texture-channel" => {
                    options.extend(photo::stamp_options(verb));
                    options.push(json!({"name":"--value","type":"number-0-through-1","required":false,"required_unless":"--mode erase"}));
                    ("--material NAME --tile UDIM --layer ID --channel NAME --points JSON [--value N] [--mode normal|erase] [BRUSH_OPTIONS]"," --layer base --points '[[4.5,4.5]]' --value 0.5")
                }
                "export-texture-channel" => ("OUTPUT.png|- --material NAME --tile UDIM --channel NAME [--layer ID]",""),
                _ => ("--material NAME --tile UDIM --layer ID --channel NAME"," --layer base"),
            };
            let (args, output) = if export {(vec![argument("output","png-file-or-stdout",true)]," roughness.png")} else {(vec![],"")};
            (args, options, syntax,format!("scene.json{output} --material Stone --tile 1001 --channel roughness{example}"))
        }
        "add-texture-mask" | "set-texture-mask" | "copy-texture-mask" | "import-texture-mask" | "paint-texture-mask" | "invert-texture-mask" | "invert-texture-mask-values"
        | "clear-texture-mask" | "remove-texture-mask" | "export-texture-mask" => {
            let mut options = vec![option("material","exact-material-name",true),option("tile","udim-integer",true),option("layer","texture-layer-id",true)];
            let mut args = vec![];
            let syntax = match verb {
                "add-texture-mask" | "set-texture-mask" => {
                    options.push(option("background","black|white",verb == "add-texture-mask"));
                    if verb == "set-texture-mask" { options.push(option("enabled","true|false",false)); }
                    if verb == "add-texture-mask" { "--material NAME --tile UDIM --layer ID --background black|white" }
                    else { "--material NAME --tile UDIM --layer ID [--background black|white] [--enabled BOOL]" }
                }
                "copy-texture-mask" => {
                    options.push(option("source-layer","texture-layer-id",true));
                    options.push(option("replace","true|false",false));
                    "--material NAME --tile UDIM --source-layer ID --layer ID [--replace BOOL] --if-revision N"
                }
                "import-texture-mask" => {
                    args.push(argument("source","png-file-or-stdin",true));
                    options.push(option("replace","true|false",false));
                    "PNG|- --material NAME --tile UDIM --layer ID [--replace BOOL] --if-revision N"
                }
                "paint-texture-mask" => {
                    options.extend(photo::stamp_options(verb));
                    options.push(option("value","number-0-through-1",false));
                    "--material NAME --tile UDIM --layer ID --points JSON [--value N] [--mode normal|erase] [--size N] [--opacity N] [--flow N] [--spacing N] [--hardness N] [--pressure MODE]"
                }
                "invert-texture-mask-values" => "--material NAME --tile UDIM --layer ID --if-revision N",
                "export-texture-mask" => {
                    args.push(argument("output","png-file-or-stdout",true));
                    "OUTPUT.png|- --material NAME --tile UDIM --layer ID"
                }
                _ => "--material NAME --tile UDIM --layer ID",
            };
            let (prefix, suffix) = match verb {
                "add-texture-mask" | "set-texture-mask" => (""," --background white"),
                "copy-texture-mask" => (""," --source-layer ink --if-revision 4"),
                "import-texture-mask" => (" mask.png"," --if-revision 4"),
                "paint-texture-mask" => (""," --points '[[4.5,4.5]]' --value 0.5"),
                "export-texture-mask" => (" mask.png",""),
                "invert-texture-mask-values" => (""," --if-revision 4"),
                _ => ("",""),
            };
            (args,options,syntax,format!("scene.json{prefix} --material Stone --tile 1001 --layer base{suffix}"))
        }
        "set-texture" | "remove-texture" | "export-texture" => {
            let (arguments, syntax, example) = match verb {
                "set-texture" => (
                    vec![argument("source", "png-file-or-stdin", true)],
                    "PNG|- --material NAME --tile UDIM",
                    "scene.json color.png --material Stone --tile 1001",
                ),
                "export-texture" => (
                    vec![argument("output", "png-file-or-stdout", true)],
                    "PNG|- --material NAME --tile UDIM",
                    "scene.json color-copy.png --material Stone --tile 1001",
                ),
                _ => (
                    vec![],
                    sculpt_cli::TEXTURE_SLOT,
                    "scene.json --material Stone --tile 1001",
                ),
            };
            (
                arguments,
                vec![
                    option("material", "exact-material-name", true),
                    option("tile", "udim-integer", true),
                ],
                syntax,
                example.into(),
            )
        }
        "read-physics" if workspace == Workspace::Sculpt => (vec![], vec![], "", "scene.json".into()),
        "clear-physics" if workspace == Workspace::Sculpt => (
            vec![], vec![], "--if-revision N", "scene.json --if-revision 5".into(),
        ),
        "set-physics" if workspace == Workspace::Sculpt => (
            vec![argument("settings","physics-settings-json-or-stdin",true)],vec![],
            "SETTINGS_JSON_OR_DASH --if-revision N","scene.json - --if-revision 3".into(),
        ),
        "bake-physics" if workspace == Workspace::Sculpt => (
            vec![],vec![option("cancel-file","local-cancellation-file",false)],
            "[--cancel-file PATH] --if-revision N","scene.json --if-revision 4".into(),
        ),
        "sample-physics" if workspace == Workspace::Sculpt => (
            vec![argument("frame","zero-based-frame",true)],vec![],"FRAME","scene.json 12".into(),
        ),
        "read-animation" if workspace == Workspace::Sculpt => (vec![], vec![], "", "scene.json".into()),
        "edit-animation" if workspace == Workspace::Sculpt => (
            vec![argument("edit","animation-edit-json-or-stdin",true)], vec![],
            "EDIT_JSON_OR_DASH --if-revision N", "scene.json - --if-revision 3".into(),
        ),
        "sample-animation" if workspace == Workspace::Sculpt => (
            vec![argument("frame","zero-based-frame",true)],vec![],"FRAME","scene.json 12".into(),
        ),
        "path-render" if workspace == Workspace::Sculpt => (
            vec![argument("output","png-or-stdout",true),argument("settings","path-settings-json-or-stdin",true)],
            vec![option("checkpoint-dir","offline-tile-checkpoint-directory",false),option("cancel-file","cancellation-file",false)],
            "OUTPUT.png|- SETTINGS_JSON_OR_DASH [--checkpoint-dir DIR] [--cancel-file FILE] --if-revision N", "scene.json final.png - --if-revision 3".into(),
        ),
        "path-sequence" if workspace == Workspace::Sculpt => (
            vec![argument("directory","output-directory",true),argument("start","zero-based-frame",true),argument("end","exclusive-end-frame",true),argument("settings","path-settings-json-or-stdin",true)], vec![option("cancel-file","cancellation-file",false)],
            "DIRECTORY START END SETTINGS_JSON_OR_DASH [--cancel-file FILE] --if-revision N", "scene.json frames 0 12 - --if-revision 3".into(),
        ),
        "inspect-path" if workspace == Workspace::Sculpt => (
            vec![argument("directory","output-directory",true)], vec![option("tiles","flag",false)],
            "DIRECTORY [--tiles] --if-revision N", "scene.json frames --if-revision 3".into(),
        ),
        "read-lighting" if workspace == Workspace::Sculpt => (vec![], vec![], "", "scene.json".into()),
        "edit-lighting" if workspace == Workspace::Sculpt => (
            vec![argument("edit","lighting-edit-json-or-stdin",true)], vec![],
            "EDIT_JSON_OR_DASH --if-revision N", "scene.json - --if-revision 1".into(),
        ),
        "set-environment" if workspace == Workspace::Sculpt => (
            vec![argument("setup","sculpt-lighting-setup-id",true), argument("png","equirectangular-png-or-stdin",true)], vec![],
            "SETUP PNG|- --if-revision N", "scene.json studio room.png --if-revision 2".into(),
        ),
        "new" | "read-scene" if workspace == Workspace::Sculpt => {
            (vec![], vec![], "", "scene.json".into())
        }
        "edit-scene" if workspace == Workspace::Sculpt => (
            vec![argument("edit", "scene-edit-json-or-stdin", true)],
            vec![],
            "EDIT_JSON_OR_DASH --if-revision REVISION",
            "scene.json - --if-revision 0".into(),
        ),
        "object-mesh" if workspace == Workspace::Sculpt => (
            vec![argument("id", "sculpt-object-id", true)], vec![], "ID", "scene.json object".into()
        ),
        "inspect" | "mesh" | "remove-mesh" | "read-cameras" if workspace == Workspace::Sculpt => {
            (vec![], vec![], "", "scene.json".into())
        }
        "fit-camera" if workspace == Workspace::Sculpt => (
            vec![],
            sculpt_cli::fit_option_help(),
            sculpt_cli::FIT_SYNTAX,
            "scene.json --if-revision 2 --width 1080 --height 1920 --margin 54 --camera 'Wing profile'".into(),
        ),
        "set-camera" if workspace == Workspace::Sculpt => {
            let mut options = sculpt_cli::camera_pose_options();
            options.push(option("frame", "zero-based-timeline-frame", false));
            (
                vec![argument("name", "exact-camera-name", true)],
                options,
                sculpt_cli::SET_CAMERA_SYNTAX,
                "scene.json Close --from 0,1.6,2 --look-at 0,1.4,0 --fov 30".into(),
            )
        }
        "add-camera" if workspace == Workspace::Sculpt => (
            vec![argument("name", "exact-camera-name", true)],
            sculpt_cli::camera_pose_options(),
            sculpt_cli::CAMERA_POSE_SYNTAX,
            "scene.json 'Wing profile' --projection ortho --yaw -90 --pitch 0".into(),
        ),
        "rename-camera" if workspace == Workspace::Sculpt => (
            vec![argument("name", "exact-camera-name", true), argument("to", "camera-name", true)],
            vec![], "NAME NEW_NAME", "scene.json 'Wing profile' 'Left wing'".into(),
        ),
        "remove-camera" if workspace == Workspace::Sculpt => (
            vec![argument("name", "exact-camera-name", true)],
            vec![], "NAME", "scene.json 'Wing profile'".into(),
        ),
        "set-mesh" => (
            vec![],
            sculpt_cli::TRANSFORM_OPTIONS
                .iter()
                .map(|(name, _)| {
                    option(
                        name,
                        if *name == "scale" {
                            "positive-number"
                        } else {
                            "number"
                        },
                        false,
                    )
                })
                .collect(),
            "[--x X] [--y Y] [--z Z] [--scale S] [--rotate-x RX] [--rotate-y RY] [--rotate-z RZ]",
            "scene.json --x 3 --scale 2 --rotate-z 90".into(),
        ),
        "import-animated-scene-glb" if workspace == Workspace::Sculpt => (
            vec![argument("source","glb-file-or-stdin",true)],
            vec![option("fps","decimal-or-positive-fraction",false)],
            "SOURCE.glb|- [--fps RATE]",
            "opening.json exported-motion.glb".into(),
        ),
        "export-animated-scene-glb" if workspace == Workspace::Sculpt => (
            vec![argument("output","glb-file-or-stdout",true)],
            vec![option("start","nonnegative-integer",true),option("end","nonnegative-integer",true)],
            "OUTPUT.glb|- --start N --end N --if-revision N",
            "scene.json moving.glb --start 0 --end 24 --if-revision 3".into(),
        ),
        "export-scene-glb" if workspace == Workspace::Sculpt => (
            vec![argument("output","glb-file-or-stdout",true)],
            vec![option("frame","integer",false)],
            "OUTPUT.glb|- [--frame N] [--if-revision N]",
            "scene.json scene.glb --frame 12 --if-revision 3".into(),
        ),
        "export" if workspace == Workspace::Sculpt => (
            vec![argument("output", "obj-glb-usd-usda-usdz-file-or-stdout", true)],
            vec![option("format","obj|glb|usd|usda|usdz",false)],
            sculpt_cli::EXPORT_SYNTAX,
            "scene.json evaluated.obj".into(),
        ),
        "new" if workspace == Workspace::Docs => (vec![], vec![], "", "story.json".into()),
        "import" if workspace == Workspace::Docs => (
            vec![argument("source", "document-or-workbook-file-or-stdin", true)],
            vec![
                json!({"name":"--format","type":"enum","values":docs_cli::IMPORT_FORMATS,"required":false}),
                json!({"name":"--without-charts","type":"flag","required":false,"default":false}),
                json!({"name":"--without-tables","type":"flag","required":false,"default":false}),
                json!({"name":"--preserve-vba","type":"flag","required":false,"default":false}),
            ],
            "SOURCE|- [--format txt|docx|odt|rtf|doc|csv|tsv|xlsx|xlsm|ods|pptx|potx|ppsx] [--without-charts] [--without-tables] [--preserve-vba]",
            "story.json draft.txt".into(),
        ),
        "inspect" if workspace == Workspace::Docs => (
            vec![argument("id", "paragraph-id", false)],
            vec![],
            "[ID]",
            "story.json p-1".into(),
        ),
        "add-sheet" | "rename-sheet" => (
            vec![argument("id", "sheet-id", true)],
            vec![option("name", "sheet-name", verb == "rename-sheet")],
            if verb == "rename-sheet" { "ID --name NAME" } else { "ID [--name NAME]" },
            "story.json budget --name 'Trip budget'".into(),
        ),
        "import-sheet" => (
            vec![argument("id","new-sheet-id",true), argument("source","csv-tsv-file-or-stdin",true)],
            vec![
                json!({"name":"--format","type":"enum","values":["csv","tsv"],"required":false,"required_for_stdin":true}),
                option("name","sheet-name",false),
                json!({"name":"--as-text","type":"flag","required":false,"default":false}),
            ],
            "ID FILE|- [--format csv|tsv] [--name NAME] [--as-text]",
            "story.json contacts contacts.csv --name Contacts --as-text".into(),
        ),
        "remove-sheet" => (
            vec![argument("id", "sheet-id", true)],
            vec![],
            "ID",
            "story.json budget".into(),
        ),
        "set-cell" => (
            vec![argument("sheet", "sheet-id", true), argument("cell", "cell-address", true)],
            vec![option("input", "cell-input-string", true)],
            "SHEET CELL --input TEXT",
            "story.json budget D2 --input '=B2*C2'".into(),
        ),
        "set-range" => (
            vec![argument("sheet", "sheet-id", true), argument("start", "cell-address", true)],
            vec![option("values", "cell-rows-json-or-stdin", true)],
            "SHEET START --values JSON|-",
            "story.json budget A1 --values '[[\"Item\",\"Qty\"],[\"Pass\",3]]'".into(),
        ),
        "preview-split-column" | "split-column" => (
            vec![argument("sheet", "sheet-id", true), argument("range", "single-column-range", true)],
            vec![option("separator", "single-unicode-character", true), option("destination", "cell-address", false)],
            "SHEET RANGE --separator CHAR [--destination CELL] --if-revision N",
            "story.json contacts A2:A5 --separator ',' --destination C2 --if-revision 4".into(),
        ),
        "format-range" => (
            vec![argument("sheet", "sheet-id", true), argument("range", "cell-range", true)],
            docs_cli::SHEET_FORMAT_FLAGS.iter().map(|(name, typ)| option(name, typ, false)).collect(),
            "SHEET RANGE [--bold BOOL] [--italic BOOL] [--underline BOOL] [--strike BOOL] [--color COLOR] [--fill COLOR] [--align ALIGN] [--number-format FORMAT] [--format-code CODE] [--decimals N] [--clear true]",
            "story.json budget B2:B4 --number-format currency --bold true".into(),
        ),
        "read-list-validation" | "read-highlight-rules" => (
            vec![argument("sheet", "sheet-id", true), argument("range", "cell-range", false)],
            vec![],
            "SHEET [RANGE]",
            "story.json orders C2:C12".into(),
        ),
        "read-list-validation-options" => (
            vec![argument("sheet", "sheet-id", true), argument("cell", "cell-address", true)],
            vec![],
            "SHEET CELL",
            "story.json orders C2".into(),
        ),
        "check-list-validation" => (
            vec![argument("sheet", "sheet-id", true), argument("cell", "cell-address", true)],
            vec![option("input", "cell-input-string", true)],
            "SHEET CELL --input TEXT",
            "story.json orders C2 --input Ready".into(),
        ),
        "set-list-validation" => (
            vec![argument("sheet", "sheet-id", true), argument("range", "cell-range", true)],
            vec![option("values", "literal-strings-json", false), option("source", "worksheet-id-and-cell-range", false), option("policy", "stop|warn", false), option("allow-blank", "true|false", false)],
            "SHEET RANGE (--values JSON | --source [SHEET!]RANGE) [--policy stop|warn] [--allow-blank BOOL]",
            r#"story.json orders C2:C12 --values '["Ready","Hold"]' --if-revision 2"#.into(),
        ),
        "add-highlight-rule" => (
            vec![argument("sheet", "sheet-id", true), argument("range", "cell-range", true)],
            vec![option("comparison", "comparison", false), option("threshold", "finite-number", false),
                option("formula", "same-sheet-scalar-formula", false), option("replace-priority", "one-based-priority", false),
                option("upper", "finite-number", false), option("fill", "rgb-color", false),
                option("color", "rgb-color", false), option("stop-if-true", "boolean", false)],
            "SHEET RANGE (--comparison OP --threshold N [--upper N] | --formula '=EXPRESSION') [--fill COLOR] [--color COLOR] [--stop-if-true BOOL] [--replace-priority N]",
            r#"story.json budget B2:B8 --formula '=$A2="due"' --fill '#FF0000' --if-revision 2"#.into(),
        ),
        "clear-range" | "read-range" | "clear-list-validation" | "clear-highlight-rules" => (
            vec![argument("sheet", "sheet-id", true), argument("range", "cell-range", true)],
            vec![],
            "SHEET RANGE",
            "story.json budget A1:D4".into(),
        ),
        "add-pivot" | "set-pivot" => (
            vec![argument("sheet", "sheet-id", true), argument("id", "pivot-id", true)],
            docs_cli::pivot::FLAGS.iter().map(|(name, kind)| {
                if *name == "function" {
                    json!({"name":"--function","type":"enum","values":docs_cli::pivot::FUNCTIONS,
                           "required":false})
                } else if matches!(*name, "row-sort" | "column-sort" | "grand-totals") {
                    let values = if *name == "grand-totals" { docs_cli::pivot::TOTALS } else { docs_cli::pivot::SORTS };
                    json!({"name":format!("--{name}"),"type":"enum","values":values,"required":false})
                } else {
                    option(name, kind, verb == "add-pivot" && matches!(*name, "at" | "rows" | "values"))
                }
            }).collect(),
            if verb == "add-pivot" {
                "SHEET ID (--range RANGE | --table TABLE_ID) --at CELL --rows FIELD --values FIELD [--columns FIELD] [--function FUNCTION] [--row-sort ORDER] [--column-sort ORDER] [--row-items JSON|all] [--column-items JSON|all] [--grand-totals MODE]"
            } else {
                "SHEET ID [--range RANGE | --table TABLE_ID] [--at CELL] [--rows FIELD] [--values FIELD] [--columns FIELD] [--function FUNCTION] [--row-sort ORDER] [--column-sort ORDER] [--row-items JSON|all] [--column-items JSON|all] [--grand-totals MODE]"
            },
            if verb == "add-pivot" { "story.json sales report --range A1:D8 --at F2 --rows Region --values Sales --columns Product" } else { "story.json sales report --function average --row-sort total-desc --grand-totals rows" }.into(),
        ),
        "refresh-pivot" | "remove-pivot" | "read-pivot" => (
            vec![argument("sheet", "sheet-id", true), argument("id", "pivot-id", true)],
            vec![],
            "SHEET ID",
            "story.json sales report".into(),
        ),
        "read-pivot-details" | "show-pivot-details" => (
            vec![argument("sheet", "sheet-id", true), argument("id", "pivot-id", true), argument("cell", "cell-address", true)],
            if verb == "show-pivot-details" { vec![option("into", "new-sheet-id", true), option("name", "new-sheet-name", false)] } else { vec![] },
            if verb == "show-pivot-details" { "SHEET ID CELL --into NEW_SHEET [--name TITLE] --if-revision N" } else { "SHEET ID CELL" },
            if verb == "show-pivot-details" { "story.json sales report G4 --into records --name 'Sales records' --if-revision 3" } else { "story.json sales report G4 --if-revision 3" }.into(),
        ),
        "add-table" | "set-table" => (
            vec![argument("sheet", "sheet-id", true), argument("id", "table-id", true)],
            docs_cli::table::FLAGS.iter().map(|(name, kind)| {
                if *name == "style" {
                    json!({"name":"--style","type":"enum","values":liris::GRID_TABLE_STYLES,
                           "required":false})
                } else {
                    option(name, kind, verb == "add-table" && *name == "range")
                }
            }).collect(),
            if verb == "add-table" {
                "SHEET ID --range RANGE [--name NAME] [--style STYLE] [--banded-rows BOOL] [--banded-columns BOOL] [--first-column BOOL] [--last-column BOOL]"
            } else {
                "SHEET ID [--range RANGE] [--name NAME] [--style STYLE] [--banded-rows BOOL] [--banded-columns BOOL] [--first-column BOOL] [--last-column BOOL]"
            },
            if verb == "add-table" { "story.json budget expenses --range A1:C5 --name Expenses" } else { "story.json budget expenses --style TableStyleMedium4 --first-column true" }.into(),
        ),
        "remove-table" | "read-table" => (
            vec![argument("sheet", "sheet-id", true), argument("id", "table-id", true)],
            vec![],
            "SHEET ID",
            "story.json budget expenses".into(),
        ),
        "add-chart" | "set-chart" => (
            vec![argument("sheet", "sheet-id", true), argument("id", "chart-id", true)],
            docs_cli::chart::FLAGS.iter().map(|(name, kind)| option(name, kind, verb == "add-chart" && *name == "range")).collect(),
            if verb == "add-chart" {
                "SHEET ID --range RANGE [--kind KIND] [--by BY] [--title TEXT] [--legend LEGEND] [--header-row BOOL] [--header-column BOOL]"
            } else {
                "SHEET ID [--range RANGE] [--kind KIND] [--by BY] [--title TEXT] [--legend LEGEND] [--header-row BOOL] [--header-column BOOL]"
            },
            if verb == "add-chart" { "story.json budget trend --range A1:C5 --kind column" } else { "story.json budget trend --kind line" }.into(),
        ),
        "remove-chart" | "read-chart" => (
            vec![argument("sheet", "sheet-id", true), argument("id", "chart-id", true)],
            vec![],
            "SHEET ID",
            "story.json budget trend".into(),
        ),
        "export-chart" => (
            vec![argument("sheet", "sheet-id", true), argument("id", "chart-id", true), argument("output", "svg-file-or-stdout", true)],
            vec![],
            "SHEET ID OUTPUT.svg|-",
            "story.json budget trend trend.svg".into(),
        ),
        "preview-merge" => (
            vec![],
            vec![option("sheet", "sheet-id", true),
                 json!({"name":"--record","type":"one-based-record","required":false,"default":1})],
            "--sheet ID [--record N]",
            "template.json --sheet contacts --record 2".into(),
        ),
        "merge" => (
            vec![argument("output", "docx-txt-md-file-or-stdout", true)],
            vec![
                option("sheet", "sheet-id", true),
                json!({"name":"--format","type":"enum","values":docs_cli::MERGE_FORMATS,"required":false,"required_for_stdout":true}),
                option("from", "one-based-record", false),
                option("to", "one-based-record", false),
            ],
            "OUTPUT|- --sheet ID [--format docx|txt|md] [--from N] [--to N]",
            "template.json letters.docx --sheet contacts --from 2 --to 5".into(),
        ),
        "add-paragraph" => (
            vec![argument("id", "new-paragraph-id", true)],
            vec![
                option("text", "paragraph-text", true),
                style(),
                option("after", "paragraph-id", false),
                option("runs", "inline-runs-json-array", false),
            ],
            "ID --text TEXT [--style STYLE] [--after OTHER_ID] [--runs JSON]",
            "story.json title --text 'Morning light' --style heading-1".into(),
        ),
        "set-paragraph" => (
            vec![paragraph()],
            vec![
                option("text", "paragraph-text", false),
                style(),
                option("runs", "inline-runs-json-array", false),
            ],
            "ID [--text TEXT] [--style STYLE] [--runs JSON]",
            "story.json title --text 'Morning at the lake'".into(),
        ),
        "format-text" => (
            vec![paragraph()],
            vec![
                option("start", "unicode-scalar-offset", true),
                option("end", "unicode-scalar-offset", true),
                option("bold", "boolean", false),
                option("italic", "boolean", false),
                option("underline", "boolean", false),
                option("strike", "boolean", false),
                json!({"name":"--clear","type":"boolean","required":false,"values":[true]}),
            ],
            "ID --start N --end N [--bold BOOL] [--italic BOOL] [--underline BOOL] [--strike BOOL] or ID --start N --end N --clear true",
            "story.json title --start 0 --end 5 --bold true".into(),
        ),
        "read-review" => (
            vec![], vec![], "[--if-revision N]", "story.json".into(),
        ),
        "propose-paragraph" => (
            vec![argument("id", "proposal-id", true), argument("paragraph", "paragraph-id", true)],
            vec![option("author", "review-author", true), option("text", "paragraph-text", false), style(), option("runs", "inline-runs-json-array", false)],
            "ID PARAGRAPH --author NAME [--text TEXT] [--style STYLE] [--runs JSON]",
            "story.json change-1 p-1 --author Mira --text 'Revised sentence.'".into(),
        ),
        "accept-change" | "reject-change" => (
            vec![argument("id", "proposal-id", false)], vec![option("all", "flag", false)],
            "ID|--all", "story.json change-1".into(),
        ),
        "add-comment" => (
            vec![argument("id", "comment-id", true), argument("paragraph", "paragraph-id", true)],
            vec![option("author", "review-author", true), option("text", "comment-text", true),
                option("start", "unicode-scalar-offset", true), option("end", "unicode-scalar-offset", true)],
            "ID PARAGRAPH --author NAME --start N --end N --text TEXT",
            "story.json comment-1 p-1 --author Mira --start 0 --end 7 --text 'Check the name.'".into(),
        ),
        "reply-comment" => (
            vec![argument("id", "reply-id", true), argument("comment", "comment-id", true)],
            vec![option("author", "review-author", true), option("text", "comment-text", true)],
            "ID COMMENT --author NAME --text TEXT", "story.json reply-1 comment-1 --author Lee --text 'Checked.'".into(),
        ),
        "resolve-comment" | "reopen-comment" => (
            vec![argument("id", "comment-id", true)], vec![], "ID", "story.json comment-1".into(),
        ),
        "move-paragraph" => (
            vec![paragraph()],
            vec![option("index", "nonnegative-integer", true)],
            "ID --index N",
            "story.json title --index 0".into(),
        ),
        "preview-outline" | "import-outline" => (
            vec![argument("input","utf8-outline-file-or-stdin",true)],
            vec![json!({"name":"--format","type":"enum","values":docs_cli::OUTLINE_FORMATS,"default":"auto","required":false}),option("after","slide-id",false)],
            "INPUT|- [--format auto|markdown|text] [--after ID]","story.json outline.md --after intro".into(),
        ),
        "render-slide" => (
            vec![argument("id","slide-id",true),argument("output","png-jpeg-file-or-stdout",true)],
            vec![option("format","png|jpeg",false),option("scale","integer-1-through-4",false),json!({"name":"--transparent","type":"switch","required":false})],
            "ID OUTPUT.png|OUTPUT.jpg|- [--format png|jpeg] [--scale 1|2|3|4] [--transparent]",
            "story.json intro slide.png --scale 2".into(),
        ),
        "export-slides" if workspace == Workspace::Docs => (
            vec![argument("output","pptx-potx-ppsx-gif-pdf-zip-file-or-stdout",true)],
            vec![
                option("format","pptx|potx|ppsx|gif|pdf|zip",false),option("width","pixels-or-named-size",false),
                option("seconds-per-slide","number-0.1-through-600",false),option("sample-fps","integer-1-through-20",false),option("slides","one-based-ordinal-ranges",false),
                option("layout","slides|handouts|notes",false),option("paper","letter|legal|a4|a3",false),
                option("orientation","portrait|landscape",false),option("per-page","1|2|3|4|6|9",false),
                json!({"name":"--no-frame","type":"switch","required":false,"format":"pdf"}),
                json!({"name":"--no-text-layer","type":"switch","required":false,"format":"pdf"}),
                json!({"name":"--visible","type":"switch","required":false,"formats":["pptx","potx","ppsx"]}),
                json!({"name":"--once","type":"switch","required":false,"format":"gif"}),
                json!({"name":"--include-hidden","type":"switch","required":false,"formats":["gif","pdf","zip"]}),
                json!({"name":"--image-format","type":"enum","values":["png","jpeg"],"default":"png","required":false,"format":"zip"}),
                json!({"name":"--scale","type":"integer","minimum":1,"maximum":4,"default":1,"required":false,"format":"zip"}),
                json!({"name":"--transparent","type":"switch","required":false,"format":"zip"}),
            ],
            "OUTPUT.pptx|OUTPUT.potx|OUTPUT.ppsx|OUTPUT.gif|OUTPUT.pdf|OUTPUT.zip|- [--format pptx|potx|ppsx|gif|pdf|zip] [--visible] [--width WIDTH] [--seconds-per-slide S] [--sample-fps FPS] [--once] [--slides RANGE] [--include-hidden] [--layout LAYOUT] [--paper PAPER] [--orientation ORIENTATION] [--per-page N] [--no-frame] [--no-text-layer] [--image-format png|jpeg] [--scale N] [--transparent]",
            "story.json workshop.potx --if-revision 3".into(),
        ),
        "slides" => (
            vec![],vec![json!({"name":"--visible","type":"switch","required":false})],
            "[--visible]","story.json --visible".into(),
        ),
        "add-slide" | "set-slide" => {
            let mut flags = vec![json!({"name":"--layout","type":"enum","values":docs_cli::SLIDE_LAYOUTS,"required":false})];
            flags.extend(["title","body","secondary","notes"].into_iter().map(|name| option(name,"string",false)));
            flags.push(option("hidden","true|false",false));
            let syntax = if verb == "add-slide" {
                flags.push(option("after","slide-id",false));
                "ID [--layout LAYOUT] [--title TEXT] [--body TEXT] [--secondary TEXT] [--notes TEXT] [--hidden BOOL] [--after ID]"
            } else {
                "ID [--layout LAYOUT] [--title TEXT] [--body TEXT] [--secondary TEXT] [--notes TEXT] [--hidden BOOL]"
            };
            (vec![argument("id","slide-id",true)],flags,syntax,"story.json intro --title 'Morning light'".into())
        }
        "duplicate-slide" => (vec![argument("id","slide-id",true),argument("new_id","new-slide-id",true)],vec![],"ID NEW_ID","story.json intro copy".into()),
        "move-slide" => (vec![argument("id","slide-id",true),argument("index","zero-based-final-index",true)],vec![],"ID INDEX","story.json intro 0".into()),
        "remove-slide" => (vec![argument("id","slide-id",true)],vec![],"ID","story.json intro".into()),
        "set-slide-footer" => (
            vec![argument("text","single-line-text",true),argument("numbers","boolean",true),argument("skip_title","boolean",true)],
            vec![],"TEXT NUMBERS SKIP_TITLE","story.json 'Field notes' true true --if-revision 2".into()
        ),
        "set-slide-theme" => (vec![json!({"name":"theme","type":"enum","values":docs_cli::SLIDE_THEMES,"required":true})],vec![],"THEME","story.json midnight".into()),
        "remove-paragraph" => (vec![paragraph()], vec![], "ID", "story.json title".into()),
        "export" if workspace == Workspace::Docs => (
            vec![argument("output", "file-or-stdout", true)],
            vec![
                json!({"name":"--format","type":"enum","values":docs_cli::EXPORT_FORMATS,"required":false,"required_unless":"output filename has a supported extension"}),
                option("sheet", "sheet-id", false),
                json!({"name":"--preserve-vba","type":"flag","required":false,"default":false}),
            ],
            "OUTPUT|- [--format txt|md|docx|odt|rtf|pdf|csv|tsv|xlsx|xlsm] [--sheet ID] [--preserve-vba]",
            "story.json story.md --format md".into(),
        ),
        "new" if workspace == Workspace::Audio => (
            vec![],
            vec![dimension("width", false), dimension("height", false)],
            "[--width N --height N]",
            "song.json".into(),
        ),
        "new" if workspace == Workspace::Photo => (
            vec![],
            vec![dimension("width", true), dimension("height", true),
                option("background", "transparent-or-hex-rgb", false),
                json!({"name":"--id","type":"new-layer-id","required":false,"default":photo::BLANK_ID,"requires":"--background"})],
            "--width N --height N [--background transparent|#RRGGBB [--id ID]]",
            "drawing.json --width 192.5 --height 96.25 --background transparent".into(),
        ),
        "new" => (
            vec![],
            vec![dimension("width", true), dimension("height", true)],
            "--width N --height N",
            "drawing.json --width 192.5 --height 96.25".into(),
        ),
        "import" if workspace == Workspace::Audio => (
            vec![argument("source", "wav-aiff-flac-m4a-midi-file-or-stdin", true)],
            vec![
                json!({"name":"--id","type":"new-clip-id","required":false,"default":audio::DEFAULT_ID,"scope":"WAV, AIFF, FLAC or M4A"}),
                option("split", "track|channel|single", false),
                option("format", "m4a", false),
            ],
            "SOURCE.wav|SOURCE.bwf|SOURCE.aiff|SOURCE.flac|SOURCE.m4a|SOURCE.mid|- [--id ID] [--format m4a | --split track|channel|single]",
            "sound.json voice.wav --id voice".into(),
        ),
        "place" if workspace == Workspace::Audio => (
            vec![
                argument("id", "new-clip-id", true),
                argument("source", "wav-aiff-flac-m4a-file-or-stdin", true),
            ],
            audio::place_descriptions(),
            audio::PLACE_USAGE,
            "sound.json voice voice.wav --start 4800 --track dialogue --fade-in 480".into(),
        ),
        "record-pcm" | "record-midi" => audio::recording::describe(verb),
        "read-mixer" | "set-mix-track" | "add-mix-bus" | "remove-mix-bus" => audio::mixer::describe(verb),
        "scan-fonts" => (
            vec![argument("directory", "local-directory", true)],
            vec![option("sample", "sample-string", false)],
            "DIRECTORY [--sample TEXT]",
            "typefaces --sample 'Liris 123'".into(),
        ),
        "inspect-font" => (
            vec![argument("font", "font-file-or-stdin", true)],
            vec![option("sample", "sample-string", false)],
            "FONT|- [--sample TEXT]",
            "typefaces/regular.ttf --sample 'Liris 123'".into(),
        ),
        "preview-font" => (
            vec![argument("font", "font-file-or-stdin", true), argument("output", "svg-file-or-stdout", true)],
            vec![option("sample", "sample-string", false), option("axes", "font-axis-overrides-json-object", false)],
            "FONT|- OUTPUT.svg|- [--sample TEXT] [--axes JSON]",
            "typefaces/regular.ttf comparison.svg --sample 'Liris 123'".into(),
        ),
        "font-collections" => (
            vec![],
            vec![],
            "",
            "drawing.json".into(),
        ),
        "add-font-collection" | "set-font-collection" => (
            vec![argument("id", "font-collection-id", true)],
            vec![
                json!({"name":"--name","type":"string","required":verb=="add-font-collection",
                    "maximum_characters":liris::FONT_COLLECTION_MAX_NAME_CHARS}),
                json!({"name":"--color","type":"six-digit-rgb-hex","required":false}),
            ],
            if verb == "add-font-collection" { "ID --name NAME [--color COLOR]" } else { "ID [--name NAME] [--color COLOR]" },
            if verb == "add-font-collection" { "drawing.json posters --name Posters" } else { "drawing.json posters --name 'Display type' --color '#13579b'" }.into(),
        ),
        "remove-font-collection" => (
            vec![argument("id", "font-collection-id", true)],
            vec![],
            "ID",
            "drawing.json posters".into(),
        ),
        "add-font-family" => (
            vec![argument("collection", "font-collection-id", true)],
            vec![option("font-file", "local-truetype-file", false), option("font", "embedded-font-sha256", false)],
            "COLLECTION (--font-file FILE | --font SHA256)...",
            "drawing.json posters --font-file Regular.ttf --font-file Bold.ttf --if-revision 1".into(),
        ),
        "add-font" => (
            vec![argument("collection", "font-collection-id", true)],
            vec![json!({"name":"--font-file","type":"truetype-file-or-stdin","required":false,
                "maximum_bytes":liris::FONT_IMPORT_MAX_BYTES}), option("font", "embedded-font-sha256", false)],
            "COLLECTION (--font-file PATH|- | --font SHA256)",
            "drawing.json posters --font-file lettering.ttf".into(),
        ),
        "remove-font" => (
            vec![argument("collection", "font-collection-id", true), argument("font", "embedded-font-sha256", true)],
            vec![],
            "COLLECTION SHA256",
            "drawing.json posters FONT_SHA256".into(),
        ),
        "midi-info" => (
            vec![argument("source", "midi-file-or-stdin", true)],
            vec![option("split", "track|channel|single", false)],
            "SOURCE.mid|- [--split track|channel|single]",
            "notes.mid --split channel".into(),
        ),
        "place-midi" => (
            vec![argument("id", "new-pattern-id-prefix", true), argument("source", "midi-file-or-stdin", true)],
            vec![option("start", "sequence-tick", true), option("split", "track|channel|single", false)],
            "ID SOURCE.mid|- --start TICK [--split track|channel|single]",
            "song.json intro notes.mid --start 384".into(),
        ),
        "move-clip" => (
            vec![clip()],
            vec![sample("start", true)],
            "ID --start N",
            "sound.json voice --start 2400".into(),
        ),
        "trim-clip" => (
            vec![clip()],
            vec![sample("start", true), sample("end", true)],
            "ID --start N --end N",
            "sound.json voice --start 3600 --end 12000".into(),
        ),
        "split-clip" => (
            vec![clip(), argument("new_id", "new-clip-id", true)],
            vec![sample("at", true)],
            "ID NEW_ID --at N",
            "sound.json voice tail --at 8200".into(),
        ),
        "fade-clip" => (
            vec![clip()],
            vec![
                json!({"name":"--side","type":"enum","values":audio::FADE_SIDES,"required":true}),
                sample("length", true),
                json!({"name":"--shape","type":"enum","values":audio::FADE_SHAPES,"required":false,"default":"linear"}),
            ],
            "ID --side in|out --length N [--shape linear|equal-power|s-curve|exponential|logarithmic]",
            "sound.json voice --side in --length 2400 --shape equal-power".into(),
        ),
        "set-clip" => (
            vec![clip()],
            vec![
                json!({"name":"--gain-db","type":"number","minimum":AUDIO_MIN_GAIN_DB,"maximum":AUDIO_MAX_GAIN_DB,"required":false}),
                option("muted", "boolean", false),
                option("locked", "boolean", false),
            ],
            "ID [--gain-db DB] [--muted BOOL] [--locked BOOL]",
            "sound.json voice --gain-db -6 --muted false".into(),
        ),
        "remove-clip" => (vec![clip()], vec![], "ID", "sound.json voice".into()),
        "bounce" if workspace == Workspace::Video => (
            vec![argument("output", "wav-file-or-stdout", true)],
            vec![
                option("from", "zero-based-frame", false),
                option("to", "zero-based-frame", false),
                audio::depth_option(),
            ],
            "OUTPUT.wav|- [--from FIRST] [--to LAST] [--bit-depth 16|24|32f]",
            "scene.json sound.wav --from 6 --to 9".into(),
        ),
        "bounce" => (
            vec![argument("output", "wav-aiff-flac-bwf-file-or-stdout", true)],
            vec![
                sample("start", false),
                sample("end", false),
                audio::depth_option(),
                json!({"name":"--format","type":"enum","values":["wav","aiff","flac","bwf","m4a"],"required":false}),
                json!({"name":"--bwf-from","type":"clip-id","required":false,"scope":"Broadcast Wave output"}),
                json!({"name":"--loudness","type":"integrated LUFS from -50 to -5","required":false}),
                json!({"name":"--true-peak","type":"ceiling from -20 to 0 dB","required":false,"default":-1,"requires":"this option or --loudness"}),
            ],
            "OUTPUT.wav|OUTPUT.aiff|OUTPUT.flac|OUTPUT.bwf|OUTPUT.m4a|- [--start N] [--end N] [--bit-depth 16|24|32f] [--format wav|aiff|flac|bwf|m4a] [--bwf-from ID] [--loudness LUFS] [--true-peak DB]",
            "sound.json mix.wav --loudness -14 --true-peak -1".into(),
        ),
        "import" if workspace == Workspace::Photo => (
            vec![argument("source", "png-jpeg-ora-psd-or-psb-file-or-stdin", true)],
            vec![
                json!({"name":"--id","type":"new-layer-id","required":false,"default":photo::DEFAULT_ID,"formats":["png","jpeg","jpg"]}),
                json!({"name":"--format","type":"enum","values":["png","jpeg","jpg","ora","psd","psb"],"required":false}),
            ],
            "INPUT.png|INPUT.jpg|INPUT.jpeg|INPUT.ora|INPUT.psd|INPUT.psb|- [--format png|jpeg|jpg|ora|psd|psb] [--id ID]",
            "drawing.json scan.png --id scan".into(),
        ),
        "place-smart" => (
            vec![argument("id", "new-layer-id", true), argument("source", "smart-source-file-or-stdin", true)],
            vec![x(), y()],
            "ID SOURCE|- --x X --y Y",
            "artwork.json label layers.ora --x 12 --y 6".into(),
        ),
        "replace-smart" => (
            vec![layer(), argument("source", "smart-source-file-or-stdin", true)],
            vec![],
            "ID SOURCE|-",
            "artwork.json label replacement.json".into(),
        ),
        "edit-smart" => (
            vec![layer(), argument("changes", "json-array-or-stdin", true)],
            vec![],
            "ID JSON_ARRAY|-",
            r#"artwork.json label '[{"op":"set","id":"source","opacity":0.75}]'"#.into(),
        ),
        "read-smart" | "rasterize-smart" => (
            vec![layer()],
            vec![],
            "ID",
            "artwork.json label".into(),
        ),
        "export-smart" => (
            vec![layer(), argument("output", "native-project-file-or-stdout", true)],
            vec![],
            "ID OUTPUT.json|-",
            "artwork.json label contents.json".into(),
        ),
        "place" => (
            vec![
                argument("id", "new-layer-id", true),
                argument("source", "png-or-jpeg-file-or-stdin", true),
            ],
            vec![
                x(),
                y(),
                json!({"name":"--width","type":"number","required":false,"description":"Without --height, the picture keeps its shape."}),
                json!({"name":"--height","type":"number","required":false,"description":"Without --width, the picture keeps its shape."}),
                json!({"name":"--format","type":"enum","values":["png","jpeg","jpg"],"required":false}),
            ],
            "ID IMAGE.png|IMAGE.jpg|IMAGE.jpeg|- --x X --y Y [--width W] [--height H] [--format png|jpeg|jpg]",
            "drawing.json decal decal.png --x 12 --y 6".into(),
        ),
        "import" if workspace == Workspace::Video => (
            vec![argument("source", "mov-timeline-zip-or-svg-file-or-stdin", true)],
            vec![
                json!({"name":"--format","type":"enum","values":["mov","mp4","otio","fcpxml","svg"],"required":false}),
                json!({"name":"--id","type":"new-layer-id","required":false,"default":video::movie_import::DEFAULT_ID,"formats":["mov","mp4"]}),
                json!({"name":"--allow-loss","type":"switch","required":false,"formats":["otio","fcpxml"]}),
            ],
            video::movie_import::SYNTAX,
            "scene.json footage.mov --id source".into(),
        ),
        "import" => (
            vec![argument("source", "svg-file-or-stdin", true)],
            vec![],
            "SOURCE.svg or - for stdin",
            "drawing.json drawing.svg".into(),
        ),
        "read-photo-trash" => (
            vec![argument("photo", "photo-id", false)], vec![],
            "[PHOTO] [--if-revision N]", "shoot.json cedar --if-revision 7".into(),
        ),
        "preview-photo-trash" | "edit-photo-trash" => (
            vec![], photo::trash::options(), "--spec JSON|- --if-revision N",
            photo::trash::TRASH_EXAMPLE.into(),
        ),
        "read-photo-stacks" => (
            vec![argument("stack", "photo-stack-id", false)], vec![],
            "[STACK] [--if-revision N]", "shoot.json bracket --if-revision 4".into(),
        ),
        "preview-photo-stack" | "edit-photo-stack" => (
            vec![], photo::stacks::options(), "--spec JSON|- --if-revision N",
            photo::stacks::EXAMPLE.into(),
        ),
        "read-smart-albums" => (
            vec![argument("album", "smart-album-id", false)], vec![],
            "[ALBUM] [--if-revision N]", "shoot.json keepers --if-revision 8".into(),
        ),
        "preview-smart-album" | "edit-smart-album" => (
            vec![], photo::smart_albums::options(), "--spec JSON|- --if-revision N",
            photo::smart_albums::EXAMPLE.into(),
        ),
        "preview-catalog-fields" | "edit-catalog-fields" => (
            vec![], photo::catalog_fields::options(),
            "--spec JSON|- --if-revision N",
            if verb == "preview-catalog-fields" { photo::catalog_fields::COPY_EXAMPLE } else { photo::catalog_fields::SET_EXAMPLE }.into(),
        ),
        "preview-catalog-sync" | "sync-catalog" => (
            vec![argument("source","photo-id",true)],
            photo::catalog_sync::options(),
            "SOURCE --target ID [--target ID ...] --group NAME [--group NAME ...] --if-revision N",
            "shoot.json ridge --target harbor --target orchard --group exposure --if-revision 2".into(),
        ),
        "develop" | "preview-development" => (
            if verb == "develop" {
                vec![argument("id","photo-id",true)]
            } else {
                vec![argument("id","photo-id",true),argument("output","png-file-or-stdout",true)]
            },
            photo::development::options(),
            if verb == "develop" {
                "ID ([--exposure N] [--temperature K] [--tint N] [--masks FILE|- | --clear-masks] [--master-curve FILE|- | --clear-master-curve] [--distortion N] [--vignetting N] [--reset-optics] [--crop X,Y,WIDTH,HEIGHT | --clear-crop] | --reset)"
            } else {
                "ID OUTPUT|- ([--exposure N] [--temperature K] [--tint N] [--masks FILE|- | --clear-masks] [--master-curve FILE|- | --clear-master-curve] [--distortion N] [--vignetting N] [--reset-optics] [--crop X,Y,WIDTH,HEIGHT | --clear-crop] | --reset)"
            },
            if verb == "develop" {"shoot.json frame --exposure 1.25"} else {"shoot.json frame preview.png --temperature 7200"}.into(),
        ),
        "read-print-layout" => (vec![], vec![], "", "shoot.json".into()),
        "edit-print-layout" => (
            vec![argument("edit", "print-layout-edit-json-or-stdin", true)], vec![],
            "EDIT_JSON|-",
            r#"shoot.json '{"action":"add_page"}' --if-revision 5"#.into(),
        ),
        "render-print-page" => (
            vec![argument("output","png-file-or-stdout",true)],
            vec![option("page","one-based-page-number",false)],
            "OUTPUT.png|- [--page N]", "shoot.json proof.png --page 2".into(),
        ),
        "export-print-layout" => (
            vec![argument("output","pdf-file-or-stdout",true)], vec![],
            "OUTPUT.pdf|-", "shoot.json folio.pdf --if-revision 6".into(),
        ),
        "export-print-template" => (
            vec![argument("template","template-id",true),argument("output","json-file-or-stdout",true)], vec![],
            "ID OUTPUT.json|-", "shoot.json folio folio-print.json".into(),
        ),
        "import-print-template" => (
            vec![argument("source","print-template-json-file-or-stdin",true)], vec![],
            "SOURCE.json|-", "second-shoot.json folio-print.json --if-revision 2".into(),
        ),
        "preview-contact-sheet" | "export-contact-sheet" => {
            let export = verb == "export-contact-sheet";
            let mut options: Vec<_> = photo::contact_sheet::FLAGS.iter()
                .map(|(name, kind)| option(name, kind, false)).collect();
            options.extend(photo::contact_sheet::SWITCHES.iter()
                .map(|name| json!({"name":format!("--{name}"),"type":"switch","required":false})));
            if !export {
                options.push(option("page", "one-based-page-number", false));
            }
            (
                vec![argument("output", if export {"pdf-file-or-stdout"} else {"png-file-or-stdout"}, export)],
                options,
                if export {
                    "OUTPUT.pdf|- [--album ID | --filter ID | --photos IDS] [--paper a4|letter] [--landscape] [--columns N] [--rows N] [--captions | --no-captions] [--page-numbers]"
                } else {
                    "[OUTPUT.png|- [--page N]] [--album ID | --filter ID | --photos IDS] [--paper a4|letter] [--landscape] [--columns N] [--rows N] [--captions | --no-captions] [--page-numbers]"
                },
                if export { "shoot.json proof.pdf --filter selects --columns 3 --rows 4 --captions" } else { "shoot.json proof.png --page 1 --album water" }.into(),
            )
        }
        "preview-slides" | "export-slides" if workspace == Workspace::Photo => (
            if verb == "export-slides" { vec![argument("output","pptx-file-or-stdout",true)] } else { vec![] },
            vec![
                json!({"name":"--album","type":"album-id","required":false,"conflicts_with":["--filter"]}),
                json!({"name":"--filter","type":"filter-id","required":false,"conflicts_with":["--album"]}),
                json!({"name":"--layout","type":"enum","values":photo::slides::LAYOUTS,"default":"fit","required":false}),
                json!({"name":"--captions","type":"switch","required":false}),
            ],
            if verb == "export-slides" {
                "OUTPUT.pptx|- [--album ID | --filter ID] [--layout LAYOUT] [--captions]"
            } else {
                "[--album ID | --filter ID] [--layout LAYOUT] [--captions]"
            },
            if verb == "export-slides" { "shoot.json selects.pptx --layout 4title --captions" } else { "shoot.json --album selects --layout 2" }.into(),
        ),
        "preview-xmp" | "import-xmp" | "export-xmp" => (
            vec![
                argument("id", "photo-id", true),
                if verb == "export-xmp" {
                    argument("output", "xmp-file-or-stdout", true)
                } else {
                    argument("source", "xmp-file-or-stdin", true)
                },
            ],
            if verb == "export-xmp" { vec![] } else { vec![
                json!({"name":"--also","type":"photo-id","repeatable":true,"required":false}),
                json!({"name":"--scope","type":"enum","values":["all","metadata","development"],"default":"all","required":false}),
            ] },
            if verb == "export-xmp" { "ID OUTPUT.xmp|-" } else { "ID FILE|- [--also ID]... [--scope all|metadata|development]" },
            "shoot.json frame frame.xmp".into(),
        ),
        "export-photo" => (
            vec![argument("id","photo-id",true),argument("output","png-jpeg-file-or-stdout",true)],
            vec![json!({"name":"--format","type":"enum","values":["png","jpeg"],"required":false}),
                 json!({"name":"--quality","type":"integer","minimum":1,"maximum":100,"required":false,"scope":"JPEG"})],
            "ID OUTPUT|- [--format png|jpeg] [--quality N]",
            "shoot.json frame developed.jpg --quality 85".into(),
        ),
        "photos" => (
            vec![],
            {
                let mut options = photo::library::query_options();
                options.push(option("filter","saved-filter-id",false));
                options
            },
            "[--filter ID | [--search TEXT] [--album ID] [--rating N] [--rating-op OP] [--flag FLAG] [--label LABEL]]",
            "shoot.json --search sunset --rating 4 --flag pick".into(),
        ),
        "create-virtual-copy" => (
            vec![argument("source","photo-id",true),argument("id","new-photo-id",true)],
            vec![option("name","string",true)],
            "SOURCE ID --name NAME","shoot.json frame alt --name 'Sunset alternate' --if-revision 2".into(),
        ),
        "detach-virtual-copy" => (
            vec![argument("id","virtual-copy-id",true)],vec![],"ID","shoot.json alt --if-revision 3".into(),
        ),
        "add-photo" | "add-photos" => (
            vec![argument("id","photo-id",true),argument("source",if verb=="add-photo" {"png-jpeg-dng-file-or-stdin"} else {"png-jpeg-dng-file"},true)],
            if verb=="add-photo" { vec![option("name","string",false)] } else { vec![] },
            if verb=="add-photo" {"ID FILE|- [--name NAME]"} else {"ID FILE [ID FILE ...]"},
            if verb=="add-photo" {"shoot.json frame Sunset.jpg"} else {"shoot.json first Sunset.jpg second Dusk.png"}.into(),
        ),
        "set-photo" => (
            vec![argument("id","photo-id",true)],
            {
                let mut options = photo::library::query_options();
                options.retain(|field| matches!(field["name"].as_str(),Some("--rating" | "--flag" | "--label")));
                options.insert(0,option("name","string",false));
                options
            },
            "ID [--name NAME] [--rating N] [--flag FLAG] [--label LABEL]",
            "shoot.json frame --rating 5 --flag pick".into(),
        ),
        "place-photo" => (
            vec![argument("id","photo-id",true),argument("layer","new-layer-id",true)],
            vec![option("x","number",false),option("y","number",false)],
            "ID LAYER [--x X] [--y Y]",
            "shoot.json frame print-layer --x 12 --y 8".into(),
        ),
        "add-album" | "set-album" => (
            vec![argument("id","album-id",true)],
            vec![option("name","string",true)],
            "ID --name NAME",
            "shoot.json prints --name Prints".into(),
        ),
        "include-photo" | "exclude-photo" => (
            vec![argument("album","album-id",true),argument("id","photo-id",true)],
            vec![],
            "ALBUM PHOTO",
            "shoot.json prints frame".into(),
        ),
        "save-filter" => (
            vec![argument("id","new-filter-id",true)],
            {
                let mut options = photo::library::query_options();
                options.insert(0,option("name","string",true));
                options
            },
            "ID --name NAME [--search TEXT] [--album ID] [--rating N] [--rating-op OP] [--flag FLAG] [--label LABEL]",
            "shoot.json best --name Best --rating 4 --flag pick".into(),
        ),
        "remove-photo" | "remove-album" | "remove-filter" => (
            vec![argument("id",match verb {"remove-photo"=>"photo-id","remove-album"=>"album-id",_=>"saved-filter-id"},true)],
            vec![],
            "ID",
            format!("shoot.json {}",match verb {"remove-photo"=>"frame","remove-album"=>"prints",_=>"best"}),
        ),
        "add-layer" => (
            vec![argument("id", "new-layer-id", true)],
            vec![
                json!({"name":"--background","type":"transparent-or-hex-rgb","required":false,"default":"transparent"}),
                option("board", "artboard-id", false),
                option("width", "positive-integer", false),
                option("height", "positive-integer", false),
                option("x", "number", false),
                option("y", "number", false),
            ],
            "ID [--background transparent|#RRGGBB] [--board ID] [--width W] [--height H] [--x X] [--y Y]",
            "drawing.json retouch --board main --background transparent".into(),
        ),
        "add-text" => (
            vec![argument("id", "new-layer-id", true)],
            typography_cli::options(verb),
            "ID --text TEXT (--font-file FONT_FILE|- | --font ID) --x N --y N [--size N | --fit-width N --fit-height N --max-size N --vertical top|middle|bottom] [--tracking N] [--leading N] [--align left|center|right] [--fill COLOR] [--axes JSON]",
            "drawing.json heading --text 'Tide charts' --font-file captions.ttf --x 16 --y 24".into(),
        ),
        "text-on-path" => (
            vec![argument("id", "existing-path-layer-id", true)],
            typography_cli::options(verb),
            "ID --text TEXT (--font-file FONT_FILE|- | --font ID) [--size PX] [--tracking N] [--align left|center|right] [--fill COLOR] [--start FRACTION] [--end FRACTION] [--offset PX] [--axes JSON]",
            "drawing.json arc --text 'Tide charts' --font-file captions.ttf --align center --start 0.1 --end 0.9".into(),
        ),
        "set-text" => (
            vec![argument("id", "text-layer-id", true)],
            typography_cli::options(verb),
            "ID [--text TEXT] [--font-file FONT_FILE|- | --font ID] [--size N | --fit-width N --fit-height N --max-size N --vertical top|middle|bottom] [--tracking N] [--leading N] [--align left|center|right] [--baseline JSON] [--axes JSON]",
            "drawing.json heading --text 'Evening tide' --tracking 40".into(),
        ),
        "outline-text" => (
            vec![argument("id", "text-layer-id", true)],
            vec![],
            "ID",
            "drawing.json heading".into(),
        ),
        "add-mask" => (
            vec![argument("id", "raster-layer-id", true)],
            vec![json!({"name":"--from","type":"enum","values":photo::MASK_FROM,"required":false,"default":"reveal"})],
            "ID [--from reveal|hide|alpha]",
            "drawing.json image-1 --from alpha".into(),
        ),
        "set-mask" => (
            vec![argument("id", "raster-layer-id", true)],
            vec![
                option("enabled","boolean",false),
                json!({"name":"--density","type":"number","minimum":0,"maximum":1,"required":false}),
                json!({"name":"--feather","type":"number","minimum":0,"maximum":liris::MASK_FEATHER_MAX,"unit":"source pixels","required":false}),
            ],
            "ID [--enabled true|false] [--density N] [--feather N]",
            "drawing.json image-1 --density 0.5 --feather 2.5".into(),
        ),
        "remove-mask" | "apply-mask" => (
            vec![argument("id", "raster-layer-id", true)],
            vec![],
            "ID",
            "drawing.json image-1".into(),
        ),
        "paint" => (
            vec![argument("id", "raster-layer-id", true)],
            photo::stamp_options(verb),
            "ID --points JSON [--target pixels|mask] [--size D] [--hardness N] [--opacity N] [--flow N] [--spacing N] [--color #RRGGBB] [--mode normal|erase] [--pressure none|size|opacity|both]",
            "drawing.json image-1 --points '[[10.5,12.5],[24.5,20.5,0.6]]' --size 12 --color '#224477' --pressure both".into(),
        ),
        "repair" => (
            vec![argument("id", "raster-layer-id", true)],
            photo::stamp_options(verb),
            "ID --points JSON [--method content-aware|proximity|texture|guided-arc|guided-corner|edge-repair] [--edge-points JSON] [--preserve-edges true|false] [--context-padding PIXELS] [--stroke-smoothing PERCENT] [--size D] [--hardness N] [--opacity N] [--flow N] [--spacing N] [--pressure none|size|opacity|both]",
            "drawing.json image-1 --points '[[20.5,20.5]]' --size 12".into(),
        ),
        "preview-repair" => {
            let mut options = photo::stamp_options(verb);
            options.push(json!({"name":"--board","type":"board-id","required":false}));
            options.push(json!({"name":"--view","type":"enum","values":["before","result","areas","source-before","source-result"],"default":"result",
                "required":false,"description":"Before and result render the artboard. Areas shades the brush and context. Source-before and source-result render the unshaded layer crop with its alpha."}));
            (
                vec![argument("id","raster-layer-id",true), argument("output","path-or-stdout",true)],
                options,
                "ID OUTPUT.png|- --points JSON [--method content-aware|proximity|texture|guided-arc|guided-corner|edge-repair] [--edge-points JSON] [--preserve-edges true|false] [--context-padding PIXELS] [--stroke-smoothing PERCENT] [--size D] [--hardness N] [--opacity N] [--flow N] [--spacing N] [--pressure none|size|opacity|both] [--view before|result|areas|source-before|source-result] [--board ID] --if-revision N",
                "drawing.json image-1 preview.png --points '[[20.5,20.5]]' --method texture --preserve-edges true --if-revision 0".into(),
            )
        }
        "clone" | "heal" => (
            vec![argument("id", "raster-layer-id", true)],
            photo::stamp_options(verb),
            "ID --points JSON (--source X,Y | --offset DX,DY) [--source-layer ID] [--stroke-smoothing PERCENT] [--size D] [--hardness N] [--opacity N] [--flow N] [--spacing N] [--pressure none|size|opacity|both]",
            "drawing.json retouch --points '[[25.5,30.5],[39.5,30.5]]' --source 15.5,30.5 --source-layer scan --size 12".into(),
        ),
        "adjust" => (
            vec![layer()],
            vec![
                json!({"name":"--exposure","type":"number","required":false,"minimum":-photo::MAX_EXPOSURE_STOPS,"maximum":photo::MAX_EXPOSURE_STOPS}),
                json!({"name":"--posterize","type":"integer","required":false,"minimum":photo::MIN_POSTERIZE_LEVELS,"maximum":photo::MAX_POSTERIZE_LEVELS}),
                json!({"name":"--threshold","type":"integer","required":false,"minimum":photo::MIN_THRESHOLD_LEVEL,"maximum":photo::MAX_THRESHOLD_LEVEL}),
                option("desaturate", "switch", false),
                option("invert", "switch", false),
                option("reset", "switch", false),
            ],
            "ID (--exposure STOPS | --posterize LEVELS | --threshold LEVEL | --desaturate | --invert | --reset)",
            "drawing.json @selection --exposure 1".into(),
        ),
        "create" => {
            let mut options = vec![
                option("x", "number", false),
                option("y", "number", false),
                option("width", "positive-number", false),
                option("height", "positive-number", false),
                option("blend", "blend-mode", false),
            ];
            options.extend(appearance());
            options.extend([path_points(), path_data()]);
            (
                vec![
                    json!({"name":"kind","type":"enum","values":["rectangle","ellipse","path"],"required":true}),
                    argument("id", "new-layer-id", true),
                ],
                options,
                "path ID --points POINTS|--d SVG_PATH [--x X --y Y --width W --height H] [paint options] | rectangle|ellipse ID --x X --y Y --width W --height H [paint options]",
                "drawing.json path mark --points '4,16 9,8@1.5 16,12' --fill none --stroke '#aa2244' --stroke-width 2 --stroke-style '{\"profile\":\"taper\"}'".into(),
            )
        }
        "select" => (vec![layer()], vec![], "ID", "drawing.json mark".into()),
        "selection" => (vec![], vec![], "", "drawing.json".into()),
        "inspect" if workspace == Workspace::Audio => (
            vec![argument("id", "clip-id", false)],
            vec![],
            "[ID]",
            "sound.json".into(),
        ),
        "inspect" => (
            vec![argument("id", "layer-or-group-id", false)],
            vec![],
            "[ID]",
            "drawing.json".into(),
        ),
        "view-bounds" => (
            vec![argument("target", "all|artboard|selection|selection:ID[,ID…]", true)],
            vec![option("board", "artboard-id", false)],
            "TARGET [--board ID]",
            "drawing.json selection".into(),
        ),
        "bounds" => (
            vec![argument("id", "layer-or-group-id", true)],
            vec![],
            "ID",
            "drawing.json mark".into(),
        ),
        "move" => (
            vec![argument("id", "layer-or-group-id", true)],
            vec![x(), y()],
            "ID --x X --y Y",
            "drawing.json mark --x 20 --y 12".into(),
        ),
        "points" => (vec![layer()], vec![], "ID", "drawing.json mark".into()),
        "move-point" => (
            vec![layer()],
            vec![
                option("segment", "nonnegative-integer", true),
                option("point", "nonnegative-integer", false),
                x(),
                y(),
            ],
            "ID --segment N --x X --y Y [--point N]",
            "drawing.json mark --segment 1 --x 5 --y 6".into(),
        ),
        "set" => {
            let mut options = vec![
                option("width", "positive-number", false),
                option("height", "positive-number", false),
                json!({"name":"--name","type":"string","required":false,"maximum_utf8_bytes":MAX_DISPLAY_NAME_BYTES,"empty":"clear"}),
                json!({"name":"--blend","type":"enum","required":false,"values":BLEND_MODES.iter().copied().chain(["pass-through"]).collect::<Vec<_>>(),"group_only":["pass-through"],"default":{"layer":"normal","group":"pass-through"}}),
            ];
            options.extend(appearance());
            options.extend([path_points(), path_data()]);
            (
                vec![argument("id", "layer-or-group-id", true)],
                options,
                "ID [--name TEXT] [--blend MODE] [--width W] [--height H] [--d SVG_PATH] [--fill PAINT | --gradient JSON] [--stroke-style JSON] [other paint options]",
                "drawing.json mark --name 'Foreground wash' --blend multiply".into(),
            )
        }
        "duplicate" => (
            vec![
                argument("id", "layer-or-group-id", true),
                argument("new_id", "new-layer-or-group-id", true),
            ],
            vec![],
            "ID NEW_ID",
            "drawing.json mark copy".into(),
        ),
        "delete" => (
            vec![argument("id", "layer-or-group-id", true)],
            vec![],
            "ID",
            "drawing.json mark".into(),
        ),
        "reorder" => (
            vec![layer()],
            {
                let mut options = order_options();
                options.push(json!({"name":"--index","type":"nonnegative-integer","required":false,"description":"Counts the other objects in the same group from the back. A group counts as one object."}));
                options
            },
            "ID (--above ID | --below ID | --to front|back | --index N) [--inside ID]",
            "drawing.json mark --below label".into(),
        ),
        "group" => (
            vec![
                argument("group_id", "new-group-id", true),
                json!({"name":"members","type":"layer-or-group-id","required":true,"variadic":true,"minimum":1}),
            ],
            vec![],
            "GROUP_ID MEMBER [MEMBER ...]",
            "drawing.json logo mark label".into(),
        ),
        "ungroup" | "unclip" => (
            vec![group()],
            vec![],
            "GROUP_ID",
            "drawing.json logo".into(),
        ),
        "transform" => (
            vec![argument("id", "layer-or-group-id", true)],
            vec![
                option("matrix", "comma-separated-affine-matrix", false),
                option("translate", "comma-separated-coordinate-pair", false),
                option("rotate", "degrees", false),
                option("scale", "comma-separated-coordinate-pair", false),
                option("origin", "comma-separated-coordinate-pair", false),
            ],
            "ID (--matrix A,B,C,D,E,F | --translate X,Y | --rotate DEGREES [--origin X,Y] | --scale X,Y [--origin X,Y])",
            "drawing.json logo --rotate 30 --origin 40,20".into(),
        ),
        "clip" => (
            vec![group(), argument("mask_id", "direct-child-layer-id", true)],
            vec![],
            "GROUP_ID MASK_ID",
            "drawing.json logo mask".into(),
        ),
        "combine" => (
            vec![
                argument("result", "new-layer-id", true),
                argument("first", "layer-id", true),
                argument("second", "layer-id", true),
            ],
            vec![json!({"name":"--mode","type":"enum","values":BOOLEAN_MODES,"required":true})],
            "RESULT FIRST SECOND --mode union|intersect|exclude|subtract|reverse-subtract",
            "drawing.json badge background foreground --mode subtract".into(),
        ),
        "align" | "distribute" => {
            let (horizontal, vertical) = arrange_cli::axis_options(verb == "distribute");
            let mut options = vec![
                json!({"name":"--horizontal","type":"enum","required":false,"values":horizontal}),
                json!({"name":"--vertical","type":"enum","required":false,"values":vertical}),
                option("board", "artboard-id", false),
                option("key", "layer-or-group-id", false),
            ];
            let (syntax, example) = if verb == "distribute" {
                options.push(option("spacing", "number", false));
                (
                    "ID... [--horizontal left|center|right|gap] [--vertical top|center|bottom|gap] [--board ID | --key ID] [--spacing N]",
                    "drawing.json one two three --horizontal gap",
                )
            } else {
                (
                    "ID... [--horizontal left|center|right] [--vertical top|center|bottom] [--board ID | --key ID]",
                    "drawing.json one two --horizontal left --vertical center",
                )
            };
            (
                vec![
                    json!({"name":"ids","type":"layer-or-group-id","required":true,"variadic":true}),
                ],
                options,
                syntax,
                example.into(),
            )
        }
        "boards" => (vec![], vec![], "", "drawing.json".into()),
        "add-board" => (
            vec![argument("id", "new-board-id", true)],
            board_options(true),
            "ID --name NAME --x X --y Y --width W --height H",
            "drawing.json cover --name 'Front cover' --x 192 --y 0 --width 320 --height 200".into(),
        ),
        "set-board" => {
            let mut options = board_options(false);
            options.push(option("locked", "boolean", false));
            (
                vec![board()],
                options,
                "ID [--name NAME] [--x X] [--y Y] [--width W] [--height H] [--locked BOOL]",
                "drawing.json cover --name 'First page' --locked true".into(),
            )
        }
        "remove-board" => (vec![board()], vec![], "ID", "drawing.json cover".into()),
        "reorder-board" => (
            vec![board()],
            vec![option("index", "nonnegative-integer", true)],
            "ID --index N",
            "drawing.json cover --index 0".into(),
        ),
        "fit-board" => (
            vec![board()],
            vec![option("target", "layer-or-group-id", false)],
            "BOARD_ID [--target ID|@selection]",
            "drawing.json main --target @selection".into(),
        ),
        "add-frame" | "set-frame" => {
            let adding = verb == "add-frame";
            let args = if adding {
                vec![
                    argument("id", "new-group-id", true),
                    json!({"name":"members","type":"layer-or-group-id","required":true,"variadic":true,"minimum":2}),
                ]
            } else {
                vec![group()]
            };
            let options = canvas::FRAME_FLAGS.iter().map(|(name, kind)| {
                option(name, kind, adding && matches!(*name, "x" | "y" | "width" | "height"))
            }).collect();
            let syntax = if adding {
                "ID MEMBER... --x X --y Y --width W --height H [--direction DIR] [--gap N] [--padding N|T,R,B,L] [--justify MODE] [--align MODE] [--hug-width BOOL] [--hug-height BOOL] [--wrap BOOL] [--line-gap N] [--lines packed|between] [--columns N] [--rows N] [--column-tracks LIST|none] [--row-tracks LIST|none]"
            } else {
                "ID [--x X] [--y Y] [--width W] [--height H] [--direction DIR] [--gap N] [--padding N|T,R,B,L] [--justify MODE] [--align MODE] [--hug-width BOOL] [--hug-height BOOL] [--wrap BOOL] [--line-gap N] [--lines packed|between] [--columns N] [--rows N] [--column-tracks LIST|none] [--row-tracks LIST|none]"
            };
            let example = if adding {
                "drawing.json cards first second --x 32 --y 24 --width 320 --height 80 --gap 16"
            } else {
                "drawing.json cards --padding 8,12,8,12 --gap 16"
            };
            (args, options, syntax, example.into())
        }
        "suggest-layout" | "apply-layout-suggestion" if workspace == Workspace::Canvas => (
            vec![argument("frame", "existing-group-or-new-frame-id", true), json!({"name":"members","type":"sibling-node-id","required":false,"variadic":true,"minimum_when_present":2})],
            vec![json!({"name":"--direction","type":"enum","values":["row","column","grid"],"required":false})],
            "FRAME [MEMBER ...] [--direction row|column|grid]",
            "design.json feature-cards card-a card-b card-c --if-revision 4".into(),
        ),
        "clear-frame" => (vec![group()], vec![], "ID", "drawing.json cards".into()),
        "set-frame-item" => (
            vec![argument("child", "frame-child-id-or-selection", true)],
            canvas::FRAME_ITEM_FLAGS.iter().map(|(name, kind)| option(name, kind, false)).collect(),
            "CHILD_ID [--fill-width BOOL] [--fill-height BOOL] [--min-width N|none] [--max-width N|none] [--min-height N|none] [--max-height N|none] [--absolute BOOL] [--resize-x fixed|low|high|center|stretch|scale] [--resize-y fixed|low|high|center|stretch|scale] [--column N|auto] [--row N|auto] [--column-span N] [--row-span N] [--horizontal start|center|end|auto] [--vertical start|center|end|auto]",
            "drawing.json card --fill-width true --min-width 40 --max-width 160".into(),
        ),
        "clear-frame-item" => (
            vec![argument("child", "frame-child-id-or-selection", true)],
            vec![], "CHILD_ID", "drawing.json card".into(),
        ),
        "set-prototype-boolean" => (
            vec![argument("id","prototype-boolean-id",true)],
            vec![option("name","string",true),option("initial","boolean",true)],
            "ID --name NAME --initial true|false",
            "drawing.json submitted --name Submitted --initial false --if-revision 0".into(),
        ),
        "clear-prototype-boolean" => (
            vec![argument("id","prototype-boolean-id",true)],
            vec![], "ID", "drawing.json submitted --if-revision 1".into(),
        ),
        "set-interaction" => (
            vec![layer()],
            vec![option("board","board-id",true),option("trigger","click|hover|press|delay",false),option("target","board-id",false),option("set-boolean","prototype-boolean-id",false),option("branch","prototype-boolean-id",false),option("value","boolean",false),option("then","board-id",false),option("else","board-id",false),option("delay-ms","milliseconds",false),option("open-overlay","board-id",false),option("swap-overlay","board-id",false),option("close-overlay","switch",false),option("anchor","screen|trigger-inside|trigger-outside",false),option("position","center|top-left|top-right|bottom-left|bottom-right",false),option("dismiss-outside","boolean",false),json!({"name":"--back","type":"switch","required":false})],
            "ID --board BOARD [--trigger click|hover|press|delay] [--delay-ms MS] (--target BOARD | --back | --open-overlay BOARD | --swap-overlay BOARD | --close-overlay | --set-boolean ID --value BOOL | --branch ID --value BOOL --then BOARD --else BOARD) [--anchor ANCHOR] [--position POSITION] [--dismiss-outside BOOL]",
            "drawing.json open --board main --target detail".into(),
        ),
        "clear-interaction" => (
            vec![layer()], vec![option("board","board-id",true),option("trigger","click|hover|press|delay",false)],
            "ID --board BOARD [--trigger click|hover|press|delay]", "drawing.json open --board main".into(),
        ),
        "preview" => (
            vec![],
            std::iter::once(option("start","board-id",false)).chain(["--click","--hover","--press"].map(|name| json!({"name":name,"type":"layer-id","required":false,"repeatable":true,"maximum_count":liris::PROTOTYPE_MAX_EVENTS}))).chain(std::iter::once(json!({"name":"--wait","type":"milliseconds","required":false,"repeatable":true,"maximum":liris::PROTOTYPE_MAX_DELAY_MS}))).chain(std::iter::once(option("dismiss-overlay","outside|escape",false))).collect(),
            "[--start BOARD] [--click ID | --hover ID | --press ID | --wait MS | --dismiss-overlay outside|escape]...",
            "drawing.json --start main --click open --click home".into(),
        ),
        "export-prototype" => (
            vec![argument("output","html-file-or-stdout",true)],
            vec![option("start","board-id",false)],
            "OUTPUT.html|- [--start BOARD]",
            "drawing.json preview.html --start main".into(),
        ),
        "preview-colors" => (
            vec![argument("input","dtcg-json-file-or-stdin",true)],
            vec![], "INPUT.json|-", "drawing.json palette.json".into(),
        ),
        "import-colors" => (
            vec![argument("input","dtcg-json-file-or-stdin",true)],
            vec![json!({"name":"--update","type":"switch","required":false})],
            "INPUT.json|- [--update]","drawing.json palette.json --update".into(),
        ),
        "export-colors" => (
            vec![argument("output","json-css-file-or-stdout",true)],
            vec![option("format","dtcg|css",false),option("collection","string",false)],
            "OUTPUT.json|OUTPUT.css|- [--format dtcg|css] [--collection NAME]",
            "drawing.json palette.css --collection Project".into(),
        ),
        "colors" => (vec![],vec![],"","drawing.json".into()),
        "add-color" => (
            vec![argument("id","new-color-token-id",true)],
            vec![option("value","#RGB|#RRGGBB",true),option("name","string",false)],
            "ID --value HEX [--name NAME]","drawing.json accent --value '#3167ab' --name Accent".into(),
        ),
        "set-color" => (
            vec![argument("id","color-token-id",true)],
            vec![option("value","#RGB|#RRGGBB",false),option("name","string",false),option("mode","color-mode-id",false)],
            "ID [--name NAME] [--value HEX [--mode ID]]","drawing.json accent --value '#369'".into(),
        ),
        "remove-color" => (
            vec![argument("id","color-token-id",true)],vec![],"ID","drawing.json accent".into(),
        ),
        "bind-color" => (
            vec![layer()],
            vec![option("field","fill|stroke",true),option("token","color-token-id",true)],
            "LAYER --field fill|stroke --token ID","drawing.json button --field fill --token accent".into(),
        ),
        "unbind-color" => (
            vec![layer()],vec![option("field","fill|stroke",true)],
            "LAYER --field fill|stroke","drawing.json button --field fill".into(),
        ),
        "add-color-mode" => (
            vec![argument("id","new-color-mode-id",true)],
            vec![option("name","string",false),option("from","color-mode-id",false)],
            "ID [--name NAME] [--from ID]", "drawing.json dark --name Dark --from base".into(),
        ),
        "rename-color-mode" => (
            vec![argument("id","color-mode-id",true)],vec![option("name","string",true)],
            "ID --name NAME","drawing.json dark --name Night".into(),
        ),
        "set-board-color-mode" => (
            vec![argument("board","artboard-id",true),argument("mode","color-mode-id-or-inherit",true)],
            vec![],"BOARD MODE|- --if-revision N","drawing.json cover dark --if-revision 6".into(),
        ),
        "remove-color-mode" | "use-color-mode" => (
            vec![argument("id","color-mode-id",true)],vec![],"ID","drawing.json dark".into(),
        ),
        "set-keep-area" => (
            vec![layer()],
            vec![option("enabled","boolean",true)],
            "ID --enabled true|false",
            "scene.json badge --enabled true".into(),
        ),
        "set-onion" => (
            vec![layer()],
            vec![option("enabled","boolean",false),json!({"name":"--solo","type":"switch","required":false})],
            "ID [--enabled true|false | --solo]",
            "drawing.json mark --solo".into(),
        ),
        "onion" => (
            vec![argument("output","png-file-or-stdout",true)],
            video::onion::options_help(),
            video::onion::SYNTAX,
            "drawing.json ghosts.png --frame 5 --before 2 --after 1".into(),
        ),
        "set-timeline" => (
            vec![],
            vec![
                json!({"name":"--fps","type":"number-or-positive-integer-fraction","required":true,"minimum":1,"maximum":video::MAX_FPS}),
                json!({"name":"--frames","type":"integer","required":true,"minimum":1,"maximum":video::MAX_FRAMES}),
            ],
            "--fps FPS --frames N",
            "scene.json --fps 12 --frames 24".into(),
        ),
        "place-mov" => (
            vec![argument("id","new-layer-id",true),argument("source","mov-mp4-file-or-stdin",true)],
            vec![
                json!({"name":"--start","type":"zero-based-frame","required":false,"default":0}),
                json!({"name":"--from","type":"zero-based-frame","required":false,"default":0}),
                option("to","inclusive-source-frame",false),
                json!({"name":"--silent","type":"switch","required":false,"default":false}),
                option("format","mov|mp4",false),
            ],
            video::movie_import::PLACE_SYNTAX,
            "scene.json footage clip.mov --start 12 --from 3 --to 10".into(),
        ),
        "place-sequence" => (
            vec![argument("id","new-layer-id",true),argument("directory","png-sequence-directory",true)],
            vec![
                json!({"name":"--start","type":"zero-based-frame","required":false,"default":0}),
                json!({"name":"--x","type":"number","required":false,"default":0}),
                json!({"name":"--y","type":"number","required":false,"default":0}),
            ],
            "ID DIRECTORY [--start N] [--x X] [--y Y]",
            "scene.json walk walk-frames --start 12 --x 16 --y 24".into(),
        ),
        "link" => (
            vec![argument("layer", "layer-id", true), argument("clip", "clip-id", true)],
            vec![],
            "LAYER CLIP",
            "scene.json video soundtrack".into(),
        ),
        "unlink" => (
            vec![argument("layer", "layer-id", true)],
            vec![],
            "LAYER",
            "scene.json video".into(),
        ),
        "ripple" => (
            vec![layer()],
            vec![
                json!({"name":"--edge","type":"enum","values":["in","out"],"required":true}),
                option("frames","signed-frame-delta",true),
            ],
            "ID --edge in|out --frames N",
            "scene.json middle --edge out --frames -2".into(),
        ),
        "slip" => (
            vec![layer()],
            vec![option("frames","signed-frame-delta",true)],
            "ID --frames N",
            "scene.json middle --frames 2".into(),
        ),
        "roll" => (
            vec![argument("left","layer-id",true),argument("right","layer-id",true)],
            vec![option("frames","signed-frame-delta",true)],
            "LEFT RIGHT --frames N",
            "scene.json left middle --frames -2".into(),
        ),
        "slide" => (
            vec![argument("left","layer-id",true),layer(),argument("right","layer-id",true)],
            vec![option("frames","signed-frame-delta",true)],
            "LEFT ID RIGHT --frames N",
            "scene.json left middle right --frames 2".into(),
        ),
        "save-tracks" => (vec![], vec![], "", "scene.json".into()),
        "add-track" | "set-track" => (
            vec![argument("id", "track-id", true)],
            {
                let mut options = vec![
                    json!({"name":"--name","type":"string","required":verb=="add-track","maximum_characters":liris::VIDEO_TRACK_MAX_NAME_CHARS}),
                    json!({"name":"--position","type":"integer","minimum":1,"maximum":liris::VIDEO_MAX_TRACKS_PER_KIND,"required":false}),
                    json!({"name":"--locked","type":"boolean","required":false,"default_for_add":false}),
                    json!({"name":"--sync-lock","type":"boolean","required":false,"default_for_add":true}),
                ];
                if verb == "add-track" {
                    options.insert(0,json!({"name":"--kind","type":"enum","values":["video","audio"],"required":true}));
                } else {
                    options.extend(["enabled","mute","solo"].map(|name| json!({
                        "name":format!("--{name}"),"type":"boolean","required":false,
                        "kind":if name=="enabled" {"video"} else {"audio"}
                    })));
                }
                options
            },
            if verb == "add-track" { "ID --kind video|audio --name NAME [--position N] [--locked BOOL] [--sync-lock BOOL]" } else { "ID [--name NAME] [--position N] [--locked BOOL] [--sync-lock BOOL] [--enabled BOOL | --mute BOOL --solo BOOL]" },
            if verb == "add-track" { "scene.json titles --kind video --name Titles" } else { "scene.json titles --name 'On-screen text' --position 1" }.into(),
        ),
        "remove-track" => (
            vec![argument("id", "empty-track-id", true)],
            vec![],
            "ID",
            "scene.json titles".into(),
        ),
        "move-to-track" => (
            vec![argument("clip", "timed-layer-or-audio-clip-id", true), argument("track", "destination-track-id", true)],
            vec![],
            "CLIP TRACK",
            "scene.json caption titles".into(),
        ),
        "lanes" => (vec![], vec![], "", "scene.json".into()),
        "seek" => (
            vec![],
            vec![
                option("from", "nonnegative-integer", true),
                option("to", "frame|start|end|forward|back|forward-5|back-5|previous-edit|next-edit|previous-edit-all|next-edit-all|clip-start|clip-end", true),
                option("track", "comma-separated-track-ids", false),
                option("clip", "comma-separated-clip-ids", false),
            ],
            "--from FRAME --to TARGET [--track ID[,ID...]] [--clip ID[,ID...]]",
            "scene.json --from 12 --to next-edit --track video-1".into(),
        ),
        "preview-edit" => (
            vec![argument("change","timing-edit-json-object",true)],
            vec![],
            "JSON",
            r#"scene.json '{"op":"slide","left":"left","id":"middle","right":"right","frames":2}'"#.into(),
        ),
        "set-span" => (
            vec![layer()],
            vec![option("start","zero-based-frame",true),option("end","exclusive-end-frame",true)],
            "ID --start N --end N",
            "scene.json badge --start 2 --end 9".into(),
        ),
        "retime-clip" => (
            vec![layer()],
            vec![option("rate","percent",true),option("reverse","boolean",false),option("ripple","boolean",false),option("preserve-pitch","boolean",false),
                json!({"name":"--duration","type":"enum","values":["round-up","whole-frames"],"required":false})],
            "ID --rate PERCENT [--duration round-up|whole-frames] [--reverse BOOL] [--ripple BOOL] [--preserve-pitch BOOL]",
            "scene.json shot --rate 137.5 --duration whole-frames --reverse true --preserve-pitch true --if-revision 3".into(),
        ),
        "clear-span" => (
            vec![layer()],
            vec![],
            "ID",
            "scene.json badge".into(),
        ),
        "move-span" => (
            vec![layer()],
            vec![option("start","zero-based-frame",true)],
            "ID --start N",
            "scene.json badge --start 4".into(),
        ),
        "split-layer" => (
            vec![layer(),argument("new_id","new-layer-id",true)],
            vec![frame(true)],
            "ID NEW_ID --frame N",
            "scene.json badge badge-tail --frame 7".into(),
        ),
        "set-key" => {
            let mut options = vec![frame(true)];
            options.extend(video::KEY_PROPERTIES.iter().map(|&property| {
                option(
                    property,
                    match property {
                        "opacity" => "unit-interval",
                        "shape" => "tween-shape-json-object",
                        _ => "number",
                    },
                    false,
                )
            }));
            options.push(option("ease", "preset-or-cubic-bezier", false));
            options.push(option("easing", "channel-easing-json-object", false));
            (
                vec![layer()],
                options,
                "ID --frame N [--x X] [--y Y] [--opacity 0..1] [--rotation DEGREES] [--scale-x RATIO] [--scale-y RATIO] [--anchor-x X] [--anchor-y Y] [--shape JSON] [--ease CURVE | --easing JSON]",
                "scene.json badge --frame 3 --x 8 --y 12 --rotation 90 --scale-x -1 --ease ease-out".into(),
            )
        }
        "remove-key" => (
            vec![layer()],
            vec![
                frame(true),
                json!({"name":"--property","type":"enum","required":false,
                    "values":video::KEY_PROPERTIES.iter().copied().chain(video::KEY_PROPERTY_ALIASES.iter().map(|&(_, field)| field)).collect::<Vec<_>>(),
                    "canonical_json_names":video::KEY_PROPERTY_ALIASES.iter().copied().collect::<std::collections::BTreeMap<_,_>>() }),
            ],
            "ID --frame N [--property x|y|opacity|rotation|scale-x|scale-y|anchor-x|anchor-y|shape]",
            "scene.json badge --frame 15 --property scale-x".into(),
        ),
        "set-motion-path" => (
            vec![layer()],
            vec![
                option("from","zero-based-frame",true),option("to","inclusive-end-frame",true),
                option("d","absolute-svg-contour",false),option("guide","guide-layer-id",false),option("orient","boolean",false),
                option("ease","preset-or-cubic-bezier",false),option("pins","motion-path-pin-array",false),
            ],
            "ID --from N --to N (--d PATH | --guide ID) [--orient true|false] [--ease CURVE] [--pins JSON]",
            "scene.json badge --from 2 --to 10 --d 'M2 4 L10 4 L10 12' --orient true".into(),
        ),
        "set-guide" => (
            vec![layer()],
            vec![option("guide","boolean",true)],
            "ID --guide true|false",
            "scene.json curve --guide true".into(),
        ),
        "clear-motion-path" | "detach-motion-guide" => (
            vec![layer()],
            vec![option("from","zero-based-frame",true)],
            "ID --from N",
            "scene.json badge --from 2".into(),
        ),
        "add-hint" => (
            vec![layer()],
            vec![frame(true),option("start","json-number-pair",false),option("end","json-number-pair",false)],
            "ID --frame N [--start '[x,y]'] [--end '[x,y]']",
            "scene.json badge --frame 3 --start '[0,0]' --end '[24,12]'".into(),
        ),
        "move-hint" => (
            vec![layer()],
            vec![frame(true),option("hint","lowercase-hint-letter",true),
                json!({"name":"--side","type":"enum","values":["start","end"],"required":true}),
                option("x","number",true),option("y","number",true)],
            "ID --frame N --hint a --side start|end --x X --y Y",
            "scene.json badge --frame 3 --hint a --side start --x 0 --y 0".into(),
        ),
        "remove-hint" => (
            vec![layer()],
            vec![frame(true),option("hint","lowercase-hint-letter",true)],
            "ID --frame N --hint a",
            "scene.json badge --frame 3 --hint a".into(),
        ),
        "clear-hints" => (
            vec![layer()],
            vec![frame(true)],
            "ID --frame N",
            "scene.json badge --frame 3".into(),
        ),
        "sample" => (
            vec![],
            vec![frame(true)],
            "--frame N",
            "scene.json --frame 9".into(),
        ),
        "apply" => (
            vec![argument("source", "json-array-or-file-or-stdin", true)],
            vec![],
            "JSON_ARRAY|FILE.json|-",
            format!("drawing.json '{}'", batch_example(workspace)),
        ),
        "undo" | "redo" => (vec![], vec![], "", "drawing.json".into()),
        "export-fcpxml" => (
            vec![argument("output", "zip-file-or-stdout", true)],
            vec![],
            "FILE.zip|-",
            "scene.json timeline.fcpxml.zip --if-revision 12".into(),
        ),
        "export-otio" => (
            vec![argument("output", "zip-file-or-stdout", true)],
            vec![],
            "FILE.zip|-",
            "scene.json timeline.otio.zip --if-revision 12".into(),
        ),
        "export" if workspace == Workspace::Photo => (
            vec![argument(
                "output",
                "svg-ora-psd-or-psb-file-directory-or-stdout",
                true,
            )],
            vec![
                option("board", "board-id", false),
                option("range", "one-based-board-range", false),
                json!({"name":"--format","type":"enum","values":["svg","ora","psd","psb"],"required":false}),
            ],
            "OUTPUT.svg|- [--board ID] or DIRECTORY --range 1-3,5, optionally --format svg, or OUTPUT.ora|OUTPUT.psd|OUTPUT.psb|- [--format ora|psd|psb]",
            "drawing.json drawing.svg".into(),
        ),
        "export" => (
            vec![argument("output", "file-directory-or-stdout", true)],
            vec![
                option("board", "board-id", false),
                option("range", "one-based-board-range", false),
            ],
            "OUTPUT.svg|- [--board ID] or DIRECTORY --range 1-3,5",
            "drawing.json drawing.svg".into(),
        ),
        "set-mesh-map" | "remove-mesh-map" | "export-mesh-map" => {
            let (args, syntax, example) = match verb {
                "set-mesh-map" => (vec![argument("input","png-file-or-stdin",true)],"INPUT.png|- --map MAP --material NAME --tile UDIM","scene.json baked.png"),
                "export-mesh-map" => (vec![argument("output","png-file-or-stdout",true)],"OUTPUT.png|- --map MAP --material NAME --tile UDIM","scene.json saved.png"),
                _ => (vec![],"--map MAP --material NAME --tile UDIM","scene.json"),
            };
            (args,vec![option("map","normal|ambient-occlusion",true),option("material","exact-material-name",true),option("tile","udim-integer",true)],
                syntax,format!("{example} --map normal --material Stone --tile 1001"))
        }
        "bake" => (
            vec![argument("output","png-file-or-stdout",true)],
            vec![option("material","exact-material-name",true),option("tile","udim-integer",true),
                option("map","normal|detail-normal|world-normal|ambient-occlusion",true),option("size","integer-16-through-1024",false),
                option("rays","integer-1-through-128",false),option("distance","number-greater-than-0-through-4",false),
                option("frontal","evaluated-target-bounds-fraction-0-through-4",false),option("rear","evaluated-target-bounds-fraction-0-through-4",false)],
            sculpt_cli::BAKE_SYNTAX,
            "scene.json map.png --material Stone --tile 1001 --map normal".into(),
        ),
        "render" if workspace == Workspace::Sculpt => (
            vec![argument("output", "png-file-or-stdout", true)],
            sculpt_cli::render_option_help(),
            sculpt_cli::RENDER_SYNTAX,
            "scene.json mesh.png --view shaded --projection perspective".into(),
        ),
        "render" => {
            let mut options = vec![
                option("board", "board-id", false),
                json!({"name":"--scale","type":"number","required":false,"minimum":liris::PNG_MIN_SCALE,"maximum":PNG_MAX_SCALE,"default":1,"note":"0.5 gives a draft of half the width and height"}),
                option("background", "hex-rgb", false),
            ];
            let syntax = if workspace.supports_timeline() {
                let mut formats = vec!["apng", "gif", "webp", "sequence", "sprite-sheet", "contact-sheet", "lottie", "jpeg", "jpg", "png"];
                if workspace == Workspace::Video {
                    formats.push("mov");
                    formats.push("mp4");
                    formats.push("prores");
                }
                options.extend([
                    frame(false),
                    json!({"name":"--format","type":"enum","required":false,"values":formats}),
                    option("from", "zero-based-frame", false),
                    option("to", "zero-based-frame", false),
                    json!({"name":"--loop","type":"nonnegative-integer","required":false,"default":0,"maximum":u32::MAX}),
                ]);
                if workspace == Workspace::Video {
                    options.extend([
                        json!({"name":"--audio","type":"enum","values":video::quicktime::AUDIO_MODES,"required":false,"default":"auto","formats":["mov","mp4","prores"]}),
                        json!({"name":"--prores-profile","type":"enum","values":liris::ProResProfile::VALUES,"required":false,"default":"hq","formats":["prores"]}),
                        json!({"name":"--alpha","type":"boolean","required":false,"default":false,"formats":["prores"],"profiles":["4444","4444xq"]}),
                    ]);
                    "OUTPUT.png|OUTPUT.jpg|OUTPUT.gif|OUTPUT.webp|OUTPUT.mov|OUTPUT.mp4|OUTPUT.zip|OUTPUT.json|-|DIRECTORY [--board ID] [--scale N] [--area X,Y,W,H]... [--around ID]... [--margin N] [--background #RRGGBB] [--frame N] [--format png|jpeg|jpg|apng|gif|webp|sequence|sprite-sheet|contact-sheet|lottie|mov|mp4|prores] [--quality N] [--from N] [--to N] [--step N] [--jobs N] [--count N] [--columns N] [--padding N] [--lottie-mode vector|frames] [--loop N] [--direction forward|reverse|ping-pong] [--audio auto|none] [--burn-captions TRACK] [--prores-profile PROFILE] [--alpha BOOL] [--media-root DIR]"
                } else {
                    "OUTPUT.png|OUTPUT.jpg|OUTPUT.gif|OUTPUT.webp|OUTPUT.zip|OUTPUT.json|-|DIRECTORY [--board ID] [--scale N] [--area X,Y,W,H]... [--around ID]... [--margin N] [--background #RRGGBB] [--frame N] [--format png|jpeg|jpg|apng|gif|webp|sequence|sprite-sheet|contact-sheet|lottie] [--quality N] [--from N] [--to N] [--step N] [--jobs N] [--count N] [--columns N] [--padding N] [--lottie-mode vector|frames] [--loop N] [--direction forward|reverse|ping-pong]"
                }
            } else {
                options.push(json!({"name":"--format","type":"enum","required":false,"values":["png","jpeg","jpg"]}));
                "OUTPUT.png|OUTPUT.jpg|- [--board ID] [--scale N] [--area X,Y,W,H]... [--around ID]... [--margin N] [--background #RRGGBB] [--format png|jpeg|jpg] [--quality N]"
            };
            let mut quality = jpeg_cli::quality_info();
            quality["name"] = json!("--quality");
            quality["required"] = json!(false);
            options.push(quality);
            options.extend([
                json!({"name":"--area","type":"x,y,width,height","required":false,"repeatable":true,"maximum":liris::RENDER_MAX_AREAS,
                    "description":"Crops the output to this region of the picture, in document pixels. Several areas give one sheet, with their numbers."}),
                json!({"name":"--around","type":"layer-or-group-id","required":false,"repeatable":true,
                    "description":"Renders only the part around this object. IDs with commas between them make one part."}),
                json!({"name":"--margin","type":"pixels","required":false,
                    "description":"The space around each object of --around. The default is a tenth of its longer side."}),
            ]);
            if workspace.supports_timeline() {
                options.extend([
                    json!({"name":"--columns","type":"integer","minimum":1,"maximum":ANIMATION_MAX_FRAMES,"requires_format":["sprite-sheet","contact-sheet"],"required":false}),
                    json!({"name":"--count","type":"integer","minimum":1,"maximum":liris::CONTACT_SHEET_MAX_FRAMES,"default":12,"requires_format":"contact-sheet","required":false}),
                    json!({"name":"--step","type":"integer","minimum":1,"default":1,"formats":["mp4","mov","prores","sequence"],"required":false,"note":"Draws each Nth frame. A movie holds it, so its length and sound stay correct"}),
                    json!({"name":"--jobs","type":"integer","minimum":1,"maximum":liris::RENDER_MAX_JOBS,"default":liris::default_render_jobs(),"formats":["mp4","mov","prores","sequence","contact-sheet"],"required":false,"note":"Threads that draw frames. The default is half of the processor cores. The picture does not depend on it"}),
                    json!({"name":"--padding","type":"integer","minimum":0,"maximum":liris::SPRITE_SHEET_MAX_PADDING,"default":0,"requires_format":"sprite-sheet","required":false}),
                    json!({"name":"--direction","type":"enum","values":["forward","reverse","ping-pong"],"default":"forward","requires_format":"webp","required":false}),
                    json!({"name":"--lottie-mode","type":"enum","values":video::lottie::MODES,"default":"vector","requires_format":"lottie","required":false}),
                ]);
            }
            if workspace == Workspace::Video {
                options.push(option("burn-captions", "enabled-caption-track-id", false));
                options.push(option("media-root", crate::video::MEDIA_ROOT, false));
            }
            (
                vec![argument(
                    "output",
                    if workspace.supports_timeline() {
                        "image-file-directory-or-stdout"
                    } else {
                        "image-file-or-stdout"
                    },
                    true,
                )],
                options,
                syntax,
                "drawing.json drawing.png --scale 2 --background '#ffffff'".into(),
            )
        }
        "export-midi" => BeatExport::Midi.describe(),
        "export-stems" => BeatExport::Stems.describe(),
        "describe" => (
            vec![argument("verb", &format!("{namespace}-verb"), true)],
            vec![],
            "VERB",
            match workspace {
                Workspace::Canvas => "boards",
                Workspace::Draw => "create",
                Workspace::Photo => "import",
                Workspace::Video => "set-timeline",
                Workspace::Audio => "bounce",
                Workspace::Docs => "add-paragraph",
                Workspace::Sculpt => "set-mesh",
            }
            .into(),
        ),
        "help" => (vec![], vec![], "", String::new()),
        _ => audio::sequence_command(verb)
            .map(|command| command.describe())
            .ok_or_else(|| workspace.unknown_verb(verb))?,
    };
    let mut positionals = Vec::new();
    let standalone_font = fonts_cli::VERBS.contains(&verb);
    if !standalone_font && !matches!(verb, "describe" | "help" | "midi-info") {
        positionals.push(argument("file", "project-file", true));
    }
    positionals.extend(arguments);
    if !standalone_font && !matches!(verb, "new" | "import" | "midi-info" | "describe" | "help") {
        options.push(option(
            "if-revision",
            "nonnegative-integer",
            matches!(
                verb,
                "preview-repair"
                    | "set-board-color-mode"
                    | "preview-unpack-composition"
                    | "unpack-composition"
                    | "set-prototype-boolean"
                    | "clear-prototype-boolean"
                    | "show-pivot-details"
                    | "preview-split-column"
                    | "split-column"
                    | "edit-scene"
                    | "edit-lighting"
                    | "edit-animation"
                    | "fit-camera"
                    | "export-animated-scene-glb"
                    | "set-physics"
                    | "clear-physics"
                    | "bake-physics"
                    | "set-environment"
                    | "path-render"
                    | "path-sequence"
                    | "inspect-path"
                    | "copy-texture-mask"
                    | "import-texture-mask"
                    | "invert-texture-mask-values"
                    | "preview-split-placement"
            ),
        ));
    }
    let example = format!("liris {namespace} {verb} {example}");
    let mut description = json!({
        "verb": verb,
        "syntax": syntax,
        "arguments": positionals,
        "options": options,
        "examples": [example.trim_end()],
    });
    if verb == "read-review" || docs_cli::REVIEW_EDITS.contains(&verb) {
        description["review"] = docs_cli::review_help();
    }
    if matches!(verb, "split-placement" | "preview-split-placement") {
        description["split_behavior"] = audio::sequence_help()["split_authored"].clone();
        description["recorded_take"] = audio::sequence_help()["split_take"].clone();
        if verb == "preview-split-placement" {
            description["examples"]
                .as_array_mut()
                .expect("CLI examples")[0] = json!(
                "liris audio preview-split-placement song.json phrase phrase-right --at 120 --if-revision 4"
            );
        }
    }
    if matches!(verb, "note-tool" | "preview-note-tool") {
        description["note_tools"] = audio::note_tool_help();
        description["examples"].as_array_mut().expect("CLI examples").push(json!(format!(
            r#"liris audio {verb} song.json intro --notes '["c","e","passing","d","a"]' --tool '{{"kind":"arpeggiate","grid":12,"grouping":"by-onset"}}' --if-revision 6"#
        )));
        description["examples"].as_array_mut().expect("CLI examples").push(json!(format!(
            r#"liris audio {verb} song.json intro --notes '["lead","harmony"]' --tool '{{"kind":"slice","tick":48}}' --if-revision 6"#
        )));
    }
    if matches!(
        verb,
        "set"
            | "set-board"
            | "set-frame"
            | "set-frame-item"
            | "set-color"
            | "set-clip"
            | "set-paragraph"
            | "set-slide"
            | "set-mesh"
            | "set-camera"
            | "set-tempo"
            | "set-pattern"
            | "set-note"
            | "set-placement"
    ) {
        description["minimum_edit_options"] = json!(1);
    }
    if matches!(verb, "create" | "set") {
        description["mutually_exclusive"] = json!(["--fill", "--gradient"]);
        description["gradient"] = gradient_help();
        description["stroke_style"] = stroke_style_help();
        description["stroke_style_behavior"] = json!(
            "Provide a JSON object to replace the entire stroke style. Omitted properties use their defaults. Use {} to reset the style. Stroke color and width are set separately."
        );
        let stroke_style = description["stroke_style"]["example"].clone();
        let example = if verb == "create" {
            format!(
                "liris {namespace} create drawing.json rectangle mark --x 4 --y 6 --width 12 --height 10 --fill none --stroke '#123456' --stroke-style '{stroke_style}'"
            )
        } else {
            format!("liris {namespace} set drawing.json mark --stroke-style '{stroke_style}'")
        };
        description["examples"]
            .as_array_mut()
            .unwrap()
            .push(json!(example));
        description["gradient_behavior"] = json!(
            "Set --gradient to an editable linear or radial fill. Inspection retains the first stop as fill while a gradient is present. Setting --fill replaces the gradient with solid paint or none."
        );
        let gradient = description["gradient"]["linear"].clone();
        let example = if verb == "create" {
            format!(
                "liris {namespace} create drawing.json rectangle mark --x 4 --y 6 --width 12 --height 10 --gradient '{gradient}'"
            )
        } else {
            format!("liris {namespace} set drawing.json mark --gradient '{gradient}'")
        };
        description["examples"]
            .as_array_mut()
            .unwrap()
            .push(json!(example));
    }
    if verb == "bounce" {
        description["bit_depth"] = json!(
            "Defaults to signed 16-bit PCM. Select 24 for signed 24-bit PCM or 32f for IEEE float32. Float output preserves finite levels above full scale. Explicit --bit-depth adds a bit_depth string to file output metadata."
        );
    }
    if matches!(verb, "add-paragraph" | "set-paragraph" | "format-text") {
        description["inline_formatting"] = docs_cli::inline_format_help();
    }
    match verb {
        "points" | "move-point" => {
            description["coordinates"] = json!(
                "Coordinates are local to the path. Segment indices count all commands including M and Z. Point indices count coordinate pairs in each command, with the anchor last. Both indices start at zero. Leave out the point to use the anchor. A path written with --points lists its written points, and stays smooth when one moves."
            );
        }
        "view-bounds" => {
            description["behavior"] = json!(
                "Reads world-space camera fit bounds without editing the project. All includes visible painted artwork across the shared drawing and falls back to the board for an empty drawing or a publication page. Selection measures the active layer or group, or explicitly named IDs."
            );
            description["response"] = json!(["revision", "x", "y", "width", "height"]);
        }
        "bounds" => {
            description["coordinates"] = json!(
                "Axis-aligned bounds in document pixels, including hidden and locked geometry and excluding strokes. A clipped group uses its mask geometry. Query a child directly to measure its geometry before clipping."
            );
            description["response"] = json!(["revision", "id", "x", "y", "width", "height"]);
        }
        "create" => {
            description["paint"] = json!("Use #RGB, #RRGGBB, or none. --d takes SVG path data.");
            description["points"] = points_help();
            description["geometry"] = json!(
                "Rectangles and ellipses need --x, --y, --width and --height. A path without them uses document pixels."
            );
            description["batch_example"] = serde_json::from_str::<Value>(BATCH_EXAMPLE).unwrap();
        }
        "set" => {
            description["paint"] = json!("Use #RGB, #RRGGBB, or none. --d takes SVG path data.");
            description["points"] = points_help();
            description["behavior"] = json!(
                "Names are display text and leave IDs unchanged. An empty name restores the ID as the label. Groups accept --name, --blend, --opacity, and --visible. Pass-through lets children blend with the surrounding artwork. Normal isolates group contents."
            );
            description["batch_example"] = json!([
                {"op":"set","id":"mark","name":"Foreground wash","blend":"multiply"},
                {"op":"set","id":"logo","name":"Logo","blend":"normal","opacity":0.8},
                {"op":"set","id":"mark","gradient":description["gradient"]["linear"]}
            ]);
        }
        "group" => {
            description["members"] = json!(
                "Use at least two sibling layers or groups. The group retains their paint order and occupies the frontmost member's position."
            );
            description["batch_example"] =
                json!([{"op":"group","id":"logo","members":["mark","label"]}]);
        }
        "reorder" => {
            description["behavior"] = json!(
                "Moves a layer or group in the paint order, and into or out of a group. It stays where it is on the page. The name of a shape with content stands for the shape and its content."
            );
            description["batch_example"] = json!([
                {"op":"reorder","id":"mark","below":"label"},
                {"op":"create","kind":"ellipse","id":"shine","x":10,"y":10,"width":20,"height":12,"fill":"#ffffff","inside":"mark"}
            ]);
        }
        "ungroup" => {
            description["behavior"] = json!(
                "Unclip the group first if needed. Ungrouping composes the group transform into its direct members."
            );
            description["batch_example"] = json!([{"op":"ungroup","id":"logo"}]);
        }
        "unclip" => {
            description["behavior"] =
                json!("Releases the mask and preserves the group and member order.");
            description["batch_example"] = json!([{"op":"unclip","id":"logo"}]);
        }
        "transform" => {
            description["exactly_one_of"] =
                json!(["--matrix", "--translate", "--rotate", "--scale"]);
            description["origin_requires_one_of"] = json!(["--rotate", "--scale"]);
            description["coordinates"] = json!(
                "Transforms pre-multiply the current matrix in parent space. Matrix order is SVG a,b,c,d,e,f. Positive rotation is clockwise, and the default origin is 0,0."
            );
            description["batch_example"] =
                json!([{"op":"transform","id":"logo","matrix":[1,0,0,1,20,12]}]);
        }
        "clip" => {
            description["behavior"] = json!(
                "Uses the geometry of a direct child layer as the mask. Clears its fill and stroke and moves it to the back. Fill added afterward paints below the clipped content. Stroke paints above it."
            );
            description["batch_example"] = json!([{"op":"clip","id":"logo","mask":"mask"}]);
        }
        "combine" => {
            description["behavior"] = json!(
                "Replaces two visible, unlocked top-level layers with a selected editable path. Paint order determines front and back independently of argument order. Subtract removes the front from the back and keeps back paint. Reverse subtract removes the back from the front and keeps front paint. Union, intersection, and exclusion keep front paint. Empty results fail."
            );
            description["geometry"] = json!(
                "Use a rectangle, ellipse, or closed path. Areas come from the geometry, including closed outlines with a fill of none."
            );
            description["batch_example"] = json!([
                {"op":"boolean","id":"badge","mode":"subtract","members":["background","foreground"]}
            ]);
        }
        "align" | "distribute" => {
            description["requires_at_least_one_of"] = json!(["--horizontal", "--vertical"]);
            description["mutually_exclusive"] = json!(["--board", "--key"]);
            description["geometry"] = json!(
                "Moves layers or groups using world-space geometric bounds. Use @selection for the active layer ID. The default target is the combined bounds of the specified items. Use --board for an artboard or --key for a stationary item included in the ID list."
            );
            if verb == "align" {
                description["minimum_items"] = json!({"combined":2,"board":1,"key":2});
                description["batch_example"] = json!([
                    {"op":"align","ids":["one","two"],"horizontal":"left","vertical":"center"}
                ]);
            } else {
                description["minimum_items"] = json!({"combined":3,"board":2,"key":2});
                description["behavior"] = json!(
                    "Distributes reference lines evenly or uses gap for equal edge-to-edge spacing. Without a key, outer lines stay fixed or outer edges move to the board edges. With a key, --spacing is required and specifies a signed line separation or edge-to-edge gap in pixels."
                );
                description["batch_example"] = json!([
                    {"op":"distribute","ids":["one","two","three"],"horizontal":"gap"}
                ]);
            }
        }
        "boards" => {
            description["response"] = json!(["revision", "boards"]);
            description["behavior"] = json!(
                "Lists artboards in document order. A new or legacy project starts with the implicit main board at the origin."
            );
        }
        "add-board" | "set-board" => {
            description["coordinates"] = json!(
                "Artboard origins use document coordinates. Width and height are pixels and may be fractional, with a minimum of 1 pixel."
            );
        }
        "reorder-board" => {
            description["behavior"] = json!("Index 0 places the board first.");
        }
        "add-frame" | "set-frame" | "clear-frame" => {
            let help = canvas::frame_help();
            let example = help["set_example"].clone();
            description["frame"] = help;
            description["behavior"] = json!(match verb {
                "add-frame" =>
                    "Groups two or more sibling members and applies a layout in one edit.",
                "set-frame" =>
                    "Patches an existing layout. A group without a layout requires all four geometry fields.",
                _ => "Clears the layout and keeps the group and its current child positions.",
            });
            description["batch_example"] = match verb {
                "add-frame" => {
                    json!([{"op":"group","id":"cards","members":["first","second"]},example])
                }
                "clear-frame" => json!([{"op":"clear_frame","id":"cards"}]),
                _ => json!([example]),
            };
        }
        "set-frame-item" | "clear-frame-item" => {
            let help = canvas::frame_item_help();
            description["batch_example"] = if verb == "set-frame-item" {
                json!([help["set_example"]])
            } else {
                json!([{"op":"clear_frame_item","id":"card"}])
            };
            description["frame_item"] = help;
        }
        "colors"
        | "add-color"
        | "set-color"
        | "remove-color"
        | "bind-color"
        | "unbind-color"
        | "add-color-mode"
        | "rename-color-mode"
        | "remove-color-mode"
        | "use-color-mode"
        | "set-board-color-mode" => {
            description["color_tokens"] = canvas::color_help();
            if verb == "set-board-color-mode" {
                description["requires_revision"] = json!(true);
                description["behavior"] = json!(
                    "Set a color mode for one artboard. Use - to inherit the project mode. Read-only previews and exports apply the mode without editing the project palette."
                );
            }
        }
        "export-colors" => description["palette_export"] = canvas::palette_help(),
        "preview-colors" | "import-colors" => {
            description["palette_import"] = canvas::palette_import_help();
        }
        "export-prototype" => {
            description["prototype_export"] = canvas::prototype_export_help();
        }
        "set-interaction"
        | "clear-interaction"
        | "set-prototype-boolean"
        | "clear-prototype-boolean"
        | "preview" => {
            let help = canvas::prototype_help();
            if verb == "set-interaction" {
                description["batch_example"] =
                    json!([help["navigate_example"], help["back_example"]]);
                description["mutually_exclusive"] = json!([
                    "--target",
                    "--back",
                    "--open-overlay",
                    "--swap-overlay",
                    "--close-overlay",
                    "--set-boolean",
                    "--branch"
                ]);
                description["boolean_batch_example"] = json!([
                    help["boolean_example"],
                    help["assignment_example"],
                    help["branch_example"]
                ]);
                description["examples"] = json!([
                    example.trim_end(),
                    "liris canvas set-interaction drawing.json submit --board main --set-boolean submitted --value true --if-revision 5",
                    "liris canvas set-interaction drawing.json continue --board main --branch submitted --value true --then success --else retry --if-revision 6",
                ]);
            } else if verb == "clear-interaction" {
                description["batch_example"] =
                    json!([{"op":"clear_interaction","id":"open","board":"main"}]);
            }
            if verb == "set-prototype-boolean" {
                description["batch_example"] = json!([help["boolean_example"]]);
            } else if verb == "clear-prototype-boolean" {
                description["batch_example"] =
                    json!([{"op":"clear_prototype_boolean","variable":"submitted"}]);
            }
            description["prototype"] = help;
        }
        "fit-board" => {
            description["behavior"] = json!(
                "Fits an artboard to the full bounds of visible artwork overlapping its current viewport. Artwork entirely outside or only touching an edge is excluded. Specify a layer, group, or @selection with --target to fit artwork outside the viewport. Bounds account for strokes, masks, and transforms. The origin and dimensions retain fractional precision. Dimensions smaller than 1 pixel fit to 1 pixel. Artwork does not move."
            );
            description["batch_example"] = json!([{"op":"fit_board","id":"main"}]);
            description["targeted_batch_example"] =
                json!([{"op":"fit_board","id":"main","target":"@selection"}]);
        }
        "export-otio" => {
            description["opentimelineio"] = video::InterchangeFormat::Otio.help();
        }
        "export-fcpxml" => {
            description["fcpxml"] = video::InterchangeFormat::Fcpxml.help();
        }
        "export" if !matches!(workspace, Workspace::Docs | Workspace::Sculpt) => {
            description["mutually_exclusive"] = json!(["--board", "--range"]);
            description["behavior"] = json!(
                "Default export uses the first artboard. Select one by ID with --board, or export one-based ordinals such as 1-3,5 into a new directory with --range. Range files follow document order and use ordinal-ID.svg filenames."
            );
            description["range_response"] = json!({"revision":"integer","output":"directory","boards":[{"id":"board-id","output":"svg-file","bytes":"integer"}]});
            description["examples"] = json!([
                example.trim_end(),
                format!("liris {namespace} export drawing.json cover.svg --board cover"),
                format!("liris {namespace} export drawing.json boards --range 1-3,5"),
            ]);
            if workspace == Workspace::Photo {
                description["openraster"] = json!({
                    "behavior":"A .ora suffix selects OpenRaster, case-insensitively. Use --format ora for binary stdout. --board and --range apply to SVG only. All file outputs refuse existing destinations.",
                    "scope":photo::ORA_SCOPE,
                    "maximum_output_bytes":ORA_MAX_BYTES,
                    "file_response":["revision","output","format","bytes"]
                });
                description["photoshop"] = json!({
                    "scope":photo::PHOTOSHOP_SCOPE,
                    "maximum_output_bytes":liris::PHOTOSHOP_MAX_BYTES,
                    "behavior":"Case-insensitive .psd and .psb suffixes select the document version. Use --format psd or --format psb for binary stdout. All layered file outputs refuse existing destinations.",
                    "file_response":["revision","output","format","bytes"]
                });
                description["examples"].as_array_mut().unwrap().extend([
                    json!("liris photo export drawing.json drawing.ora"),
                    json!("liris photo export drawing.json - --format ora"),
                    json!("liris photo export drawing.json drawing.psd"),
                    json!("liris photo export drawing.json - --format psb"),
                ]);
            }
        }
        "place-smart" | "replace-smart" | "read-smart" | "edit-smart" | "export-smart"
        | "rasterize-smart" => {
            description["smart_objects"] = photo::smart_help();
        }
        "preview-xmp" | "import-xmp" | "export-xmp" => {
            let help = photo::sidecar::help();
            if verb == "import-xmp" {
                description["batch_example"] = json!([help["batch_example"]]);
            }
            description["photo_xmp"] = help;
        }
        "read-photo-trash" | "preview-photo-trash" | "edit-photo-trash" => {
            let help = photo::trash::help();
            if verb != "read-photo-trash" {
                description["requires_revision"] = json!(true);
                if let Some(flag) = description["options"].as_array_mut().and_then(|options| {
                    options
                        .iter_mut()
                        .find(|option| option["name"] == "--if-revision")
                }) {
                    flag["required"] = json!(true);
                }
                description["examples"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(format!(
                        "liris photo {verb} {}",
                        photo::trash::RESTORE_EXAMPLE
                    )));
            }
            if verb == "edit-photo-trash" {
                description["batch_example"] = json!([help["batch_example"]]);
            }
            description["photo_trash"] = help;
        }
        "read-photo-stacks" | "preview-photo-stack" | "edit-photo-stack" => {
            let help = photo::stacks::help();
            if verb != "read-photo-stacks" {
                description["requires_revision"] = json!(true);
                if let Some(flag) = description["options"].as_array_mut().and_then(|options| {
                    options
                        .iter_mut()
                        .find(|option| option["name"] == "--if-revision")
                }) {
                    flag["required"] = json!(true);
                }
            }
            if verb == "edit-photo-stack" {
                description["batch_example"] = json!([help["batch_example"]]);
            }
            description["photo_stacks"] = help;
        }
        "read-smart-albums" | "preview-smart-album" | "edit-smart-album" => {
            let help = photo::smart_albums::help();
            if verb != "read-smart-albums" {
                description["requires_revision"] = json!(true);
                if let Some(flag) = description["options"].as_array_mut().and_then(|options| {
                    options
                        .iter_mut()
                        .find(|option| option["name"] == "--if-revision")
                }) {
                    flag["required"] = json!(true);
                }
            }
            if verb == "edit-smart-album" {
                description["batch_example"] = json!([help["batch_example"]]);
            }
            description["photo_smart_albums"] = help;
        }
        "preview-catalog-fields" | "edit-catalog-fields" => {
            let help = photo::catalog_fields::help();
            description["requires_revision"] = json!(true);
            if let Some(flag) = description["options"].as_array_mut().and_then(|options| {
                options
                    .iter_mut()
                    .find(|option| option["name"] == "--if-revision")
            }) {
                flag["required"] = json!(true);
            }
            if verb == "edit-catalog-fields" {
                description["batch_example"] = json!([help["batch_example"]]);
                description["examples"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(format!(
                        "liris photo edit-catalog-fields {}",
                        photo::catalog_fields::COPY_EXAMPLE
                    )));
            }
            description["photo_catalog_fields"] = help;
        }
        "preview-catalog-sync" | "sync-catalog" => {
            let help = photo::catalog_sync::help();
            description["requires_revision"] = json!(true);
            description["repeatable"] = json!(["--target", "--group"]);
            if let Some(flag) = description["options"].as_array_mut().and_then(|options| {
                options
                    .iter_mut()
                    .find(|option| option["name"] == "--if-revision")
            }) {
                flag["required"] = json!(true);
            }
            if verb == "sync-catalog" {
                description["batch_example"] = json!([help["batch_example"]]);
            }
            description["photo_catalog_sync"] = help;
        }
        "develop" | "preview-development" | "export-photo" => {
            let development = photo::development::help();
            if verb == "develop" {
                description["batch_example"] = json!([development["batch_examples"]["develop"]]);
                description["examples"] = json!([
                    "liris photo develop shoot.json frame --exposure 1.25",
                    "liris photo develop shoot.json frame --masks masks.json --if-revision 3",
                    "liris photo develop shoot.json frame --clear-masks"
                ]);
            }
            description["photo_development"] = development;
        }
        "photos"
        | "add-photo"
        | "add-photos"
        | "set-photo"
        | "remove-photo"
        | "place-photo"
        | "add-album"
        | "set-album"
        | "remove-album"
        | "include-photo"
        | "exclude-photo"
        | "save-filter"
        | "remove-filter"
        | "create-virtual-copy"
        | "detach-virtual-copy" => {
            let library = photo::library::help();
            if let Some(example) = library["batch_examples"].get(verb) {
                description["batch_example"] = json!([example]);
            }
            if verb == "add-photos" {
                description["batch_example"] = json!([
                    library["batch_examples"]["add-photo"],
                    {"op":"add_photo","id":"dusk","name":"Dusk.png","image_data":"STANDARD_PADDED_BASE64"}
                ]);
                description["repeatable"] = json!(["id", "source"]);
            }
            description["photo_library"] = library;
            if matches!(verb, "add-photo" | "add-photos") {
                description["photo_development"] = photo::development::help();
            }
        }
        "add-layer" => {
            description["behavior"] = json!(photo::RASTER_LAYER_DEFAULTS);
            description["batch_example"] = json!([{"op":"add_raster","id":"retouch","board":"main","background":"transparent"}]);
        }
        "new" if workspace == Workspace::Photo => {
            description["behavior"] = json!(
                "Use --background transparent or #RRGGBB to create a selected raster layer ready for painting. Without --background the artboard starts empty. The destination must be new."
            );
        }
        "add-text" | "text-on-path" | "set-text" | "outline-text" => {
            description["typography"] = typography_cli::capabilities();
            if verb != "add-text" {
                description["selection_alias"] = json!("@selection");
            }
            match verb {
                "add-text" => {
                    description["exactly_one_of"] = json!(["--font-file", "--font"]);
                    description["batch_example"] = json!([
                        {"op":"add_text","id":"heading","text":"Tide charts","font":"EXISTING_FONT_ID","x":16,"y":24,"size":32}
                    ]);
                }
                "text-on-path" => {
                    description["exactly_one_of"] = json!(["--font-file", "--font"]);
                    description["baseline"] = typography_cli::baseline_capabilities();
                    description["behavior"] = json!(
                        "Fits one line of editable text to an unlocked ordinary path with one open or closed contour. Conversion preserves layer position, view dimensions and transforms, and replaces the existing paint with a solid fill. Alignment follows the available baseline range."
                    );
                    description["batch_example"] = json!([
                        {"op":"text_on_path","id":"arc","text":"Tide charts","font":"EXISTING_FONT_ID","align":"center","start":0.1,"end":0.9}
                    ]);
                }
                "set-text" => {
                    description["mutually_exclusive"] = json!(["--font-file", "--font"]);
                    description["minimum_edit_options"] = json!(1);
                    description["baseline"] = typography_cli::baseline_capabilities();
                    description["batch_example"] = json!([
                        {"op":"set_text","id":"heading","text":"Evening tide","tracking":40}
                    ]);
                    description["baseline_batch_example"] = json!([
                        {"op":"set_text","id":"arc","baseline":{"d":"M0 40 Q50 0 100 40","start":0,"end":1,"offset":0}}
                    ]);
                    let baseline = r#"{"d":"M0 40 Q50 0 100 40","start":0,"end":1,"offset":0}"#;
                    description["examples"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!(format!(
                            "liris {namespace} set-text drawing.json arc --baseline '{baseline}'"
                        )));
                    description["behavior"] = json!(
                        "Rebuilds the text outlines and updates supplied text properties. Keeps the layer's origin, transforms, and styling. Use --baseline to replace the baseline on a text-on-path layer. Omitted start, end and offset keep their previous values. A text with --fit-width or --fit-height keeps its box: new words get a new size. --size ends that. The answer gives the size, the bounds of the letters and the artboard that contains them."
                    );
                }
                _ => {
                    description["batch_example"] = json!([{"op":"outline_text","id":"heading"}]);
                    description["behavior"] = json!(
                        "Converts editable text into an ordinary editable path. The visible outlines and layer styling are preserved."
                    );
                }
            }
        }
        "add-mask" | "set-mask" | "remove-mask" | "apply-mask" => {
            let help = photo::mask_help();
            let operation = verb.replace('-', "_");
            description["batch_example"] = json!([help[operation]]);
            description["layer_mask"] = help;
            description["behavior"] = json!(match verb {
                "add-mask" =>
                    "Adds one mask. The default reveals all pixels. Hide starts fully masked. Alpha copies the original transparency into the mask.",
                "set-mask" =>
                    "Changes mask density, feather, enabled state, or any combination. Density 0 reveals the underlying layer completely.",
                "remove-mask" => "Removes the mask and keeps the underlying pixels.",
                _ =>
                    "Bakes the enabled mask, feather and density into pixel alpha and removes the mask. A disabled mask is removed without changing the pixels.",
            });
            description["selection_alias"] = json!("@selection");
            if verb == "set-mask" {
                description["minimum_edit_options"] = json!(1);
            }
        }
        "paint" => {
            description["behavior"] = json!(
                "Paints or erases an unlocked raster layer in one undoable edit per stroke. Use @selection for the active raster layer. For long point lists, pass a batch on stdin with liris photo apply PROJECT -."
            );
            description["coordinates"] = json!(photo::PAINT_COORDINATES);
            description["batch_example"] = json!([photo::paint_example()]);
            description["layer_mask"] = photo::mask_help();
        }
        "repair" | "preview-repair" => {
            description["behavior"] = if verb == "preview-repair" {
                json!(
                    "Renders the proposed repair on an artboard as PNG without changing the project. Supply the reviewed revision. Apply the same settings through repair."
                )
            } else {
                json!(photo::REPAIR_BEHAVIOR)
            };
            description["coordinates"] = json!(photo::PAINT_COORDINATES);
            description["batch_example"] = json!([photo::repair_example()]);
            description["methods"] = photo::repair_methods();
            let area_example = "liris photo preview-repair drawing.json image-1 areas.png --points '[[20.5,20.5]]' --size 8 --method texture --context-padding 32 --view areas --if-revision 0";
            let result_example = "liris photo preview-repair drawing.json image-1 - --points '[[20.5,20.5]]' --size 8 --method texture --context-padding 32 --if-revision 0 > proposed.png";
            let apply_example = "liris photo repair drawing.json image-1 --points '[[20.5,20.5]]' --size 8 --method texture --context-padding 32 --if-revision 0";
            let examples = description["examples"]
                .as_array_mut()
                .expect("description examples");
            if verb == "preview-repair" {
                examples.extend([json!(area_example), json!(result_example)]);
            } else {
                examples.push(json!(apply_example));
            }
            let protected_preview = "liris photo preview-repair drawing.json image-1 protected.png --points '[[20.5,20.5]]' --size 12 --protect-rects '[[18,18,2,3]]' --view areas --if-revision 0";
            let protected_apply = "liris photo repair drawing.json image-1 --points '[[20.5,20.5]]' --size 12 --protect-rects '[[18,18,2,3]]' --if-revision 0";
            description["examples"]
                .as_array_mut()
                .expect("description examples")
                .push(json!(if verb == "preview-repair" {
                    protected_preview
                } else {
                    protected_apply
                }));
            description["protected_repair"] = json!({
                "behavior":"Protected source pixels retain their original RGBA. Guided corner and Edge repair also exclude them from the surrounding evidence. Protecting pixels can change or prevent either proposal.",
                "rectangles":"Use [x,y,width,height] integer rectangles. Right and bottom are exclusive. Overlaps count once. The whole rectangle must lie inside the target raster.",
                "preview":protected_preview, "apply":protected_apply,
                "area_report":"Cyan shows the effective write footprint. Magenta shows protected pixels. File output lists requested, protected, and effective pixel counts.",
            });
            description["targeted_repair"] = json!({
                "behavior": "Specify Texture and context padding to bound all inference samples to the affected brush's source-pixel bounding rectangle expanded on each side, clipped at image boundaries. The sampled brush determines which pixels can change. The source alpha channel is unchanged. Omitting context padding keeps the standard repair.",
                "areas_example": area_example,
                "raw_result_example": result_example,
                "apply_example": apply_example,
                "area_report": "Rectangles use source-pixel coordinates [x,y,width,height]. The marked crop shades affected pixels in cyan and the inference context in amber. The default result view returns the proposed artboard PNG, with raw PNG bytes when OUTPUT is -."
            });
            description["preserve_edges"] = photo::repair_edge_option();
            description["guided_arc"] = json!({
                "behavior":"Pick three visible points on the same circular edge, bracketing a single dab. The brush is the write region. Cyan in the area preview marks its exact support. The arc geometry comes from the supplied points. Use Heal or Clone for other shapes.",
                "example_context":"Use edge.json seeded with the circular sign recipe.",
                "before":"liris photo preview-repair edge.json image before.png --points '[[48.77,36.30]]' --edge-points '[[39.75,16.25],[44.24,20.99],[40.95,53.03]]' --size 13.4 --method guided-arc --view before --if-revision 0",
                "after":"liris photo preview-repair edge.json image proposed.png --points '[[48.77,36.30]]' --edge-points '[[39.75,16.25],[44.24,20.99],[40.95,53.03]]' --size 13.4 --method guided-arc --if-revision 0",
                "apply":"liris photo repair edge.json image --points '[[48.77,36.30]]' --edge-points '[[39.75,16.25],[44.24,20.99],[40.95,53.03]]' --size 13.4 --method guided-arc --if-revision 0"
            });
            description["guided_corner"] = json!({
                "guides":"Supply source pixel coordinate pairs [vertex, visible point on first ray, visible point on second ray]. The vertex must be near the center of the dab. The other points must remain outside the dab.",
                "limits":"One dab up to 32 source pixels wide. Rays 35 through 145 degrees apart. Opaque, sufficiently contrasting, smooth faces must agree at both guides and around the brush.",
                "preview":"liris photo preview-repair corner.json image proposed.png --points '[[38,36]]' --edge-points '[[38,36],[57,36],[38,55]]' --size 14 --method guided-corner --if-revision 0",
                "apply":"liris photo repair corner.json image --points '[[38,36]]' --edge-points '[[38,36],[57,36],[38,55]]' --size 14 --method guided-corner --if-revision 0"
            });
            description["edge_repair"] = json!({
                "behavior":"Mark the interruption where it crosses one straight edge or corner. Surrounding opaque source pixels must support the same continuation. Compare the proposed pixels against the saved image, and protect any detail you intend to keep.",
                "limits":"One dab 4–32 source pixels in diameter without smoothing or guide points. Context defaults to 32 source pixels of padding. The sampled brush controls the possible changes. Source alpha and protected pixels stay exact.",
                "preview":"liris photo preview-repair edge.json image proposed.png --points '[[42.5,37.5]]' --size 16 --method edge-repair --if-revision 0",
                "source_preview":"Use --view source-before or --view source-result to compare unshaded layer pixels around the same dab. File output reports the crop's source rectangle.",
                "apply":"liris photo repair edge.json image --points '[[42.5,37.5]]' --size 16 --method edge-repair --if-revision 0"
            });
        }
        "clone" | "heal" => {
            description["exactly_one_of"] = json!(["--source", "--offset"]);
            description["behavior"] = json!(if verb == "heal" {
                photo::HEAL_BEHAVIOR
            } else {
                "Samples the source raster as it was before the stroke and composites over the unlocked target. The source defaults to the target and can be locked when used for sampling. Transparent samples and samples outside the source leave the target unchanged. Each stroke is one undoable edit. Use @selection for the active target or pass long point lists via liris photo apply PROJECT -."
            });
            description["coordinates"] = json!(
                "Points are continuous target-local pixel coordinates. Pixel centers lie at half coordinates. --source gives the source-local pixel sampled at the first point. --offset gives sample minus target. Each offset axis rounds to the nearest integer, with ties away from zero. Size is a diameter in source pixels. Spacing is a fraction of the diameter, and point pressure defaults to 1."
            );
            description["batch_example"] = json!([photo::sampled_stamp_example(verb)]);
        }
        "adjust" => {
            description["exactly_one_of"] = json!(photo::ADJUST_FLAGS);
            description["behavior"] = json!(
                "Adjusts the pixels of an unlocked image and preserves alpha. Adjustments accumulate until --reset restores the original pixels. Each command is undoable. Use @selection for the active image."
            );
            description["adjustment_examples"] = json!([
                {"kind":"exposure","stops":1},
                {"kind":"posterize","levels":8},
                {"kind":"threshold","level":128},
                {"kind":"desaturate"},
                {"kind":"invert"},
                {"kind":"reset"}
            ]);
            description["batch_example"] = json!([
                {"op":"adjust","id":"@selection","adjustment":{"kind":"exposure","stops":1}}
            ]);
        }
        "import" | "place" if workspace == Workspace::Sculpt => {
            description["behavior"] = if verb == "import" {
                json!(
                    "Opens an OBJ mesh or a GLB model as a new project. A GLB can hold many objects, and the answer has a report of what it holds and what is skipped. Use - for stdin."
                )
            } else {
                json!(
                    "Adds a model to the project as a single edit. A GLB adds its objects to the scene. An OBJ requires a project without a mesh. Use - for stdin."
                )
            };
            description["limits"] = json!({"maximum_input_bytes": OBJ_IMPORT_MAX_BYTES,"maximum_glb_input_bytes":liris::GLB_MAX_BYTES});
            description["mesh_import"] = sculpt_cli::mesh_import_help();
            description["scope"] = json!(sculpt_cli::SCOPE);
        }
        "create-texture" | "paint-texture" => {
            let help = sculpt_cli::texture_edit_help();
            let op = verb.replace('-', "_");
            description["batch_example"] = json!([help[op]]);
            description["texture_edit"] = help;
            description["texture_layers"] = sculpt_cli::texture_layer_help();
            description["limits"] = sculpt_cli::texture_limits();
        }
        "add-texture-layer"
        | "set-texture-layer"
        | "duplicate-texture-layer"
        | "remove-texture-layer"
        | "flatten-texture" => {
            let help = sculpt_cli::texture_layer_help();
            description["batch_example"] = json!([help[verb.replace('-', "_")]]);
            description["texture_layers"] = help;
        }
        "add-texture-mask"
        | "set-texture-mask"
        | "copy-texture-mask"
        | "import-texture-mask"
        | "paint-texture-mask"
        | "invert-texture-mask"
        | "invert-texture-mask-values"
        | "clear-texture-mask"
        | "remove-texture-mask"
        | "export-texture-mask" => {
            description["texture_masks"] = sculpt_cli::texture_mask_help();
            if verb != "export-texture-mask" {
                description["batch_example"] = json!([sculpt_cli::texture_mask_example(verb)]);
            }
        }
        "fill-texture-channel"
        | "paint-texture-channel"
        | "remove-texture-channel"
        | "export-texture-channel" => {
            let help = sculpt_cli::texture_channel_help();
            if verb != "export-texture-channel" {
                description["batch_example"] = json!([help[verb.replace('-', "_")]]);
            }
            description["texture_channels"] = help;
        }
        "set-texture" => {
            description["behavior"] = json!(
                "Embeds a PNG as the base color for an exact material name and a UDIM tile covered by that material. Replaces a plain texture in the selected slot. Flatten a layered texture before replacing it. Use - for PNG stdin."
            );
            description["limits"] = sculpt_cli::texture_limits();
        }
        "remove-texture" => {
            description["behavior"] = json!(
                "Removes the explicit base color texture from the selected material and UDIM tile."
            );
            description["batch_example"] =
                json!([{"op":"remove_texture","material":"Stone","tile":1001}]);
        }
        "export-texture" => {
            description["behavior"] = json!(
                "Exports the stored PNG for the selected material and tile. Use - for PNG stdout. File output refuses existing destinations."
            );
            description["file_response"] =
                json!(["revision", "output", "bytes", "material", "tile"]);
        }
        "read-physics" | "set-physics" | "clear-physics" | "bake-physics" | "sample-physics"
            if workspace == Workspace::Sculpt =>
        {
            description["physics"] = sculpt_cli::physics::help();
        }
        "read-animation" | "edit-animation" | "sample-animation"
            if workspace == Workspace::Sculpt =>
        {
            description["animation"] = sculpt_cli::animation::help();
        }
        "path-render" | "path-sequence" | "inspect-path" if workspace == Workspace::Sculpt => {
            description["settings"] = json!(liris::sculpt_lighting::SculptPathOptions::default());
            description["offline"] = json!({"set":{"offline":true},"camera_samples":8388608,
                "tiles":[64,32],"subtiles":[32,16],"subtile_work_limit":16000000,"total_work_limit":3072000000_u64,
                "recovery":"Use --checkpoint-dir for an offline still. Repeat with the same revision, camera and settings.",
                "inspect":"Use inspect-path DIRECTORY --tiles --if-revision N.",
                "cancellation":"Create the file supplied to --cancel-file. Saved tiles can be resumed."});
            description["range"] = json!({"exclusive_end":true,"maximum_frames":240,"color_profile":"sRGB","resume":"Run the same command with the same revision, range and settings to verify and reuse existing frames."});
        }
        "read-lighting" | "edit-lighting" | "set-environment" if workspace == Workspace::Sculpt => {
            description["lighting"] = sculpt_cli::lighting::help();
        }
        "import-animated-scene-glb" if workspace == Workspace::Sculpt => {
            description["animated_glb"] = sculpt_cli::animated_glb_import_help();
        }
        "export-animated-scene-glb" if workspace == Workspace::Sculpt => {
            description["animated_glb"] = sculpt_cli::animated_glb_help();
        }
        "export-scene-glb" if workspace == Workspace::Sculpt => {
            description["scene_glb"] = sculpt_cli::scene_glb_help();
        }
        "read-scene" | "edit-scene" | "object-mesh" if workspace == Workspace::Sculpt => {
            description["scene"] = json!({
                "units": "m",
                "transform": "3×4 row-major affine matrix acting on column vectors",
                "legacy_object": "object",
                "studio": "POST [PROJECT_PREFIX]/apply with revision and a sculpt_scene change",
                "operations": ["create_primitive", "create_geometry", "duplicate", "select", "rename", "collect", "transform", "reparent", "remove"],
                "primitive_example": {
                    "operations": [
                        {"action":"create_primitive","id":"base","name":"Base","unit":"cm","primitive":{"kind":"box","width":40,"height":15,"depth":30}},
                        {"action":"create_primitive","id":"top","name":"Top","unit":"cm","primitive":{"kind":"sphere","diameter":20},"local":[[1,0,0,0],[0,1,0,0.175],[0,0,1,0]]}
                    ]
                }
            });
        }
        "set-mesh" => {
            description["behavior"] = json!(
                "Sets absolute transform properties. Uniform scale and rotation pivot about the original bounds center. Rotation uses degrees and applies in X, Y, Z order before translation."
            );
            description["batch_example"] =
                serde_json::from_str::<Value>(sculpt_cli::BATCH_EXAMPLE).unwrap();
        }
        "remove-mesh" => {
            description["batch_example"] = json!([{"op":"remove_mesh"}]);
        }
        "mesh" => {
            description["behavior"] = json!(
                "Returns evaluated positions, normals, UVs, triangles, material indices, names and bounds. Indices start at zero."
            );
        }
        "read-cameras" | "add-camera" | "set-camera" | "rename-camera" | "remove-camera" => {
            description["cameras"] = sculpt_cli::camera_help();
            if verb == "set-camera" {
                for option in description["options"].as_array_mut().unwrap() {
                    option.as_object_mut().unwrap().remove("default");
                }
            }
        }
        "export" if workspace == Workspace::Sculpt => {
            description["behavior"] = json!(
                "Writes evaluated geometry as OBJ, binary glTF, standalone USD or portable USDZ. The filename extension selects the format. Textured standalone USD writes relative companion assets. Stdout defaults to raw OBJ."
            );
            description["scope"] = json!(sculpt_cli::SCOPE);
            description["file_response"] = json!(["revision", "output", "bytes", "left_out"]);
            description["glb"] = sculpt_cli::glb_help();
            description["usdz"] = sculpt_cli::usdz_help();
            description["usd"] = sculpt_cli::usd_help();
        }
        "new" if workspace == Workspace::Docs => {
            description["behavior"] = json!(
                "Creates a blank writing project with an empty paragraph list and an 816 × 1056 artboard."
            );
        }
        "import" if workspace == Workspace::Docs => {
            description["delimited_scope"] = json!(docs_cli::DELIMITED_SCOPE);
            description["xlsx_scope"] = json!(docs_cli::XLSX_SCOPE);
            description["workbook_exchange"] = workbook_cli::help();
            description["slide_import"] = docs_cli::slide_import_help();
            description["behavior"] = json!(
                "Creates a new project. Known extensions select their formats case-insensitively. Other names and stdin default to TXT. Use an explicit --format for structured input from stdin. TXT uses one paragraph per line and preserves empty and trailing lines."
            );
            description["limits"] = json!({"maximum_input_bytes": TXT_IMPORT_MAX_BYTES, "maximum_docx_input_bytes": DOCX_IMPORT_MAX_BYTES,"maximum_delimited_input_bytes":liris::DELIMITED_IMPORT_MAX_BYTES,"maximum_xlsx_input_bytes":liris::XLSX_IMPORT_MAX_BYTES});
            description["docx_scope"] = json!(docs_cli::DOCX_SCOPE);
            description["document_exchange"] = docs_cli::exchange_help();
            description["examples"] = json!([
                example.trim_end(),
                "liris docs import story.json draft.docx",
                "liris docs import story.json - --format docx",
                "liris docs import report.json field.odt",
                "liris docs import notes.json notes.rtf",
                "liris docs import archive.json archive.doc",
                "liris docs import budget.json report.csv",
                "liris docs import budget.json - --format tsv",
                "liris docs import budget.json budget.xlsx",
                "liris docs import survey.json stations.xlsm --preserve-vba",
                "liris docs import values.json stations.ods",
                "liris docs import story.json deck.pptx",
                "liris docs import story.json - --format pptx"
            ]);
        }
        "import-sheet" => {
            description["behavior"] = json!(docs_cli::IMPORT_SHEET_SCOPE);
            description["maximum_input_bytes"] = json!(liris::DELIMITED_IMPORT_MAX_BYTES);
            description["response"] = json!(["revision", "action", "sheet"]);
        }
        "preview-merge" | "merge" => {
            description["mail_merge"] = json!(docs_cli::MERGE_SCOPE);
            if verb == "preview-merge" {
                description["response"] = json!([
                    "revision",
                    "sheet",
                    "fields",
                    "records",
                    "record",
                    "row",
                    "paragraphs"
                ]);
            } else {
                description["behavior"] = json!(
                    "Defaults to all records. The .docx, .txt and .md suffixes select format case-insensitively. Use an explicit --format for stdout. File output refuses existing destinations."
                );
                description["file_response"] =
                    json!(["revision", "output", "format", "sheet", "bytes"]);
            }
        }
        "add-paragraph" => {
            description["behavior"] = json!(
                "Appends a normal paragraph by default. Use --after to insert after an existing paragraph and --style to set its style. Use --runs JSON to supply direct formatting ranges."
            );
            description["batch_example"] = json!([{"op":"add_paragraph","id":"title","text":"Morning light","style":"heading-1"}]);
        }
        "set-paragraph" => {
            description["behavior"] = json!(
                "Changes the paragraph text, style, or direct runs. --runs replaces the run list. Use [] to clear it. Text edits without --runs retain formatting on the unchanged prefix and suffix. Inserted text inherits the preceding character’s marks, or the first replaced character’s marks at the start."
            );
            description["batch_example"] =
                json!([{"op":"set_paragraph","id":"title","text":"Morning at the lake"}]);
        }
        "preview-split-column" | "split-column" => {
            description["behavior"] = json!(
                "Split a single column using one separator, with doubled quotes inside quoted fields. Fields remain literal text. Empty fields are blank cells. Omit --destination to split at the source. A separate destination must be empty and outside the source. Formulas, spills, pivot output, and table headers are protected."
            );
            if verb == "preview-split-column" {
                description["response"] = json!({"revision":"integer","source":"cell-range","destination":"cell-range","rows":[["text-field"]]});
            } else {
                description["batch_example"] = json!([{"op":"split_column","sheet":"contacts","range":"A2:A5","separator":",","destination":"C2"}]);
            }
        }
        "add-sheet" | "rename-sheet" | "remove-sheet" | "set-cell" | "set-range"
        | "clear-range" | "format-range" | "read-range" => {
            description["spreadsheet"] = docs_cli::spreadsheet_help();
            match verb {
                "add-sheet" => {
                    description["behavior"] = json!(
                        "Creates a sheet in the shared project. The display name defaults to its stable ID."
                    );
                    description["batch_example"] =
                        json!([{"op":"add_sheet","id":"budget","name":"Trip budget"}]);
                }
                "rename-sheet" => {
                    description["batch_example"] =
                        json!([{"op":"rename_sheet","id":"budget","name":"Final budget"}]);
                }
                "remove-sheet" => {
                    description["batch_example"] = json!([{"op":"remove_sheet","id":"budget"}]);
                }
                "set-cell" => {
                    description["batch_example"] =
                        json!([{"op":"set_cell","sheet":"budget","cell":"D2","input":"=B2*C2"}]);
                }
                "set-range" => {
                    description["behavior"] = json!(
                        "Writes a rectangular matrix starting at the address supplied. Use --values - for JSON on stdin. Null or empty strings clear cells."
                    );
                    description["batch_example"] = json!([{"op":"set_range","sheet":"budget","start":"A1","values":[["Item","Qty"],["Pass",3]]}]);
                }
                "format-range" => {
                    description["batch_example"] =
                        json!([docs_cli::sheet_format_help()["example"]]);
                }
                "clear-range" => {
                    description["batch_example"] =
                        json!([{"op":"clear_range","sheet":"budget","range":"A1:D4"}]);
                }
                _ => {
                    description["response"] = json!({"revision":"integer","sheet":"sheet-id","range":"cell-range","rows":[["cell-object-or-null"]],"styles":"optional-sparse-map-by-cell-address","highlights":"optional-sparse-conditional-colors-by-cell-address"});
                }
            }
        }
        "read-highlight-rules" | "add-highlight-rule" | "clear-highlight-rules" => {
            description["comparisons"] = json!([
                "greater_than",
                "greater_than_or_equal",
                "less_than",
                "less_than_or_equal",
                "equal",
                "not_equal",
                "between",
                "not_between"
            ]);
            description["behavior"] = json!(
                "Numeric rules compare calculated cells with numeric thresholds. Blanks compare as zero, text and booleans sort above numbers, and errors are skipped. Rules cover one rectangular range. New rules have first priority. Replacement keeps the chosen one-based priority. Clear removes every intersecting rule."
            );
            description["defaults"] = json!({"fill":"#FFC7CE","color":"#9C0006"});
            description["upper"] = json!(
                "Required and inclusive for between. Required for not_between, where both boundaries are excluded."
            );
            description["formula"] = json!(
                "One line up to 256 bytes beginning with =. Same-sheet individual cell references, literals, scalar arithmetic and comparisons, IF and IFERROR. References use the range's top-left as the anchor, with $ locking a row or column. TRUE or a nonzero number applies the rule. Blank, text, or errors in the final expression do not apply it. Range, sheet-qualified, external, named and spill references, and other functions are refused."
            );
            if verb == "add-highlight-rule" {
                description["batch_example"] = json!([{"op":"add_highlight_rule","sheet":"budget","rule":{"range":"B2:B8","formula":"=$A2=\"due\"","colors":{"fill":"#FFC7CE"}}}]);
                description["examples"].as_array_mut().expect("description examples").push(json!(
                    "liris docs add-highlight-rule story.json budget B2:B8 --comparison greater_than --threshold 12 --if-revision 2"
                ));
            } else if verb == "clear-highlight-rules" {
                description["batch_example"] =
                    json!([{"op":"clear_highlight_rules","sheet":"budget","range":"B2:B8"}]);
            }
        }
        "read-list-validation"
        | "read-list-validation-options"
        | "check-list-validation"
        | "set-list-validation"
        | "clear-list-validation" => {
            description["behavior"] = json!(
                "Choices match without ASCII case sensitivity. Range sources resolve calculated values in worksheet order, skip empty cells and offer error values as text. Stop rejects invalid edits, and Warn reports saved violations."
            );
        }
        "add-pivot" | "set-pivot" | "refresh-pivot" | "remove-pivot" | "read-pivot"
        | "read-pivot-details" | "show-pivot-details" => {
            description["pivot"] = docs_cli::pivot::help();
            match verb {
                "add-pivot" => {
                    description["batch_example"] = json!([{
                        "op":"add_pivot","sheet":"sales","id":"report","range":"A1:D8","at":"F2",
                        "rows":"Region","columns":"Product","values":"Sales","function":"sum"
                    }])
                }
                "set-pivot" => {
                    description["batch_example"] = json!([{
                        "op":"set_pivot","sheet":"sales","id":"report","columns":"","function":"average"
                    }])
                }
                "refresh-pivot" | "remove-pivot" => {
                    description["batch_example"] = json!([{
                        "op":verb.replace('-', "_"),"sheet":"sales","id":"report"
                    }])
                }
                "show-pivot-details" => {
                    description["batch_example"] = json!([{
                        "op":"show_pivot_details","sheet":"sales","id":"report","cell":"G4","into":"records","name":"Sales records"
                    }]);
                }
                "read-pivot-details" => {
                    description["response"] = json!({
                        "revision":"integer","sheet":"sheet-id","pivot":"pivot-id","cell":"report cell",
                        "source":"source range","headers":["calculated cell or null"],
                        "records":[{"row":"one-based source row","cells":["calculated cell or null"]}]
                    });
                }
                _ => {
                    description["response"] = json!({
                        "revision":"integer","sheet":"sheet-id","pivot":"saved report settings",
                        "rows":[["calculated cell object or null"]]
                    })
                }
            }
        }
        "add-table" | "set-table" | "remove-table" | "read-table" => {
            description["table"] = docs_cli::table::help();
            match verb {
                "add-table" => {
                    description["batch_example"] = json!([{
                        "op":"add_table","sheet":"budget","id":"expenses","range":"A1:C5","name":"Expenses"
                    }])
                }
                "set-table" => {
                    description["batch_example"] = json!([{
                        "op":"set_table","sheet":"budget","id":"expenses","banded_rows":false,"first_column":true
                    }])
                }
                "remove-table" => {
                    description["batch_example"] = json!([{
                        "op":"remove_table","sheet":"budget","id":"expenses"
                    }])
                }
                _ => {
                    description["response"] = json!({
                        "revision":"integer","sheet":"sheet-id","table":"table settings with resolved columns",
                        "rows":[["calculated cell object or null"]]
                    })
                }
            }
        }
        "add-chart" | "set-chart" | "remove-chart" | "read-chart" | "export-chart" => {
            description["chart"] = docs_cli::chart::help();
            match verb {
                "add-chart" => {
                    description["batch_example"] = json!([{
                        "op":"add_chart","sheet":"budget","id":"trend","range":"A1:C5"
                    }])
                }
                "set-chart" => {
                    description["batch_example"] = json!([{
                        "op":"set_chart","sheet":"budget","id":"trend","kind":"line"
                    }])
                }
                "remove-chart" => {
                    description["batch_example"] = json!([{
                        "op":"remove_chart","sheet":"budget","id":"trend"
                    }])
                }
                "read-chart" => {
                    description["response"] = json!({
                        "revision":"integer","sheet":"sheet-id","chart":"chart settings",
                        "categories":["label"],"series":[{"name":"label","values":["number or null"]}]
                    })
                }
                _ => {
                    description["file_response"] =
                        json!(["revision", "sheet", "chart", "output", "bytes"])
                }
            }
        }
        "preview-outline" | "import-outline" => {
            description["slide_outline"] = docs_cli::outline_help()
        }
        "render-slide" => description["slide_render"] = docs_cli::slide_render_help(),
        "read-print-layout"
        | "edit-print-layout"
        | "render-print-page"
        | "export-print-layout"
        | "export-print-template"
        | "import-print-template" => {
            let help = photo::print_layout::help();
            if verb == "edit-print-layout" {
                description["batch_example"] =
                    json!([{"op":"edit_photo_print","edit":help["add_cell"]}]);
                description["revision_behavior"] =
                    json!("Saves one undoable layout edit and returns the saved geometry.");
            }
            description["photo_print_layout"] = help;
        }
        "preview-contact-sheet" | "export-contact-sheet" => {
            description["photo_contact_sheet"] = photo::contact_sheet::help();
        }
        "preview-slides" | "export-slides" if workspace == Workspace::Photo => {
            description["photo_slides"] = photo::slides::help();
        }
        "export-slides" => description["slide_export"] = docs_cli::slide_export_help(),
        "set-slide-footer" => {
            description["behavior"] = json!(
                "Sets the entire deck footer. Use empty text to clear the footer line. Automatic numbers follow deck order, including hidden slides, and skip-title applies to title layouts. A filtered PowerPoint export numbers its own slide sequence."
            );
            description["batch_example"] = json!([{"op":"set_slide_footer","footer":{"text":"Field notes","numbers":true,"skip_title":true}}]);
        }
        "slides" | "add-slide" | "set-slide" | "duplicate-slide" | "move-slide"
        | "remove-slide" | "set-slide-theme" => {
            description["slides"] = docs_cli::slide_help();
            description["behavior"] = json!(match verb {
                "slides" =>
                    "Reads all slides and speaker notes by default. Use --visible to exclude hidden slides and omit speaker notes.",
                "add-slide" => "Appends a new slide or inserts it after the specified slide.",
                "set-slide" =>
                    "Updates only the supplied slide fields. Use empty text to clear a text field.",
                "duplicate-slide" =>
                    "Copies a slide immediately after the source and retains its original link destinations.",
                "move-slide" => "Moves a slide to its zero-based final position.",
                "remove-slide" =>
                    "Removes the slide, its speaker notes and incoming slide jumps in one undoable edit. Reports the number of incoming jumps removed.",
                _ => "Changes the theme for the entire deck.",
            });
        }
        "format-text" => {
            description["behavior"] = json!(
                "Changes the specified direct marks in the half-open range. Use --clear true by itself to restore inherited formatting on that range. An edit requires at least one mark or --clear true."
            );
            description["mutually_exclusive"] =
                json!({"--clear":["--bold","--italic","--underline","--strike"]});
            description["batch_example"] =
                json!([{"op":"format_text","id":"title","start":0,"end":5,"bold":true}]);
        }
        "move-paragraph" => {
            description["behavior"] = json!("Moves a paragraph to its zero-based final index.");
            description["batch_example"] = json!([{"op":"move_paragraph","id":"title","index":0}]);
        }
        "remove-paragraph" => {
            description["batch_example"] = json!([{"op":"remove_paragraph","id":"title"}]);
        }
        "export" if workspace == Workspace::Docs => {
            description["delimited_scope"] = json!(docs_cli::DELIMITED_SCOPE);
            description["xlsx_scope"] = json!(docs_cli::XLSX_SCOPE);
            description["workbook_exchange"] = workbook_cli::help();
            description["delimited_limits"] =
                json!({"maximum_cells":liris::GRID_MAX_CELLS,"maximum_bytes":MAX_FILE_BYTES});
            description["behavior"] = json!(
                "Select an editable document, workbook, plain text, sheet values or report PDF format by suffix. TXT and Markdown omit direct inline marks on ordinary documents. Use --sheet with CSV or TSV. XLSX exports the entire workbook. Use - and an explicit --format for stdout. File output refuses existing destinations."
            );
            description["docx_scope"] = json!(docs_cli::DOCX_SCOPE);
            description["document_exchange"] = docs_cli::exchange_help();
            description["examples"] = json!([
                example.trim_end(),
                "liris docs export story.json story.docx --format docx",
                "liris docs export report.json field.odt",
                "liris docs export notes.json notes.rtf",
                "liris docs export report.json field.pdf",
                "liris docs export budget.json report.csv --sheet sheet-1",
                "liris docs export budget.json - --format tsv",
                "liris docs export budget.json budget.xlsx",
                "liris docs export survey.json stations.xlsm --preserve-vba"
            ]);
            description["file_response"] = json!(["revision", "output", "format", "bytes"]);
        }
        "new" if workspace == Workspace::Audio => {
            description["behavior"] = json!(
                "Creates a blank shared project. The artwork dimensions default to 1920 by 1080. The first sequencer edit creates an audio session at 48 kHz when no session exists."
            );
        }
        "import" | "place" if workspace == Workspace::Audio => {
            let recordings = "Mono or stereo signed PCM16, signed PCM24, or IEEE float32 WAV or AIFF/AIFF-C, or mono or stereo PCM16 or PCM24 FLAC, at 44.1 or 48 kHz";
            description["format"] = if verb == "import" {
                json!(format!("{recordings}, or Standard MIDI"))
            } else {
                description["batch_example"] = json!([{"op":"place_clip","id":"voice","path":"voice.wav","start":4800,"track":"dialogue","fade_in":480}]);
                json!(recordings)
            };
            description["aiff"] = audio::aiff_help();
            description["flac"] = audio::flac_help();
            description["aac"] = audio::aac_help();
            description["bwf"] = audio::bwf_help();
            description["limits"] = json!({
                "maximum_input_bytes": WAV_IMPORT_MAX_BYTES,
                "maximum_endpoint": AUDIO_MAX_END,
                "maximum_clips": AUDIO_MAX_CLIPS
            });
            description["behavior"] = if verb == "import" {
                json!(
                    "Creates a new project with an empty 1920 × 1080 artboard. Recordings start at sample frame zero. MIDI creates editable patterns and uses the source tempo."
                )
            } else {
                json!(
                    "Places a clip at the given sample frame. The input must match the project's sample rate if one is set."
                )
            };
        }
        "move-clip" => {
            description["behavior"] =
                json!("Changes the clip start while retaining its source offset and length.");
            description["batch_example"] = json!([{"op":"move_clip","id":"voice","start":2400}]);
        }
        "trim-clip" => {
            description["behavior"] = json!(
                "Updates both absolute timeline boundaries while preserving the source alignment. Start is inclusive and end is exclusive."
            );
            description["batch_example"] =
                json!([{"op":"trim_clip","id":"voice","start":3600,"end":12000}]);
        }
        "split-clip" => {
            description["behavior"] = json!(
                "Splits at an absolute sample frame strictly inside the clip. The left clip keeps its ID and fade-in. The right clip gets NEW_ID and keeps the fade-out. Both retain the source and gain."
            );
            description["batch_example"] =
                json!([{"op":"split_clip","id":"voice","new_id":"tail","at":8200}]);
        }
        "fade-clip" => {
            description["behavior"] = json!(
                "Sets a fade-in or fade-out in samples. A length of zero clears that side. The fade is capped at clip length, and overlapping fades multiply."
            );
            description["batch_example"] =
                json!([{"op":"fade_clip","id":"voice","side":"in","length":2400,"shape":"linear"}]);
        }
        "set-clip" => {
            description["behavior"] =
                json!("Changes gain, mute, or lock. A locked clip accepts an unlock by itself.");
            description["batch_example"] =
                json!([{"op":"set_clip","id":"voice","gain_db":-6,"muted":false}]);
        }
        "remove-clip" => {
            description["batch_example"] = json!([{"op":"remove_clip","id":"voice"}]);
        }
        "bounce" if workspace == Workspace::Video => {
            description["behavior"] = json!(
                "Mixes project audio into stereo WAV for an inclusive zero-based video frame range. Omitted bounds use the full timeline. Requires a saved timeline and audio session. Uses the stored frame rate, with silence outside clips. Use - for WAV bytes on stdout."
            );
            description["file_response"] = json!([
                "revision",
                "output",
                "bytes",
                "from",
                "to",
                "start",
                "end",
                "sample_rate"
            ]);
            description["sample_range"] =
                json!("The reported sample start is inclusive and end is exclusive.");
            description["limits"] = json!({"maximum_sample_endpoint": AUDIO_MAX_END, "maximum_output_bytes": MAX_FILE_BYTES, "maximum_output_sample_frames_by_bit_depth":audio::depth_frame_limits()});
        }
        "bounce" => {
            description["aiff"] = audio::aiff_help();
            description["flac"] = audio::flac_help();
            description["aac"] = audio::aac_help();
            description["mastering"] = json!({
                "loudness":"Brings the integrated loudness of the range to this value. -14 is usual for online video, -16 for speech and -23 for European broadcast.",
                "true_peak":"A look-ahead limiter keeps the true peak below this value. AAC can add up to about 1 dB, so use -2 or lower for M4A.",
                "report":"mastering.lufs and true_peak_db are measured on the result. largest_reduction_db says how much the limiter lowers the loudest peak. Read mastering.warnings.",
                "stems":"export-stems accepts the same two options. Each stem gets the gain of the complete mix, so that the stems still add up to the mastered mix."
            });
            description["bwf"] = audio::bwf_help();
            description["behavior"] = json!(
                "Mixes clips into stereo WAV, AIFF, FLAC or Broadcast Wave. Range boundaries are integer sample frames with an inclusive start and exclusive end. Defaults are zero and the last clip end. Explicit ranges may include tail silence. Use - for raw bytes on stdout."
            );
            description["limits"] = json!({"maximum_endpoint": AUDIO_MAX_END, "maximum_output_bytes": MAX_FILE_BYTES, "maximum_output_sample_frames_by_bit_depth":audio::depth_frame_limits()});
        }
        "import" if workspace == Workspace::Video => {
            description["quicktime_import"] = video::movie_import::help();
            description["otio_import"] = video::movie_import::otio_import_help();
            description["timeline_import"] = video::movie_import::timeline_import_help();
            description["examples"].as_array_mut().unwrap().extend([
                json!("liris video import scene.json footage.otio.zip"),
                json!("liris video import scene.json - --format otio"),
                json!("liris video import scene.json nested.fcpxml.zip --allow-loss"),
                json!("liris video import scene.json - --format fcpxml"),
            ]);
        }
        "import" | "place" if workspace == Workspace::Photo => {
            description["format"] = json!(
                "Any static PNG, or an 8-bit grayscale or three-channel JPEG. Colors become sRGB"
            );
            description["jpeg"] = json!({"scope":photo::JPEG_SCOPE,"maximum_input_bytes":liris::JPEG_IMPORT_MAX_BYTES});
            description["examples"]
                .as_array_mut()
                .unwrap()
                .push(if verb == "import" {
                    json!("liris photo import drawing.json scan.jpg --id scan")
                } else {
                    json!("liris photo place drawing.json scan - --x 12 --y 6 --format jpeg")
                });
            description["limits"] = json!({
                "maximum_input_bytes": PNG_IMPORT_MAX_BYTES,
                "maximum_width": PNG_MAX_DIMENSION,
                "maximum_height": PNG_MAX_DIMENSION,
                "maximum_pixels": PNG_MAX_PIXELS
            });
            description["behavior"] = if verb == "import" {
                json!(
                    "Creates a revision-zero project from PNG, JPEG, OpenRaster, PSD or PSB. Filename suffixes are case-insensitive. Stdin defaults to PNG. Use --format to select a different stdin format. The destination must be new."
                )
            } else {
                json!(
                    "Embeds an image at document coordinates and selects the new layer. Placement is one undoable edit. A .jpg or .jpeg suffix selects JPEG case-insensitively. Use --format jpeg for JPEG stdin."
                )
            };
            if verb == "import" {
                description["openraster"] =
                    json!({"scope":photo::ORA_SCOPE,"maximum_input_bytes":ORA_MAX_BYTES});
                description["photoshop"] = json!({
                    "scope":photo::PHOTOSHOP_SCOPE,"maximum_input_bytes":liris::PHOTOSHOP_MAX_BYTES,
                    "maximum_width": PNG_MAX_DIMENSION,"maximum_height":PNG_MAX_DIMENSION,
                    "maximum_pixels_per_layer":PNG_MAX_PIXELS
                });
                description["examples"].as_array_mut().unwrap().extend([
                    json!("liris photo import drawing.json drawing.ora"),
                    json!("liris photo import drawing.json - --format ora"),
                    json!("liris photo import drawing.json drawing.psd"),
                    json!("liris photo import drawing.json - --format psb"),
                ]);
            }
        }
        "set-keep-area" => {
            let help = video::keep_area_help();
            description["batch_example"] = json!([help["example"]]);
            description["keep_area"] = help;
            description["selection_alias"] = json!("@selection");
        }
        "set-onion" => {
            description["behavior"] = json!(
                "Toggles inclusion in onion previews by default. Explicit --enabled sets inclusion. --solo isolates the layer or restores inclusion for eligible layers when it is already solo."
            );
            description["mutually_exclusive"] = json!(["--enabled", "--solo"]);
            description["selection_alias"] = json!("@selection");
            description["batch_example"] = json!([video::onion::help()["set_example"]]);
        }
        "onion" => {
            description["onion"] = video::onion::help();
        }
        "set-timeline" => {
            description["behavior"] = json!(
                "Sets the project frame rate and total frame count. FPS accepts a number or an integer fraction such as 30000/1001. The receipt includes the rational movie clock derived from the saved numeric rate."
            );
            description["batch_example"] = json!([{"op":"set_timeline","fps":12,"frames":24}]);
            description["examples"].as_array_mut().unwrap().push(json!(
                format!("liris {} set-timeline scene.json --fps 30000/1001 --frames 240 --if-revision 3", workspace.name())
            ));
        }
        "place-mov" => {
            description["quicktime_placement"] = video::movie_import::placement_help();
        }
        "place-sequence" => {
            description["sequence"] = video::sequence::help();
            description["directory_scope"] = json!(
                "Reads only regular PNG files directly in the directory. Does not traverse subdirectories or follow symbolic links."
            );
            description["revision_behavior"] =
                json!("Places and selects one layer in one undoable edit.");
        }
        "link" | "unlink" => {
            let link = video::link_help();
            description["batch_example"] = json!([link[verb]]);
            description["selection_alias"] = json!("@selection");
        }
        "lanes" => {
            description["timeline_lanes"] = video::lanes_help();
            description["tracks"] = video::tracks::help();
        }
        "seek" => {
            description["navigation"] = video::navigation::help();
            description["revision_behavior"] = json!(
                "Reads one saved revision and leaves the current playhead, selection and project history unchanged."
            );
            description["response"] = json!({
                "revision":"integer","from":"position","target":"resolved target kind",
                "frame":"target position","preview_frame":"playable frame at the target",
                "frames":"timeline length","fps":"frames per second","tracks":["searched track ID"],
                "matches":[{"id":"clip ID","kind":"video or audio","track":"track ID",
                    "edge":"start or end","start":"inclusive frame","end":"exclusive position"}]
            });
            description["examples"] = json!([
                "liris video seek scene.json --from 12 --to next-edit --track video-1 --if-revision 7",
                "liris video seek scene.json --from 3 --to clip-end --clip video:picture",
                "liris video seek scene.json --from 18 --to previous-edit-all"
            ]);
        }
        "save-tracks" | "add-track" | "set-track" | "remove-track" | "move-to-track" => {
            let tracks = video::tracks::help();
            description["batch_example"] = json!([tracks["batch_examples"][verb]]);
            description["tracks"] = tracks;
            if workspace == Workspace::Audio && verb == "save-tracks" {
                description["batch_example"] = json!([{"op":"save_audio_tracks"}]);
            }
        }
        "slip" | "roll" | "slide" | "ripple" | "preview-edit" => {
            let cut = video::cut_help();
            if verb == "preview-edit" {
                description["span_preview"] = video::span_preview_help();
                description["track_output"] = video::tracks::help()["output_examples"].clone();
                description["behavior"] = json!(
                    "Previews slip, roll, slide, ripple, retime_clip, move_span or set_span without changing the project. Cut previews return requested and clamped deltas. Retime previews report exact picture, audio and timeline changes. Span previews report key shifts. Add --if-revision to check a saved revision."
                );
            } else {
                let behavior = match verb {
                    "ripple" => {
                        "Trims or extends one sequence edge and shifts eligible later timed layers and audio by the duration change."
                    }
                    "slip" => {
                        "Shifts the source in and out frames together while the layer's timeline span and keys stay fixed."
                    }
                    "roll" => {
                        "Moves the shared cut between adjacent layers while their outside edges and source origins stay fixed."
                    }
                    _ => {
                        "Moves the middle layer, its source origin and its keys together. Adjusts the two adjacent cuts and preserves the outside edges."
                    }
                };
                description["behavior"] = json!(behavior);
                description["batch_example"] = json!([cut[verb]]);
            }
            description["cut_edit"] = cut;
        }
        "set-span" | "clear-span" | "move-span" | "split-layer" => {
            let (example, behavior) = match verb {
                "set-span" => (
                    "set_example",
                    "Sets the active frame span on an unlocked layer. Existing keys are preserved.",
                ),
                "clear-span" => (
                    "clear_example",
                    "Clears a span and preserves keys. Ordinary layers become active throughout the timeline. Sequences restore their available footage within the timeline.",
                ),
                "move-span" => (
                    "move_example",
                    "Shifts an unlocked layer’s span and its keys by the same number of frames. The span and every key must remain within the timeline.",
                ),
                _ => (
                    "split_example",
                    "Splits an unlocked root layer at a frame strictly inside its span. The halves are adjacent and retain the same keys. The later half takes the new ID and becomes selected.",
                ),
            };
            if matches!(verb, "move-span" | "set-span") {
                description["span_preview"] = video::span_preview_help();
            }
            let timing = video::span_help();
            description["timing"] = timing["frames"].clone();
            description["visibility"] = timing["visibility"].clone();
            description["behavior"] = json!(behavior);
            description["selection_alias"] = json!("@selection");
            description["batch_example"] = json!([timing[example]]);
        }
        "retime-clip" => {
            description["behavior"] = json!(
                "Changes constant clip speed with frame sampling. The current source trim becomes the retimed window. Linked sound follows speed and changes pitch by default. With ripple disabled, other clips keep their positions and the timeline grows if needed."
            );
            description["limits"] = json!({"minimum_percent":1,"maximum_percent":1000,"decimal_places":2,"maximum_frames":liris::SEQUENCE_MAX_FRAMES});
            description["audio"] = json!(
                "Linked PCM follows the speed and direction. Both audio modes use the selected half-open source range. Broadcast Wave time references and variable rate are unsupported."
            );
            description["preserve_pitch"] = json!({
                "default":false,
                "minimum_percent":50,
                "maximum_percent":200,
                "behavior":"Preserves the pitch of linked audio at a constant rate, in either direction. The render uses the original selected soundtrack. Very short windows have fewer opportunities for waveform alignment."
            });
            description["duration"] = json!({
                "round-up":"Includes a partial final frame. This is the default for footage without a saved duration mode.",
                "whole-frames":"Uses complete output frames with a one-frame minimum. Linked audio fits the shared timeline sample boundaries. When the minimum applies, audio fits the frame using only the selected source.",
                "preview":"Reports requested speed and unrounded duration, output frames, source bounds, the one-frame minimum, and linked sample count. Omit duration to retain the saved mode."
            });
            description["interchange"] = json!(
                "Timeline interchange contains sampled picture frames and rendered linked PCM. Speed remains editable in the native project."
            );
            description["ripple"] = json!({
                "default":false,
                "behavior":"Moves later spans, their keys and audio from the original end of the edited clip by its duration change. Locked and sync-excluded tracks stay fixed, except the unlocked edited track and its linked sound track. Overlaps and split linked pairs are rejected.",
                "preview":"Use preview-edit with the proposed change and --if-revision. Layers use frames and audio ranges use sample frames."
            });
            description["batch_example"] = json!([{"op":"retime_clip","id":"shot","rate":50,"reverse":false,"ripple":true,"preserve_pitch":true}]);
        }
        "set-key" => {
            description["minimum_edit_options"] = json!(1);
            description["mutually_exclusive"] = json!(["--ease", "--easing"]);
            description["easing"] = video::easing_help();
            description["easing"]["position_points"] = json!({
                "channels":"All except shape","number_of_interior_points":[1,8],
                "time":"Strictly increasing finite times inside (0, 1)",
                "progress":[-1,2],"endpoints":[[0,0],[1,1]],
                "interpolation":"Linear between points unless explicit Bézier handles are present. Progress outside 0 to 1 overshoots.",
                "handles":{
                    "optional":true,
                    "wire":"handles contains one [[out-time,out-progress],[in-time,in-progress]] pair per segment, in order",
                    "coordinates":"Absolute normalized time and progress. In each segment: left time ≤ outgoing time ≤ incoming time ≤ right time.",
                    "progress":[-1,2],
                    "behavior":"Handles are independently editable. A join is smooth when its incoming and outgoing tangents align.",
                    "example":{"x":{"points":[[0.5,1.25]],"handles":[[[0.18,0.32],[0.35,1.05]],[[0.66,1.48],[0.84,1.12]]]}}
                },
                "revision":"Pass --if-revision N when saving the curve.",
                "example":{"x":{"points":[[0.5,1.25],[0.9,1.02]]}}
            });
            if let Some(examples) = description["examples"].as_array_mut() {
                examples.push(json!(format!("liris {} set-key scene.json badge --frame 3 --easing '{{\"x\":{{\"points\":[[0.5,1.25]]}}}}' --if-revision 5",workspace.name())));
            }

            description["shape_key"] = video::shape_key_help();
            description["keep_area"] = video::keep_area_help();
            description["key_properties"] = json!(
                video::KEY_PROPERTIES
                    .iter()
                    .map(|name| format!("--{name}"))
                    .collect::<Vec<_>>()
            );
            description["behavior"] = json!(
                "Sets or merges properties on a zero-based frame. Positions use layer coordinates before the existing transform. Each channel uses the current key’s easing until its next key. Linear is the default. Before the first key and after the last key, values hold. Other channels use the base layer values."
            );
            description["motion"] = json!({
                "rotation":"Unwrapped clockwise degrees. Default 0.",
                "scale":"Signed ratios, where 1 is native size and 0 hides the sampled layer.",
                "anchor":"Local offsets from the sampled x and y. Defaults to half the layer width and height.",
                "order":"Scale then rotate around the anchor, then apply the existing base transform."
            });
            description["groups"] = json!(
                "ID can be a group: the whole group moves, turns, scales and fades as one. X and y are then offsets from its saved place (0 without a key), and the anchor is a point in the coordinates of its members (the centre of the group without a key). Groups have no shape keys."
            );
            description["batch_example"] = json!([
                {"op":"set_key","id":"badge","frame":3,"x":8,"y":12,"opacity":1,"easing":{"x":"ease-in","y":"hold"}},
                {"op":"set_key","id":"badge","frame":15,"rotation":90,"scale_x":-1,"scale_y":1,"anchor_x":8,"anchor_y":6},
                video::shape_key_help()["set_example"]
            ]);
        }
        "remove-key" => {
            description["shape_key"] = video::shape_key_help();
            description["behavior"] = json!(
                "Removes the whole key at the frame unless --property names one channel. Scale and anchor property names accept hyphens or underscores. Removing a channel also removes its easing."
            );
            description["batch_example"] = json!([
                {"op":"remove_key","id":"badge","frame":15,"property":"scale_x"},
                video::shape_key_help()["remove_example"]
            ]);
        }
        "set-motion-path" | "clear-motion-path" | "set-guide" | "detach-motion-guide" => {
            let help = video::motion_path_help();
            let operation = verb.replace('-', "_");
            description["batch_example"] = json!([help[operation]]);
            description["motion_path"] = help;
            description["selection_alias"] = json!("@selection");
        }
        "add-hint" | "move-hint" | "remove-hint" | "clear-hints" => {
            let help = video::hint_help();
            let operation = verb.replace('-', "_");
            description["batch_example"] = json!([help[operation]]);
            description["shape_hints"] = help;
            description["selection_alias"] = json!("@selection");
        }
        "sample" => {
            description["keep_area"] = video::keep_area_help();
            description["motion_path"] = video::motion_path_help();
            description["sequence_assets"] = video::sequence::asset_help();
            description["behavior"] = json!(
                "Returns the evaluated layer properties along with timeline metadata, frame, and revision. A layer with transform keys also reports its sampled rotation, scale_x, scale_y, anchor_x, and anchor_y in motion. Requires an existing timeline and a frame below its frame count."
            );
        }
        "inspect" if workspace.supports_timeline() => {
            description["behavior"] = json!(
                "Shows the base layer properties and any stored timeline keys. Use sample to evaluate a frame."
            );
        }
        "set-mesh-map" | "remove-mesh-map" | "export-mesh-map" => {
            let help = sculpt_cli::mesh_map_help();
            if verb == "remove-mesh-map" {
                description["batch_example"] = help["batch_example"].clone();
            }
            description["mesh_maps"] = help;
        }
        "fit-camera" => {
            description["behavior"] = json!(
                "Suggests a fitted native mesh PNG camera without editing the project. Bounds are continuous pixels in left, top, right, bottom order. The fit preserves yaw, pitch and projection. With --object only that visible object is fitted, using the full scene's camera coordinates. Save the returned pose with add-camera or set-camera and the returned revision."
            );
            description["requires_revision"] = json!(true);
        }
        "bake" => description["bake"] = sculpt_cli::bake_help(),
        "render" if workspace == Workspace::Sculpt => {
            description["material_preview"] = sculpt_cli::material_preview_help();
            description["behavior"] = json!(
                "Renders the saved mesh as a PNG. The camera and saved mesh transform apply to mesh views. Color shows unlit base colors and shaded uses standard lighting. Material uses physically based studio lighting. Roughness and metallic show the isolated scalar channels in unlit grayscale. The UV view uses UV coordinates and zoom. Use - to write raw PNG bytes to stdout. File output refuses existing destinations."
            );
            description["limits"] = json!({
                "maximum_width": SCULPT_PNG_MAX_DIMENSION,
                "maximum_height": SCULPT_PNG_MAX_DIMENSION,
                "maximum_pixels": SCULPT_PNG_MAX_PIXELS
            });
            description["file_response"] = json!([
                "revision",
                "output",
                "bytes",
                "width",
                "height",
                "view",
                "projection"
            ]);
        }
        "render" => {
            description["behavior"] = json!(
                "Renders the first artboard or --board ID. PNG uses straight RGBA8. Fractional dimensions are multiplied by scale before rounding to the nearest pixel, with halves rounded up. PNG defaults to a transparent background. An opaque background uses #RRGGBB. Use - for image bytes on stdout. A file export refuses existing destinations."
            );
            description["limits"] = json!({
                "maximum_width": PNG_MAX_DIMENSION,
                "maximum_height": PNG_MAX_DIMENSION,
                "maximum_pixels": PNG_MAX_PIXELS,
                "maximum_raster_surface_bytes": PNG_MAX_SURFACE_BYTES,
                "maximum_png_bytes": MAX_FILE_BYTES,
            });
            description["file_response"] = json!(["revision", "output", "bytes", "scale"]);
            description["jpeg"] = json!({
                "behavior":"Use a .jpg or .jpeg suffix, case-insensitively, or set --format jpeg or jpg. JPEG flattens to opaque RGB over white by default. Set --background for another color. --quality controls JPEG encoding. Animation options require an animated format.",
                "quality":jpeg_cli::quality_info(),
                "maximum_bytes":liris::JPEG_MAX_BYTES,
                "file_response":["revision","output","bytes","scale","format","quality"]
            });
            description["examples"]
                .as_array_mut()
                .unwrap()
                .push(json!(format!(
                    "liris {namespace} render drawing.json - --format jpeg --quality 85"
                )));
            if workspace == Workspace::Video {
                description["quicktime"] = video::quicktime::help();
                description["mp4"] = video::quicktime::mp4_help();
                description["prores"] = video::quicktime::prores_help();
                description["examples"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("liris video render scene.json movie.mp4"));
                description["examples"].as_array_mut().unwrap().push(json!(
                    "liris video render scene.json draft.mp4 --scale 0.5 --step 2"
                ));
                description["examples"].as_array_mut().unwrap().push(json!(
                    "liris video render scene.json shot.png --format contact-sheet --from 0 --to 119"
                ));
                description["examples"].as_array_mut().unwrap().push(json!(
                    "liris video render scene.json movie.mov --from 4 --to 15 --quality 85 --audio none"
                ));
                description["examples"].as_array_mut().unwrap().push(json!(
                    "liris video render scene.json transparent.mov --format prores --prores-profile 4444 --alpha true --from 0 --to 23"
                ));
            }
            if workspace.supports_timeline() {
                description["sprite_sheet"] = video::sprite_sheet::help();
                description["contact_sheet"] = video::contact_sheet::help();
                description["lottie"] = video::lottie::help();
                description["frame_behavior"] = json!(
                    "The default renders the base artwork. Supply --frame N to evaluate an existing timeline at a zero-based frame below the frame count."
                );
                description["animation_behavior"] = json!(
                    "Use an .apng, .gif or .webp suffix (case insensitive) or set --format apng, gif, webp or sequence. Use --from and --to for an inclusive zero-based range. Each frame uses the same fractional dimension rounding as PNG. APNG, GIF and WebP use --loop for total plays, with 0 repeating forever. Use - for animated image bytes on stdout. Sequences require a new directory and use one-based filenames such as frame_00001.png."
                );
                description["movies_and_sequences"] = json!(
                    "MP4, ProRes and PNG sequences have no limit of length. Motion JPEG MOV files and every movie on stdout end at 32 MiB. Long renders report progress as JSON lines on stderr, about every 10 seconds."
                );
                description["animation_limits"] = json!({
                    "applies_to": ["apng", "gif", "webp", "sprite-sheet", "lottie"],
                    "maximum_frames": ANIMATION_MAX_FRAMES,
                    "maximum_total_pixels": ANIMATION_MAX_PIXELS,
                    "maximum_apng_bytes": APNG_MAX_BYTES,
                    "maximum_gif_bytes": liris::GIF_MAX_BYTES,
                    "maximum_gif_playback_fps": liris::GIF_MAX_FPS,
                    "maximum_gif_plays": liris::GIF_MAX_LOOPS,
                    "maximum_webp_bytes": liris::WEBP_MAX_BYTES,
                    "maximum_webp_plays": liris::WEBP_MAX_LOOPS
                });
                description["webp"] = json!({
                    "behavior":"Lossless straight RGBA with exact replacement of changed pixels, including transparent pixels. Consecutive identical frames share one stored hold. Timing rounds cumulative boundaries to milliseconds from the start of the export.",
                    "direction":"Forward, reverse or ping-pong. The reverse leg omits both endpoints.",
                    "file_response":["frames","stored_frames","duration_ms","direction","loop","revision","output","bytes"]
                });
                description["gif_behavior"] = json!(
                    "GIF stores one image per source frame, with cumulative timing rounded to centiseconds. Timing uses at least two centiseconds per frame, so timelines above 50 fps play at 50 fps with all source frames included. File metadata reports that effective rate. Up to 65536 total plays are supported. On transparent backgrounds alpha below 128 becomes transparent. A supplied #RRGGBB background produces opaque frames."
                );
                description["examples"].as_array_mut().unwrap().extend([
                    json!(format!("liris {namespace} render scene.json frame.png --frame 9")),
                    json!(format!("liris {namespace} render scene.json animation.png --format apng --loop 0")),
                    json!(format!("liris {namespace} render scene.json animation.gif --format gif --from 6 --to 9 --loop 2")),
                    json!(format!("liris {namespace} render scene.json animation.webp --from 6 --to 9 --loop 2 --direction ping-pong --if-revision 1")),
                    json!(format!("liris {namespace} render scene.json frames --format sequence --from 6 --to 9")),
                    json!(format!("liris {namespace} render scene.json sprites.png --format sprite-sheet --columns 4 --padding 2")),
                    json!(format!("liris {namespace} render scene.json animation.json --format lottie --lottie-mode frames")),
                ]);
            }
        }
        "apply" => {
            description["commands"] = json!({
                "rule":"Each command that changes the project works in a batch too. Write its name as op, with underscores, and its arguments and options by name. The object of the command is id. Paths start at the folder where you run the command.",
                "examples":[
                    {"op":"add_text","id":"title","text":"Tide charts","font_file":"captions.ttf","x":16,"y":24,"size":32},
                    {"op":"add_live_effect","id":"title","kind":"outline","width":4,"color":"#ffffff"},
                    {"op":"transform","id":"title","translate":[10,20]}
                ],
                "errors":"An error gives the number of the change, its op and its ID. The answer lists up to 10 errors that do not depend on each other. Nothing is saved."
            });
            description["pictures"] = json!({
                "example":{"op":"place_image","id":"hero","source":"hero.png","x":0,"y":0,"width":640},
                "source":"A PNG or JPEG file, read from the folder where you run the command. The project keeps a copy. Many layers with the same file share its pixels.",
                "size":"Native size without width and height. With one of them the other follows.",
                "inside_a_composition":"Place the pictures, then add a precompose change with their IDs to the same batch."
            });
            description["operations"] = Value::from(vec![
                "place_image",
                "create",
                "select",
                "move",
                "move_point",
                "set",
                "duplicate",
                "delete",
                "reorder",
                "group",
                "ungroup",
                "transform",
                "clip",
                "unclip",
                "adjust",
                "paint",
                "add_mask",
                "set_mask",
                "remove_mask",
                "apply_mask",
                "clone",
                "heal",
                "repair",
                "add_raster",
                "boolean",
                "add_text",
                "text_on_path",
                "set_text",
                "save_tracks",
                "add_track",
                "set_track",
                "remove_track",
                "move_to_track",
                "outline_text",
                "outline_stroke",
                "edit_path_endpoints",
                "add_photo",
                "set_photo",
                "remove_photo",
                "place_photo",
                "develop_photo",
                "import_xmp",
                "add_album",
                "set_album",
                "remove_album",
                "include_photo",
                "exclude_photo",
                "save_filter",
                "remove_filter",
                "add_font_collection",
                "set_font_collection",
                "remove_font_collection",
                "add_font",
                "remove_font",
                "add_board",
                "set_board",
                "remove_board",
                "reorder_board",
                "fit_board",
                "set_frame",
                "clear_frame",
                "set_frame_item",
                "clear_frame_item",
                "set_interaction",
                "clear_interaction",
                "set_prototype_boolean",
                "clear_prototype_boolean",
                "add_color",
                "import_colors",
                "set_color",
                "remove_color",
                "bind_color",
                "unbind_color",
                "add_color_mode",
                "rename_color_mode",
                "remove_color_mode",
                "use_color_mode",
                "align",
                "distribute",
                "set_timeline",
                "set_onion",
                "set_keep_area",
                "set_key",
                "set_span",
                "set_clip_label",
                "clear_span",
                "move_span",
                "split_layer",
                "link",
                "unlink",
                "slip",
                "ripple",
                "roll",
                "slide",
                "remove_key",
                "add_hint",
                "move_hint",
                "remove_hint",
                "clear_hints",
                "set_motion_path",
                "clear_motion_path",
                "move_clip",
                "trim_clip",
                "split_clip",
                "fade_clip",
                "set_clip",
                "edit_clip_gain",
                "render_clip_gain",
                "remove_clip",
                "set_tempo",
                "set_tempo_map",
                "set_beat_synth",
                "set_beat_sample_controls",
                "reset_beat_instrument",
                "add_pattern",
                "set_pattern",
                "remove_pattern",
                "add_note",
                "set_note",
                "remove_note",
                "place_pattern",
                "set_placement",
                "save_audio_tracks",
                "set_mix_track",
                "write_mix_range",
                "thin_mix_automation",
                "split_placement",
                "remove_placement",
                "add_paragraph",
                "edit_report",
                "edit_report_structure",
                "set_paragraph",
                "format_text",
                "move_paragraph",
                "remove_paragraph",
                "add_slide",
                "import_outline",
                "set_slide",
                "duplicate_slide",
                "move_slide",
                "remove_slide",
                "set_slide_theme",
                "edit_slide_master",
                "edit_slide_media",
                "arrange_slide_objects",
                "set_slide_playback",
                "edit_slide_av",
                "add_sheet",
                "set_freeze_panes",
                "sheet_view",
                "sparkline",
                "remove_workbook_macros",
                "rename_sheet",
                "remove_sheet",
                "set_cell",
                "set_range",
                "split_column",
                "clear_range",
                "format_range",
                "add_chart",
                "set_chart",
                "remove_chart",
                "add_table",
                "set_table",
                "remove_table",
                "add_pivot",
                "set_pivot",
                "refresh_pivot",
                "show_pivot_details",
                "remove_pivot",
                "set_mesh",
                "remove_mesh",
                "create_texture",
                "paint_texture",
                "add_texture_layer",
                "set_texture_layer",
                "duplicate_texture_layer",
                "remove_texture_layer",
                "flatten_texture",
                "add_texture_mask",
                "set_texture_mask",
                "paint_texture_mask",
                "invert_texture_mask",
                "clear_texture_mask",
                "remove_texture_mask",
                "fill_texture_channel",
                "paint_texture_channel",
                "remove_texture_channel",
                "remove_texture",
                "remove_mesh_map",
            ]);
            if workspace == Workspace::Audio {
                description["operations"] = json!(liris::audio_operations());
                description["describe_operation"] = json!("liris audio describe OPERATION");
            }
            if workspace == Workspace::Photo {
                description["operations"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("photo_sampler_point"));
            }
            if workspace == Workspace::Sculpt {
                description["operations"].as_array_mut().unwrap().extend([
                    json!("import_stencil"),
                    json!("trace_stencil"),
                    json!("edit_stencil"),
                    json!("sculpt_camera"),
                    json!("sculpt_scene"),
                    json!("sculpt_geometry"),
                    json!("sculpt_rig"),
                ]);
                description["stencil"] = stencil_cli::help();
            }
            description["batch_example"] =
                serde_json::from_str::<Value>(batch_example(workspace)).unwrap();
            if workspace == Workspace::Docs {
                description["report"] = report_cli::help();
            }
        }
        _ => {}
    }
    if (workspace == Workspace::Video && verb == "import")
        || matches!(
            verb,
            "link"
                | "unlink"
                | "set-timeline"
                | "set-span"
                | "clear-span"
                | "move-span"
                | "retime-clip"
                | "split-layer"
                | "slip"
                | "ripple"
                | "roll"
                | "slide"
                | "preview-edit"
                | "delete"
                | "move-clip"
                | "trim-clip"
                | "split-clip"
                | "remove-clip"
        )
        || (matches!(workspace, Workspace::Video | Workspace::Audio)
            && matches!(verb, "inspect" | "apply"))
    {
        description["linked_clips"] = video::link_help();
    }
    if workspace == Workspace::Audio
        && (audio::sequence_command(verb).is_some()
            || matches!(verb, "new" | "apply" | "inspect" | "bounce"))
    {
        description["sequencer"] = audio::sequence_help();
    }
    if matches!(
        verb,
        "font-collections"
            | "add-font-collection"
            | "set-font-collection"
            | "remove-font-collection"
            | "add-font"
            | "add-font-family"
            | "remove-font"
    ) || (matches!(workspace, Workspace::Draw | Workspace::Canvas) && verb == "inspect")
    {
        let collections = fonts_cli::collection_help();
        if let Some(example) = collections["batch_examples"].get(verb) {
            description["batch_example"] = json!([example]);
        }
        if verb == "add-font" {
            description["exactly_one_of"] = json!(["--font-file", "--font"]);
        }
        if verb == "add-font-family" {
            description["repeatable"] = json!(["--font-file", "--font"]);
            description["requires_revision"] = json!(true);
            if let Some(flag) = description["options"].as_array_mut().and_then(|options| {
                options
                    .iter_mut()
                    .find(|option| option["name"] == "--if-revision")
            }) {
                flag["required"] = json!(true);
            }
        }
        description["font_collections"] = collections;
    }
    if workspace == Workspace::Docs && matches!(verb, "preview-split-column" | "split-column") {
        description["requires_revision"] = json!(true);
    }
    if standalone_font {
        description["fonts"] = fonts_cli::help();
    }
    if workspace == Workspace::Audio && matches!(verb, "import" | "place-midi" | "midi-info") {
        description["midi_import"] = audio::midi_import::help();
    }
    if workspace == Workspace::Video
        && (video::captions::positions(verb).is_some() || matches!(verb, "render" | "apply"))
    {
        description["captions"] = video::captions::help();
        if video::captions::requires_revision(verb) {
            description["requires_revision"] = json!(true);
            if let Some(flag) = description["options"].as_array_mut().and_then(|options| {
                options
                    .iter_mut()
                    .find(|option| option["name"] == "--if-revision")
            }) {
                flag["required"] = json!(true);
            }
        }
    }
    if workspace == Workspace::Audio && matches!(verb, "record-pcm" | "record-midi") {
        description["recording"] = audio::recording::help();
    }
    if workspace == Workspace::Audio
        && matches!(
            verb,
            "read-mixer" | "set-mix-track" | "add-mix-bus" | "remove-mix-bus"
        )
    {
        description["mixer"] = audio::mixer::help();
    }
    match verb {
        "export-midi" => description["midi_export"] = BeatExport::Midi.help(),
        "export-stems" => description["stem_export"] = BeatExport::Stems.help(),
        _ => {}
    }
    if matches!(workspace, Workspace::Video | Workspace::Draw)
        && (video::symbols::positions(verb).is_some() || matches!(verb, "apply" | "sample"))
    {
        description["symbols"] = video::symbols::help();
    }
    if workspace == Workspace::Video
        && (video::compositions::positions(verb).is_some()
            || matches!(verb, "apply" | "lanes" | "render"))
    {
        description["compositions"] = video::compositions::help();
    }
    Ok(description)
}

fn batch_example(workspace: Workspace) -> &'static str {
    match workspace {
        Workspace::Draw => BATCH_EXAMPLE,
        Workspace::Canvas => canvas::BATCH_EXAMPLE,
        Workspace::Photo => photo::BATCH_EXAMPLE,
        Workspace::Video => video::BATCH_EXAMPLE,
        Workspace::Audio => audio::BATCH_EXAMPLE,
        Workspace::Docs => docs_cli::BATCH_EXAMPLE,
        Workspace::Sculpt => sculpt_cli::BATCH_EXAMPLE,
    }
}

fn command_verbs(workspace: Workspace) -> impl Iterator<Item = &'static str> {
    workspace
        .verbs()
        .iter()
        .copied()
        .chain(revision_cli::VERBS.iter().copied())
        .chain(handoff_cli::VERBS.iter().copied())
        .chain(versions_cli::VERBS.iter().copied())
        .chain(sync_cli::VERBS.iter().copied())
        .chain(
            position_velocity_cli::VERBS
                .iter()
                .copied()
                .filter(move |_| matches!(workspace, Workspace::Draw | Workspace::Video)),
        )
        .chain(
            artwork_views_cli::VERBS
                .iter()
                .copied()
                .filter(move |_| matches!(workspace, Workspace::Draw | Workspace::Canvas)),
        )
        .chain(
            artwork_guides_cli::VERBS
                .iter()
                .copied()
                .filter(move |_| matches!(workspace, Workspace::Draw | Workspace::Canvas)),
        )
        .chain(
            extensions_cli::VERBS
                .iter()
                .copied()
                .filter(move |_| matches!(workspace, Workspace::Draw | Workspace::Canvas)),
        )
        .chain(
            action_cli::VERBS
                .iter()
                .copied()
                .filter(move |_| matches!(workspace, Workspace::Draw | Workspace::Canvas)),
        )
        .chain(asset_links_cli::VERBS.iter().copied().filter(move |_| {
            matches!(
                workspace,
                Workspace::Draw | Workspace::Canvas | Workspace::Photo
            )
        }))
        .chain(
            gradient_presets_cli::verbs()
                .filter(move |_| matches!(workspace, Workspace::Draw | Workspace::Canvas)),
        )
        .chain(
            artwork_find_cli::VERBS
                .iter()
                .copied()
                .filter(move |_| matches!(workspace, Workspace::Draw | Workspace::Canvas)),
        )
        .chain(
            paste_boards_cli::VERBS
                .iter()
                .copied()
                .filter(move |_| matches!(workspace, Workspace::Draw | Workspace::Canvas)),
        )
        .chain(canvas::publication::verbs().filter(move |_| workspace == Workspace::Canvas))
        .chain(
            compound_cli::verbs()
                .chain(object_blend_cli::VERBS.iter().copied())
                .chain(envelope_cli::verbs())
                .chain(appearance_cli::verbs())
                .chain(vector_pdf_cli::VERBS.iter().copied())
                .chain(draw_animation_import_cli::VERBS.iter().copied())
                .chain(draw_scenes_cli::VERBS.iter().copied())
                .chain(draw_camera_cli::VERBS.iter().copied())
                .chain(draw_shift_keys_cli::VERBS.iter().copied())
                .chain(draw_similar_cli::VERBS.iter().copied())
                .chain(draw_color_edits_cli::VERBS.iter().copied())
                .chain(draw_selection_sets_cli::VERBS.iter().copied())
                .chain(draw_detach_cli::VERBS.iter().copied())
                .filter(move |_| workspace == Workspace::Draw),
        )
}

fn import_svg(project: &ProjectFile, source: &str) -> Result<Document> {
    project.check_new_destination().map_err(|e| e.to_string())?;
    let bytes = if source == "-" {
        data(std::io::stdin().lock())?
    } else {
        data(File::open(source).map_err(|e| format!("Cannot open {source}: {e}"))?)?
    };
    let svg = std::str::from_utf8(&bytes).map_err(|e| format!("Invalid SVG UTF-8: {e}"))?;
    Document::from_svg(svg)
}

fn read_source(source: &str, limit: usize, format: &str) -> Result<Vec<u8>> {
    let read = |source: &mut dyn Read| -> Result<Vec<u8>> {
        let mut data = Vec::new();
        source
            .take((limit + 1) as u64)
            .read_to_end(&mut data)
            .map_err(|error| error.to_string())?;
        if data.len() > limit {
            return Err(format!(
                "{} input exceeds {limit} bytes",
                format.to_ascii_uppercase()
            ));
        }
        Ok(data)
    };
    if source == "-" {
        read(&mut io::stdin().lock())
    } else {
        let mut file =
            File::open(source).map_err(|error| format!("Cannot open {source}: {error}"))?;
        read(&mut file)
    }
}

fn data<R: Read>(r: R) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    r.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    if buf.len() as u64 > MAX_FILE_BYTES {
        return Err("Input exceeds 32 MiB".into());
    }
    Ok(buf)
}
/// Refuses an option that the command does not have, before a check that would name another cause.
fn only_options(fields: &Value, known: &[&str]) -> Result<()> {
    let mut names = fields
        .as_object()
        .into_iter()
        .flat_map(|fields| fields.keys());
    match names.find(|name| !known.contains(&name.as_str())) {
        Some(name) => Err(format!("Unknown option --{}", name.replace('_', "-"))),
        None => Ok(()),
    }
}

/// Adds the options that the command has to the error for an unknown option.
fn name_options(workspace: Workspace, verb: &str, error: String) -> String {
    if !error.starts_with("Unknown option --") {
        return error;
    }
    let Ok(description) = describe(workspace, verb) else {
        return error;
    };
    let names: Vec<_> = description["options"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|option| option["name"].as_str())
        .collect();
    let command = format!("liris {} {verb}", workspace.name());
    format!("{error}. {command} has these options: {}", names.join(", "))
}

fn props(args: &[String]) -> Result<Value> {
    if !args.len().is_multiple_of(2) {
        return Err("Expected --property value pairs".into());
    }
    let mut p = json!({});
    for pair in args.chunks_exact(2) {
        let k = pair[0]
            .strip_prefix("--")
            .ok_or("Expected a named option")?;
        let v = &pair[1];
        let key = match k {
            "fill-rule" => "fill_rule",
            "stroke-width" => "stroke_width",
            "stroke-style" => "stroke_style",
            "gain-db" => "gain_db",
            _ => video::key_field(k),
        };
        if p.get(key).is_some() {
            return Err(format!("Repeated --{k}"));
        }
        p[key] = match k {
            "fill" | "fill-rule" | "stroke" | "d" | "points" | "name" | "blend" | "property"
            | "ease" | "above" | "below" | "to" | "inside" => {
                json!(v)
            }
            "gradient" | "stroke-style" | "easing" | "shape" => {
                let object = serde_json::from_str::<Value>(v)
                    .map_err(|error| format!("Invalid --{k} JSON: {error}"))?;
                if !object.is_object() {
                    return Err(format!("--{k} requires a JSON object"));
                }
                object
            }
            "visible" | "locked" | "muted" => json!(
                v.parse::<bool>()
                    .map_err(|_| format!("Expected true or false for {k}"))?
            ),
            "fps" if v.contains('/') => json!(v),
            "index" | "segment" | "point" | "x" | "y" | "width" | "height" | "opacity"
            | "stroke-width" | "fps" | "frames" | "frame" | "gain-db" | "start" | "end"
            | "rotation" | "scale-x" | "scale-y" | "anchor-x" | "anchor-y" => {
                let n = v
                    .parse::<serde_json::Number>()
                    .map_err(|_| format!("Expected a number for {k}"))?;
                Value::Number(n)
            }
            _ => return Err(format!("Unknown option --{k}")),
        }
    }
    if p.get("fill").is_some() && p.get("gradient").is_some() {
        return Err("--fill and --gradient are mutually exclusive".into());
    }
    Ok(p)
}
fn find_entry<'a>(entries: &'a Value, id: &str) -> Option<&'a Value> {
    entries.as_array()?.iter().find(|entry| entry["id"] == id)
}
fn resolve<'a>(doc: &'a Value, id: &'a str) -> Result<&'a str> {
    if id == "@selection" {
        doc["selection"]
            .as_str()
            .ok_or_else(|| "No layer selected".into())
    } else {
        Ok(id)
    }
}
fn finite_number(value: &str, flag: &str) -> Result<f64> {
    value
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
        .ok_or_else(|| format!("Expected a finite number for {flag}"))
}

fn numbers<const N: usize>(value: &str, flag: &str) -> Result<[f64; N]> {
    let mut parts = value.split(',');
    let mut values = [0.0; N];
    let wrong_count = || format!("Expected {N} comma-separated numbers for {flag}");
    for value in &mut values {
        *value = finite_number(parts.next().ok_or_else(wrong_count)?, flag)?;
    }
    if parts.next().is_some() {
        return Err(wrong_count());
    }
    Ok(values)
}

fn transform_matrix(args: &[String]) -> Result<[f64; 6]> {
    if !args.len().is_multiple_of(2) {
        return Err("Expected a value for each transform option".into());
    }
    let mut matrix = None;
    let mut origin = None;
    let mut allows_origin = false;
    for pair in args.chunks_exact(2) {
        let flag = pair[0].as_str();
        let value = &pair[1];
        if flag == "--origin" {
            if origin.is_some() {
                return Err("Repeated --origin".into());
            }
            origin = Some(numbers::<2>(value, flag)?);
            continue;
        }
        if matrix.is_some() {
            return Err(
                "Provide exactly one of --matrix, --translate, --rotate, or --scale".into(),
            );
        }
        allows_origin = matches!(flag, "--scale" | "--rotate");
        matrix = Some(match flag {
            "--matrix" => numbers(value, flag)?,
            "--translate" => {
                let [x, y] = numbers(value, flag)?;
                [1.0, 0.0, 0.0, 1.0, x, y]
            }
            "--rotate" => {
                let degrees = finite_number(value, flag)?;
                let (sin, cos) = (degrees % 360.0).to_radians().sin_cos();
                [cos, sin, -sin, cos, 0.0, 0.0]
            }
            "--scale" => {
                let [x, y] = numbers(value, flag)?;
                [x, 0.0, 0.0, y, 0.0, 0.0]
            }
            _ => return Err(format!("Unknown transform option {flag}")),
        });
    }
    let mut matrix =
        matrix.ok_or("Provide exactly one of --matrix, --translate, --rotate, or --scale")?;
    if let Some([x, y]) = origin {
        if !allows_origin {
            return Err("--origin requires --rotate or --scale".into());
        }
        matrix[4] = x - (matrix[0] * x + matrix[2] * y);
        matrix[5] = y - (matrix[1] * x + matrix[3] * y);
    }
    if !matrix.iter().all(|entry| entry.is_finite()) {
        return Err("Transform matrix must contain finite numbers".into());
    }
    Ok(matrix)
}

/// The commands that add one object and can place it in the same call.
const ADDS_OBJECT: [&str; 5] = ["create", "add-text", "text-on-path", "duplicate", "group"];

fn order_options() -> Vec<Value> {
    vec![
        json!({"name":"--above","type":"layer-or-group-id","required":false,"description":"In front of this object, in the same group."}),
        json!({"name":"--below","type":"layer-or-group-id","required":false,"description":"Behind this object, in the same group."}),
        json!({"name":"--to","type":"enum","values":["front","back"],"required":false}),
        json!({"name":"--inside","type":"layer-or-group-id","required":false,
            "description":"Into this group, or into this shape. A shape cuts its content to its outline, keeps its fill below it and its stroke above it. page moves the object out of all groups."}),
    ]
}

fn steps(workspace: Workspace, op: &str, a: &[String]) -> Result<Vec<Value>> {
    if ADDS_OBJECT.contains(&op) {
        let mut rest = Vec::new();
        let mut place = Vec::new();
        let mut words = a.iter();
        while let Some(word) = words.next() {
            if matches!(word.as_str(), "--above" | "--below" | "--to" | "--inside") {
                place.push(word.clone());
                place.extend(words.next().cloned());
            } else {
                rest.push(word.clone());
            }
        }
        if !place.is_empty() {
            let mut changes = steps(workspace, op, &rest)?;
            let [change] = changes.as_mut_slice() else {
                return Err(format!(
                    "{op} adds more than one object here; use reorder after it"
                ));
            };
            let place = props(&place)?;
            for (word, target) in place.as_object().expect("named options") {
                change[word] = target.clone();
            }
            return Ok(changes);
        }
    }
    if workspace == Workspace::Video
        && matches!(op, "add-adjustment-layer" | "set-adjustment-layer")
    {
        return video::adjustment::edits(op, a);
    }
    let mut v = match (op, a) {
        (op, args) if video::compositions::is_edit(op) => video::compositions::edit(op, args)?,
        (op, args) if video::symbols::is_edit(op) => video::symbols::edit(op, args)?,
        ("edit-scene", [source]) if workspace == Workspace::Sculpt => {
            let input = if source == "-" {
                data(std::io::stdin().lock())?
            } else {
                source.as_bytes().to_vec()
            };
            let edit: liris::sculpt_scene::SceneEdit =
                serde_json::from_slice(&input).map_err(|error| error.to_string())?;
            return Ok(vec![json!({"op":"sculpt_scene","edit":edit})]);
        }
        ("apply", [source]) => {
            let input = if source == "-" {
                data(std::io::stdin().lock())?
            } else if source.trim_start().starts_with(['[', '{']) {
                source.as_bytes().to_vec()
            } else {
                data(File::open(source).map_err(|error| {
                    format!("Expected a JSON array, a file with one, or -: {source}: {error}")
                })?)?
            };
            let mut changes: Vec<Value> =
                serde_json::from_slice(&input).map_err(|e| e.to_string())?;
            audio::operations::load_files(&mut changes)?;
            batch_cli::expand(workspace, &mut changes)?;
            return Ok(changes);
        }
        ("create", [kind, id, flags @ ..]) => {
            let mut p = props(flags)?;
            p["kind"] = json!(kind);
            p["id"] = json!(id);
            p
        }
        ("move" | "move-point" | "set" | "reorder", [id, flags @ ..]) if !flags.is_empty() => {
            let mut p = props(flags)?;
            p["id"] = json!(id);
            p
        }
        ("delete" | "select" | "ungroup" | "unclip", [id]) => json!({"id":id}),
        ("duplicate", [id, new_id]) => json!({"id":id,"new_id":new_id}),
        ("group", [id, members @ ..]) if !members.is_empty() => {
            json!({"id":id,"members":members})
        }
        ("group", _) => return Err("Expected a group ID and at least one member".into()),
        ("transform", [id, flags @ ..]) => json!({"id":id,"matrix":transform_matrix(flags)?}),
        ("clip", [id, mask]) => json!({"id":id,"mask":mask}),
        (
            "add-font-collection"
            | "set-font-collection"
            | "remove-font-collection"
            | "add-font"
            | "add-font-family"
            | "remove-font",
            _,
        ) => fonts_cli::collection_change(op, a)?,
        ("add-text" | "text-on-path" | "set-text", [id, flags @ ..]) => {
            typography_cli::edit(op, id, flags)?
        }
        ("outline-text", [id]) => json!({"id":id}),
        (
            "add-photo"
            | "add-photos"
            | "set-photo"
            | "remove-photo"
            | "place-photo"
            | "add-album"
            | "set-album"
            | "remove-album"
            | "include-photo"
            | "exclude-photo"
            | "save-filter"
            | "remove-filter"
            | "create-virtual-copy"
            | "detach-virtual-copy",
            _,
        ) => return photo::library::steps(op, a),
        ("import-xmp", _) => return Ok(vec![photo::sidecar::change(a)?]),
        ("edit-photo-trash", _) => return Ok(vec![photo::trash::change(a)?]),
        ("edit-photo-stack", _) => return Ok(vec![photo::stacks::change(a)?]),
        ("edit-smart-album", _) => return Ok(vec![photo::smart_albums::change(a)?]),
        ("edit-catalog-fields", _) => return Ok(vec![photo::catalog_fields::change(a)?]),
        ("sync-catalog", _) => {
            let mut change = photo::catalog_sync::selection(a)?;
            change["op"] = json!("sync_photo_catalog");
            return Ok(vec![change]);
        }
        ("develop", _) => return Ok(vec![photo::development::change(a)?]),
        ("edit-print-layout" | "import-print-template", _) => {
            return photo::print_layout::edit(op, a);
        }
        ("edit-smart", [id, source]) => {
            let input = if source == "-" {
                data(std::io::stdin().lock())?
            } else {
                source.as_bytes().to_vec()
            };
            let changes: Vec<Value> =
                serde_json::from_slice(&input).map_err(|error| error.to_string())?;
            json!({"id":id,"changes":changes})
        }
        ("rasterize-smart", [id]) => json!({"id":id}),
        ("add-layer", [id, flags @ ..]) => return Ok(vec![photo::add_layer(id, flags)?]),
        ("add-mask" | "set-mask" | "remove-mask" | "apply-mask", [id, flags @ ..]) => {
            photo::mask_edit(op, id, flags)?
        }
        ("paint" | "clone" | "heal" | "repair", [id, flags @ ..]) => photo::stamp(op, id, flags)?,
        ("adjust", [id, flags @ ..]) => {
            json!({"id":id,"adjustment":photo::adjustment(flags)?})
        }
        ("combine", [id, first, second, flag, mode]) if flag == "--mode" => {
            if !BOOLEAN_MODES.contains(&mode.as_str()) {
                return Err(format!(
                    "Unknown combine mode {mode:?}. Use {}",
                    BOOLEAN_MODES.join(", ")
                ));
            }
            return Ok(vec![
                json!({"op":"boolean","id":id,"mode":mode,"members":[first,second]}),
            ]);
        }
        ("combine", _) => {
            return Err(
                "Expected liris draw combine PROJECT RESULT FIRST SECOND --mode MODE".into(),
            );
        }
        ("add-board" | "set-board" | "reorder-board", [id, flags @ ..]) if !flags.is_empty() => {
            let mut properties = props(flags)?;
            properties["id"] = json!(id);
            properties
        }
        ("move-clip" | "trim-clip" | "set-clip", [id, flags @ ..]) => {
            let mut properties = props(flags)?;
            properties["id"] = json!(id);
            properties
        }
        (
            "add-sheet"
            | "rename-sheet"
            | "remove-sheet"
            | "set-cell"
            | "set-range"
            | "clear-range"
            | "format-range"
            | "set-list-validation"
            | "clear-list-validation"
            | "add-highlight-rule"
            | "clear-highlight-rules",
            _,
        ) => docs_cli::sheet_change(op, a)?,
        ("split-column", _) => docs_cli::split_change(a)?,
        ("add-chart" | "set-chart" | "remove-chart", _) => {
            docs_cli::range_object_change(op, a, docs_cli::chart::FLAGS)?
        }
        ("add-table" | "set-table" | "remove-table", _) => {
            docs_cli::range_object_change(op, a, docs_cli::table::FLAGS)?
        }
        ("add-paragraph" | "set-paragraph", [id, flags @ ..]) => {
            docs_cli::paragraph_fields(id, flags, op == "add-paragraph")?
        }
        (verb, args) if docs_cli::REVIEW_EDITS.contains(&verb) => {
            return Ok(vec![docs_cli::review_change(verb, args)?]);
        }
        ("format-text", [id, flags @ ..]) => docs_cli::format_fields(id, flags)?,
        ("move-paragraph", [id, flag, index]) if flag == "--index" => {
            json!({"id":id,"index":docs_cli::paragraph_index(index)?})
        }
        ("set-mesh", flags) => sculpt_cli::set_mesh(flags)?,
        ("add-camera" | "set-camera" | "rename-camera" | "remove-camera", _) => {
            return Ok(vec![sculpt_cli::edit_camera(op, a)?]);
        }
        ("remove-mesh", []) => json!({}),
        (
            "add-texture-mask"
            | "set-texture-mask"
            | "copy-texture-mask"
            | "paint-texture-mask"
            | "invert-texture-mask"
            | "invert-texture-mask-values"
            | "clear-texture-mask"
            | "remove-texture-mask",
            flags,
        ) => sculpt_cli::edit_texture(op, flags)?,
        ("fill-texture-channel" | "paint-texture-channel" | "remove-texture-channel", flags) => {
            sculpt_cli::edit_texture(op, flags)?
        }
        ("remove-mesh-map", flags) => sculpt_cli::remove_mesh_map(flags)?,
        ("remove-texture", flags) => sculpt_cli::remove_texture(flags)?,
        (
            "create-texture"
            | "paint-texture"
            | "add-texture-layer"
            | "set-texture-layer"
            | "duplicate-texture-layer"
            | "remove-texture-layer"
            | "flatten-texture",
            flags,
        ) => sculpt_cli::edit_texture(op, flags)?,
        (
            "add-slide" | "set-slide" | "duplicate-slide" | "move-slide" | "remove-slide"
            | "set-slide-theme" | "set-slide-footer",
            _,
        ) => docs_cli::slide_change(op, a)?,
        ("remove-paragraph", [id]) => json!({"id":id}),
        ("split-clip", [id, new_id, flag, at]) if flag == "--at" => {
            json!({"id":id,"new_id":new_id,"at":audio::sample_frame(at)?})
        }
        ("split-clip", _) => {
            return Err("Expected liris audio split-clip PROJECT ID NEW_ID --at N".into());
        }
        ("fade-clip", [id, flags @ ..]) => audio::fade(id, flags)?,
        ("remove-clip", [id]) => json!({"id":id}),
        (op, flags) if workspace == Workspace::Video && video::captions::is_edit(op) => {
            video::captions::edit(op, flags)?
        }
        ("set-timeline", flags) => props(flags)?,
        ("set-onion", [id, flags @ ..]) => video::onion::edit(id, flags)?,
        ("set-keep-area", [id, flags @ ..]) => video::keep_area(id, flags)?,
        ("set-span" | "clear-span" | "move-span" | "split-layer", _) => video::span_edit(op, a)?,
        ("retime-clip", _) => video::retime_edit(a)?,
        ("save-tracks", []) if workspace == Workspace::Audio => {
            return Ok(vec![json!({"op":"save_audio_tracks"})]);
        }
        ("set-mix-track", _) => audio::mixer::edit(a)?,
        ("add-mix-bus", [id, flag, name]) if flag == "--name" => json!({"id":id,"name":name}),
        ("add-mix-bus", _) => {
            return Err("Expected liris audio add-mix-bus PROJECT ID --name NAME".into());
        }
        ("remove-mix-bus", [id]) => json!({"id":id}),
        ("remove-mix-bus", _) => {
            return Err("Expected liris audio remove-mix-bus PROJECT ID".into());
        }
        ("save-tracks" | "add-track" | "set-track" | "remove-track" | "move-to-track", _) => {
            video::tracks::change(op, a)?
        }
        ("slip" | "roll" | "slide", _) => video::cut_edit(op, a)?,
        ("ripple", _) => video::ripple_edit(a)?,
        (video::footage::CROP, _) => video::footage::crop_edit(a)?,
        ("link" | "unlink", _) => video::link_edit(op, a)?,
        ("set-guide", [id, flag, state]) if flag == "--guide" => {
            json!({"id":id,"guide":state.parse::<bool>().map_err(|_|"--guide expects true or false")?})
        }
        ("set-motion-path" | "clear-motion-path" | "detach-motion-guide", [id, flags @ ..]) => {
            video::motion_path_edit(op, id, flags)?
        }
        ("add-hint" | "move-hint" | "remove-hint" | "clear-hints", [id, flags @ ..]) => {
            video::hint_edit(op, id, flags)?
        }
        ("set-key" | "remove-key", [id, flags @ ..]) => {
            let mut properties = props(flags)?;
            if op == "set-key" {
                video::apply_ease_shorthand(&mut properties)?;
            }
            if op == "remove-key"
                && let Some(property) = properties["property"].as_str()
            {
                properties["property"] = json!(video::key_field(property));
            }
            properties["id"] = json!(id);
            properties
        }
        ("align" | "distribute", _) => arrange_cli::parse(op, a)?,
        ("import-colors", _) => canvas::import_colors(a)?,
        ("import-outline", _) => docs_cli::import_outline(a)?,
        ("set-interaction" | "clear-interaction", _) => canvas::interaction(op, a)?,
        ("set-prototype-boolean" | "clear-prototype-boolean", _) => {
            canvas::prototype_boolean(op, a)?
        }
        (
            "add-color"
            | "set-color"
            | "remove-color"
            | "bind-color"
            | "unbind-color"
            | "add-color-mode"
            | "rename-color-mode"
            | "remove-color-mode"
            | "use-color-mode"
            | "set-board-color-mode",
            _,
        ) => canvas::color_change(op, a)?,
        ("fit-board", [id]) => json!({"id":id}),
        ("fit-board", [id, flag, target]) if flag == "--target" => json!({"id":id,"target":target}),
        ("fit-board", _) => {
            return Err(
                "Expected liris canvas fit-board PROJECT BOARD_ID [--target ID|@selection]".into(),
            );
        }
        ("remove-board" | "clear-frame" | "clear-frame-item", [id]) => json!({"id":id}),
        _ => {
            let command = audio::sequence_command(op).ok_or_else(|| {
                format!(
                    "Unknown command or arguments for {op}. Run liris {} help",
                    workspace.name()
                )
            })?;
            command.edit(a)?
        }
    };
    v["op"] = json!(op.replace('-', "_"));
    Ok(vec![v])
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum AnimationFormat {
    Apng,
    Gif,
    Webp,
    Sequence,
}

fn write_stdout_line(value: impl std::fmt::Display) -> Result<()> {
    let mut stream = io::stdout().lock();
    writeln!(stream, "{value}")
        .and_then(|()| stream.flush())
        .map_err(stdout_error)
}

/// A reader such as `head` may close the pipe when it has enough. The command
/// did its work, so that is not an error.
fn stdout_error(error: io::Error) -> String {
    if error.kind() == io::ErrorKind::BrokenPipe {
        std::process::exit(0);
    }
    format!("could not write stdout: {error}")
}

fn print_text(text: &str) -> Result<Option<Value>> {
    write_binary_stdout(text.as_bytes())
}

fn diagnostic(message: Value) {
    let _ = writeln!(io::stderr().lock(), "{message}");
}

fn write_binary_stdout(data: &[u8]) -> Result<Option<Value>> {
    let mut stdout = io::stdout().lock();
    stdout
        .write_all(data)
        .and_then(|()| stdout.flush())
        .map_err(stdout_error)?;
    Ok(None)
}

/// Reads a render scale such as 2 or 0.5.
fn render_scale(value: &str) -> Result<f64> {
    value
        .parse::<f64>()
        .ok()
        .filter(|_| value.starts_with(|first: char| first.is_ascii_digit()))
        .filter(|scale| (liris::PNG_MIN_SCALE..=f64::from(PNG_MAX_SCALE)).contains(scale))
        .ok_or_else(|| {
            format!(
                "Render scale must be a number from {} to {PNG_MAX_SCALE}",
                liris::PNG_MIN_SCALE
            )
        })
}

/// A whole scale stays an integer in the JSON result.
pub(crate) fn scale_value(scale: f64) -> Value {
    if scale.fract() == 0.0 {
        json!(scale as u64)
    } else {
        json!(scale)
    }
}

/// Tells an agent that a long render still runs. Short renders print nothing.
fn report_progress(drawn: u32, frames: u32) {
    static STARTED: OnceLock<Instant> = OnceLock::new();
    static REPORTED: AtomicU64 = AtomicU64::new(0);
    const SECONDS: u64 = 10;
    let elapsed = STARTED.get_or_init(Instant::now).elapsed().as_secs();
    if elapsed >= REPORTED.load(Ordering::Relaxed) + SECONDS && drawn < frames {
        REPORTED.store(elapsed, Ordering::Relaxed);
        let left = elapsed * u64::from(frames - drawn) / u64::from(drawn);
        let _ = writeln!(
            io::stderr().lock(),
            "{}",
            json!({"progress":{"drawn":drawn,"frames":frames,"seconds":elapsed,"seconds_left":left}})
        );
    }
}

/// `X,Y,WIDTH,HEIGHT` in document pixels.
fn render_area(value: &str) -> Result<liris::ViewBounds> {
    let numbers: Vec<_> = value
        .split(',')
        .map(|part| finite_number(part.trim(), "--area"))
        .collect::<Result<_>>()?;
    let [x, y, width, height] = numbers[..] else {
        return Err("--area needs X,Y,WIDTH,HEIGHT, such as 1800,600,1500,1000".into());
    };
    Ok(liris::ViewBounds {
        x,
        y,
        width,
        height,
    })
}

fn render_image(
    workspace: Workspace,
    mut snapshot: Snapshot,
    args: &[String],
) -> Result<Option<Value>> {
    let [target, flags @ ..] = args else {
        return Err(format!(
            "Expected an output path or -. Run liris {} render --help",
            workspace.name()
        ));
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Expected a value for each render option".into());
    }
    let mut scale = None;
    let mut frame = None;
    let mut animation = None;
    let mut explicit_format = false;
    let mut jpeg = jpeg_cli::has_jpeg_extension(target);
    let mov_extension = video::quicktime::has_extension(target);
    let mut mov = mov_extension;
    let mp4_extension = video::quicktime::has_mp4_extension(target);
    let mut mp4 = mp4_extension;
    let mut prores = false;
    let mut prores_profile = None;
    let mut prores_alpha = None;
    let mut include_audio = None;
    let mut burn_captions = None;
    let mut quality = None;
    let mut media_root = None;
    let mut loops = None;
    let mut direction = None;
    let mut sheet_columns = None;
    let mut sheet_padding = None;
    let mut sheet_count = None;
    let mut contact_sheet = false;
    let mut step = None;
    let mut sprite_sheet = false;
    let mut lottie = false;
    let mut lottie_mode = None;
    let mut options = AnimationOptions::default();
    let mut areas = Vec::new();
    let mut margin = None;
    let animated = workspace.supports_timeline();
    for pair in flags.chunks_exact(2) {
        let value = pair[1].as_str();
        match pair[0].as_str() {
            "--board" if options.board.is_none() => options.board = Some(value),
            "--area" => areas.push(liris::RenderArea::Rect(render_area(value)?)),
            "--around" => areas.push(liris::RenderArea::Around(value)),
            "--margin" if margin.is_none() => margin = Some(finite_number(value, "--margin")?),
            "--background" if options.background.is_none() => options.background = Some(value),
            "--scale" if scale.is_none() => {
                scale = Some(render_scale(value)?);
            }
            "--frame" if animated && frame.is_none() => frame = Some(video::frame_number(value)?),
            "--from" if animated && options.from.is_none() => {
                options.from = Some(video::frame_number(value)?)
            }
            "--to" if animated && options.to.is_none() => {
                options.to = Some(video::frame_number(value)?)
            }
            "--loop" if animated && loops.is_none() => loops = Some(video::loop_count(value)?),
            "--direction" if animated && direction.is_none() => {
                direction = Some(value.parse::<liris::WebpDirection>()?)
            }
            "--columns" if animated && sheet_columns.is_none() => {
                sheet_columns = Some(video::sprite_sheet::columns(value)?)
            }
            "--count" if animated && sheet_count.is_none() => {
                sheet_count = Some(video::frame_number(value)?)
            }
            "--step" if animated && step.is_none() => step = Some(video::frame_number(value)?),
            "--jobs" if animated && options.jobs.is_none() => {
                options.jobs = Some(video::frame_number(value)?)
            }
            "--padding" if animated && sheet_padding.is_none() => {
                sheet_padding = Some(video::sprite_sheet::padding(value)?)
            }
            "--lottie-mode" if animated && lottie_mode.is_none() => {
                lottie_mode = Some(video::lottie::mode(value)?)
            }
            "--format" if !explicit_format => {
                explicit_format = true;
                jpeg = matches!(value, "jpeg" | "jpg");
                mov = value == "mov" && workspace == Workspace::Video;
                mp4 = value == "mp4" && workspace == Workspace::Video;
                prores = value == "prores" && workspace == Workspace::Video;
                sprite_sheet = animated && value == "sprite-sheet";
                contact_sheet = animated && value == video::contact_sheet::FORMAT;
                lottie = animated && value == "lottie";
                if value != "png"
                    && !(jpeg || mov || mp4 || prores || sprite_sheet || contact_sheet || lottie)
                {
                    animation = Some(match value {
                        "apng" if animated => AnimationFormat::Apng,
                        "gif" if animated => AnimationFormat::Gif,
                        "webp" if animated => AnimationFormat::Webp,
                        "sequence" if animated => AnimationFormat::Sequence,
                        _ if workspace == Workspace::Video => {
                            return Err(
                                "Render format must be png, jpeg, jpg, apng, gif, webp, sequence, sprite-sheet, contact-sheet, lottie, mov, mp4, or prores"
                                    .into(),
                            );
                        }
                        _ if animated => {
                            return Err(
                                "Render format must be png, jpeg, jpg, apng, gif, webp, sequence, sprite-sheet, contact-sheet, or lottie".into()
                            );
                        }
                        _ => return Err("Render format must be png, jpeg, or jpg".into()),
                    });
                }
            }
            "--media-root" if workspace == Workspace::Video && media_root.is_none() => {
                media_root = Some(value);
            }
            "--quality" if quality.is_none() => quality = Some(jpeg_cli::quality(value)?),
            "--prores-profile" if workspace == Workspace::Video && prores_profile.is_none() => {
                prores_profile = Some(liris::ProResProfile::parse(value)?);
            }
            "--alpha" if workspace == Workspace::Video && prores_alpha.is_none() => {
                prores_alpha = Some(
                    value
                        .parse::<bool>()
                        .map_err(|_| "--alpha expects true or false")?,
                );
            }
            "--burn-captions" if workspace == Workspace::Video && burn_captions.is_none() => {
                burn_captions = Some(value)
            }
            "--audio" if workspace == Workspace::Video && include_audio.is_none() => {
                include_audio = Some(video::quicktime::audio(value)?);
            }
            "--audio" if workspace == Workspace::Video => {
                return Err("Repeated render option --audio".into());
            }
            flag @ ("--prores-profile" | "--alpha") if workspace == Workspace::Video => {
                return Err(format!("Repeated render option {flag}"));
            }
            flag @ ("--board" | "--scale" | "--background" | "--quality" | "--format"
            | "--margin") => {
                return Err(format!("Repeated render option {flag}"));
            }
            flag @ ("--frame" | "--from" | "--to" | "--loop" | "--columns" | "--padding"
            | "--lottie-mode" | "--direction" | "--count" | "--step" | "--jobs")
                if animated =>
            {
                return Err(format!("Repeated render option {flag}"));
            }
            flag => return Err(format!("Unknown render option {flag}")),
        }
    }
    if let Some(folder) = media_root {
        snapshot
            .document
            .set_media_folders(vec![std::path::PathBuf::from(folder)]);
    }
    let suffix = Path::new(target).extension();
    let inferred = match suffix {
        Some(ext) if ext.eq_ignore_ascii_case("gif") => Some(AnimationFormat::Gif),
        Some(ext) if ext.eq_ignore_ascii_case("apng") => Some(AnimationFormat::Apng),
        Some(ext) if ext.eq_ignore_ascii_case("webp") => Some(AnimationFormat::Webp),
        _ => None,
    };
    if let Some(format) = inferred {
        if !animated {
            return Err("GIF, APNG and WebP timeline exports require Draw or Video".into());
        }
        if explicit_format && animation != Some(format) {
            return Err("The render format conflicts with the animation file extension".into());
        }
        animation = Some(format);
    }
    if direction.is_some() && animation != Some(AnimationFormat::Webp) {
        return Err("--direction requires WebP export".into());
    }
    if animation == Some(AnimationFormat::Webp) && target != "-" && inferred != animation {
        return Err("WebP output requires a .webp extension or - for stdout".into());
    }
    options.scale = scale.unwrap_or(1.0);
    options.step = step.unwrap_or(1);
    options.progress = Some(report_progress);
    let movie = mov || mp4 || prores;
    let sequence = animation == Some(AnimationFormat::Sequence);
    if !areas.is_empty()
        && (movie || animation.is_some() || contact_sheet || lottie || sprite_sheet)
    {
        return Err("--area and --around need a still picture, as PNG or JPEG".into());
    }
    if margin.is_some()
        && !areas
            .iter()
            .any(|area| matches!(area, liris::RenderArea::Around(_)))
    {
        return Err("--margin requires --around".into());
    }
    if step.is_some() && !movie && !sequence {
        return Err("--step requires a movie or --format sequence".into());
    }
    if options.jobs.is_some() && !movie && !sequence && !contact_sheet {
        return Err("--jobs requires a movie, --format sequence or --format contact-sheet".into());
    }
    if sheet_count.is_some() && !contact_sheet {
        return Err("--count requires --format contact-sheet".into());
    }
    if !prores && (prores_profile.is_some() || prores_alpha.is_some()) {
        return Err("--prores-profile and --alpha require --format prores".into());
    }
    if burn_captions.is_some()
        && !(movie || contact_sheet)
        && (frame.is_none() || animation.is_some() || lottie || sprite_sheet)
    {
        return Err("--burn-captions requires a still --frame or a movie export".into());
    }
    if contact_sheet {
        if frame.is_some() || loops.is_some() || include_audio.is_some() || sheet_padding.is_some()
        {
            return Err(
                "A contact sheet accepts neither --frame, --loop, --audio, nor --padding".into(),
            );
        }
        return video::contact_sheet::render(
            &snapshot,
            target,
            liris::ContactSheetOptions {
                animation: options,
                scale,
                count: sheet_count,
                columns: sheet_columns,
                captions: burn_captions,
                quality,
            },
        );
    }
    if lottie {
        if frame.is_some()
            || loops.is_some()
            || quality.is_some()
            || include_audio.is_some()
            || sheet_columns.is_some()
            || sheet_padding.is_some()
        {
            return Err("Lottie export supports only --lottie-mode, --from, --to, --board, --scale, and --background".into());
        }
        return video::lottie::render(&snapshot, target, options, lottie_mode.unwrap_or_default());
    }
    if lottie_mode.is_some() {
        return Err("--lottie-mode requires --format lottie".into());
    }
    if sprite_sheet {
        if frame.is_some() || loops.is_some() || quality.is_some() || include_audio.is_some() {
            return Err(
                "Sprite sheet export accepts neither --frame, --loop, --quality, nor --audio"
                    .into(),
            );
        }
        return video::sprite_sheet::render(
            &snapshot,
            target,
            liris::SpriteSheetOptions {
                animation: options,
                columns: sheet_columns,
                padding: sheet_padding.unwrap_or(0),
            },
        );
    }
    if sheet_columns.is_some() || sheet_padding.is_some() {
        return Err(
            "--columns requires --format sprite-sheet or contact-sheet, and --padding a sprite-sheet"
                .into(),
        );
    }
    if prores {
        if frame.is_some() || loops.is_some() || quality.is_some() {
            return Err("ProRes export does not accept --frame, --loop, or --quality".into());
        }
        return video::quicktime::render_prores(
            &snapshot,
            target,
            options,
            liris::ProResOptions {
                profile: prores_profile.unwrap_or_default(),
                alpha: prores_alpha.unwrap_or(false),
                include_audio: include_audio.unwrap_or(true),
            },
            burn_captions,
        );
    }
    if mov || mp4 {
        if workspace != Workspace::Video {
            return Err("Movie rendering is available in the Video workspace".into());
        }
        if frame.is_some() || loops.is_some() {
            return Err("--frame and --loop are unavailable for movie rendering".into());
        }
        return video::quicktime::render(
            &snapshot,
            target,
            options,
            quality,
            include_audio,
            burn_captions,
            mp4,
        );
    }
    if mov_extension {
        return Err("The .mov extension requires QuickTime rendering".into());
    }
    if mp4_extension {
        return Err("The .mp4 extension requires H.264 MP4 rendering".into());
    }
    if include_audio.is_some() {
        return Err("--audio is only available for MOV and MP4 rendering".into());
    }
    jpeg_cli::check_extension(target, jpeg)?;
    if !jpeg && quality.is_some() {
        return Err("--quality applies only to JPEG rendering".into());
    }
    if let Some(format) = animation {
        if frame.is_some() {
            return Err(
                "--frame cannot be combined with an animated render; use --from and --to".into(),
            );
        }
        return render_animation(
            &snapshot,
            target,
            options,
            format,
            loops,
            direction.unwrap_or_default(),
        );
    }
    if options.from.is_some() || options.to.is_some() || loops.is_some() {
        return Err("--from, --to, and --loop require an animated render format".into());
    }
    if let Some(frame) = frame {
        snapshot.document = match burn_captions {
            Some(track) => snapshot
                .document
                .at_frame_with_captions(frame, options.board, track)?,
            None => snapshot.document.at_frame(frame)?,
        };
    }
    let quality = quality.unwrap_or(liris::JPEG_DEFAULT_QUALITY);
    let (board, scale, background) = (options.board, options.scale, options.background);
    if let Some(board) = board {
        canvas::stories::warn_overset(&snapshot.document, board)?;
    }
    if !jpeg {
        output_name::check(target, "png", "render")?;
    }
    if !areas.is_empty() {
        let options = liris::AreaRenderOptions {
            board,
            scale,
            background,
            margin,
            quality: jpeg.then_some(quality),
        };
        if target == "-" {
            return write_binary_stdout(&snapshot.document.render_areas(&areas, options)?.0);
        }
        let (bytes, areas) = snapshot
            .write_areas(Path::new(target), &areas, options)
            .map_err(|error| error.to_string())?;
        let mut result = json!({"revision":snapshot.revision,"output":target,"bytes":bytes,
            "scale":scale_value(scale),"areas":areas});
        if let Some(frame) = frame {
            result["frame"] = json!(frame);
        }
        return Ok(Some(result));
    }
    if target == "-" {
        let data = if jpeg {
            snapshot
                .document
                .render_jpeg(board, scale, background, quality)?
        } else {
            snapshot.document.render_png(board, scale, background)?
        };
        return write_binary_stdout(&data);
    }

    let path = Path::new(target);
    let bytes = if jpeg {
        snapshot.write_jpeg(path, board, scale, background, quality)
    } else {
        snapshot.write_png(path, board, scale, background)
    }
    .map_err(|error| error.to_string())?;
    let mut result = json!({"revision":snapshot.revision,"output":target,"bytes":bytes,"scale":scale_value(scale)});
    if jpeg {
        result["format"] = json!("jpeg");
        result["quality"] = json!(quality);
    }
    if let Some(board) = options.board {
        result["board"] = json!(board);
    }
    if let Some(frame) = frame {
        result["frame"] = json!(frame);
    }
    Ok(Some(result))
}

fn render_animation(
    snapshot: &Snapshot,
    target: &str,
    options: AnimationOptions<'_>,
    format: AnimationFormat,
    loops: Option<u32>,
    direction: liris::WebpDirection,
) -> Result<Option<Value>> {
    let path = Path::new(target);
    let (report, name) = match format {
        AnimationFormat::Apng => {
            if target == "-" {
                let data = snapshot.document.render_apng(options, loops.unwrap_or(0))?;
                return write_binary_stdout(&data);
            }
            (
                snapshot
                    .write_apng(path, options, loops.unwrap_or(0))
                    .map(|report| json!(report)),
                "apng",
            )
        }
        AnimationFormat::Gif => {
            let loops = video::gif_loop_count(loops.unwrap_or(0))?;
            if target == "-" {
                let data = snapshot.document.render_gif(options, loops)?;
                return write_binary_stdout(&data);
            }
            (
                snapshot
                    .write_gif(path, options, loops)
                    .map(|report| json!(report)),
                "gif",
            )
        }
        AnimationFormat::Webp => {
            let loops = loops.unwrap_or(0);
            if target == "-" {
                let data = snapshot.document.render_webp(options, loops, direction)?;
                return write_binary_stdout(&data);
            }
            (
                snapshot
                    .write_webp(path, options, loops, direction)
                    .map(|report| json!(report)),
                "webp",
            )
        }
        AnimationFormat::Sequence => {
            if loops.is_some() {
                return Err("--loop applies only to APNG, GIF and WebP export".into());
            }
            if target == "-" {
                return Err("A PNG sequence requires a new output directory".into());
            }
            (
                snapshot
                    .write_png_sequence(path, options)
                    .map(|report| json!(report)),
                "sequence",
            )
        }
    };
    let mut result = report.map_err(|error| error.to_string())?;
    result["revision"] = json!(snapshot.revision);
    result["output"] = json!(target);
    result["format"] = json!(name);
    result["scale"] = scale_value(options.scale);
    if let Some(board) = options.board {
        result["board"] = json!(board);
    }
    if matches!(
        format,
        AnimationFormat::Apng | AnimationFormat::Gif | AnimationFormat::Webp
    ) {
        result["loop"] = json!(loops.unwrap_or(0));
    }
    Ok(Some(result))
}
fn read_snapshot(
    workspace: Workspace,
    op: &str,
    args: &[String],
    snapshot: Snapshot,
) -> Result<Option<Value>> {
    let revision = snapshot.revision;
    if op == "read-range" {
        return docs_cli::read_range(&snapshot, args).map(Some);
    }
    if op == "bounce" {
        return if workspace == Workspace::Video {
            video::bounce(&snapshot, args)
        } else {
            audio::bounce(&snapshot, args)
        };
    }
    if workspace == Workspace::Sculpt && op == "read-scene" {
        if !args.is_empty() {
            return Err("Expected liris sculpt read-scene PROJECT".into());
        }
        let mut report = json!(snapshot.document.inspect_sculpt_scene()?);
        report["revision"] = json!(revision);
        return Ok(Some(report));
    }
    if workspace == Workspace::Sculpt && op == "object-mesh" {
        let [id] = args else {
            return Err("Expected liris sculpt object-mesh PROJECT ID".into());
        };
        let mut mesh = json!(snapshot.document.sculpt_object_mesh(id)?);
        mesh["object"] = json!(id);
        mesh["revision"] = json!(revision);
        return Ok(Some(mesh));
    }
    if op == "mesh" {
        if !args.is_empty() {
            return Err("Expected liris sculpt mesh PROJECT".into());
        }
        return snapshot.document.mesh_json().map(Some);
    }
    if op == "export" {
        return match workspace {
            Workspace::Sculpt => sculpt_cli::export(&snapshot, args),
            Workspace::Docs => docs_cli::export(&snapshot, args),
            Workspace::Photo => photo::export(&snapshot, args),
            Workspace::Video if snapshot.document.has_motion_controllers() => {
                Err("Video SVG export cannot preserve motion controllers. Render an explicit frame instead.".into())
            }
            _ => canvas::export(&snapshot, args),
        };
    }
    if op == "export-texture" {
        return sculpt_cli::export_texture(&snapshot, args);
    }
    if op == "render" {
        if workspace == Workspace::Sculpt {
            return sculpt_cli::render(&snapshot, args);
        }
        return render_image(workspace, snapshot, args);
    }
    if op == "sample" {
        let [flag, value] = args else {
            return Err(format!(
                "Expected liris {} sample PROJECT --frame N",
                workspace.name()
            ));
        };
        if flag != "--frame" {
            return Err(format!("Unknown sample option {flag}"));
        }
        let frame = video::frame_number(value)?;
        let mut sample = snapshot.document.sample_frame(frame)?;
        sample["frame"] = json!(frame);
        sample["revision"] = json!(revision);
        return Ok(Some(sample));
    }
    if op == "boards" {
        if !args.is_empty() {
            return Err("Expected liris canvas boards PROJECT".into());
        }
        return Ok(Some(
            json!({"revision":revision,"boards":snapshot.document.artboards()}),
        ));
    }
    if op == "view-bounds" {
        let (target, board) = match args {
            [target] => (target, None),
            [target, flag, id] if flag == "--board" => (target, Some(id.as_str())),
            _ => {
                return Err(format!(
                    "Expected liris {} view-bounds PROJECT TARGET [--board ID]",
                    workspace.name()
                ));
            }
        };
        let mut info = json!(snapshot.document.view_bounds(board, target)?);
        info["revision"] = json!(revision);
        return Ok(Some(info));
    }
    if op == "bounds" {
        let [id] = args else {
            return Err(format!(
                "Expected liris {} bounds PROJECT ID",
                workspace.name()
            ));
        };
        let mut info = json!(snapshot.document.bounds(id)?);
        info["revision"] = json!(revision);
        return Ok(Some(info));
    }
    let document = snapshot.document.inspect();
    match (op, args) {
        ("colors", []) => Ok(Some(canvas::colors(&snapshot))),
        ("inspect", []) => {
            let mut info = document;
            info["revision"] = json!(revision);
            Ok(Some(info))
        }
        ("inspect", [_]) if workspace == Workspace::Sculpt => {
            Err("Expected liris sculpt inspect PROJECT".into())
        }
        ("inspect", [id]) if workspace == Workspace::Docs => {
            let paragraph = find_entry(&document["docs"]["paragraphs"], id)
                .ok_or_else(|| format!("Unknown paragraph {id}"))?;
            Ok(Some(paragraph.clone()))
        }
        ("inspect", [id]) if workspace == Workspace::Audio => {
            let clip = find_entry(&document["audio"]["clips"], id)
                .ok_or_else(|| format!("Unknown clip {id}"))?;
            Ok(Some(clip.clone()))
        }
        ("inspect", [id]) => {
            let id = resolve(&document, id)?;
            let mut entry = find_entry(&document["layers"], id)
                .or_else(|| find_entry(&document["groups"], id))
                .cloned()
                .ok_or_else(|| format!("Unknown layer or group {id}"))?;
            // The place and opacity of a shape with content are on the group that holds it.
            if let Some(group) = snapshot.document.content_group_id(id) {
                entry["inside"] = find_entry(&document["groups"], group)
                    .cloned()
                    .unwrap_or_default();
            }
            Ok(Some(entry))
        }
        ("points", [id]) => {
            let points = snapshot.document.points(resolve(&document, id)?)?;
            Ok(Some(json!({"revision": revision, "points": points})))
        }
        ("selection", []) => Ok(Some(match document["selection"].as_str() {
            Some(id) => find_entry(&document["layers"], id)
                .cloned()
                .ok_or_else(|| format!("Unknown layer {id}"))?,
            None => Value::Null,
        })),
        _ => Err(format!("Invalid arguments for {op}")),
    }
}

fn run() -> Result<Option<Value>> {
    let mut input = env::args().skip(1).collect::<Vec<_>>();
    #[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
    if env::args_os().next().as_deref() == Some(std::ffi::OsStr::new("/worker"))
        && input.first().is_some_and(|arg| {
            matches!(
                arg.as_str(),
                audio::CLAP_WORKER_ARGUMENT | audio::VST3_WORKER_ARGUMENT
            )
        })
    {
        return audio::run_plugin_worker(&input).map(|()| None);
    }
    match input.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] | ["help" | "--help" | "-h"] => return print_text(&help_cli::root()),
        ["help" | "--help" | "-h", ..] => {
            // `liris help draw create` reads as `liris draw help create`.
            input.remove(0);
            if input[0].starts_with('-') {
                return Err(discovery_cli::search_hint(&input));
            }
            input.insert(1.min(input.len()), "help".into());
        }
        ["--version"] => {
            return print_text(&format!(
                "liris {}\n",
                option_env!("VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))
            ));
        }
        _ => {}
    }
    if input.first().is_some_and(|arg| arg == "find") {
        return discovery_cli::find(&input[1..]).map(Some);
    }
    if input.first().is_some_and(|arg| arg == "commands") {
        return discovery_cli::run(&input[1..]).map(Some);
    }
    if input.first().is_some_and(|arg| arg == "org") {
        return org_cli::run(&input[1..]);
    }
    if input.first().is_some_and(|arg| arg == "studio") {
        return studio::run(&input[1..]);
    }
    if input.first().is_some_and(|arg| arg == "inspect-app") {
        return inspection_cli::run(&input[1..]);
    }
    if input.first().is_some_and(|arg| arg == "preferences") {
        return preferences_cli::run(&input[1..]);
    }
    let workspace = match input.first().map(String::as_str) {
        Some("canvas") => {
            input.remove(0);
            Workspace::Canvas
        }
        Some("photo") => {
            input.remove(0);
            Workspace::Photo
        }
        Some("video") => {
            input.remove(0);
            Workspace::Video
        }
        Some("audio") => {
            input.remove(0);
            Workspace::Audio
        }
        Some("sculpt") => {
            input.remove(0);
            Workspace::Sculpt
        }
        Some("docs") => {
            input.remove(0);
            Workspace::Docs
        }
        Some("draw" | "vector") => {
            input.remove(0);
            Workspace::Draw
        }
        Some(word) => {
            return Err(format!(
                "Unknown command {word}. {}. Run liris help",
                discovery_cli::suggest(None, word)
            ));
        }
        None => unreachable!("an empty command line shows the help"),
    };
    if input.is_empty() || matches!(input[0].as_str(), "help" | "--help" | "-h") && input.len() == 1
    {
        return print_text(&help_cli::workspace(workspace));
    }
    let replaces_exports = take_overwrite(workspace, &mut input)?;
    liris::set_export_command(&input[1..], replaces_exports);
    match input.as_slice() {
        [verb, flag] if matches!(flag.as_str(), "--help" | "-h") => {
            return Ok(Some(describe(workspace, verb)?));
        }
        [command, name]
            if matches!(command.as_str(), "describe" | "help")
                && audio::operations::is_only(workspace, name) =>
        {
            return Ok(Some(audio::operations::describe(workspace.name(), name)?));
        }
        [command, verb] if matches!(command.as_str(), "describe" | "help") => {
            // A batch writes the names of the commands with underscores.
            return Ok(Some(describe(workspace, &verb.replace('_', "-"))?));
        }
        [command, ..] if command == "describe" => {
            return Err(format!("Expected liris {} describe VERB", workspace.name()));
        }
        [verb, ..]
            if !(workspace.verbs().contains(&verb.as_str())
                || revision_cli::VERBS.contains(&verb.as_str())
                || handoff_cli::VERBS.contains(&verb.as_str())
                || versions_cli::VERBS.contains(&verb.as_str())
                || sync_cli::VERBS.contains(&verb.as_str())
                || matches!(workspace, Workspace::Draw | Workspace::Canvas)
                    && (artwork_guides_cli::VERBS.contains(&verb.as_str())
                        || artwork_views_cli::VERBS.contains(&verb.as_str()))
                || matches!(workspace, Workspace::Draw | Workspace::Canvas)
                    && extensions_cli::VERBS.contains(&verb.as_str())
                || matches!(workspace, Workspace::Draw | Workspace::Canvas)
                    && action_cli::VERBS.contains(&verb.as_str())
                || matches!(
                    workspace,
                    Workspace::Draw | Workspace::Canvas | Workspace::Photo
                ) && asset_links_cli::VERBS.contains(&verb.as_str())
                || matches!(workspace, Workspace::Draw | Workspace::Canvas)
                    && (gradient_presets_cli::verbs().any(|value| value == verb)
                        || artwork_find_cli::VERBS.contains(&verb.as_str())
                        || paste_boards_cli::VERBS.contains(&verb.as_str()))
                || matches!(workspace, Workspace::Draw | Workspace::Video)
                    && position_velocity_cli::VERBS.contains(&verb.as_str())
                || workspace == Workspace::Draw
                    && compound_cli::verbs()
                        .chain(object_blend_cli::VERBS.iter().copied())
                        .chain(envelope_cli::verbs())
                        .chain(appearance_cli::verbs())
                        .chain(vector_pdf_cli::VERBS.iter().copied())
                        .chain(draw_animation_import_cli::VERBS.iter().copied())
                        .chain(draw_scenes_cli::VERBS.iter().copied())
                        .chain(draw_camera_cli::VERBS.iter().copied())
                        .chain(draw_shift_keys_cli::VERBS.iter().copied())
                        .chain(draw_similar_cli::VERBS.iter().copied())
                        .chain(draw_color_edits_cli::VERBS.iter().copied())
                        .chain(draw_selection_sets_cli::VERBS.iter().copied())
                        .chain(draw_detach_cli::VERBS.iter().copied())
                        .any(|value| value == verb)
                || workspace == Workspace::Canvas
                    && canvas::publication::verbs().any(|value| value == verb)) =>
        {
            return Err(workspace.unknown_verb(verb));
        }
        _ => {}
    }
    revision_guard::complete(workspace, &mut input)?;
    if matches!(workspace, Workspace::Draw | Workspace::Canvas)
        && artwork_views_cli::VERBS.contains(&input[0].as_str())
    {
        return artwork_views_cli::run(workspace.name(), &input[0], &input[1..]);
    }
    if matches!(workspace, Workspace::Draw | Workspace::Canvas)
        && artwork_guides_cli::VERBS.contains(&input[0].as_str())
    {
        return artwork_guides_cli::run(workspace.name(), &input[0], &input[1..]);
    }
    if sync_cli::VERBS.contains(&input[0].as_str()) {
        return sync_cli::run(&input[0], &input[1..]);
    }
    if matches!(workspace, Workspace::Draw | Workspace::Canvas)
        && extensions_cli::VERBS.contains(&input[0].as_str())
    {
        return extensions_cli::run(&input[0], &input[1..]);
    }
    if matches!(workspace, Workspace::Draw | Workspace::Canvas)
        && action_cli::VERBS.contains(&input[0].as_str())
    {
        return action_cli::run(&input[0], &input[1..]);
    }
    if matches!(
        workspace,
        Workspace::Draw | Workspace::Canvas | Workspace::Photo
    ) && asset_links_cli::VERBS.contains(&input[0].as_str())
    {
        return asset_links_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Docs && docs_cli::subtotals::VERBS.contains(&input[0].as_str()) {
        return docs_cli::subtotals::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Docs && docs_cli::format_painter::VERBS.contains(&input[0].as_str())
    {
        return docs_cli::format_painter::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Docs && docs_cli::text_fragment::VERBS.contains(&input[0].as_str()) {
        return docs_cli::text_fragment::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Docs && docs_cli::structure::VERBS.contains(&input[0].as_str()) {
        return docs_cli::structure::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Docs && docs_cli::arrange::VERBS.contains(&input[0].as_str()) {
        return docs_cli::arrange::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Docs && docs_cli::distinct::VERBS.contains(&input[0].as_str()) {
        return docs_cli::distinct::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Docs && docs_cli::sort::VERBS.contains(&input[0].as_str()) {
        return docs_cli::sort::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Docs && docs_cli::fill::VERBS.contains(&input[0].as_str()) {
        return docs_cli::fill::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Docs && docs_cli::filter::VERBS.contains(&input[0].as_str()) {
        return docs_cli::filter::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Docs && docs_cli::sparklines::VERBS.contains(&input[0].as_str()) {
        return docs_cli::sparklines::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Docs && docs_cli::views::VERBS.contains(&input[0].as_str()) {
        return docs_cli::views::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Docs && docs_cli::freeze::VERBS.contains(&input[0].as_str()) {
        return docs_cli::freeze::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Photo && photo::sampler_points::VERBS.contains(&input[0].as_str()) {
        return photo::sampler_points::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Photo && photo::mask_refine::VERBS.contains(&input[0].as_str()) {
        return photo::mask_refine::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Photo && photo::mask_effects::VERBS.contains(&input[0].as_str()) {
        return photo::mask_effects::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Photo && input[0] == photo::corner_suggestion::VERB {
        return photo::corner_suggestion::run(&input[1..]);
    }
    if workspace == Workspace::Photo && photo::export_presets::VERBS.contains(&input[0].as_str()) {
        return photo::export_presets::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Photo && photo::collection_export::VERBS.contains(&input[0].as_str())
    {
        return photo::collection_export::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Draw && draw_detach_cli::VERBS.contains(&input[0].as_str()) {
        return draw_detach_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Draw && draw_selection_sets_cli::VERBS.contains(&input[0].as_str()) {
        return draw_selection_sets_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Draw && draw_color_edits_cli::VERBS.contains(&input[0].as_str()) {
        return draw_color_edits_cli::run(&input[0], &input[1..]);
    }
    if matches!(workspace, Workspace::Draw | Workspace::Canvas)
        && paste_boards_cli::VERBS.contains(&input[0].as_str())
    {
        return paste_boards_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Draw && draw_similar_cli::VERBS.contains(&input[0].as_str()) {
        return draw_similar_cli::run(&input[1..]);
    }
    if matches!(workspace, Workspace::Draw | Workspace::Video)
        && position_velocity_cli::VERBS.contains(&input[0].as_str())
    {
        return position_velocity_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Draw && draw_shift_keys_cli::VERBS.contains(&input[0].as_str()) {
        return draw_shift_keys_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Draw && draw_camera_cli::VERBS.contains(&input[0].as_str()) {
        return draw_camera_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Draw && draw_scenes_cli::VERBS.contains(&input[0].as_str()) {
        return draw_scenes_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Draw && draw_animation_import_cli::VERBS.contains(&input[0].as_str())
    {
        return draw_animation_import_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Draw && vector_pdf_cli::VERBS.contains(&input[0].as_str()) {
        return vector_pdf_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Canvas && input[0] == "inspect-sketch" {
        return canvas::sketch_design::inspect(&input[1..]);
    }
    if workspace == Workspace::Canvas && input[0] == "inspect-penpot" {
        return canvas::penpot::inspect(&input[1..]);
    }
    if workspace == Workspace::Canvas
        && matches!(
            input[0].as_str(),
            "inspect-idml"
                | "inspect-indd"
                | "inspect-indd-stories"
                | "export-indd-preview"
                | "export-indd-rendition"
        )
    {
        return canvas::idml::inspect(&input[0], &input[1..]);
    }
    if workspace == Workspace::Canvas && fonts_cli::activation::VERBS.contains(&input[0].as_str()) {
        return fonts_cli::activation::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Canvas && fonts_cli::labels::VERBS.contains(&input[0].as_str()) {
        return fonts_cli::labels::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Canvas && fonts_cli::VERBS.contains(&input[0].as_str()) {
        return fonts_cli::run(&input[0], &input[1..]);
    }
    if matches!(workspace, Workspace::Draw | Workspace::Canvas)
        && artwork_find_cli::VERBS.contains(&input[0].as_str())
    {
        return artwork_find_cli::run(&input[0], &input[1..]).map(Some);
    }
    if workspace == Workspace::Docs && docs_cli::find::VERBS.contains(&input[0].as_str()) {
        return docs_cli::find::run(&input[0], &input[1..]).map(Some);
    }
    if workspace == Workspace::Docs && docs_cli::compare::VERBS.contains(&input[0].as_str()) {
        return docs_cli::compare::run(&input[0], &input[1..]).map(Some);
    }
    if workspace == Workspace::Docs && slide_comments_cli::VERBS.contains(&input[0].as_str()) {
        return slide_comments_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Docs && slide_links_cli::VERBS.contains(&input[0].as_str()) {
        return slide_links_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Docs && slide_media_cli::VERBS.contains(&input[0].as_str()) {
        return slide_media_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Docs && master_cli::VERBS.contains(&input[0].as_str()) {
        return master_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Docs && workbook_cli::VERBS.contains(&input[0].as_str()) {
        return workbook_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Docs && report_cli::VERBS.contains(&input[0].as_str()) {
        return report_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Docs && pdf_cli::VERBS.contains(&input[0].as_str()) {
        return pdf_cli::run(&input[0], &input[1..]);
    }
    if matches!(workspace, Workspace::Audio | Workspace::Video)
        && aaf_cli::VERBS.contains(&input[0].as_str())
    {
        return aaf_cli::run(workspace.name(), &input[0], &input[1..]);
    }
    if workspace == Workspace::Draw && draw_perspective_cli::VERBS.contains(&input[0].as_str()) {
        return draw_perspective_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && level_controls_cli::VERBS.contains(&input[0].as_str()) {
        return level_controls_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && scene_detection_cli::VERBS.contains(&input[0].as_str()) {
        return scene_detection_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && point_track_cli::VERBS.contains(&input[0].as_str()) {
        return point_track_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && audio_keys_cli::VERBS.contains(&input[0].as_str()) {
        return audio_keys_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && input[0] == "read-timeline" {
        return video::movie_import::read_timeline(&input[1..]).map(Some);
    }
    if workspace == Workspace::Video && video::proxy::VERBS.contains(&input[0].as_str()) {
        return video::proxy::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && video::recording_slate::VERBS.contains(&input[0].as_str()) {
        return video::recording_slate::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && input[0] == video::footage::VERB {
        return video::footage::run(&input[1..]);
    }
    if workspace == Workspace::Video && video::recordings::VERBS.contains(&input[0].as_str()) {
        return video::recordings::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && input[0] == "preview-recording" {
        return video::recording_preview::run(&input[1..]);
    }
    if workspace == Workspace::Video && video::transcripts::VERBS.contains(&input[0].as_str()) {
        return video::transcripts::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && video::speech::VERBS.contains(&input[0].as_str()) {
        return video::speech::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Sculpt && sculpt_cli::organic::VERBS.contains(&input[0].as_str()) {
        return sculpt_cli::organic::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Sculpt && sculpt_cli::texture_ray::VERBS.contains(&input[0].as_str())
    {
        return sculpt_cli::texture_ray::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Sculpt
        && sculpt_cli::texture_picks::VERBS.contains(&input[0].as_str())
    {
        return sculpt_cli::texture_picks::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Sculpt && sculpt_cli::texture_mix::VERBS.contains(&input[0].as_str())
    {
        return sculpt_cli::texture_mix::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Sculpt
        && sculpt_cli::texture_stack::VERBS.contains(&input[0].as_str())
    {
        return sculpt_cli::texture_stack::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Sculpt && sculpt_cli::decal::VERBS.contains(&input[0].as_str()) {
        return sculpt_cli::decal::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Sculpt && sculpt_cli::modifiers::VERBS.contains(&input[0].as_str()) {
        return sculpt_cli::modifiers::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Sculpt && sculpt_cli::density::VERBS.contains(&input[0].as_str()) {
        return sculpt_cli::density::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Sculpt && sculpt_cli::components::VERBS.contains(&input[0].as_str())
    {
        return sculpt_cli::components::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Sculpt && sculpt_cli::geometry::VERBS.contains(&input[0].as_str()) {
        return sculpt_cli::geometry::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Sculpt && sculpt_cli::rigging::VERBS.contains(&input[0].as_str()) {
        return sculpt_cli::rigging::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Sculpt && sculpt_cli::character::VERBS.contains(&input[0].as_str()) {
        return sculpt_cli::character::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Canvas && canvas::brand::VERBS.contains(&input[0].as_str()) {
        return canvas::brand::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && video::episode_audio::VERBS.contains(&input[0].as_str()) {
        return video::episode_audio::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && video::range_edit::VERBS.contains(&input[0].as_str()) {
        let [verb, path, args @ ..] = input.as_slice() else {
            return Err("Expected a Video project path".into());
        };
        return video::range_edit::run(&ProjectFile::new(path), verb, args);
    }
    if workspace == Workspace::Video && video::guides::VERBS.contains(&input[0].as_str()) {
        return video::guides::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && video::gaps::VERBS.contains(&input[0].as_str()) {
        let [verb, path, args @ ..] = input.as_slice() else {
            return Err("Provide a project path".into());
        };
        return video::gaps::run(&ProjectFile::new(path), verb, args);
    }
    if workspace == Workspace::Video && video::monitor::VERBS.contains(&input[0].as_str()) {
        return video::monitor::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && video::snapshots::VERBS.contains(&input[0].as_str()) {
        return video::snapshots::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && input[0] == "read-scopes" {
        return video::scopes::run(&input[1..]);
    }
    if workspace == Workspace::Video && video::clip_grade::VERBS.contains(&input[0].as_str()) {
        return video::clip_grade::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && video::paste_attributes::VERBS.contains(&input[0].as_str())
    {
        return video::paste_attributes::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && video::replace_picture::VERBS.contains(&input[0].as_str()) {
        return video::replace_picture::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && video::frame_hold::VERBS.contains(&input[0].as_str()) {
        return video::frame_hold::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && video::label_presets::VERBS.contains(&input[0].as_str()) {
        return video::label_presets::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && video::clip_labels::VERBS.contains(&input[0].as_str()) {
        return video::clip_labels::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && video::episode::VERBS.contains(&input[0].as_str()) {
        return video::episode::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && video::episode_render::VERBS.contains(&input[0].as_str()) {
        return video::episode_render::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video
        && video::episode_publication::VERBS.contains(&input[0].as_str())
    {
        return video::episode_publication::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && video::episode_delivery::VERBS.contains(&input[0].as_str())
    {
        return video::episode_delivery::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && video::episode_plan::VERBS.contains(&input[0].as_str()) {
        return video::episode_plan::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && video::episode_package::VERBS.contains(&input[0].as_str()) {
        return video::episode_package::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && video::episode_graphics::VERBS.contains(&input[0].as_str())
    {
        return video::episode_graphics::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && video::product_insert::VERBS.contains(&input[0].as_str()) {
        return video::product_insert::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Video && input[0] == "codec-status" {
        if input.len() != 1 {
            return Err("Expected liris video codec-status".into());
        }
        return Ok(Some(liris::CodecTools::availability()));
    }

    if workspace == Workspace::Sculpt && sculpt_cli::DETAIL_VERBS.contains(&input[0].as_str()) {
        return sculpt_cli::run_detail(&input[0], &input[1..]);
    }
    if workspace == Workspace::Audio && input[0] == audio::editor_report::VERB {
        return audio::editor_report::run(&input[1..]);
    }
    if workspace == Workspace::Audio && audio::arrangements::VERBS.contains(&input[0].as_str()) {
        return audio::arrangements::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Audio && input[0] == audio::transients::VERB {
        return audio::transients::run(&input[1..]);
    }
    if workspace == Workspace::Audio && input[0] == audio::note::VERB {
        return audio::note::run(&input[1..]);
    }
    if workspace == Workspace::Audio && input[0] == audio::analyze::VERB {
        return audio::analyze::run(&input[1..]);
    }
    if workspace == Workspace::Audio && input[0] == audio::stereo_review::VERB {
        return audio::stereo_review::run(&input[1..]);
    }
    if workspace == Workspace::Audio && input[0] == audio::range_audition::VERB {
        return audio::range_audition::run(&input[1..]);
    }
    if workspace == Workspace::Audio && input[0] == audio::approved_stream::VERB {
        return audio::approved_stream::run(&input[1..]);
    }
    if workspace == Workspace::Audio && input[0] == audio::monitor::VERB {
        return audio::monitor::run(&input[1..]);
    }
    if workspace == Workspace::Audio && audio::unique_pattern::VERBS.contains(&input[0].as_str()) {
        return audio::unique_pattern::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Audio && input[0] == audio::return_test::VERB {
        return audio::return_test::run(&input[1..]);
    }
    if workspace == Workspace::Audio && audio::take_timing::VERBS.contains(&input[0].as_str()) {
        return audio::take_timing::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Audio && input[0] == audio::roundtrip::VERB {
        return audio::roundtrip::run(&input[1..]);
    }
    if workspace == Workspace::Audio && audio::waveform_sync::VERBS.contains(&input[0].as_str()) {
        return audio::waveform_sync::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Audio && audio::consolidate::VERBS.contains(&input[0].as_str()) {
        return audio::consolidate::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Audio && audio::heal::VERBS.contains(&input[0].as_str()) {
        return audio::heal::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Audio && audio::punch::VERBS.contains(&input[0].as_str()) {
        return audio::punch::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Audio && audio::repeat::VERBS.contains(&input[0].as_str()) {
        return audio::repeat::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Audio && audio::clip_gain::VERBS.contains(&input[0].as_str()) {
        return audio::clip_gain::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Audio && audio::mix_transfer::VERBS.contains(&input[0].as_str()) {
        return audio::mix_transfer::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Audio && audio::mix_range::VERBS.contains(&input[0].as_str()) {
        return audio::mix_range::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Audio && audio::split_mono::VERBS.contains(&input[0].as_str()) {
        return audio::split_mono::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Audio && audio::track_print::VERBS.contains(&input[0].as_str()) {
        return audio::track_print::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Audio && audio::strip_preset::VERBS.contains(&input[0].as_str()) {
        return audio::strip_preset::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Audio && audio::strip_silence::VERBS.contains(&input[0].as_str()) {
        return audio::strip_silence::run(&input);
    }
    if workspace == Workspace::Audio && audio::plugin_bounce::VERBS.contains(&input[0].as_str()) {
        return audio::plugin_bounce::run(&input);
    }
    if workspace == Workspace::Audio && input[0] == audio::vst3::VERB {
        return audio::vst3::inspect(&input[1..]).map(Some);
    }
    if workspace == Workspace::Audio && audio::sample_browser::VERBS.contains(&input[0].as_str()) {
        return audio::sample_browser::run(&input);
    }
    if workspace == Workspace::Audio && input[0] == "read-mix-effects" {
        return if input.len() == 1 {
            Ok(Some(liris::mixer_effect_catalog()))
        } else {
            Err("Expected liris audio read-mix-effects".into())
        };
    }
    if workspace == Workspace::Video
        && video::animation_exchange::VERBS.contains(&input[0].as_str())
    {
        return video::animation_exchange::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Audio && input[0] == "midi-info" {
        return audio::midi_import::info(&input[1..]).map(Some);
    }
    if workspace == Workspace::Docs
        && docs_cli::merge_recipients::VERBS.contains(&input[0].as_str())
    {
        return docs_cli::merge_recipients::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Docs && docs_cli::deck_timing::VERBS.contains(&input[0].as_str()) {
        return docs_cli::deck_timing::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Canvas && canvas::duplicate::VERBS.contains(&input[0].as_str()) {
        return canvas::duplicate::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Sculpt && stencil_cli::VERBS.contains(&input[0].as_str()) {
        return stencil_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Sculpt && sketch_arc_cli::VERBS.contains(&input[0].as_str()) {
        return sketch_arc_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Sculpt && sketch_dxf_cli::VERBS.contains(&input[0].as_str()) {
        return sketch_dxf_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Sculpt && material_sbs_cli::VERBS.contains(&input[0].as_str()) {
        return material_sbs_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Sculpt && material_transfer_cli::VERBS.contains(&input[0].as_str()) {
        return material_transfer_cli::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Photo && photo::develop_variants::VERBS.contains(&input[0].as_str())
    {
        return photo::develop_variants::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Photo && photo::import_choices::VERBS.contains(&input[0].as_str()) {
        return photo::import_choices::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Photo && photo::actions::VERBS.contains(&input[0].as_str()) {
        return photo::actions::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Photo && photo::thumbnail::VERBS.contains(&input[0].as_str()) {
        return photo::thumbnail::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Photo && photo::dimensions::VERBS.contains(&input[0].as_str()) {
        return photo::dimensions::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Photo && photo::layer_comps::VERBS.contains(&input[0].as_str()) {
        return photo::layer_comps::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Photo && photo::stack_modes::VERBS.contains(&input[0].as_str()) {
        return photo::stack_modes::run(&input[0], &input[1..]);
    }
    if workspace == Workspace::Photo && photo::depth::VERBS.contains(&input[0].as_str()) {
        return photo::depth::run(&input[0], &input[1..]);
    }
    if input.len() < 2 {
        return Err("Expected a project file. Run liris help".into());
    }
    let op = input.remove(0);
    let project = ProjectFile::new(input.remove(0));
    if workspace == Workspace::Draw && draw_grid_cli::VERBS.contains(&op.as_str()) {
        return draw_grid_cli::run(&project, &op, &input);
    }
    if workspace == Workspace::Draw
        && (path_cli::SIMPLIFY_VERBS.contains(&op.as_str())
            || path_cli::OUTLINE_VERBS.contains(&op.as_str())
            || path_cli::ENDPOINT_VERBS.contains(&op.as_str())
            || path_cli::ANCHOR_VERBS.contains(&op.as_str()))
    {
        return path_cli::run(&project, &op, &input).map(Some);
    }
    if handoff_cli::VERBS.contains(&op.as_str()) {
        return handoff_cli::run(&project, &op, &input);
    }
    if matches!(workspace, Workspace::Draw | Workspace::Canvas)
        && selection_cli::VERBS.contains(&op.as_str())
    {
        return selection_cli::run(&project, &op, &input);
    }
    if workspace == Workspace::Video && markers_cli::VERBS.contains(&op.as_str()) {
        return markers_cli::run(&project, &op, &input);
    }
    if revision_cli::VERBS.contains(&op.as_str()) {
        return revision_cli::run(&project, &op, &input);
    }
    if versions_cli::VERBS.contains(&op.as_str()) {
        return versions_cli::run(&project, &op, &input);
    }
    if workspace == Workspace::Audio && audio::instruments::VERBS.contains(&op.as_str()) {
        return audio::instruments::run(&op, &project, &input);
    }
    if workspace == Workspace::Video && video::through_edits::VERBS.contains(&op.as_str()) {
        return video::through_edits::run(&project, &op, &input);
    }
    if workspace == Workspace::Video && video::source_frames::VERBS.contains(&op.as_str()) {
        return video::source_frames::run(&project, &op, &input);
    }
    if workspace == Workspace::Video && video::caption_gestures::VERBS.contains(&op.as_str()) {
        return video::caption_gestures::run(&project, &op, &input);
    }
    if workspace == Workspace::Video && video::paste_keys::VERBS.contains(&op.as_str()) {
        return video::paste_keys::run(&project, &op, &input);
    }
    if workspace == Workspace::Video && video::reverse_keys::VERBS.contains(&op.as_str()) {
        return video::reverse_keys::run(&project, &op, &input);
    }
    if workspace == Workspace::Video && video::window_link::VERBS.contains(&op.as_str()) {
        return video::window_link::run(&project, &op, &input);
    }
    if workspace == Workspace::Video && video::expression::VERBS.contains(&op.as_str()) {
        return video::expression::run(&op, &project, &input);
    }
    if workspace == Workspace::Video && video::controller::VERBS.contains(&op.as_str()) {
        return video::controller::run(&project, &op, &input);
    }
    if workspace == Workspace::Video && video::mask_stack::VERBS.contains(&op.as_str()) {
        return video::mask_stack::run(&op, &project, &input);
    }
    if workspace == Workspace::Video && video::motion_scene::VERBS.contains(&op.as_str()) {
        return video::motion_scene::run(&op, &project, &input);
    }
    if workspace == Workspace::Video && video::multicam::VERBS.contains(&op.as_str()) {
        return video::multicam::run(&op, &project, &input);
    }
    if workspace == Workspace::Sculpt && material_comments_cli::VERBS.contains(&op.as_str()) {
        return material_comments_cli::run(&op, &project, &input);
    }
    if workspace == Workspace::Sculpt && material_cli::VERBS.contains(&op.as_str()) {
        return material_cli::run(&op, &project, &input);
    }
    if workspace == Workspace::Sculpt && sketch_cli::handles(&op) {
        return sketch_cli::run(&op, &project, &input);
    }
    if matches!(workspace, Workspace::Draw | Workspace::Canvas)
        && gradient_presets_cli::verbs().any(|verb| verb == op)
    {
        return gradient_presets_cli::run(&op, &project, &input);
    }
    if workspace == Workspace::Draw && appearance_cli::verbs().any(|verb| verb == op) {
        return appearance_cli::run(&op, &project, &input);
    }
    if workspace == Workspace::Draw && envelope_cli::verbs().any(|verb| verb == op) {
        return envelope_cli::run(&op, &project, &input);
    }
    if workspace == Workspace::Draw && object_blend_cli::VERBS.contains(&op.as_str()) {
        return object_blend_cli::run(&project, &op, &input);
    }
    if workspace == Workspace::Draw && compound_cli::verbs().any(|verb| verb == op) {
        return compound_cli::run(&op, &project, &input);
    }
    if workspace == Workspace::Canvas && canvas::publication::verbs().any(|verb| verb == op) {
        return canvas::publication::run(&project, &op, &input);
    }
    if op == "import-sheet" {
        return docs_cli::import_sheet(&project, &input).map(Some);
    }
    let mut expected = None;
    let revision_index = if let Some(start) =
        video::symbols::positions(&op).or_else(|| video::compositions::positions(&op))
    {
        (start..input.len())
            .step_by(2)
            .find(|&i| input[i] == "--if-revision")
    } else if let Some(start) =
        video::captions::positions(&op).filter(|_| workspace == Workspace::Video)
    {
        (start..input.len())
            .step_by(2)
            .find(|&i| input[i] == "--if-revision")
    } else if let Some(command) = audio::sequence_command(&op) {
        (command.position_count()..input.len())
            .step_by(2)
            .find(|&i| input[i] == "--if-revision")
    } else if op == "add-frame" {
        (canvas::frame_option_start(&input)..input.len())
            .step_by(2)
            .find(|&i| input[i] == "--if-revision")
    } else if matches!(op.as_str(), "align" | "distribute") {
        (arrange_cli::option_start(&input)..input.len())
            .step_by(2)
            .find(|&i| input[i] == "--if-revision")
    } else if workspace == Workspace::Photo
        && matches!(
            op.as_str(),
            "preview-contact-sheet" | "export-contact-sheet"
        )
    {
        photo::contact_sheet::revision_index(&input)
    } else if workspace == Workspace::Photo
        && matches!(op.as_str(), "preview-slides" | "export-slides")
    {
        photo::slides::revision_index(&input, usize::from(op == "export-slides"))
    } else if matches!(
        op.as_str(),
        "preview-catalog-fields"
            | "edit-catalog-fields"
            | "preview-smart-album"
            | "edit-smart-album"
            | "preview-photo-stack"
            | "edit-photo-stack"
            | "preview-photo-trash"
            | "edit-photo-trash"
    ) {
        (0..input.len())
            .step_by(2)
            .find(|&i| input[i] == "--if-revision")
    } else if matches!(op.as_str(), "preview-catalog-sync" | "sync-catalog") {
        (1..input.len())
            .step_by(2)
            .find(|&i| input[i] == "--if-revision")
    } else if matches!(op.as_str(), "preview-development" | "develop") {
        let start = if op == "develop" { 1 } else { 2 };
        photo::development::revision_index(&input, start)
    } else if matches!(
        op.as_str(),
        "export-photo"
            | "preview-repair"
            | "preview-xmp"
            | "import-xmp"
            | "export-xmp"
            | "place-smart"
            | "replace-smart"
            | "edit-smart"
            | "export-smart"
    ) {
        (2..input.len())
            .step_by(2)
            .find(|&i| input[i] == "--if-revision")
    } else if matches!(op.as_str(), "photos" | "add-photos") {
        (0..input.len())
            .step_by(2)
            .find(|&i| input[i] == "--if-revision")
    } else if matches!(
        op.as_str(),
        "remove-font"
            | "move-to-track"
            | "propose-paragraph"
            | "add-comment"
            | "reply-comment"
            | "add-photo"
            | "create-virtual-copy"
            | "place-photo"
            | "include-photo"
            | "exclude-photo"
    ) {
        (2..input.len())
            .step_by(2)
            .find(|&i| input[i] == "--if-revision")
    } else if op == "export-chart" {
        (3..input.len())
            .step_by(2)
            .find(|&i| input[i] == "--if-revision")
    } else if op == "render-slide" || (workspace == Workspace::Docs && op == "export-slides") {
        let start = if op == "render-slide" { 2 } else { 1 };
        (start..input.len()).find(|&i| input[i] == "--if-revision")
    } else if matches!(op.as_str(), "read-pivot-details" | "show-pivot-details") {
        (3..input.len())
            .step_by(2)
            .find(|&i| input[i] == "--if-revision")
    } else if matches!(
        op.as_str(),
        "set-cell"
            | "preview-split-column"
            | "split-column"
            | "set-range"
            | "format-range"
            | "add-highlight-rule"
            | "set-list-validation"
            | "check-list-validation"
            | "add-chart"
            | "set-chart"
            | "remove-chart"
            | "read-chart"
            | "add-table"
            | "set-table"
            | "remove-table"
            | "read-table"
            | "add-pivot"
            | "set-pivot"
            | "refresh-pivot"
            | "remove-pivot"
            | "read-pivot"
    ) {
        (2..input.len())
            .step_by(2)
            .find(|&i| input[i] == "--if-revision")
    } else if matches!(
        op.as_str(),
        "set"
            | "add-board"
            | "set-board"
            | "reorder-board"
            | "fit-board"
            | "set-frame"
            | "set-frame-item"
            | "add-color"
            | "set-color"
            | "add-color-mode"
            | "rename-color-mode"
            | "bind-color"
            | "unbind-color"
            | "add-paragraph"
            | "set-paragraph"
            | "add-slide"
            | "set-slide"
            | "merge"
            | "add-sheet"
            | "rename-sheet"
            | "format-text"
            | "paint"
            | "clone"
            | "heal"
            | "repair"
            | "add-layer"
            | "set-photo"
            | "set-mix-track"
            | "add-mix-bus"
            | "remove-mix-bus"
            | "remove-photo"
            | "detach-virtual-copy"
            | "add-album"
            | "set-album"
            | "remove-album"
            | "save-filter"
            | "remove-filter"
            | "add-mask"
            | "set-mask"
            | "remove-mask"
            | "apply-mask"
            | "read-smart"
            | "rasterize-smart"
            | "add-text"
            | "text-on-path"
            | "set-text"
            | "add-font"
            | "add-font-family"
            | "add-track"
            | "set-track"
            | "remove-track"
            | "add-font-collection"
            | "set-font-collection"
            | "remove-font-collection"
            | "set-motion-path"
            | "clear-motion-path"
            | "detach-motion-guide"
            | "set-guide"
            | "set-texture"
            | "import-texture-mask"
            | "export-texture"
            | "export-texture-mask"
            | "export-texture-channel"
            | "bake"
            | "onion"
            | "set-mesh-map"
            | "export-mesh-map"
            | "export-midi"
            | "export-stems"
            | "export-prototype"
            | "export-colors"
            | "preview-outline"
            | "import-outline"
    ) {
        // Option values may contain the literal text of a flag.
        (1..input.len())
            .step_by(2)
            .find(|&i| input[i] == "--if-revision")
    } else if matches!(
        op.as_str(),
        "create-texture"
            | "paint-texture"
            | "remove-texture"
            | "add-texture-layer"
            | "set-texture-layer"
            | "duplicate-texture-layer"
            | "remove-texture-layer"
            | "flatten-texture"
            | "add-texture-mask"
            | "set-texture-mask"
            | "copy-texture-mask"
            | "paint-texture-mask"
            | "invert-texture-mask"
            | "invert-texture-mask-values"
            | "fit-camera"
            | "clear-texture-mask"
            | "remove-texture-mask"
            | "fill-texture-channel"
            | "paint-texture-channel"
            | "remove-texture-channel"
            | "remove-mesh-map"
            | "preview-merge"
            | "preview"
    ) {
        (0..input.len())
            .step_by(2)
            .find(|&i| input[i] == "--if-revision")
    } else if op == "place-mov" {
        (2..input.len()).find(|&i| input[i] == "--if-revision")
    } else if matches!(
        op.as_str(),
        "place" | "place-sequence" | "place-midi" | "record-pcm" | "record-midi"
    ) {
        let start = if workspace == Workspace::Sculpt { 1 } else { 2 };
        (start..input.len())
            .step_by(2)
            .find(|&i| input[i] == "--if-revision")
    } else {
        input.iter().position(|arg| arg == "--if-revision")
    };
    if let Some(i) = revision_index {
        expected = Some(
            input
                .get(i + 1)
                .ok_or("Missing revision")?
                .parse::<u64>()
                .map_err(|_| "Invalid revision")?,
        );
        input.drain(i..i + 2);
    }
    if matches!(
        op.as_str(),
        "preview-unpack-composition" | "unpack-composition"
    ) && expected.is_none()
    {
        return Err("Composition unpack preview and apply require --if-revision".into());
    }
    if matches!(op.as_str(), "preview-split-column" | "split-column") && expected.is_none() {
        return Err("Column split preview and apply require --if-revision".into());
    }
    if matches!(
        op.as_str(),
        "preview-catalog-fields" | "edit-catalog-fields"
    ) && expected.is_none()
    {
        return Err("Photo catalog fields preview and apply require --if-revision".into());
    }
    if matches!(op.as_str(), "preview-photo-trash" | "edit-photo-trash") && expected.is_none() {
        return Err("Photo recovery preview and apply require --if-revision".into());
    }
    if matches!(op.as_str(), "preview-photo-stack" | "edit-photo-stack") && expected.is_none() {
        return Err("Photo stack preview and apply require --if-revision".into());
    }
    if matches!(op.as_str(), "preview-smart-album" | "edit-smart-album") && expected.is_none() {
        return Err("Smart album preview and apply require --if-revision".into());
    }
    if matches!(op.as_str(), "preview-catalog-sync" | "sync-catalog") && expected.is_none() {
        return Err("Photo catalog sync preview and apply require --if-revision".into());
    }
    let args = &input[..];
    if workspace == Workspace::Sculpt && sculpt_cli::physics::VERBS.contains(&op.as_str()) {
        return sculpt_cli::physics::run(&project, &op, args, expected).map(Some);
    }
    if workspace == Workspace::Sculpt && sculpt_cli::animation::VERBS.contains(&op.as_str()) {
        return sculpt_cli::animation::run(&project, &op, args, expected).map(Some);
    }
    if workspace == Workspace::Sculpt
        && matches!(
            op.as_str(),
            "path-render" | "path-sequence" | "inspect-path"
        )
    {
        return sculpt_cli::lighting::render(&project, &op, args, expected);
    }
    if workspace == Workspace::Sculpt && sculpt_cli::lighting::VERBS.contains(&op.as_str()) {
        return sculpt_cli::lighting::run(&project, &op, args, expected).map(Some);
    }
    if workspace == Workspace::Audio
        && matches!(op.as_str(), "split-placement" | "preview-split-placement")
    {
        return audio::run_split_placement(&project, &op, args, expected);
    }
    if workspace == Workspace::Audio && matches!(op.as_str(), "note-tool" | "preview-note-tool") {
        return audio::run_note_tool(&project, &op, args, expected);
    }
    if workspace == Workspace::Canvas
        && matches!(op.as_str(), "suggest-layout" | "apply-layout-suggestion")
    {
        return canvas::layout_suggestion(&project, &op, args, expected);
    }
    if workspace == Workspace::Audio && matches!(op.as_str(), "record-pcm" | "record-midi") {
        return audio::recording::run(&project, &op, args, expected).map(Some);
    }
    if workspace == Workspace::Video && video::title_holds::VERBS.contains(&op.as_str()) {
        return video::title_holds::run(&project, &op, args, expected);
    }
    if workspace == Workspace::Sculpt && op == "import-texture-mask" {
        return sculpt_cli::mask_bitmap::run(&project, args, expected).map(Some);
    }
    let read_only = matches!(
        op.as_str(),
        "inspect-motion-sheet"
            | "render-motion-sheet"
            | "preview-merge"
            | "merge"
            | "export-prototype"
            | "export-colors"
            | "export-texture-mask"
            | "export-texture-channel"
            | "bake"
            | "onion"
            | "export-mesh-map"
            | "preview-colors"
            | "slides"
            | "export-slides"
            | "preview-slides"
            | "preview-contact-sheet"
            | "export-contact-sheet"
            | "read-print-layout"
            | "render-print-page"
            | "export-print-layout"
            | "export-print-template"
            | "render-slide"
            | "read-chart"
            | "read-table"
            | "read-review"
            | "read-cameras"
            | "fit-camera"
            | "read-mixer"
            | "read-compositions"
            | "read-composition-unpack"
            | "preview-unpack-composition"
            | "read-composition"
            | "render-composition"
            | "read-symbols"
            | "read-symbol"
            | "render-symbol"
            | "read-captions"
            | "export-captions"
            | "read-pivot"
            | "read-pivot-details"
            | "font-collections"
            | "photos"
            | "read-smart"
            | "export-smart"
            | "preview-development"
            | "preview-catalog-sync"
            | "read-photo-trash"
            | "preview-photo-trash"
            | "read-photo-stacks"
            | "preview-photo-stack"
            | "read-smart-albums"
            | "preview-smart-album"
            | "preview-catalog-fields"
            | "preview-repair"
            | "export-photo"
            | "preview-xmp"
            | "export-xmp"
            | "export-chart"
            | "preview-outline"
            | "preview"
            | "preview-edit"
            | "lanes"
            | "seek"
            | "export-otio"
            | "export-fcpxml"
            | "export-midi"
            | "export-stems"
            | "selection"
            | "colors"
            | "inspect"
            | "bounds"
            | "view-bounds"
            | "points"
            | "export"
            | "export-texture"
            | "mesh"
            | "read-scene"
            | "export-scene-glb"
            | "export-animated-scene-glb"
            | "object-mesh"
            | "render"
            | "sample"
            | "bounce"
            | "boards"
            | "read-range"
            | "preview-split-column"
            | "read-list-validation"
            | "read-list-validation-options"
            | "read-highlight-rules"
            | "check-list-validation"
    );
    let creates_project = matches!(op.as_str(), "new" | "import" | "import-animated-scene-glb");
    if expected.is_some() && creates_project {
        return Err("Revision checks require an existing project".into());
    }
    if creates_project {
        let mut report = None;
        let document = if op == "new" && workspace == Workspace::Docs {
            docs_cli::new(args)?
        } else if op == "new"
            && matches!(workspace, Workspace::Audio | Workspace::Sculpt)
            && args.is_empty()
        {
            Document::new(1920, 1080)?
        } else if op == "new" && workspace == Workspace::Photo {
            photo::new_document(&project, args)?
        } else if op == "new" {
            let p = props(args)?;
            only_options(&p, &["width", "height"])
                .map_err(|error| name_options(workspace, "new", error))?;
            if args.len() != 4 {
                return Err("Provide --width and --height".into());
            }
            let size = |k: &str| {
                p[k].as_f64()
                    .ok_or_else(|| format!("Expected a number for --{k}"))
            };
            Document::new_sized(size("width")?, size("height")?)?
        } else if workspace == Workspace::Photo {
            photo::import(&project, args)?
        } else if workspace == Workspace::Audio {
            audio::import(&project, args)?
        } else if workspace == Workspace::Sculpt {
            if op == "import-animated-scene-glb" {
                let (document, details) = sculpt_cli::import_animated_scene_glb(&project, args)?;
                report = Some(details);
                document
            } else {
                let (document, details) = sculpt_cli::import(&project, args)?;
                report = details;
                document
            }
        } else if workspace == Workspace::Docs {
            docs_cli::import(&project, args)?
        } else if workspace == Workspace::Video {
            let (document, prepared) = video::movie_import::import(&project, args)?;
            report = prepared;
            document
        } else {
            let [source] = args else {
                return Err(format!(
                    "Expected liris {} import PROJECT SOURCE.svg or - for stdin",
                    workspace.name()
                ));
            };
            import_svg(&project, source)?
        };
        let saved = project.create(document).map_err(|e| e.to_string())?;
        let mut response = json!({"revision":saved.revision,"action":op});
        if let Some(report) = report {
            response["report"] = report;
        }
        return Ok(Some(response));
    }
    if read_only {
        let snapshot = project.read().map_err(|e| e.to_string())?;
        let revision = snapshot.revision;
        // Check the same immutable snapshot that supplies the result. A second
        // file read could race a concurrent edit before the export starts.
        if let Some(expected) = expected
            && expected != revision
        {
            return Err(liris::ProjectError::Conflict {
                current_revision: revision,
            }
            .to_string());
        }
        return match op.as_str() {
            "inspect-motion-sheet" | "render-motion-sheet" if workspace == Workspace::Sculpt => {
                sculpt_cli::motion_review::run(&snapshot, &op, args, expected)
            }
            "bake" => sculpt_cli::bake(&snapshot, args),
            "export-scene-glb" => sculpt_cli::export_scene_glb(&snapshot, args),
            "export-animated-scene-glb" if expected.is_some() => {
                sculpt_cli::export_animated_scene_glb(&snapshot, args)
            }
            "export-animated-scene-glb" => {
                Err("Animated Sculpt scene GLB export requires --if-revision".into())
            }
            "fit-camera" => {
                if expected.is_none() {
                    return Err("liris sculpt fit-camera requires --if-revision".into());
                }
                sculpt_cli::fit_camera(&snapshot, args)
            }
            "read-cameras" if args.is_empty() => {
                let mut cameras = snapshot.document.sculpt_cameras();
                cameras["revision"] = json!(snapshot.revision);
                Ok(Some(cameras))
            }
            "read-cameras" => Err("Expected liris sculpt read-cameras PROJECT".into()),
            "onion" => video::onion::render(&snapshot, args),
            "export-mesh-map" => sculpt_cli::export_mesh_map(&snapshot, args),
            "preview-edit" => video::preview_edit(&snapshot, args).map(Some),
            "preview" => canvas::prototype_args(&snapshot, args).map(Some),
            "export-prototype" => canvas::export_prototype(&snapshot, args),
            "export-colors" => canvas::export_colors(&snapshot, args),
            "export-texture-mask" | "export-texture-channel" => {
                sculpt_cli::export_texture_scalar(&snapshot, &op, args)
            }
            "preview-colors" => canvas::preview_colors(&snapshot, args).map(Some),
            "slides" => docs_cli::slides(&snapshot, args).map(Some),
            "preview-development" => {
                photo::development::preview(&snapshot, args, expected.is_some())
            }
            "preview-catalog-sync" => photo::catalog_sync::preview(&snapshot, args).map(Some),
            "read-photo-trash" => photo::trash::read(&snapshot, args).map(Some),
            "preview-photo-trash" => photo::trash::preview(&snapshot, args).map(Some),
            "read-photo-stacks" => photo::stacks::read(&snapshot, args).map(Some),
            "preview-photo-stack" => photo::stacks::preview(&snapshot, args).map(Some),
            "read-smart-albums" => photo::smart_albums::read(&snapshot, args).map(Some),
            "preview-smart-album" => photo::smart_albums::preview(&snapshot, args).map(Some),
            "preview-catalog-fields" => photo::catalog_fields::preview(&snapshot, args).map(Some),
            "preview-repair" => {
                if expected.is_none() {
                    return Err("Specify --if-revision for the repair preview".into());
                }
                photo::preview_repair(snapshot, args)
            }
            "export-photo" => photo::development::export(&snapshot, args),
            "read-print-layout" => photo::print_layout::read(&snapshot, args),
            "render-print-page" | "export-print-layout" | "export-print-template" => {
                photo::print_layout::output(&snapshot, &op, args)
            }
            "preview-contact-sheet" | "export-contact-sheet" => {
                photo::contact_sheet::run(&snapshot, args, op == "export-contact-sheet")
            }
            "preview-slides" if workspace == Workspace::Photo => {
                photo::slides::preview(&snapshot, args)
            }
            "export-slides" if workspace == Workspace::Photo => {
                photo::slides::export(&snapshot, args)
            }
            "preview-xmp" => photo::sidecar::preview(&snapshot, args),
            "export-xmp" => photo::sidecar::export(&snapshot, args),
            "photos" => photo::library::read(&snapshot, args).map(Some),
            "read-smart" | "export-smart" => photo::read_smart(&snapshot, &op, args),
            "font-collections" => fonts_cli::collections(&snapshot, args).map(Some),
            "read-list-validation" | "read-list-validation-options" | "check-list-validation" => {
                docs_cli::read_list_validation(&snapshot, &op, args).map(Some)
            }
            "preview-split-column" => docs_cli::preview_split(&snapshot, args).map(Some),
            "read-highlight-rules" => docs_cli::read_highlight_rules(&snapshot, args).map(Some),
            "read-pivot" => docs_cli::pivot::read(&snapshot, args).map(Some),
            "read-pivot-details" => docs_cli::pivot::details(&snapshot, args).map(Some),
            "read-table" => docs_cli::table::read(&snapshot, args).map(Some),
            "read-mixer" if args.is_empty() => {
                let mut mixer = snapshot.document.read_mixer()?;
                mixer["revision"] = json!(revision);
                Ok(Some(mixer))
            }
            "read-mixer" => Err("Expected liris audio read-mixer PROJECT [--if-revision N]".into()),
            "read-review" if args.is_empty() => {
                let mut review = snapshot.document.paragraph_review();
                review["revision"] = json!(revision);
                Ok(Some(review))
            }
            "read-review" => {
                Err("Expected liris docs read-review PROJECT [--if-revision N]".into())
            }
            "read-compositions"
            | "read-composition"
            | "render-composition"
            | "read-composition-unpack"
            | "preview-unpack-composition" => video::compositions::read(&op, &snapshot, args),
            "read-symbols" | "read-symbol" | "render-symbol" => {
                video::symbols::read(&op, &snapshot, args)
            }
            "read-captions" => video::captions::read(&snapshot, args),
            "export-captions" => video::captions::export(&snapshot, args),
            "read-chart" => docs_cli::chart::read(&snapshot, args).map(Some),
            "export-chart" => docs_cli::chart::export(&snapshot, args),
            "export-slides" => docs_cli::export_slides(&snapshot, args),
            "render-slide" => docs_cli::render_slide(&snapshot, args),
            "preview-outline" => docs_cli::outline_preview_args(&snapshot, args).map(Some),
            "export-otio" => video::InterchangeFormat::Otio.export(&snapshot, args),
            "export-fcpxml" => video::InterchangeFormat::Fcpxml.export(&snapshot, args),
            "export-midi" => BeatExport::Midi.export(&snapshot, args),
            "export-stems" => BeatExport::Stems.export(&snapshot, args),
            "lanes" if args.is_empty() => video::lanes(&snapshot).map(Some),
            "lanes" => Err("Expected liris video lanes PROJECT [--if-revision N]".into()),
            "seek" => video::navigation::cli(&snapshot, args),
            "preview-merge" => docs_cli::preview_merge(&snapshot, args).map(Some),
            "merge" => docs_cli::merge(&snapshot, args),
            _ => read_snapshot(workspace, &op, args, snapshot),
        };
    }
    if workspace == Workspace::Sculpt && op == "edit-scene" && expected.is_none() {
        return Err("liris sculpt edit-scene requires --if-revision".into());
    }
    let removed_slide_links = if workspace == Workspace::Docs
        && op == "remove-slide"
        && let [id] = args
    {
        let before = project.read().map_err(|error| error.to_string())?;
        if expected.is_some_and(|revision| revision != before.revision) {
            return Err(liris::ProjectError::Conflict {
                current_revision: before.revision,
            }
            .to_string());
        }
        expected = Some(before.revision);
        Some(before.document.slide_incoming_link_count(id)?)
    } else {
        None
    };
    let edit = match (op.as_str(), args) {
        ("undo", []) => ProjectEdit::Undo,
        ("redo", []) => ProjectEdit::Redo,
        ("set-texture", _) => sculpt_cli::set_texture(args)?,
        ("set-mesh-map", _) => sculpt_cli::set_mesh_map(args)?,
        ("place-sequence", _) => video::sequence::place(args)?,
        ("add-frame", _) => ProjectEdit::Batch(
            EditBatch::try_from(canvas::add_frame(args)?).map_err(|error| error.to_string())?,
        ),
        ("set-frame" | "set-frame-item", _) => {
            let snapshot = project.read().map_err(|error| error.to_string())?;
            if expected.is_some_and(|expected| expected != snapshot.revision) {
                return Err(liris::ProjectError::Conflict {
                    current_revision: snapshot.revision,
                }
                .to_string());
            }
            expected = Some(snapshot.revision);
            let changes = if op == "set-frame" {
                canvas::set_frame(&snapshot, args)?
            } else {
                canvas::set_frame_item(&snapshot, args)?
            };
            ProjectEdit::Batch(EditBatch::try_from(changes).map_err(|error| error.to_string())?)
        }
        ("show-pivot-details", _) => ProjectEdit::Batch(
            EditBatch::try_from(vec![docs_cli::pivot::show_details(args, expected)?])
                .map_err(|error| error.to_string())?,
        ),
        ("add-pivot" | "set-pivot" | "refresh-pivot" | "remove-pivot", _) => ProjectEdit::Batch(
            EditBatch::try_from(vec![docs_cli::pivot::change(
                &project,
                &mut expected,
                &op,
                args,
            )?])
            .map_err(|error| error.to_string())?,
        ),
        ("place-mov", _) => video::movie_import::place(args)?,
        ("place-midi", _) => audio::midi_import::place(args)?,
        ("place", _) if workspace == Workspace::Sculpt => sculpt_cli::place(args)?,
        ("place", _) if workspace == Workspace::Audio => audio::place(args)?,
        ("place", _) => photo::place(args).map_err(|error| name_options(workspace, &op, error))?,
        ("place-smart" | "replace-smart", _) => photo::smart_placement(&op, args)
            .map_err(|error| name_options(workspace, &op, error))?,
        _ => {
            let changes =
                steps(workspace, &op, args).map_err(|error| name_options(workspace, &op, error))?;
            if expected.is_none() && changes.iter().any(photo::development::requires_revision) {
                return Err(
                    "Saving a development section state, master tone curve, local color adjustment, catalog optics or crop requires --if-revision"
                        .into(),
                );
            }
            if expected.is_none()
                && changes.iter().any(|change| {
                    change["op"] == "set_key"
                        && change["easing"].as_object().is_some_and(|easing| {
                            easing.values().any(|curve| curve.get("points").is_some())
                        })
                })
            {
                return Err("Saving intermediate easing points requires --if-revision".into());
            }
            let batch = if op == "apply" {
                EditBatch::with_files(changes, &mut |source, limit| {
                    if source == "-" {
                        return Err("place_image needs a file, not standard input".into());
                    }
                    photo::read_input(source, limit, "Picture")
                })
            } else {
                EditBatch::try_from(changes)
            };
            ProjectEdit::Batch(batch.map_err(|e| e.to_string())?)
        }
    };
    let texts = match &edit {
        ProjectEdit::Batch(batch) => batch.written_texts(),
        _ => Vec::new(),
    };
    let clips = match &edit {
        ProjectEdit::Batch(batch) => batch.placed_clips(),
        _ => Vec::new(),
    };
    // Ids can change when a placed model joins a scene, so the answer lists them.
    let known_objects = (workspace == Workspace::Sculpt && op == "place")
        .then(|| sculpt_cli::object_ids(&project))
        .transpose()?;
    let saved = project.update(expected, edit).map_err(|e| e.to_string())?;
    let mut result = json!({"revision":saved.revision,"action":op});
    if let ("duplicate", [id, new_id]) = (op.as_str(), args) {
        let ids = saved.document.copied_ids(id, new_id)?;
        if ids.len() > 1 {
            result["ids"] = json!(ids);
        }
    }
    if let ("place", Workspace::Audio, [id, ..]) = (op.as_str(), workspace, args) {
        let place = saved.document.audio_clip_place(id)?;
        for (name, value) in place.as_object().into_iter().flatten() {
            result[name] = value.clone();
        }
    }
    // A later operation of the batch can remove a clip again.
    let clips: Vec<_> = clips
        .iter()
        .filter_map(|id| saved.document.audio_clip_place(id).ok())
        .collect();
    if !clips.is_empty() {
        result["clips"] = json!(clips);
    }
    let texts = saved.document.text_reports(&texts);
    if !texts.is_empty() {
        result["text"] = json!(texts);
    }
    if op == "set-timeline" {
        result["timeline_clock"] = json!(saved.document.timeline_clock());
    }
    if matches!(op.as_str(), "edit-print-layout" | "import-print-template") {
        result["print"] = saved.document.photo_print_view()?;
    }
    if let Some(count) = removed_slide_links {
        result["removed_slide_links"] = json!(count);
    }
    if let Some(known) = known_objects {
        let scene = saved.document.inspect_sculpt_scene()?;
        let added = scene
            .objects
            .iter()
            .filter(|object| !known.contains(object.id))
            .map(|object| {
                let mut added = json!({"id":object.id,"name":object.name,"parent":object.parent});
                if let Some(bone) = object.bone {
                    added["bone"] = json!(bone);
                }
                if !object.rig_bones.is_empty() {
                    added["bones"] = json!(object.rig_bones.len());
                }
                added
            });
        result["objects"] = added.collect();
        // Several objects also have the name of their model, which can be new.
        if let Some(object) = scene.objects.iter().find(|item| !known.contains(item.id))
            && let Some(model) = object.collection
        {
            result["model"] = json!(model);
        }
    }
    if workspace == Workspace::Sculpt && op == "edit-scene" {
        result["scene"] = json!(saved.document.inspect_sculpt_scene()?);
    }
    if workspace == Workspace::Docs
        && matches!(
            op.as_str(),
            "apply"
                | "set-cell"
                | "set-range"
                | "split-column"
                | "clear-range"
                | "set-list-validation"
                | "clear-list-validation"
                | "undo"
                | "redo"
        )
    {
        let issues = saved.document.list_validation_issues();
        if !issues.is_empty() {
            result["list_validation_issues"] = json!(issues);
        }
    }
    Ok(Some(result))
}
fn main() -> ExitCode {
    if liris::guard_media_tools() {
        return ExitCode::SUCCESS;
    }
    match run().and_then(|value| value.map_or(Ok(()), write_stdout_line)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            diagnostic(json!({"error":error}));
            ExitCode::FAILURE
        }
    }
}

#[test]
fn each_advertised_command_has_examples_and_distinct_options() {
    for workspace in [
        Workspace::Canvas,
        Workspace::Draw,
        Workspace::Photo,
        Workspace::Video,
        Workspace::Audio,
        Workspace::Sculpt,
        Workspace::Docs,
    ] {
        for verb in command_verbs(workspace) {
            let description = describe(workspace, verb).unwrap();
            let name = workspace.name();
            assert_eq!(description["verb"], verb, "{name} {verb}");
            let syntax = description["syntax"].as_str().unwrap();
            let command = format!("liris {name} {verb}");
            assert!(
                syntax == command || syntax.starts_with(&format!("{command} ")),
                "{syntax}"
            );
            assert_eq!(syntax.matches("liris ").count(), 1, "{syntax}");
            assert!(
                description["examples"]
                    .as_array()
                    .is_some_and(|list| !list.is_empty()),
                "{name} {verb} has no example"
            );
            let mut options = std::collections::HashSet::new();
            for option in description["options"].as_array().into_iter().flatten() {
                let flag = option["name"].as_str().unwrap();
                assert!(options.insert(flag), "{name} {verb} repeats {flag}");
            }
            assert!(
                description.to_string().contains("\"batch"),
                "{name} {verb} must have a batch form or say that it has none"
            );
        }
    }
}

#[test]
fn a_description_shows_the_batch_form_of_its_own_example() {
    for (workspace, verb, expected) in [
        (Workspace::Canvas, "add-color", "add_color"),
        (Workspace::Canvas, "bind-color", "bind_color"),
        (Workspace::Canvas, "use-color-mode", "use_color_mode"),
        (Workspace::Draw, "move", "move"),
        (Workspace::Draw, "reorder", "reorder"),
    ] {
        let description = describe(workspace, verb).unwrap();
        assert_eq!(description["batch_example"][0]["op"], expected, "{verb}");
    }
    let colors = describe(Workspace::Canvas, "import-colors").unwrap();
    assert!(
        colors["batch"]
            .as_str()
            .unwrap()
            .contains("\"import_colors\"")
    );
    let refresh = describe(Workspace::Canvas, "refresh-asset-link").unwrap();
    assert!(refresh["batch"].as_str().unwrap().contains("no batch form"));
    assert_eq!(
        shell_words(r#"a 'b "c" d' "e \"f\"" '' g"#),
        ["a", "b \"c\" d", "e \"f\"", "", "g"]
    );
}
