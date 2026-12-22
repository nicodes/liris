use liris::{
    EditBatch, ProjectEdit, ProjectError, ProjectFile, VIDEO_GUIDE_MAX_INPUT, VideoGuideEdit,
};
use serde_json::{Value, json};

use crate::{Result, argument, option, read_source};

pub(crate) const VERBS: &[&str] = &[
    "read-composition-guides",
    "preview-composition-guides",
    "edit-composition-guides",
    "export-composition-guides",
    "preview-import-composition-guides",
    "import-composition-guides",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let escaping = matches!(
        verb,
        "export-composition-guides" | "read-composition-guides"
    );
    let importing = verb.ends_with("import-composition-guides");
    let (input, example) = if importing {
        (" SETTINGS.json|-", " guide-settings.json")
    } else if escaping {
        ("", "")
    } else {
        (
            " EDIT_JSON|-",
            r#" '{"action":"move","id":"title","position_px":40}'"#,
        )
    };
    let mut arguments = vec![argument("project", "project-file", true)];
    if !input.is_empty() {
        arguments.push(argument(
            "input",
            if importing {
                "settings-file-or-stdin"
            } else {
                "edit-json-or-stdin"
            },
            true,
        ));
    }
    let mut flags = vec![option("if-revision", "nonnegative-integer", true)];
    let board = if verb == "export-composition-guides" {
        ""
    } else {
        flags.push(option("board", "composition-artboard-id", false));
        " [--board ID]"
    };
    let replace = if importing {
        flags.push(option("replace", "true|false", false));
        " [--replace true|false]"
    } else {
        ""
    };
    Some(json!({
        "verb":verb,
        "syntax":format!("liris video {verb} PROJECT{input} --if-revision N{board}{replace}"),
        "arguments":arguments,"options":flags,
        "examples":[format!("liris video {verb} cut.json{example} --if-revision 4")],
        "operations":[
            {"action":"add","guide":{"id":"title","axis":"horizontal","unit":"percent","position":75}},
            {"action":"move","id":"title","position_px":40},
            {"action":"convert","id":"title","unit":"pixels"},
            {"action":"remove","id":"title"},{"action":"clear"},{"action":"lock","locked":true}
        ],
        "scope":"Saved Video viewer overlays, independent of Canvas and Draw layout guides. Vertical positions use local width; horizontal positions use local height. Both axes start at the board's top-left. Off-canvas positions resolve normally and stay outside the visible image.",
        "behavior":"Conversion preserves the current position on the selected artboard. Moves are expressed in local pixels and retain the guide's saved unit. Lock prevents editing or importing until unlocked. Reads and previews do not edit projects, and guides never appear in standard renders.",
        "exchange":"Export returns version 1 JSON on stdout. Import appends by default and refuses duplicate IDs. Explicit --replace true replaces the current set. Lock and visibility do not travel in exported settings.",
        "limits":{"max_guides":liris::VIDEO_GUIDE_MAX_COUNT,"maximum_absolute_position":liris::VIDEO_GUIDE_MAX_POSITION,"input_bytes":VIDEO_GUIDE_MAX_INPUT},
        "batch_example":[{"op":"edit_video_guides","edit":{"action":"add","guide":{"id":"title","axis":"horizontal","unit":"percent","position":75}}}]
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, args @ ..] = args else {
        return Err("Supply a Video project path".into());
    };
    let exporting = verb == "export-composition-guides";
    let reading = verb == "read-composition-guides";
    let importing = verb.ends_with("import-composition-guides");
    let (input, args) = if exporting || reading {
        (None, args)
    } else {
        let [input, rest @ ..] = args else {
            return Err("Supply guide edit JSON or a settings file".into());
        };
        (Some(input.as_str()), rest)
    };
    let (mut board, mut revision, mut replace) = (None, None, None);
    for pair in args.chunks(2) {
        match pair {
            [flag, value] if flag == "--if-revision" && revision.is_none() => {
                revision = Some(value.parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            [flag, value] if flag == "--board" && !exporting && board.is_none() => {
                board = Some(value.as_str())
            }
            [flag, value] if flag == "--replace" && importing && replace.is_none() => {
                replace = Some(
                    value
                        .parse::<bool>()
                        .map_err(|_| "Use --replace true or false")?,
                )
            }
            _ => return Err("Unexpected or repeated composition guide option".into()),
        }
    }
    let revision = revision.ok_or("Composition guides require --if-revision")?;
    let project = ProjectFile::new(file);
    let saved = project.read().map_err(|err| err.to_string())?;
    if saved.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: saved.revision,
        }
        .to_string());
    }
    if reading {
        return Ok(Some(
            json!({"revision":revision,"view":saved.document.read_video_guides(board)?}),
        ));
    }
    if exporting {
        return Ok(Some(json!(saved.document.export_video_guides()?)));
    }
    let input = input.expect("required edit input");
    let edit = if importing {
        if input != "-" && !std::path::Path::new(input).is_file() {
            return Err(
                "Choose a regular Video guide settings file or use - for standard input".into(),
            );
        }
        let bytes = read_source(input, VIDEO_GUIDE_MAX_INPUT, "Video guide settings")?;
        let settings_json =
            String::from_utf8(bytes).map_err(|_| "Video guide settings must be UTF-8")?;
        VideoGuideEdit::Import {
            settings_json,
            replace: replace.unwrap_or(false),
        }
    } else {
        let from_stdin;
        let bytes = if input == "-" {
            from_stdin = read_source("-", VIDEO_GUIDE_MAX_INPUT, "Video guide edit")?;
            from_stdin.as_slice()
        } else if input.len() <= VIDEO_GUIDE_MAX_INPUT {
            input.as_bytes()
        } else {
            return Err("Video guide edit exceeds 16 KiB".into());
        };
        serde_json::from_slice(bytes)
            .map_err(|error| format!("Invalid Video guide edit: {error}"))?
    };
    let plan = saved.document.preview_video_guides(board, edit.clone())?;
    let revision = if verb.starts_with("preview-") {
        revision
    } else {
        let change = json!({"op":"edit_video_guides","board":board,"edit":edit});
        let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
        project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
            .revision
    };
    Ok(Some(json!({"revision":revision,"plan":plan})))
}
