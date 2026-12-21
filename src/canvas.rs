mod booklet;
pub(crate) mod brand;
pub(crate) mod component_cli;
pub(crate) mod duplicate;
pub(crate) mod idml;
mod index;
mod numbering;
pub(crate) mod package;
pub(crate) mod penpot;
pub(crate) mod publication;
mod relink;
pub(crate) mod sketch_design;
pub(crate) mod stories;
pub(crate) mod tables;

use std::{fs, path::Path};

use liris::{Artboard, Snapshot};
use serde_json::{Value, json};

use crate::Result;

pub(super) const VERBS: &[&str] = &[
    "new",
    "preview-publication-duplicate",
    "duplicate-publication-pages",
    "pack-brand-kit",
    "read-brand-kit",
    "preview-brand-kit",
    "apply-brand-kit",
    "set-brand-overrides",
    "clear-brand-kit",
    "export-brand-kit",
    "import",
    "inspect",
    "boards",
    "copy-selection",
    "preview-selection-export",
    "export-selection",
    "preview-paste",
    "paste-selection",
    "view-bounds",
    "add-board",
    "set-board",
    "remove-board",
    "reorder-board",
    "fit-board",
    "add-frame",
    "suggest-layout",
    "apply-layout-suggestion",
    "set-frame",
    "clear-frame",
    "set-frame-item",
    "clear-frame-item",
    "set-prototype-boolean",
    "clear-prototype-boolean",
    "set-interaction",
    "clear-interaction",
    "preview",
    "export-prototype",
    "colors",
    "export-colors",
    "preview-colors",
    "import-colors",
    "add-color",
    "set-color",
    "remove-color",
    "bind-color",
    "unbind-color",
    "add-color-mode",
    "rename-color-mode",
    "remove-color-mode",
    "use-color-mode",
    "set-board-color-mode",
    "align",
    "distribute",
    "scan-fonts",
    "inspect-font",
    "preview-font",
    "font-collections",
    "read-project-font-labels",
    "preview-font-session",
    "export-font-session",
    "edit-project-font-labels",
    "add-font-collection",
    "set-font-collection",
    "remove-font-collection",
    "add-font",
    "add-font-family",
    "remove-font",
    "add-text",
    "text-on-path",
    "set-text",
    "outline-text",
    "apply",
    "undo",
    "redo",
    "export",
    "render",
    "describe",
    "help",
];

pub(super) const BATCH_EXAMPLE: &str = r#"[{"op":"add_board","id":"cover","name":"Front cover","x":192,"y":0,"width":320.5,"height":200.25},{"op":"reorder_board","id":"cover","index":0}]"#;

pub(super) fn export(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    for warning in snapshot.document.draw_appearance_svg_losses() {
        crate::diagnostic(json!({"warning":warning}));
    }
    if snapshot.document.has_draw_compounds() {
        crate::diagnostic(
            json!({"warning":"SVG includes the current Draw compound paths; native projects retain members and live modes"}),
        );
    }

    if snapshot.document.has_canvas_components() {
        eprintln!(
            "{}",
            json!({"warning":"SVG includes current component artwork without native links or variants"})
        );
    }
    let (target, board) = match args {
        [target] => (target, None),
        [target, flag, board] if flag == "--board" => (target, Some(board)),
        [target, flag, range] if flag == "--range" && target != "-" => {
            return export_range(snapshot, target, range).map(Some);
        }
        [_, flag, _] if flag == "--range" => {
            return Err("A board range requires a new output directory".into());
        }
        _ => {
            return Err(
                "Expected OUTPUT.svg or - with optional --board ID, or DIRECTORY --range 1-3,5"
                    .into(),
            );
        }
    };
    if let Some(board) = board {
        stories::warn_overset(&snapshot.document, board)?;
    }
    if target == "-" {
        let svg = match board {
            Some(id) => snapshot.document.svg_for_board(id)?,
            None => snapshot.document.svg()?,
        };
        crate::write_stdout_line(svg)?;
        return Ok(None);
    }
    let path = Path::new(target);
    let bytes = match board {
        Some(id) => snapshot.write_svg_for_board(path, id),
        None => snapshot.write_svg(path),
    }
    .map_err(|error| error.to_string())?;
    let mut output = json!({"revision":snapshot.revision,"output":target,"bytes":bytes});
    if let Some(board) = board {
        output["board"] = json!(board);
    }
    Ok(Some(output))
}

fn export_range(snapshot: &Snapshot, target: &str, range: &str) -> Result<Value> {
    let boards = snapshot.document.artboards();
    let ordinals = board_ordinals(range, boards.len())?;
    for ordinal in &ordinals {
        if snapshot
            .document
            .publication_page_overset(&boards[*ordinal - 1].id)?
            .is_some()
        {
            stories::warn_overset(&snapshot.document, &boards[*ordinal - 1].id)?;
            break;
        }
    }
    let directory = Path::new(target);
    fs::create_dir(directory)
        .map_err(|error| format!("Cannot create {}: {error}", directory.display()))?;
    let output = write_range(snapshot, directory, &boards, &ordinals)?;
    Ok(json!({"revision":snapshot.revision,"output":target,"boards":output}))
}

fn write_range(
    snapshot: &Snapshot,
    directory: &Path,
    boards: &[Artboard],
    ordinals: &[usize],
) -> Result<Vec<Value>> {
    let mut output = Vec::new();
    for ordinal in ordinals {
        let board = &boards[*ordinal - 1];
        let path = directory.join(format!("{ordinal:02}-{}.svg", board.id));
        // The library publishes each file without replacement. A concurrent
        // addition to the claimed directory cannot be overwritten.
        let bytes = snapshot
            .write_svg_for_board(&path, &board.id)
            .map_err(|error| error.to_string())?;
        output.push(json!({"id":board.id,"output":path,"bytes":bytes}));
    }
    Ok(output)
}

