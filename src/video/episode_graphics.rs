use std::path::Path;

use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{
    ProjectEdit, ProjectError, ProjectFile,
    episode::graphics::{EpisodeGraphicsCompositor, GraphicEdit},
    recordings::RecordingRoot,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "read-episode-graphics",
    "edit-episode-graphics",
    "preview-episode-graphics",
];
pub(crate) const MAX_BODY: usize = 48 * 1024;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Request {
    Read,
    Edit {
        edit: GraphicEdit,
    },
    Preview {
        frame: u32,
        width: Option<u32>,
        height: Option<u32>,
        #[serde(default)]
        source: bool,
    },
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let (flags, behavior, example) = match verb {
        "read-episode-graphics" => (
            "",
            "Read editable graphics, resolved frame ranges, pins and placement diagnostics.",
            "episode.json --if-revision 7",
        ),
        "edit-episode-graphics" => (
            " --spec JSON",
            "Save or remove an editable episode graphic, or pin its current frame range.",
            r#"episode.json --spec '{"action":"set","spec":{"id":"opening","anchor":{"kind":"output","start_frame":0,"end_frame":24},"content":{"kind":"title","title":"A harbor at work"}}}' --if-revision 6"#,
        ),
        "preview-episode-graphics" => (
            " --frame N [--width W] [--height H] [--source true|false] [--media-root DIR] [--output FILE.png|-]",
            "Render a transparent graphic frame, or with --source true the same picture as the movie: the recording with the graphic over it. The size is that of the project by default. --output writes a new PNG file, or the PNG to stdout with -, in place of the base64 field.",
            "episode.json --frame 12 --source true --output frame.png --if-revision 7",
        ),
        _ => return None,
    };
    let mut options = vec![option("if-revision", "nonnegative-integer", true)];
    if verb == "edit-episode-graphics" {
        options.push(option("spec", "json", true));
    }
    if verb == "preview-episode-graphics" {
        options.extend([
            option("frame", "zero-based-approved-frame", true),
            option("width", "pixels", false),
            option("height", "pixels", false),
            option("source", "boolean", false),
            option("media-root", "local-directory", false),
            option("output", "new-png-file-or-stdout", false),
        ]);
    }
    Some(
        json!({"verb":verb,"syntax":format!("liris video {verb} PROJECT{flags} --if-revision N"),"behavior":behavior,
            "examples":[format!("liris video {verb} {example}")],"arguments":[argument("project","project-file",true)],"options":options,
            "coordinates":"Placement, diagram coordinates, callout targets, progress and opacity are in thousandths of the output or clip duration. Output end frames are exclusive.",
            "actions":["set","pin","remove"],"content":["title","lower_third","diagram","callout","scene"],"anchors":["output","clip","speech","marker"],
            "scene":{
                "content":{"kind":"scene","file":"name-tag.json","text":{"name":"Ada"},"hold_at":20},
                "behavior":"Draw a Liris project of your own over the recording, with its animation and transparency. Liris reads the file when you save the graphic. Save it again after you change the project.",
                "text":"New words for editable text layers, by layer ID. One project can serve each name.",
                "hold_at":"The scene waits on this frame. The frames after it play at the end of the graphic, so one project fits each length.",
                "playback":["hold","loop"],
                "artboard":"The first artboard by default.",
                "placement":"The full picture by default. The scene keeps its proportions.",
                "recordings":"The drawing can show recordings from place-recording, also transparent ones. They stay outside the project. The episode keeps their paths and digests, and their folder relative to its own file."
            },
        }),
    )
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let invalid = || format!("Invalid arguments. Run liris video describe {verb}");
    let [path, flags @ ..] = args else {
        return Err(invalid());
    };
    if !flags.len().is_multiple_of(2) {
        return Err(invalid());
    }
    let mut revision = None;
    let mut spec = None;
    let mut frame = None;
    let mut width = None;
    let mut height = None;
    let mut source = None;
    let mut root = None;
    let mut output = None;
    for pair in flags.chunks_exact(2) {
        match pair[0].as_str() {
            "--if-revision" if revision.is_none() => {
                revision = Some(pair[1].parse::<u64>().map_err(|_| invalid())?)
            }
            "--spec"
                if spec.is_none()
                    && verb == "edit-episode-graphics"
                    && pair[1].len() <= MAX_BODY =>
            {
                spec = Some(serde_json::from_str(&pair[1]).map_err(|error| error.to_string())?)
            }
            "--frame" if frame.is_none() && verb == "preview-episode-graphics" => {
                frame = Some(pair[1].parse::<u32>().map_err(|_| invalid())?)
            }
            "--width" if width.is_none() && verb == "preview-episode-graphics" => {
                width = Some(pair[1].parse::<u32>().map_err(|_| invalid())?)
            }
            "--height" if height.is_none() && verb == "preview-episode-graphics" => {
                height = Some(pair[1].parse::<u32>().map_err(|_| invalid())?)
            }
            "--source" if source.is_none() && verb == "preview-episode-graphics" => {
                source = Some(pair[1].parse::<bool>().map_err(|_| invalid())?)
            }
            "--media-root" if root.is_none() && verb == "preview-episode-graphics" => {
                root = Some(Path::new(&pair[1]))
            }
            "--output" if output.is_none() && verb == "preview-episode-graphics" => {
                output = Some(pair[1].as_str())
            }
            _ => return Err(invalid()),
        }
    }
    if let Some(edit) = &mut spec {
        GraphicEdit::read_scene(edit, &ProjectFile::new(path), &mut |path, limit| {
            super::episode_plan::read_file(Path::new(path), limit)
        })?;
    }
    let request = match verb {
        "read-episode-graphics" => Request::Read,
        "edit-episode-graphics" => Request::Edit {
            edit: spec.ok_or_else(invalid)?,
        },
        "preview-episode-graphics" => Request::Preview {
            frame: frame.ok_or_else(invalid)?,
            width,
            height,
            source: source.unwrap_or(false),
        },
        _ => return Err(invalid()),
    };
    let value = execute(
        &ProjectFile::new(path),
        revision.ok_or_else(invalid)?,
        request,
        root,
        &mut || false,
    )
    .map_err(|error| error.to_string())?;
    super::deliver_png(value, output)
}

