pub(super) mod adjustment;
pub(crate) mod animation_exchange;
pub(crate) mod caption_gestures;
pub(crate) mod captions;
pub(crate) mod clip_grade;
pub(crate) mod clip_labels;
pub(crate) mod compositions;
pub(crate) mod contact_sheet;
pub(crate) mod controller;
pub(crate) mod episode;
pub(crate) mod episode_audio;
pub(crate) mod episode_delivery;
pub(crate) mod episode_graphics;
pub(crate) mod episode_package;
pub(crate) mod episode_plan;
pub(crate) mod episode_publication;
pub(crate) mod episode_render;
pub(crate) mod expression;
pub(crate) mod footage;
pub(crate) mod frame_hold;
pub(crate) mod gaps;
pub(crate) mod guides;
pub(crate) mod label_presets;
pub(crate) mod lottie;
pub(crate) mod mask_stack;
pub(crate) mod monitor;
pub(crate) mod motion_scene;
pub(crate) mod movie_import;
pub(crate) mod multicam;
pub(crate) mod navigation;
pub(crate) mod onion;
pub(crate) mod paste_attributes;
pub(crate) mod paste_keys;
pub(crate) mod product_insert;
pub(crate) mod proxy;
pub(crate) mod quicktime;
pub(crate) mod range_edit;
pub(crate) mod recording_preview;
pub(crate) mod recording_slate;
pub(crate) mod recordings;
pub(crate) mod replace_picture;
pub(crate) mod reverse_keys;
pub(crate) mod scopes;
pub(crate) mod sequence;
pub(crate) mod snapshots;
pub(crate) mod source_frames;
pub(crate) mod speech;
pub(crate) mod sprite_sheet;
pub(crate) mod symbols;
pub(crate) mod through_edits;
pub(crate) mod title_holds;
pub(crate) mod tracks;
pub(crate) mod transcripts;
pub(crate) mod window_link;

use std::path::Path;