fn board_ordinals(range: &str, count: usize) -> Result<Vec<usize>> {
    let ordinal = |part: &str| {
        if part.bytes().all(|byte| byte.is_ascii_digit())
            && let Ok(number) = part.parse::<usize>()
            && (1..=count).contains(&number)
        {
            return Ok(number);
        }
        Err(format!(
            "Board range ordinal {part:?} must be between 1 and {count}"
        ))
    };
    let mut selected = vec![false; count];
    for part in range.split(',') {
        let (first, last) = match part.split_once('-') {
            Some((first, last)) => (ordinal(first)?, ordinal(last)?),
            None => {
                let only = ordinal(part)?;
                (only, only)
            }
        };
        if first > last {
            return Err(format!("Board range {part:?} must be ascending"));
        }
        for (index, selected) in selected.iter_mut().enumerate().take(last).skip(first - 1) {
            if *selected {
                return Err(format!(
                    "Board ordinal {} appears more than once",
                    index + 1
                ));
            }
            *selected = true;
        }
    }
    Ok(selected
        .into_iter()
        .enumerate()
        .filter_map(|(index, selected)| selected.then_some(index + 1))
        .collect())
}

pub(super) const FRAME_FLAGS: &[(&str, &str)] = &[
    ("x", "number"),
    ("y", "number"),
    ("width", "positive-number"),
    ("height", "positive-number"),
    ("direction", "row|column|grid"),
    ("columns", "integer-1-through-128"),
    ("rows", "integer-1-through-128"),
    ("column-tracks", "comma-separated-tracks-or-none"),
    ("row-tracks", "comma-separated-tracks-or-none"),
    ("gap", "number"),
    ("wrap", "true|false"),
    ("line-gap", "number"),
    ("lines", "packed|between"),
    ("padding", "number-or-top,right,bottom,left"),
    ("justify", "start|center|end|between|around|evenly"),
    ("align", "start|center|end"),
    ("hug-width", "true|false"),
    ("hug-height", "true|false"),
];

pub(super) fn frame_help() -> Value {
    json!({
        "state":"groups[].frame",
        "geometry":"Frame x, y, width and height are expressed in group-local coordinates. Negative gap overlaps items. Padding is nonnegative.",
        "selection":"For set-frame and clear-frame, @selection targets the selected layer's direct parent.",
        "default_layout":{"direction":"row","gap":0,"padding":[0,0,0,0],"justify":"start","align":"start","hug_width":false,"hug_height":false,"wrap":false,"line_gap":0,"lines":"packed","columns":2,"rows":2,"column_tracks":[],"row_tracks":[]},
        "options":{
            "direction":["row","column","grid"],"justify":["start","center","end","between","around","evenly"],
            "align":["start","center","end"],"lines":["packed","between"],"padding_order":["top","right","bottom","left"]
        },
        "wrapping":"Fixed main dimensions wrap greedily using a nonnegative gap for line breaks. A hugged main axis stays on one line. Line gap can be negative. Between spreads extra cross-axis space between lines; align positions lines and items within a line.",
        "grid":{
            "flow":"Visible flowing children fill cells in layer order, row-major. Additional rows use 1fr.",
            "tracks":"Use a positive pixel size, auto, or a positive fr weight such as 1.5fr. CLI track lists infer the count; an explicit count must match. A count without a track list resets that axis to equal tracks. Use none to reset just the track list.",
            "example":{"op":"set_frame","id":"cards","direction":"grid","x":0,"y":0,"width":320,"height":200,"columns":3,"rows":2,"column_tracks":["auto",40,"2fr"],"row_tracks":["1fr","2fr"]},
            "spacing":"Gap separates columns and line gap separates rows. Grid ignores wrap and lines. Justify aligns horizontally and align aligns vertically. Justify spacing modes use start."
        },
        "apply":"set_frame replaces the layout. Include all four geometry fields. clear_frame removes the layout and preserves the current positions.",
        "set_example":{"op":"set_frame","id":"cards","x":32,"y":24,"width":320,"height":80,"direction":"row","padding":[8,12,8,12],"gap":16,"wrap":true,"line_gap":12,"lines":"packed"}
    })
}

pub(super) fn frame_option_start(args: &[String]) -> usize {
    args.iter()
        .position(|arg| arg.starts_with("--"))
        .unwrap_or(args.len())
}

fn frame_number(value: &str) -> Result<f64> {
    value
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
        .ok_or_else(|| format!("Expected a finite frame number, got {value:?}"))
}

fn frame_padding(value: &str) -> Result<[f64; 4]> {
    let parts = value
        .split(',')
        .map(str::trim)
        .map(frame_number)
        .collect::<Result<Vec<_>>>()?;
    let values = match parts.as_slice() {
        [same] => [*same; 4],
        [top, right, bottom, left] => [*top, *right, *bottom, *left],
        _ => return Err("--padding requires N or T,R,B,L".into()),
    };
    if values.iter().any(|value| *value < 0.0) {
        return Err("--padding requires nonnegative values".into());
    }
    Ok(values)
}

fn frame_tracks(value: &str) -> Result<Value> {
    if value == "none" {
        return Ok(json!([]));
    }
    let mut tracks = Vec::new();
    for track in value.split(',').map(str::trim) {
        if tracks.len() == 128 {
            return Err("Grid tracks must contain at most 128 entries".into());
        }
        let parsed = if track == "auto" {
            json!(track)
        } else {
            let weight = track.strip_suffix("fr");
            let number = frame_number(weight.unwrap_or(track))?;
            if number <= 0.0 {
                return Err("Grid track sizes and weights must be positive".into());
            }
            if weight.is_some() {
                json!(track)
            } else {
                json!(number)
            }
        };
        tracks.push(parsed);
    }
    Ok(json!(tracks))
}

fn patch_grid_tracks(changed: &mut serde_json::Map<String, Value>) -> Result<()> {
    for (count, tracks) in [("columns", "column_tracks"), ("rows", "row_tracks")] {
        let explicit = changed.get(count).and_then(Value::as_u64);
        if let Some(list) = changed.get(tracks).and_then(Value::as_array) {
            if !list.is_empty() {
                let inferred = list.len() as u64;
                if explicit.is_some_and(|count| count != inferred) {
                    return Err(format!(
                        "--{count} must match --{}",
                        tracks.replace('_', "-")
                    ));
                }
                changed.insert(count.into(), json!(inferred));
            }
        } else if explicit.is_some() {
            changed.insert(tracks.into(), json!([]));
        }
    }
    Ok(())
}