pub(crate) fn execute(
    file: &ProjectFile,
    revision: u64,
    request: Request,
    root: Option<&Path>,
    cancelled: &mut impl FnMut() -> bool,
) -> std::result::Result<Value, ProjectError> {
    let invalid = ProjectError::InvalidEdit;
    let guard = |current_revision| {
        if current_revision == revision {
            Ok(())
        } else {
            Err(ProjectError::Conflict { current_revision })
        }
    };
    let mut snapshot = file.read()?;
    guard(snapshot.revision)?;
    match request {
        Request::Read => Ok(json!({
            "revision":revision,
            "graphics":snapshot.document.inspect_episode_graphics().map_err(invalid)?,
            "brand":snapshot.document.resolved_brand_style(),
        })),
        Request::Edit { edit } => {
            let saved = file.update(Some(revision), ProjectEdit::EpisodeGraphics(edit))?;
            Ok(json!({
                "revision":saved.revision,
                "graphics":saved.document.inspect_episode_graphics().map_err(invalid)?,
                "brand":saved.document.resolved_brand_style(),
            }))
        }
        Request::Preview {
            frame,
            width,
            height,
            source,
        } => {
            let project = snapshot.document.episode_preview_size().map_err(invalid);
            let (width, height) = match (width, height) {
                (Some(width), Some(height)) => (width, height),
                (width, height) => {
                    let [w, h] = project?;
                    (width.unwrap_or(w), height.unwrap_or(h))
                }
            };
            let program = snapshot
                .document
                .resolve_episode_program()
                .map_err(invalid)?
                .ok_or_else(|| invalid("Apply an approved episode first".into()))?;
            if let Some(root) = root {
                let root = RecordingRoot::new(root).map_err(invalid)?;
                file.connect_media(&mut snapshot.document, Some(&root));
            }
            let mut compositor =
                EpisodeGraphicsCompositor::new(&snapshot.document, &program).map_err(invalid)?;
            let png = if source {
                let root = file
                    .recording_root(&snapshot.document, root)
                    .map_err(invalid)?;
                snapshot
                    .document
                    .preview_episode_graphics_source(&root, frame, [width, height], cancelled)
                    .map_err(invalid)?
            } else {
                compositor
                    .render_png(frame, width, height)
                    .map_err(invalid)?
            };
            guard(file.read()?.revision)?;
            Ok(
                json!({"revision":revision,"frame":frame,"png":STANDARD.encode(png),"active":compositor.active_ids(frame).collect::<Vec<_>>() }),
            )
        }
    }
}