/// A word of a command as a person or an agent types it in a shell.
pub(crate) fn shell_word(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_./:@%+=,".contains(c);
    if !word.is_empty() && word.chars().all(plain) {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

/// Says why a command does not take an option.
pub(crate) fn refused_option(verb: &str, flags: &[String], option: &str) -> String {
    let names = || flags.iter().step_by(2).filter(|name| *name == option);
    let value = flags
        .chunks(2)
        .find(|pair| pair[0] == option)
        .and_then(|pair| pair.get(1));
    let reason = match value {
        None => format!("{option} needs a value"),
        Some(_) if names().count() > 1 => format!("Give {option} one time"),
        Some(value) => {
            let value: String = value.chars().take(60).collect();
            format!("{verb} does not take {option} {value:?}")
        }
    };
    format!("{reason}. Run liris video describe {verb}")
}

/// What `--media-root` is, and where a command looks without it.
pub(crate) const MEDIA_ROOT: &str = "local-directory (defaults to the folder with the recordings: the one that the project keeps, LIRIS_MEDIA_ROOT, or the project folder)";

use base64::{Engine, engine::general_purpose::STANDARD};
use liris::Snapshot;
use serde_json::{Value, json};

use crate::{Result, audio, write_binary_stdout};

/// Moves the base64 `png` of a preview to a new file, or to stdout for `-`.
pub(crate) fn deliver_png(mut value: Value, output: Option<&str>) -> Result<Option<Value>> {
    let Some(output) = output else {
        return Ok(Some(value));
    };
    let png = STANDARD
        .decode(value["png"].as_str().ok_or("The preview has no picture")?)
        .map_err(|error| error.to_string())?;
    if output == "-" {
        return write_binary_stdout(&png);
    }
    liris::write_export(Path::new(output), &png).map_err(|error| error.to_string())?;
    value.as_object_mut().expect("preview report").remove("png");
    value["output"] = json!(output);
    value["bytes"] = json!(png.len());
    Ok(Some(value))
}

pub(super) const VERBS: &[&str] = &[
    "add-adjustment-layer",
    "set-adjustment-layer",
    "list-markers",
    "add-marker",
    "set-marker",
    "delete-marker",
    "next-marker",
    "previous-marker",
    "export-markers",
    "read-animation",
    "import-animation",
    "read-aaf",
    "read-timeline",
    "read-clip-labels",
    "read-label-presets",
    "preview-label-preset",
    "edit-label-preset",
    "export-label-preset",
    "preview-import-label-preset",
    "import-label-preset",
    "find-video-gaps",
    "read-composition-guides",
    "preview-composition-guides",
    "edit-composition-guides",
    "export-composition-guides",
    "preview-import-composition-guides",
    "import-composition-guides",
    "preview-close-gap",
    "close-gap",
    "preview-range-edit",
    "lift-range",
    "extract-range",
    "read-frame-hold",
    "preview-frame-hold",
    "set-frame-hold",
    "preview-clip-picture-replacement",
    "replace-clip-picture",
    "set-clip-label",
    "preview-scene-detection",
    "apply-scene-detection",
    "point-track-frame",
    "preview-point-track",
    "apply-point-track",
    "codec-status",
    "create-recording-proxy",
    "inspect-recording-proxy",
    "rebuild-recording-proxy",
    "recording-proxy-progress",
    "cancel-recording-proxy",
    "remove-recording-proxy",
    "browse-recordings",
    "probe-recording",
    "attach-recording",
    "place-recording",
    "crop-recording",
    "preview-transcript",
    "import-transcript",
    "read-transcript",
    "export-transcript",
    "remove-transcript",
    "transcribe-recording",
    "preview-transcript-alignment",
    "search-transcript",
    "list-transcript-speakers",
    "preview-transcript-speaker",
    "rename-transcript-speaker",
    "search-speech",
    "check-transcript-timing",
    "preview-speech-range",
    "correct-transcript-word",
    "read-transcript-segment",
    "preview-transcript-segment-correction",
    "correct-transcript-segment",
    "list-recordings",
    "read-recording-slate",
    "preview-recording-slate",
    "set-recording-slate",
    "preview-recording",
    "read-episode",
    "read-episode-audio",
    "set-episode-audio",
    "preview-episode-audio",
    "preview-episode",
    "preview-episode-picture-hold",
    "save-episode-draft",
    "edit-episode-choice",
    "review-episode-draft",
    "apply-episode",
    "render-episode",
    "queue-episode-render",
    "read-episode-publication",
    "read-episode-caption-pass",
    "preview-episode-caption-pass",
    "edit-episode-caption-pass",
    "read-episode-graphics",
    "edit-episode-graphics",
    "preview-episode-graphics",
    "preview-product-insert",
    "place-product-insert",
    "refresh-product-insert",
    "edit-episode-publication",
    "export-episode-captions",
    "export-episode-metadata",
    "preview-episode-caption",
    "list-episode-renders",
    "run-episode-render",
    "cancel-episode-render",
    "inspect-episode-render",
    "remove-episode-render",
    "episode-delivery-preset",
    "verify-episode-delivery",
    "inspect-episode-package",
    "export-episode-package",
    "build-episode",
    "recording-status",
    "preview-relink-recording",
    "relink-recording",
    "set-recording-matrix",
    "remove-recording",
    "read-aaf-export",
    "export-aaf",
    "import-aaf",
    "place-aaf",
    "read-expressions",
    "set-expression",
    "remove-expression",
    "set-blur",
    "queue-render",
    "list-renders",
    "run-render",
    "cancel-render",
    "export-render",
    "remove-render",
    "read-motion",
    "read-motion-controllers",
    "edit-motion-controller",
    "set-mask-key",
    "read-layer-masks",
    "set-layer-masks",
    "preview-layer-masks",
    "set-depth-key",
    "set-camera-key",
    "set-light-key",
    "set-matte",
    "remove-motion-key",
    "clear-layer-motion",
    "clear-motion",
    "read-multicam",
    "create-multicam",
    "switch-angle",
    "remove-multicam-cut",
    "set-multicam-angle",
    "set-multicam-grade",
    "set-multicam-audio",
    "set-multicam-range",
    "remove-multicam",
    "preview-flatten-multicam",
    "flatten-multicam",
    "read-compositions",
    "read-composition-unpack",
    "preview-unpack-composition",
    "unpack-composition",
    "read-composition",
    "render-composition",
    "precompose",
    "add-composition",
    "set-composition",
    "remove-composition",
    "edit-composition",
    "place-composition",
    "set-composition-instance",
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
    "set-timeline",
    "set-onion",
    "set-keep-area",
    "onion",
    "set-key",
    "preview-paste-keys",
    "paste-keys",
    "preview-paste-attributes",
    "paste-attributes",
    "read-clip-grade",
    "read-scopes",
    "read-frame-monitor",
    "render-frame-monitor",
    "take-frame-snapshot",
    "inspect-frame-snapshot",
    "compare-frame-snapshot",
    "preview-clip-grade",
    "set-clip-grade",
    "export-clip-grade",
    "preview-reverse-keys",
    "reverse-keys",
    "place-sequence",
    "place-mov",
    "link",
    "preview-link-windows",
    "link-windows",
    "unlink",
    "slip",
    "ripple",
    "roll",
    "slide",
    "preview-edit",
    "preview-audio-keys",
    "bake-audio-keys",
    "read-level-controls",
    "preview-level-control",
    "edit-level-controls",
    "lanes",
    "seek",
    "read-captions",
    "add-caption-track",
    "set-caption-track",
    "remove-caption-track",
    "add-caption",
    "preview-caption-gesture",
    "apply-caption-gesture",
    "set-caption",
    "split-caption",
    "merge-caption-with-next",
    "duplicate-caption",
    "remove-caption",
    "import-captions",
    "export-captions",
    "add-title",
    "read-title-keys",
    "set-title-key",
    "remove-title-key",
    "set-text",
    "save-tracks",
    "add-track",
    "set-track",
    "remove-track",
    "move-to-track",
    "set-span",
    "clear-span",
    "move-span",
    "retime-clip",
    "split-layer",
    "match-source-frame",
    "reverse-match-source-frame",
    "list-duplicate-frames",
    "render-source-frame",
    "find-through-edits",
    "preview-join-through-edit",
    "join-through-edit",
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
    "export-otio",
    "export-fcpxml",
    "render",
    "bounce",
    "describe",
    "help",
];

pub(super) const INTERCHANGE_MEDIA_TYPE: &str = "application/zip";

#[derive(Clone, Copy)]
pub(super) enum InterchangeFormat {
    Otio,
    Fcpxml,
}

impl InterchangeFormat {
    fn name(self) -> &'static str {
        match self {
            Self::Otio => "otio",
            Self::Fcpxml => "fcpxml",
        }
    }

    pub(super) fn extension(self) -> &'static str {
        match self {
            Self::Otio => ".otio.zip",
            Self::Fcpxml => ".fcpxml.zip",
        }
    }

    pub(super) fn help(self) -> Value {
        let (format, contents) = match self {
            Self::Otio => (
                "OpenTimelineIO (ZIP)",
                "The ZIP contains timeline.otio and relative media references under media/. Sources are deduplicated. Full sources, including unused trim handles, are included as recompressed Motion JPEG MOV and normalized WAV.",
            ),
            Self::Fcpxml => (
                "Final Cut Pro XML (ZIP)",
                "The ZIP contains timeline.fcpxml and relative media references under media/. Full sources, including unused trim handles, are included. Picture is recompressed to Motion JPEG. Linked sound is embedded as stereo PCM16, and independent audio is stored as normalized WAV.",
            ),
        };
        json!({
            "format":format,
            "media_type":INTERCHANGE_MEDIA_TYPE,
            "maximum_bytes":liris::INTERCHANGE_MAX_BYTES,
            "contents":contents,
            "scope":"Exports saved straight cuts of timed image sequences at the origin that match viewport dimensions, plus compatible linked or independent audio. Uses the entire timeline. Projects with audio patterns cannot export editable timelines. WAV bounce and QuickTime rendering with audio include the saved mix. Unsupported artwork, motion, compositing or audio settings fail the export.",
            "output":"Use a .zip destination or - for ZIP bytes on stdout. File export refuses existing destinations.",
            "file_response":["revision","output","bytes","format"]
        })
    }

    pub(super) fn export_cancellable(
        self,
        snapshot: &Snapshot,
        cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>> {
        match self {
            Self::Otio => snapshot.document.export_otio_cancellable(cancelled),
            Self::Fcpxml => snapshot.document.export_fcpxml_cancellable(cancelled),
        }
    }

    pub(super) fn export(self, snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
        let format = self.name();
        let [output] = args else {
            return Err(format!(
                "Expected liris video export-{format} PROJECT FILE.zip|-"
            ));
        };
        if output == "-" {
            let bytes = self.export_cancellable(snapshot, || false)?;
            return crate::write_binary_stdout(&bytes);
        }
        let path = std::path::Path::new(output);
        if !path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
        {
            let name = match self {
                Self::Otio => "OpenTimelineIO",
                Self::Fcpxml => "FCPXML",
            };
            return Err(format!(
                "{name} package output requires a .zip filename or -"
            ));
        }
        let bytes = match self {
            Self::Otio => snapshot.write_otio(path),
            Self::Fcpxml => snapshot.write_fcpxml(path),
        }
        .map_err(|error| error.to_string())?;
        Ok(Some(
            json!({"revision":snapshot.revision,"output":output,"bytes":bytes,"format":format}),
        ))
    }
}

pub(super) const MAX_FPS: u32 = 240;
pub(super) const MAX_FRAMES: u32 = 1_000_000;
pub(super) const KEY_PROPERTIES: &[&str] = &[
    "x", "y", "opacity", "rotation", "scale-x", "scale-y", "anchor-x", "anchor-y", "shape",
];
pub(super) const KEY_PROPERTY_ALIASES: &[(&str, &str)] = &[
    ("scale-x", "scale_x"),
    ("scale-y", "scale_y"),
    ("anchor-x", "anchor_x"),
    ("anchor-y", "anchor_y"),
];

pub(super) fn key_field(property: &str) -> &str {
    KEY_PROPERTY_ALIASES
        .iter()
        .find_map(|&(flag, field)| (property == flag).then_some(field))
        .unwrap_or(property)
}

pub(super) const EASING_PRESETS: &[&str] = &[
    "linear",
    "hold",
    "ease-in",
    "ease-out",
    "ease-in-out",
    "back-in",
    "back-out",
    "back-in-out",
    "bounce-out",
    "spring",
];

pub(crate) fn shape_key_help() -> Value {
    let size = json!({"type":"number","exclusive_minimum":0,"maximum":u32::MAX,"required":true});
    json!({
        "shape":{"kind":{"values":["rectangle","ellipse","path"],"required":true},
            "width":size,"height":size,"fill":{"type":"hex-rgb","required":true},
            "d":{"type":"closed-local-svg-contours","required_for":"path","commands":["M","L","Q","C","Z"],"maximum_contours":16,"maximum_segments":128,"maximum_bytes":16*1024}},
        "behavior":"Shape keys interpolate geometry, size and fill on solid vector layers. Raster layers, gradients and editable text are unsupported. Shape easing is independent from position and the other channels. The exact keyed shape is used at a key and held outside the shape key range.",
        "compound_paths":"Each contour begins with M and closes with Z. Compound path keys require the nonzero fill rule. Shape keys pair contours by descending absolute enclosed area, breaking ties by path order. Unmatched contours grow or shrink during the tween.",
        "hints":"Use add-hint, move-hint, remove-hint and clear-hints when both endpoints have a single contour.",
        "lottie":"Single-contour shape tweens can export as editable contour and color properties, including geometry-only clips. Compound tweens require Lottie frames mode.",
        "set_example":{"op":"set_key","id":"badge","frame":3,"shape":{"kind":"rectangle","width":24,"height":12,"fill":"#336699"},"easing":{"shape":"ease-in-out"}},
        "remove_example":{"op":"remove_key","id":"badge","frame":3,"property":"shape"}
    })
}

pub(crate) fn hint_help() -> Value {
    json!({
        "behavior":"Hints guide correspondence between consecutive single-contour shape keys. Start and end coordinates are shape-local and snap to the nearest point on the corresponding contour. A hint affects the tween after both sides are placed.",
        "inspection":"Inspect layers[].keyframes[].hints. A hint's letter is its position in the array, starting at a. Removing a hint reindexes the remaining letters.",
        "maximum_hints":26,
        "add_hint":{"op":"add_hint","id":"badge","frame":3,"start":[0,0],"end":[24,12]},
        "move_hint":{"op":"move_hint","id":"badge","frame":3,"hint":"a","side":"start","x":0,"y":0},
        "remove_hint":{"op":"remove_hint","id":"badge","frame":3,"hint":"a"},
        "clear_hints":{"op":"clear_hints","id":"badge","frame":3}
    })
}

pub(super) fn hint_edit(verb: &str, id: &str, flags: &[String]) -> Result<Value> {
    if !flags.len().is_multiple_of(2) {
        return Err(format!("Expected a value for each {verb} option"));
    }
    let mut change = json!({"id":id});
    for pair in flags.chunks_exact(2) {
        let flag = pair[0].as_str();
        let text = pair[1].as_str();
        let value = match (verb, flag) {
            (_, "--frame") => json!(frame_number(text)?),
            ("add-hint", "--start" | "--end") => {
                let coordinates: [f64; 2] = serde_json::from_str(text)
                    .map_err(|_| format!("Expected {flag} as a JSON coordinate pair [x,y]"))?;
                if !coordinates.iter().all(|value| value.is_finite()) {
                    return Err(format!("Expected finite coordinates for {flag}"));
                }
                json!(coordinates)
            }
            ("move-hint" | "remove-hint", "--hint") => {
                if text.len() != 1 || !text.as_bytes()[0].is_ascii_lowercase() {
                    return Err("Hint must be one letter from a to z".into());
                }
                json!(text)
            }
            ("move-hint", "--side") if matches!(text, "start" | "end") => json!(text),
            ("move-hint", "--side") => return Err("Hint side must be start or end".into()),
            ("move-hint", "--x" | "--y") => json!(crate::finite_number(text, flag)?),
            _ => return Err(format!("Unknown {verb} option {flag}")),
        };
        let key = &flag[2..];
        if change.get(key).is_some() {
            return Err(format!("Repeated {flag}"));
        }
        change[key] = value;
    }
    let required = match verb {
        "move-hint" => &["frame", "hint", "side", "x", "y"][..],
        "remove-hint" => &["frame", "hint"],
        _ => &["frame"],
    };
    for key in required {
        if change.get(key).is_none() {
            return Err(format!("{verb} requires --{key}"));
        }
    }
    Ok(change)
}

pub(crate) fn keep_area_help() -> Value {
    json!({
        "behavior":"Keep Area is off by default. On an unlocked layer with a timeline, enabling it changes sampling while preserving authored keys.",
        "interpolation":"Same-sign, nonzero scale values interpolate geometrically after easing. Hold and transitions through zero retain their existing behavior.",
        "follow":"When just one scale channel has two or more keys, the other follows inversely using its initial scale and the driver's first authored scale. At zero driver scale, the other retains its initial value. Two authored keys on both axes disable automatic following, even when one axis has identical values at both keys.",
        "state":"Inspect layer.keep_area. Use sample to read the effective scale_x and scale_y.",
        "example":{"op":"set_keep_area","id":"badge","enabled":true}
    })
}

pub(super) fn keep_area(id: &str, flags: &[String]) -> Result<Value> {
    let [flag, enabled] = flags else {
        return Err("Expected set-keep-area ID --enabled true|false".into());
    };
    if flag != "--enabled" {
        return Err("Expected set-keep-area ID --enabled true|false".into());
    }
    let enabled = enabled
        .parse::<bool>()
        .map_err(|_| "Keep Area enabled must be true or false")?;
    Ok(json!({"id":id,"enabled":enabled}))
}

pub(crate) fn motion_path_help() -> Value {
    json!({
        "range":"Use an inclusive zero-based frame range with from less than to. Setting a path with the same start replaces it. Multiple disjoint paths can coexist. Outside the path range the original X and Y keys are used.",
        "coordinates":"Use one absolute SVG contour in parent coordinates, before the layer base transform. The evaluated layer pivot follows the contour. Supported commands are M, L, Q and C, optionally closed with Z.",
        "guides":"Mark a static top-level path as a guide, then use --guide in place of --d. A linked follower uses the current guide geometry. Guides are visible only in editing views. Detaching preserves the current curve and timing.",
        "set_guide":{"op":"set_guide","id":"curve","guide":true},
        "detach_motion_guide":{"op":"detach_motion_guide","id":"badge","from":2},
        "orientation":"With orient enabled, the tangent change relative to the first sample is added to keyed rotation.",
        "pins":"Pins attach interior anchors to specific absolute frames. Anchor numbering starts at 1 after M. Pin anchors and frame positions must be strictly increasing. Easing applies separately between pins.",
        "inspection":{"keyframe":"motion_path contains duration, d, orient, ease and pin offsets relative to from","layer":"motion_paths reports each from/to range and its frame samples [pivotX,pivotY,rotationDelta]"},
        "set_motion_path":{"op":"set_motion_path","id":"badge","from":2,"to":10,"d":"M2 4 L10 4 L10 12","orient":true,"ease":"ease-in-out","pins":[{"anchor":1,"frame":6}]},
        "clear_motion_path":{"op":"clear_motion_path","id":"badge","from":2}
    })
}

pub(super) fn motion_path_edit(verb: &str, id: &str, flags: &[String]) -> Result<Value> {
    if !flags.len().is_multiple_of(2) {
        return Err(format!("Expected a value for each {verb} option"));
    }
    let setting = verb == "set-motion-path";
    let mut change = json!({"id":id});
    for pair in flags.chunks_exact(2) {
        let flag = pair[0].as_str();
        let text = pair[1].as_str();
        let value = match flag {
            "--from" => json!(frame_number(text)?),
            "--to" if setting => json!(frame_number(text)?),
            "--d" | "--guide" if setting => json!(text),
            "--orient" if setting => json!(
                text.parse::<bool>()
                    .map_err(|_| "Expected --orient true or false")?
            ),
            "--ease" if setting => timing_curve(text)?,
            "--pins" if setting => {
                let pins = serde_json::from_str::<Value>(text)
                    .map_err(|error| format!("Invalid --pins JSON: {error}"))?;
                if !pins.is_array() {
                    return Err("--pins requires a JSON array".into());
                }
                pins
            }
            _ => return Err(format!("Unknown {verb} option {flag}")),
        };
        let key = &flag[2..];
        if change.get(key).is_some() {
            return Err(format!("Repeated {flag}"));
        }
        change[key] = value;
    }
    let required = if setting {
        &["from", "to"][..]
    } else {
        &["from"][..]
    };
    for key in required {
        if change.get(key).is_none() {
            return Err(format!("{verb} requires --{key}"));
        }
    }
    if setting && (change.get("d").is_some() == change.get("guide").is_some()) {
        return Err("set-motion-path requires exactly one of --d or --guide".into());
    }
    Ok(change)
}

pub(super) fn easing_help() -> Value {
    json!({
        "presets": EASING_PRESETS,
        "cubic_bezier": {"coordinates":["x1","y1","x2","y2"],"times_x1_x2":[0,1],"progress_y1_y2":[-1,2],"example":[0.34,1.56,0.64,1]},
        "overshoot":"Progress below 0 or above 1 goes past the key: back-in, back-out, back-in-out and spring do this. bounce-out does not. Opacity stays from 0 to 1, a scale to 0 stops at 0, and shape tweens and motion paths refuse such curves.",
        "channels": KEY_PROPERTIES.iter().map(|name| key_field(name)).collect::<Vec<_>>(),
        "segment":"From the edited key to the next key of the same channel.",
        "shorthand":"--ease applies to channels whose values are supplied in the same command.",
        "per_channel":"--easing accepts an object with curves for supplied or already keyed channels.",
        "update":"Omitting a channel curve preserves it. Linear clears it. Deleting a channel removes its curve."
    })
}

pub(super) fn apply_ease_shorthand(properties: &mut Value) -> Result<()> {
    let fields = properties
        .as_object_mut()
        .expect("parsed key fields are an object");
    let Some(ease) = fields.remove("ease") else {
        return Ok(());
    };
    if fields.contains_key("easing") {
        return Err("--ease and --easing are mutually exclusive".into());
    }
    let channels: Vec<_> = KEY_PROPERTIES
        .iter()
        .map(|name| key_field(name))
        .filter(|&name| fields.contains_key(name))
        .collect();
    if channels.is_empty() {
        return Err("--ease requires at least one keyframe channel value".into());
    }

    let value = ease.as_str().expect("parsed --ease is a string");
    let easing = timing_curve(value)?;
    let per_channel = channels
        .into_iter()
        .map(|name| (name.to_owned(), easing.clone()))
        .collect();
    fields.insert("easing".into(), Value::Object(per_channel));
    Ok(())
}

fn timing_curve(value: &str) -> Result<Value> {
    if EASING_PRESETS.contains(&value) {
        Ok(json!(value))
    } else {
        let curve: [f64; 4] = serde_json::from_str(value).map_err(|_| {
            format!(
                "Expected --ease {} or a JSON array [x1,y1,x2,y2]",
                EASING_PRESETS.join("|")
            )
        })?;
        Ok(json!(curve))
    }
}

pub(super) fn link_help() -> Value {
    json!({
        "pair":"Link one timed raster sequence to one audio clip. Full source duration must match within one audio sample frame, and the clip start, offset and length must align with the active picture span. Matching multi-frame MOV footage and PCM soundtracks link on import.",
        "state":"Inspect audio.clips[].linked_layer for the sequence layer ID.",
        "timing":"Layer span and cut edits update paired audio together. Splitting creates a linked clip named after the new layer.",
        "guard":"Unlink before changing the project's frame rate, moving, trimming or splitting the audio clip on its own, or deleting either member. Mixing controls and locking remain available.",
        "link":{"op":"link","id":"video","clip":"soundtrack"},
        "unlink":{"op":"unlink","id":"video"},
        "selection_alias":"@selection",
        "preview_audio":{
            "behavior":"Cut previews include audio ranges when a paired clip is affected. All numeric range fields are sample frames.",
            "example":{"audio":[{"id":"soundtrack","linked_layer":"video","before":{"start":4000,"offset":4000,"length":8000},"after":{"start":4000,"offset":0,"length":8000}}]}
        }
    })
}

pub(super) fn link_edit(verb: &str, args: &[String]) -> Result<Value> {
    match (verb, args) {
        ("link", [id, clip]) => Ok(json!({"id":id,"clip":clip})),
        ("unlink", [id]) => Ok(json!({"id":id})),
        ("link", _) => Err("Expected liris video link PROJECT LAYER CLIP".into()),
        _ => Err("Expected liris video unlink PROJECT LAYER".into()),
    }
}

pub(super) fn span_help() -> Value {
    json!({
        "frames":"Frames are zero-based. A span includes start and excludes end, which may equal the timeline frame count. Requires a timeline.",
        "visibility":"Ordinary layers without a span are active throughout the timeline. A sequence without a trim is active where its source frames fall within the timeline. Timed samples and frame exports hide inactive artwork. Untimed exports use the base artwork.",
        "set_example":{"op":"set_span","id":"badge","start":2,"end":9},
        "clear_example":{"op":"clear_span","id":"badge"},
        "move_example":{"op":"move_span","id":"badge","start":4},
        "split_example":{"op":"split_layer","id":"badge","new_id":"badge-tail","frame":7}
    })
}

pub(super) fn span_preview_help() -> Value {
    json!({
        "behavior":"Preview the exact move-span or set-span edit without writing. Preview uses the same bounds and lock checks as commit. Use @selection for the active layer. Times are zero-based and end is exclusive.",
        "move_example":{"op":"move_span","id":"middle","start":2},
        "trim_example":{"op":"set_span","id":"middle","start":4,"end":7},
        "response":{"op":"operation name","layers":[{"id":"middle",
            "before":{"start":4,"end":8,"source_in":4,"source_out":8},
            "after":{"start":2,"end":6,"source_in":4,"source_out":8},"key_shift":-2}],
            "audio":"Optional linked clip ranges in sample frames.",
            "revision":"integer"},
        "ranges":"Layers without a span use their effective full range. Source ranges appear only for sequences. key_shift is the signed frame shift for a move and zero for a trim."
    })
}

pub(super) fn span_edit(verb: &str, args: &[String]) -> Result<Value> {
    match (verb, args) {
        ("set-span", [id, first, a, second, b]) => {
            let (start, end) = match (first.as_str(), second.as_str()) {
                ("--start", "--end") => (a, b),
                ("--end", "--start") => (b, a),
                _ => return Err("Expected ID --start N --end N".into()),
            };
            Ok(json!({"id":id,"start":frame_number(start)?,"end":frame_number(end)?}))
        }
        ("clear-span", [id]) => Ok(json!({"id":id})),
        ("move-span", [id, flag, start]) if flag == "--start" => {
            Ok(json!({"id":id,"start":frame_number(start)?}))
        }
        ("split-layer", [id, new_id, flag, frame]) if flag == "--frame" => {
            Ok(json!({"id":id,"new_id":new_id,"frame":frame_number(frame)?}))
        }
        _ => Err(format!("Invalid timing arguments. See {verb} --help")),
    }
}

pub(super) fn cut_help() -> Value {
    json!({
        "layers":"Use unlocked PNG sequence layers. Roll and slide require distinct sibling layers with abutting spans in the specified order. Use @selection for the active layer ID.",
        "frames":"Specify a signed integer frame delta. Zero is valid. Slip, roll and slide clamp to source, timeline and key bounds. Ripple clamps to available source footage and at least one remaining frame, and rejects conflicting edits.",
        "slip":{"op":"slip","id":"middle","frames":2},
        "ripple":{"op":"ripple","id":"middle","edge":"out","frames":-2},
        "ripple_timing":{
            "in":"Positive frames remove head footage while keeping the layer start fixed. Negative frames restore head footage.",
            "out":"Positive frames extend the tail, and negative frames trim it.",
            "shift":"Later explicit spans, their keys, and later independent audio on participating tracks shift from the original edited edge. Saved timelines retain stationary tails when contracting.",
            "tracks":"Locked tracks and tracks with sync_lock=false stay fixed. The edited picture track and its linked audio track always follow when unlocked. Shifting only one half of any other linked pair is refused.",
            "guards":"Target locks, individual clip locks on participating tracks, overlaps in removed time on participating tracks, and edits exceeding other timing limits cause the whole edit to fail."
        },
        "roll":{"op":"roll","left":"left","right":"middle","frames":-2},
        "slide":{"op":"slide","left":"left","id":"middle","right":"right","frames":2},
        "preview":{"deltas":["requested_frames","applied_frames","min_frames","max_frames"],
            "ripple":{"timeline":{"before":"frame count","after":"frame count"},"order":"Primary layer first, followed by moved layers. Source offsets appear only for image sequences.","independent_audio":"Unlinked audio entries have linked_layer: null. Audio positions and lengths use sample frames."},
            "layers":[{"id":"layer-id","before":{"start":"timeline frame","end":"exclusive timeline frame","source_in":"source frame","source_out":"exclusive source frame"},
                      "after":{"start":"timeline frame","end":"exclusive timeline frame","source_in":"source frame","source_out":"exclusive source frame"}}]}
    })
}

pub(super) fn retime_edit(args: &[String]) -> Result<Value> {
    let [id, flags @ ..] = args else {
        return Err("Expected liris video retime-clip PROJECT ID --rate PERCENT [--duration round-up|whole-frames] [--reverse BOOL] [--ripple BOOL] [--preserve-pitch BOOL]".into());
    };
    let mut options = json!({"id":id});
    let mut flags = flags.iter();
    while let Some(flag) = flags.next() {
        let value = flags
            .next()
            .ok_or_else(|| format!("{flag} requires a value"))?;
        let key = match flag.as_str() {
            "--rate" if options.get("rate").is_none() => {
                options["rate"] = json!(crate::finite_number(value, flag)?);
                continue;
            }
            "--duration" if options.get("duration").is_none() => {
                if !matches!(value.as_str(), "round-up" | "whole-frames") {
                    return Err("--duration expects round-up or whole-frames".into());
                }
                options["duration"] = json!(value);
                continue;
            }
            "--reverse" if options.get("reverse").is_none() => "reverse",
            "--ripple" if options.get("ripple").is_none() => "ripple",
            "--preserve-pitch" if options.get("preserve_pitch").is_none() => "preserve_pitch",
            _ => return Err(format!("Unknown or repeated retime-clip option {flag}")),
        };
        options[key] = json!(
            value
                .parse::<bool>()
                .map_err(|_| format!("{flag} expects true or false"))?
        );
    }
    if options.get("rate").is_none() {
        return Err("retime-clip requires --rate PERCENT".into());
    }
    Ok(options)
}

pub(super) fn ripple_edit(args: &[String]) -> Result<Value> {
    let [id, first, a, second, b] = args else {
        return Err("Expected liris video ripple PROJECT LAYER --edge in|out --frames N".into());
    };
    let (edge, frames) = match (first.as_str(), second.as_str()) {
        ("--edge", "--frames") => (a, b),
        ("--frames", "--edge") => (b, a),
        _ => return Err("Expected one --edge and one --frames option".into()),
    };
    if !matches!(edge.as_str(), "in" | "out") {
        return Err("Ripple edge must be in or out".into());
    }
    Ok(json!({"id":id,"edge":edge,"frames":cut_delta(frames)?}))
}

fn cut_delta(frames: &str) -> Result<i32> {
    frames
        .parse()
        .map_err(|_| "Expected a signed integer frame delta".into())
}

pub(super) fn cut_edit(verb: &str, args: &[String]) -> Result<Value> {
    let mut args = args.iter();
    let Some(id) = args.next() else {
        return Err(format!("Expected layer IDs and --frames N for {verb}"));
    };
    let mut fields = match verb {
        "slip" => json!({"id":id}),
        "roll" => json!({"left":id,"right":args.next().ok_or("Expected a right layer ID")?}),
        _ => json!({"left":id,"id":args.next().ok_or("Expected a middle layer ID")?,
                    "right":args.next().ok_or("Expected a right layer ID")?}),
    };
    let (Some(flag), Some(frames), None) = (args.next(), args.next(), args.next()) else {
        return Err(format!(
            "Expected layer IDs followed by --frames N for {verb}"
        ));
    };
    if flag != "--frames" {
        return Err(format!("Expected --frames N for {verb}"));
    }
    fields["frames"] = json!(cut_delta(frames)?);
    Ok(fields)
}

pub(super) fn lanes_help() -> Value {
    json!({
        "behavior":"Read a compact timeline projection from one saved revision. Requires a timeline. Only layers with explicit spans appear. Lane numbers are automatic by default. After save-tracks, lane numbers index the saved tracks and empty tracks remain visible.",
        "response":{"revision":"integer","frames":"integer","fps":"number","sample_rate":"integer-or-null","video":"array","audio":"array","tracks":"optional saved video/audio tracks"},
        "ranges":"Timeline ranges are zero-based with inclusive start and exclusive end. Only sequences have source_in and source_out. Audio sample_start, sample_end and offset are in sample frames.",
        "retime":"Playback reports rate percent, direction and the selected endpoints in original source frames. Top-level source_in and source_out remain offsets into the sampled footage used by timeline exchange.",
        "video":"Lane 1 is the lowest paint lane. Automatic placement gives a higher lane to later overlapping layers.",
        "audio":"Automatic placement puts clips in the lowest available lane in time order. Linked audio uses its layer span. Independent audio is rounded outward to display frames and can extend past the timeline."
    })
}

pub(super) fn lanes(snapshot: &Snapshot) -> Result<Value> {
    let mut lanes = snapshot.document.video_lanes()?;
    lanes["revision"] = json!(snapshot.revision);
    Ok(lanes)
}

pub(super) fn preview_edit(snapshot: &Snapshot, args: &[String]) -> Result<Value> {
    let [change] = args else {
        return Err("Expected liris video preview-edit PROJECT JSON".into());
    };
    let change = serde_json::from_str(change)
        .map_err(|error| format!("Invalid preview edit JSON: {error}"))?;
    let mut preview = snapshot.document.preview_edit(change)?;
    preview["revision"] = json!(snapshot.revision);
    Ok(preview)
}

pub(super) const BATCH_EXAMPLE: &str = r#"[{"op":"set_timeline","fps":12,"frames":24},{"op":"set_key","id":"badge","frame":3,"x":8,"y":12,"opacity":1},{"op":"set_key","id":"badge","frame":15,"x":104,"y":60,"opacity":0.25,"rotation":90,"scale_x":1.25,"easing":{"rotation":"ease-out"}}]"#;

pub(super) fn bounce(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let [target, flags @ ..] = args else {
        return Err("Expected liris video bounce PROJECT OUTPUT.wav|- [--from N] [--to N] [--bit-depth 16|24|32f]".into());
    };
    crate::output_name::check(target, "wav", "bounce")?;
    let options = audio::bounce_options(flags, "--from", "--to", frame_number)?;
    let range = snapshot
        .document
        .video_audio_range(options.start, options.end)?;
    let mut output = audio::bounce_output(
        snapshot,
        target,
        Some(range.start),
        Some(range.end),
        options.depth,
    )?;
    if let Some(output) = &mut output {
        output["from"] = json!(range.from);
        output["to"] = json!(range.to);
        output["sample_rate"] = json!(range.sample_rate);
    }
    Ok(output)
}

pub(super) fn frame_number(value: &str) -> Result<u32> {
    unsigned_number(value).ok_or_else(|| "Expected a zero-based integer frame".into())
}

pub(super) fn loop_count(value: &str) -> Result<u32> {
    unsigned_number(value)
        .ok_or_else(|| format!("Expected an integer APNG loop count from 0 to {}", u32::MAX))
}

pub(super) fn gif_loop_count(loops: u32) -> Result<u32> {
    if loops > liris::GIF_MAX_LOOPS {
        return Err(format!(
            "GIF loop count must be from 0 to {}",
            liris::GIF_MAX_LOOPS
        ));
    }
    Ok(loops)
}

fn unsigned_number(value: &str) -> Option<u32> {
    value
        .parse()
        .ok()
        .filter(|_| value.bytes().all(|byte| byte.is_ascii_digit()))
}