fn frame_edit(id: &str, flags: &[String], saved: Option<&Value>) -> Result<Value> {
    if flags.is_empty() || !flags.len().is_multiple_of(2) {
        return Err("Provide a value for each frame option".into());
    }
    let mut frame = saved
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut changed = serde_json::Map::new();
    for pair in flags.chunks_exact(2) {
        let flag = pair[0].as_str();
        let value = pair[1].as_str();
        let parsed = match flag {
            "--x" | "--y" | "--gap" | "--line-gap" => json!(frame_number(value)?),
            "--width" | "--height" => {
                let number = frame_number(value)?;
                if number <= 0.0 {
                    return Err(format!("{flag} requires a positive frame size"));
                }
                json!(number)
            }
            "--padding" => json!(frame_padding(value)?),
            "--direction" if matches!(value, "row" | "column" | "grid") => json!(value),
            "--columns" | "--rows" => json!(
                value
                    .parse::<u32>()
                    .ok()
                    .filter(|count| (1..=128).contains(count))
                    .ok_or_else(|| format!("{flag} requires an integer from 1 through 128"))?
            ),
            "--column-tracks" | "--row-tracks" => frame_tracks(value)?,
            "--justify"
                if matches!(
                    value,
                    "start" | "center" | "end" | "between" | "around" | "evenly"
                ) =>
            {
                json!(value)
            }
            "--align" if matches!(value, "start" | "center" | "end") => json!(value),
            "--lines" if matches!(value, "packed" | "between") => json!(value),
            "--hug-width" | "--hug-height" | "--wrap" => json!(
                value
                    .parse::<bool>()
                    .map_err(|_| format!("{flag} requires true or false"))?
            ),
            _ => return Err(format!("Invalid frame option or value for {flag}")),
        };
        let key = flag[2..].replace('-', "_");
        if changed.insert(key, parsed).is_some() {
            return Err(format!("Duplicate frame option {flag}"));
        }
    }
    patch_grid_tracks(&mut changed)?;
    frame.extend(changed);
    if !["x", "y", "width", "height"]
        .iter()
        .all(|&key| frame.contains_key(key))
    {
        return Err("A new frame requires --x, --y, --width and --height".into());
    }
    frame.insert("id".into(), json!(id));
    frame.insert("op".into(), json!("set_frame"));
    Ok(Value::Object(frame))
}

pub(super) fn add_frame(args: &[String]) -> Result<Vec<Value>> {
    let (members, flags) = args.split_at(frame_option_start(args));
    let [id, members @ ..] = members else {
        return Err("Expected a new frame ID and at least two members".into());
    };
    if members.len() < 2 {
        return Err("Expected at least two frame members".into());
    }
    Ok(vec![
        json!({"op":"group","id":id,"members":members}),
        frame_edit(id, flags, None)?,
    ])
}

pub(super) fn layout_suggestion(
    project: &liris::ProjectFile,
    verb: &str,
    args: &[String],
    expected: Option<u64>,
) -> Result<Option<Value>> {
    let (ids, flags) = args.split_at(frame_option_start(args));
    let [id, members @ ..] = ids else {
        return Err("Expected a frame ID and optional sibling member IDs".into());
    };
    let mut change = json!({"op":"apply_layout_suggestion","id":id,"members":members});
    match flags {
        [] => {}
        [flag, direction]
            if flag == "--direction" && ["row", "column", "grid"].contains(&direction.as_str()) =>
        {
            change["direction"] = json!(direction);
        }
        _ => return Err("Use --direction row, column, or grid".into()),
    }
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if expected.is_some_and(|revision| revision != snapshot.revision) {
        return Err(liris::ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let mut report = snapshot.document.preview_edit(change.clone())?;
    let revision = if verb == "apply-layout-suggestion" {
        let batch = liris::EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
        project
            .update(Some(snapshot.revision), liris::ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
            .revision
    } else {
        snapshot.revision
    };
    report["revision"] = json!(revision);
    Ok(Some(report))
}

pub(super) fn set_frame(snapshot: &Snapshot, args: &[String]) -> Result<Vec<Value>> {
    let [id, flags @ ..] = args else {
        return Err("Expected a group ID and one or more frame options".into());
    };
    let state = snapshot.document.inspect();
    let group = if id == "@selection" {
        let selected = state["selection"].as_str().ok_or("No layer is selected")?;
        parent_group(&state, selected).ok_or("The selected layer has no parent group")?
    } else {
        crate::find_entry(&state["groups"], id).ok_or_else(|| format!("Unknown group {id}"))?
    };
    Ok(vec![frame_edit(id, flags, group.get("frame"))?])
}

fn parent_group<'a>(state: &'a Value, child: &str) -> Option<&'a Value> {
    state["groups"].as_array()?.iter().find(|group| {
        group["members"]
            .as_array()
            .is_some_and(|members| members.iter().any(|member| member.as_str() == Some(child)))
    })
}

pub(super) const FRAME_ITEM_FLAGS: &[(&str, &str)] = &[
    ("fill-width", "true|false"),
    ("fill-height", "true|false"),
    ("min-width", "number-or-none"),
    ("max-width", "number-or-none"),
    ("min-height", "number-or-none"),
    ("max-height", "number-or-none"),
    ("absolute", "true|false"),
    ("resize-x", "fixed|low|high|center|stretch|scale"),
    ("resize-y", "fixed|low|high|center|stretch|scale"),
    ("column", "integer-0-through-127-or-auto"),
    ("row", "integer-0-through-127-or-auto"),
    ("column-span", "integer-1-through-128"),
    ("row-span", "integer-1-through-128"),
    ("horizontal", "start|center|end|auto"),
    ("vertical", "start|center|end|auto"),
];

pub(super) fn frame_item_help() -> Value {
    json!({
        "state":"groups[].frame_items[CHILD_ID]",
        "target":"Use a direct child ID or @selection for the selected layer.",
        "fill":"Fill sizes translation-only rectangles, ellipses and nested frames on the selected axes. Nested frames must have hugging off on a filled axis. Minimums are nonnegative, maximums positive, and limits apply only to filled axes. Use none to remove a limit. Turning fill off clears limits on that axis.",
        "absolute":"Absolute children stay outside layout flow and cannot fill either axis. Fixed preserves the existing position and size on that axis.",
        "resize":{
            "axes":["resize_x","resize_y"],
            "rules":["fixed","low","high","center","stretch","scale"],
            "behavior":"Low follows the left or top edge, high follows the right or bottom edge, and center follows the midpoint. Stretch preserves both margins. Scale preserves relative position and size. Rules use the frame’s local origin and its final size, including when an enclosing grid or flow changes a nested frame.",
            "limits":"Rules require a direct absolute translation-only static layer. Stretch and scale resize rectangles and ellipses. Incompatible geometry, locked children and nonpositive dimensions refuse the entire edit.",
            "example":{"op":"set_frame_item","id":"badge","absolute":true,"resize_x":"high","resize_y":"low"}
        },
        "apply":"set_frame_item replaces the settings. Omitted booleans default to false and omitted limits are unset. clear_frame_item restores ordinary flow.",
        "grid":{
            "coordinates":"Zero-based row and column, 0 through 127. The default span is 1 on each axis. Use auto to clear a pinned coordinate or alignment override. Grid settings stay saved outside Grid or while an item is absolute.",
            "placement":"Items with both coordinates reserve their span before automatic row-major placement. Explicitly pinned items may overlap. With only one pinned coordinate, the other uses the first available slot. If a pinned row is full, placement falls back to column zero. Columns clamp to fit and extra rows are implicit.",
            "alignment":"Horizontal and vertical overrides align within the full spanned area.",
            "example":{"op":"set_frame_item","id":"card","column":0,"row":1,"column_span":2,"horizontal":"center"}
        },
        "set_example":{"op":"set_frame_item","id":"card","fill_width":true,"min_width":40,"max_width":160}
    })
}

pub(super) fn set_frame_item(snapshot: &Snapshot, args: &[String]) -> Result<Vec<Value>> {
    let [id, flags @ ..] = args else {
        return Err("Expected a frame child ID and one or more item options".into());
    };
    if flags.is_empty() || !flags.len().is_multiple_of(2) {
        return Err("Provide a value for each frame item option".into());
    }
    let state = snapshot.document.inspect();
    let child = crate::resolve(&state, id)?;
    let parent = parent_group(&state, child)
        .filter(|group| group.get("frame").is_some())
        .ok_or_else(|| format!("{child:?} is not a direct member of a frame"))?;
    let mut item = parent["frame_items"][child]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let mut patch = serde_json::Map::new();
    for pair in flags.chunks_exact(2) {
        let flag = pair[0].as_str();
        let value = pair[1].as_str();
        let parsed = match flag {
            "--fill-width" | "--fill-height" | "--absolute" => json!(
                value
                    .parse::<bool>()
                    .map_err(|_| format!("{flag} requires true or false"))?
            ),
            "--resize-x" | "--resize-y" if value == "fixed" => Value::Null,
            "--resize-x" | "--resize-y"
                if matches!(value, "low" | "high" | "center" | "stretch" | "scale") =>
            {
                json!(value)
            }
            "--resize-x" | "--resize-y" => {
                return Err(format!(
                    "{flag} requires fixed, low, high, center, stretch or scale"
                ));
            }
            "--min-width" | "--max-width" | "--min-height" | "--max-height" if value == "none" => {
                Value::Null
            }
            "--min-width" | "--max-width" | "--min-height" | "--max-height" => {
                json!(frame_number(value)?)
            }
            "--column" | "--row" | "--horizontal" | "--vertical" if value == "auto" => Value::Null,
            "--column" | "--row" => json!(
                value
                    .parse::<u32>()
                    .ok()
                    .filter(|index| *index <= 127)
                    .ok_or_else(|| format!(
                        "{flag} requires an integer from 0 through 127 or auto"
                    ))?
            ),
            "--column-span" | "--row-span" => json!(
                value
                    .parse::<u32>()
                    .ok()
                    .filter(|span| (1..=128).contains(span))
                    .ok_or_else(|| format!("{flag} requires an integer from 1 through 128"))?
            ),
            "--horizontal" | "--vertical" if matches!(value, "start" | "center" | "end") => {
                json!(value)
            }
            "--horizontal" | "--vertical" => {
                return Err(format!("{flag} requires start, center, end or auto"));
            }
            _ => return Err(format!("Unknown frame item option {flag}")),
        };
        let key = flag[2..].replace('-', "_");
        if patch.insert(key, parsed).is_some() {
            return Err(format!("Duplicate frame item option {flag}"));
        }
    }
    for (fill, min, max) in [
        ("fill_width", "min_width", "max_width"),
        ("fill_height", "min_height", "max_height"),
    ] {
        if patch.get(fill).and_then(Value::as_bool) == Some(false) {
            item.remove(min);
            item.remove(max);
        }
    }
    if patch.get("absolute").and_then(Value::as_bool) == Some(false) {
        item.remove("resize_x");
        item.remove("resize_y");
    }
    for (key, value) in patch {
        if value.is_null() {
            item.remove(&key);
        } else {
            item.insert(key, value);
        }
    }
    item.insert("op".into(), json!("set_frame_item"));
    item.insert("id".into(), json!(id));
    Ok(vec![Value::Object(item)])
}

pub(super) fn prototype_help() -> Value {
    json!({
        "state":"interactions",
        "trigger":"click",
        "triggers":["click","hover","press","delay"],
        "actions":["navigate","back","open_overlay","swap_overlay","close_overlay","set_boolean","branch"],
        "boolean_definitions":"prototype_booleans",
        "maximum_booleans":liris::PROTOTYPE_MAX_BOOLEANS,
        "boolean_state":"Preview returns variables keyed by ID when Booleans are defined. Set Boolean changes the playback session only. Branch compares the stored value to the specified value and navigates to the matching or else artboard. Restart restores authored defaults; Back and overlays preserve session values.",
        "boolean_edit":"set_prototype_boolean and clear_prototype_boolean require a revision. Links authored with set_boolean or branch also require a revision. Remove references before deleting a Boolean.",
        "boolean_example":{"op":"set_prototype_boolean","id":"submitted","name":"Submitted","initial":false},
        "assignment_example":{"op":"set_interaction","id":"submit","board":"main","trigger":"click","action":"set_boolean","state":{"variable":"submitted","value":true}},
        "branch_example":{"op":"set_interaction","id":"continue","board":"main","trigger":"click","action":"branch","state":{"variable":"submitted","value":true},"target":"success","else_target":"retry"},
        "maximum_overlays":liris::PROTOTYPE_MAX_OVERLAYS,
        "overlay_state":["board","foreground","overlays","hotspots"],
        "overlay_anchor":["screen","trigger_inside","trigger_outside"],
        "overlay_position":["center","top_left","top_right","bottom_left","bottom_right"],
        "scope":"Each board and layer pair may have one interaction per trigger. Hover uses pointer entry and press uses primary pointer down. Preview starts on the first board by default. Back with empty history stays on the current board. The event limit applies to the combined sequence.",
        "hotspots":"Visible hotspots are clipped to the board and returned in bottom-to-top paint order using board-local coordinates.",
        "maximum_clicks":liris::PROTOTYPE_MAX_CLICKS,
        "maximum_events":liris::PROTOTYPE_MAX_EVENTS,
        "maximum_delay_ms":liris::PROTOTYPE_MAX_DELAY_MS,
        "timed_request":{"revision":0,"start":"main","steps":[{"trigger":"hover","id":"open"},{"wait_ms":400}]},
        "timing":"A delay trigger fires once per board entry. Hover and press can defer their action. Pending actions are canceled on departure. Wait advances a simulated clock.",
        "maximum_interactions":liris::PROTOTYPE_MAX_INTERACTIONS,
        "route":"POST [PROJECT_PREFIX]/prototype",
        "request":{"revision":0,"start":"main","clicks":["open"]},
        "event_request":{"revision":0,"start":"main","events":[{"trigger":"hover","id":"open"}]},
        "response":["revision","board","history","hotspots"],
        "navigate_example":{"op":"set_interaction","id":"open","board":"main","trigger":"click","action":"navigate","target":"detail"},
        "back_example":{"op":"set_interaction","id":"home","board":"detail","trigger":"click","action":"back"}
    })
}

pub(super) fn prototype_boolean(verb: &str, args: &[String]) -> Result<Value> {
    let [id, flags @ ..] = args else {
        return Err("Provide a prototype Boolean ID".into());
    };
    if verb == "clear-prototype-boolean" && flags.is_empty() {
        return Ok(json!({"variable":id}));
    }
    if verb != "set-prototype-boolean" || flags.len() != 4 {
        return Err("Expected ID --name NAME --initial true|false when setting a Boolean or just ID when clearing".into());
    }
    let mut name = None;
    let mut initial = None;
    for [flag, value] in flags.as_chunks::<2>().0 {
        match flag.as_str() {
            "--name" if name.is_none() => name = Some(value),
            "--initial" if initial.is_none() => {
                initial = Some(
                    value
                        .parse::<bool>()
                        .map_err(|_| "--initial expects true or false")?,
                );
            }
            _ => {
                return Err(format!(
                    "Unknown or repeated prototype Boolean option {flag}"
                ));
            }
        }
    }
    Ok(
        json!({"id":id,"name":name.ok_or("Provide --name NAME")?,"initial":initial.ok_or("Provide --initial true|false")?}),
    )
}

pub(super) fn interaction(verb: &str, args: &[String]) -> Result<Value> {
    let [id, flags @ ..] = args else {
        return Err("Provide a layer ID and --board BOARD".into());
    };
    let mut board = None;
    let mut trigger = None;
    let mut action: Option<(&str, Option<&str>)> = None;
    let mut delay = None;
    let (mut variable, mut value, mut then_target, mut else_target) = (None, None, None, None);
    let mut overlay = serde_json::Map::new();
    let mut flags = flags.iter();
    let setting = verb == "set-interaction";
    while let Some(flag) = flags.next() {
        match flag.as_str() {
            "--board" if board.is_none() => {
                board = Some(flags.next().ok_or("Missing --board value")?)
            }
            "--trigger" if trigger.is_none() => {
                let value = flags.next().ok_or("Missing --trigger value")?;
                if !matches!(value.as_str(), "click" | "hover" | "press" | "delay") {
                    return Err("Interaction trigger must be click, hover, press or delay".into());
                }
                trigger = Some(value);
            }
            flag @ ("--target" | "--open-overlay" | "--swap-overlay")
                if setting && action.is_none() =>
            {
                let kind = match flag {
                    "--open-overlay" => "open_overlay",
                    "--swap-overlay" => "swap_overlay",
                    _ => "navigate",
                };
                action = Some((
                    kind,
                    Some(
                        flags
                            .next()
                            .ok_or_else(|| format!("Missing {flag} artboard"))?,
                    ),
                ));
            }
            flag @ ("--back" | "--close-overlay") if setting && action.is_none() => {
                action = Some((
                    if flag == "--back" {
                        "back"
                    } else {
                        "close_overlay"
                    },
                    None,
                ));
            }
            flag @ ("--set-boolean" | "--branch") if setting && action.is_none() => {
                variable = Some(flags.next().ok_or("Missing prototype Boolean ID")?);
                action = Some((
                    if flag == "--branch" {
                        "branch"
                    } else {
                        "set_boolean"
                    },
                    None,
                ));
            }
            "--value" if setting && value.is_none() => {
                value = Some(
                    flags
                        .next()
                        .ok_or("Missing --value Boolean")?
                        .parse::<bool>()
                        .map_err(|_| "--value expects true or false")?,
                );
            }
            "--then" if setting && then_target.is_none() => {
                then_target = Some(flags.next().ok_or("Missing --then artboard")?);
            }
            "--else" if setting && else_target.is_none() => {
                else_target = Some(flags.next().ok_or("Missing --else artboard")?);
            }
            flag @ ("--anchor" | "--position" | "--dismiss-outside") if setting => {
                let key = flag[2..].replace('-', "_");
                let value = flags
                    .next()
                    .ok_or_else(|| format!("Missing {flag} value"))?;
                let value = if flag == "--dismiss-outside" {
                    json!(
                        value
                            .parse::<bool>()
                            .map_err(|_| "Dismiss outside must be true or false")?
                    )
                } else {
                    json!(value.replace('-', "_"))
                };
                if overlay.insert(key, value).is_some() {
                    return Err(format!("Repeated interaction flag {flag}"));
                }
            }
            "--delay-ms" if setting && delay.is_none() => {
                delay = Some(prototype_duration(
                    flags.next().ok_or("Missing --delay-ms value")?,
                )?);
            }
            _ => return Err(format!("Unknown or repeated interaction flag {flag}")),
        }
    }
    let board = board.ok_or("Interaction requires --board BOARD")?;
    let trigger = trigger.map_or("click", String::as_str);
    if !setting {
        return Ok(json!({"id":id,"board":board,"trigger":trigger}));
    }
    let (action, target) = action.ok_or("Provide one navigation, overlay or Boolean action")?;
    if action != "branch" && (then_target.is_some() || else_target.is_some()) {
        return Err("--then and --else apply only to --branch".into());
    }
    let target = if action == "branch" {
        Some(then_target.ok_or("Branch requires --then BOARD")?.as_str())
    } else {
        target
    };
    let mut interaction = json!({"id":id,"board":board,"trigger":trigger,"action":action});
    if let Some(target) = target {
        interaction["target"] = json!(target);
    }
    match (variable, value) {
        (Some(variable), Some(value)) => {
            interaction["state"] = json!({"variable":variable,"value":value})
        }
        (Some(_), None) => return Err("Provide --value true|false for a Boolean action".into()),
        (None, Some(_)) => return Err("--value applies only to a Boolean action".into()),
        (None, None) => {}
    }
    if action == "branch" {
        interaction["else_target"] = json!(else_target.ok_or("Branch requires --else BOARD")?);
    }
    if !overlay.is_empty() {
        interaction["overlay"] = Value::Object(overlay);
    }
    if let Some(delay) = delay {
        interaction["delay_ms"] = json!(delay);
    }
    Ok(interaction)
}

pub(crate) fn preview_prototype(
    snapshot: &Snapshot,
    start: Option<&str>,
    clicks: &[String],
) -> Result<Value> {
    let mut preview = snapshot.document.preview_prototype(start, clicks)?;
    preview["revision"] = json!(snapshot.revision);
    Ok(preview)
}

pub(crate) fn preview_prototype_events(
    snapshot: &Snapshot,
    start: Option<&str>,
    events: &[liris::PrototypeEvent],
) -> Result<Value> {
    let mut preview = snapshot.document.preview_prototype_events(start, events)?;
    preview["revision"] = json!(snapshot.revision);
    Ok(preview)
}

pub(crate) fn preview_prototype_steps(
    snapshot: &Snapshot,
    start: Option<&str>,
    steps: &[liris::PrototypeStep],
) -> Result<Value> {
    let mut preview = snapshot.document.preview_prototype_steps(start, steps)?;
    preview["revision"] = json!(snapshot.revision);
    Ok(preview)
}

fn prototype_duration(value: &str) -> Result<u32> {
    value
        .parse::<u32>()
        .ok()
        .filter(|value| *value <= liris::PROTOTYPE_MAX_DELAY_MS)
        .ok_or_else(|| {
            format!(
                "Duration must be an integer from 0 to {} milliseconds",
                liris::PROTOTYPE_MAX_DELAY_MS
            )
        })
}

pub(super) fn prototype_args(snapshot: &Snapshot, flags: &[String]) -> Result<Value> {
    if !flags.len().is_multiple_of(2) {
        return Err("Provide a value for each preview option".into());
    }
    let mut start = None;
    let mut events = Vec::new();
    let mut steps = Vec::new();
    let mut timed = false;
    for [flag, value] in flags.as_chunks::<2>().0 {
        use liris::{PrototypeStep, PrototypeTrigger};
        let trigger = match flag.as_str() {
            "--start" if start.is_none() => {
                start = Some(value.as_str());
                continue;
            }
            "--dismiss-overlay" => {
                let dismiss = match value.as_str() {
                    "outside" => liris::OverlayDismiss::Outside,
                    "escape" => liris::OverlayDismiss::Escape,
                    _ => return Err("Dismiss overlay expects outside or escape".into()),
                };
                timed = true;
                steps.push(PrototypeStep::Dismiss {
                    dismiss,
                    elapsed_ms: 0,
                });
                continue;
            }
            "--wait" => {
                timed = true;
                steps.push(PrototypeStep::Wait {
                    wait_ms: prototype_duration(value)?,
                });
                continue;
            }
            "--click" => PrototypeTrigger::Click,
            "--hover" => PrototypeTrigger::Hover,
            "--press" => PrototypeTrigger::Press,
            flag => return Err(format!("Unknown or repeated preview option {flag}")),
        };
        events.push(liris::PrototypeEvent {
            trigger,
            id: value.clone(),
        });
        steps.push(PrototypeStep::Input {
            trigger,
            id: value.clone(),
            elapsed_ms: 0,
        });
    }
    if timed {
        preview_prototype_steps(snapshot, start, &steps)
    } else if events
        .iter()
        .all(|event| event.trigger == liris::PrototypeTrigger::Click)
    {
        let clicks = events.into_iter().map(|event| event.id).collect::<Vec<_>>();
        preview_prototype(snapshot, start, &clicks)
    } else {
        preview_prototype_events(snapshot, start, &events)
    }
}

pub(super) fn prototype_export_help() -> Value {
    json!({
        "route":"GET [PROJECT_PREFIX]/prototype.html?revision=N[&start=BOARD]",
        "media_type":"text/html; charset=utf-8",
        "scope":"Exports a single offline HTML player. Every board, including unlinked boards, is included as an embedded PNG with its click, hover, press and delayed hotspots. The first board opens by default.",
        "maximum_boards":liris::PROTOTYPE_HTML_MAX_BOARDS,
        "maximum_total_pixels":liris::PROTOTYPE_HTML_MAX_PIXELS,
        "maximum_output_bytes":liris::PROTOTYPE_HTML_MAX_BYTES,
        "file_response":["revision","output","bytes","format"]
    })
}

pub(super) fn export_prototype(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    use std::io::Write as _;

    let (target, start) = match args {
        [target] => (target, None),
        [target, flag, start] if flag == "--start" => (target, Some(start.as_str())),
        _ => return Err("Expected OUTPUT.html or - with optional --start BOARD".into()),
    };
    if target == "-" {
        let html = snapshot.document.export_prototype_html(start)?;
        std::io::stdout()
            .lock()
            .write_all(&html)
            .map_err(|error| error.to_string())?;
        return Ok(None);
    }
    let path = Path::new(target);
    if !path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("html"))
    {
        return Err("Expected a .html output path or - for stdout".into());
    }
    let bytes = snapshot
        .write_prototype_html(path, start)
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":snapshot.revision,"output":target,"bytes":bytes,"format":"html"}),
    ))
}

pub(super) fn color_help() -> Value {
    json!({
        "state":"color_tokens, color_modes, active_color_mode, board_color_modes, layers[].fill_token, layers[].stroke_token",
        "list_response":{"revision":"integer","color_tokens":"array of Base tokens","color_modes":"array of extra modes","active_color_mode":"mode id","resolved":"token ID mapped to active literal color","usage":"token ID mapped to [{id,field}]"},
        "fields":["fill","stroke"],
        "value":"#RGB or #RRGGBB",
        "behavior":"Editing a token updates bound paint, including on hidden or locked layers. Binding and unbinding require an unlocked layer. Different direct paint detaches the binding. Removing a token or unbinding retains the displayed paint.",
        "modes":"Base is an implicit immutable mode. New modes copy Base unless from specifies an existing mode. set-color edits the active mode unless --mode is supplied with --value. Removing the active mode switches to Base. Unassigned artboards use the active project mode.",
        "artboard_modes":"Set a specific mode or use - to inherit the active project mode. Assignments affect the selected viewport and its rendered exports. Removing an assigned mode restores inheritance.",
        "maximum_extra_modes":liris::MAX_COLOR_MODES,
        "maximum_mode_values":liris::MAX_COLOR_MODE_VALUES,
        "mode_examples":[
            {"op":"add_color_mode","id":"dark","name":"Dark","from":"base"},
            {"op":"set_color","id":"accent","value":"#abcdef","mode":"dark"},
            {"op":"use_color_mode","id":"dark"},
            {"op":"set_board_color_mode","id":"main","mode":"dark"}
        ],
        "examples":[
            {"op":"add_color","id":"accent","name":"Accent","value":"#3167ab"},
            {"op":"bind_color","id":"button","field":"fill","token":"accent"}
        ]
    })
}

pub(super) fn colors(snapshot: &Snapshot) -> Value {
    use std::collections::BTreeMap;

    let state = snapshot.document.inspect();
    let tokens = state["color_tokens"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let modes = state["color_modes"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let active = state["active_color_mode"].as_str().unwrap_or("base");
    let resolved = if active == "base" {
        json!(
            tokens
                .iter()
                .filter_map(|token| token["id"].as_str().map(|id| (id, &token["value"])))
                .collect::<BTreeMap<_, _>>()
        )
    } else {
        modes
            .iter()
            .find(|mode| mode["id"] == active)
            .map_or_else(|| json!({}), |mode| mode["values"].clone())
    };
    let mut usage: BTreeMap<&str, Vec<Value>> = tokens
        .iter()
        .filter_map(|token| token["id"].as_str().map(|id| (id, Vec::new())))
        .collect();
    for layer in state["layers"].as_array().into_iter().flatten() {
        for (field, attribute) in [("fill", "fill_token"), ("stroke", "stroke_token")] {
            if let Some(bindings) = layer[attribute].as_str().and_then(|id| usage.get_mut(id)) {
                bindings.push(json!({"id":layer["id"],"field":field}));
            }
        }
    }
    json!({"revision":snapshot.revision,"color_tokens":tokens,"color_modes":modes,"active_color_mode":active,"board_color_modes":state.get("board_color_modes").cloned().unwrap_or_else(|| json!({})),"resolved":resolved,"usage":usage})
}

pub(super) fn color_change(verb: &str, args: &[String]) -> Result<Value> {
    if verb == "set-board-color-mode" {
        let [id, mode] = args else {
            return Err("Provide BOARD and MODE or - to inherit".into());
        };
        return Ok(json!({"id":id,"mode":(mode != "-").then_some(mode)}));
    }
    let [id, flags @ ..] = args else {
        return Err("Provide a token or layer ID".into());
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Provide a value for each color option".into());
    }
    let mut data = json!({"id":id});
    for pair in flags.chunks_exact(2) {
        let flag = pair[0].as_str();
        let value = pair[1].as_str();
        let key = match (verb, flag) {
            ("add-color" | "set-color" | "add-color-mode" | "rename-color-mode", "--name") => {
                "name"
            }
            ("add-color-mode", "--from") => "from",
            ("set-color", "--mode") => "mode",
            ("add-color" | "set-color", "--value")
                if matches!(value.len(), 4 | 7)
                    && value.starts_with('#')
                    && value.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit) =>
            {
                "value"
            }
            ("add-color" | "set-color", "--value") => {
                return Err("--value requires #RGB or #RRGGBB".into());
            }
            ("bind-color" | "unbind-color", "--field") if matches!(value, "fill" | "stroke") => {
                "field"
            }
            ("bind-color" | "unbind-color", "--field") => {
                return Err("--field requires fill or stroke".into());
            }
            ("bind-color", "--token") => "token",
            _ => return Err(format!("Unknown option {flag} for {verb}")),
        };
        if data.get(key).is_some() {
            return Err(format!("Duplicate color option {flag}"));
        }
        data[key] = json!(value);
    }
    match verb {
        "add-color" if data.get("value").is_none() => Err("add-color requires --value".into()),
        "set-color" if data.get("mode").is_some() && data.get("value").is_none() => {
            Err("--mode requires --value".into())
        }
        "rename-color-mode" if data.get("name").is_none() => {
            Err("rename-color-mode requires --name".into())
        }
        "set-color" if flags.is_empty() => Err("set-color requires --name or --value".into()),
        "bind-color" if data.get("token").is_none() => Err("bind-color requires --token".into()),
        "bind-color" | "unbind-color" if data.get("field").is_none() => {
            Err(format!("{verb} requires --field"))
        }
        _ => Ok(data),
    }
}

pub(super) const DEFAULT_COLLECTION: &str = "Project";

pub(super) fn palette_help() -> Value {
    json!({
        "formats":["dtcg","css"],
        "default_collection":DEFAULT_COLLECTION,
        "scope":"Exports all color modes with Base as the default. DTCG groups tokens by collection, then nests their slash-separated display names. CSS uses :root for Base and collection-specific data attributes for other modes.",
        "routes":{
            "dtcg":"GET [PROJECT_PREFIX]/colors.json?revision=N[&collection=NAME]",
            "css":"GET [PROJECT_PREFIX]/colors.css?revision=N[&collection=NAME]"
        },
        "maximum_output_bytes":liris::COLOR_EXPORT_MAX_BYTES,
        "output":"The target extension selects the format unless --format is supplied. Stdout defaults to DTCG.",
        "file_response":["revision","output","bytes","format","collection"]
    })
}

pub(super) fn export_colors(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    use std::io::Write as _;

    let [target, flags @ ..] = args else {
        return Err("Provide OUTPUT.json, OUTPUT.css or - for stdout".into());
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Provide a value for each color export option".into());
    }
    let mut format = None;
    let mut collection = None;
    for pair in flags.chunks_exact(2) {
        match pair[0].as_str() {
            "--format" if format.is_none() => {
                format = Some(match pair[1].as_str() {
                    "dtcg" => liris::ColorFormat::Dtcg,
                    "css" => liris::ColorFormat::Css,
                    _ => return Err("--format requires dtcg or css".into()),
                })
            }
            "--collection" if collection.is_none() => collection = Some(pair[1].as_str()),
            flag => return Err(format!("Unknown or repeated color export option {flag}")),
        }
    }
    let collection = collection.unwrap_or(DEFAULT_COLLECTION);
    let path = Path::new(target);
    let format = match format {
        Some(format) => format,
        None if target == "-" => liris::ColorFormat::Dtcg,
        None => match path.extension() {
            Some(extension) if extension.eq_ignore_ascii_case("json") => liris::ColorFormat::Dtcg,
            Some(extension) if extension.eq_ignore_ascii_case("css") => liris::ColorFormat::Css,
            _ => {
                return Err("Expected a .json or .css output path, or an explicit --format".into());
            }
        },
    };
    if target == "-" {
        let bytes = snapshot.document.export_colors(format, collection)?;
        std::io::stdout()
            .lock()
            .write_all(&bytes)
            .map_err(|error| error.to_string())?;
        return Ok(None);
    }
    let name = match format {
        liris::ColorFormat::Dtcg => "dtcg",
        liris::ColorFormat::Css => "css",
    };
    let bytes = snapshot
        .write_colors(path, format, collection)
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":snapshot.revision,"output":target,"bytes":bytes,"format":name,"collection":collection}),
    ))
}

pub(super) fn palette_import_help() -> Value {
    json!({
        "input":"UTF-8 DTCG JSON with one collection and supported opaque sRGB colors. Accepts #RGB, #RRGGBB and nested groups. Color aliases are unsupported.",
        "modes":"The first source mode maps to Base. Other modes match by display name or are added. Import keeps the active mode.",
        "updates":"Names match exactly. Use --update to replace matching colors without changing their IDs or bindings.",
        "maximum_input_bytes":liris::COLOR_IMPORT_MAX_BYTES,
        "route":"POST [PROJECT_PREFIX]/preview-colors",
        "request":{"revision":0,"json":"DTCG JSON source as a string"},
        "preview_fields":["revision","collection","added","updated","colors","modes"],
        "apply":{"op":"import_colors","json":"DTCG JSON source as a string","update":false}
    })
}

fn read_palette(source: &str) -> Result<String> {
    let bytes = crate::read_source(source, liris::COLOR_IMPORT_MAX_BYTES, "DTCG color")?;
    String::from_utf8(bytes).map_err(|_| "DTCG color input must be UTF-8".into())
}

pub(crate) fn preview_color_import(snapshot: &Snapshot, source: &str) -> Result<Value> {
    let mut preview = snapshot.document.preview_color_import(source)?;
    preview["revision"] = json!(snapshot.revision);
    Ok(preview)
}

pub(super) fn preview_colors(snapshot: &Snapshot, args: &[String]) -> Result<Value> {
    let [source] = args else {
        return Err("Expected INPUT.json or - for stdin".into());
    };
    preview_color_import(snapshot, &read_palette(source)?)
}

pub(super) fn import_colors(args: &[String]) -> Result<Value> {
    let (source, update) = match args {
        [source] => (source, false),
        [source, flag] if flag == "--update" => (source, true),
        _ => return Err("Expected INPUT.json or - for stdin with optional --update".into()),
    };
    Ok(json!({"json":read_palette(source)?,"update":update}))
}
