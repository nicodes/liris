use std::path::Path;

use liris::{EditBatch, ProjectEdit, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-detach-symbol", "detach-symbol"];

pub(crate) fn describe(verb: &str) -> Value {
    let preview = verb == "preview-detach-symbol";
    let mut options = vec![option("if-revision", "nonnegative-integer", true)];
    if preview {
        options.push(option("png", "new-png-path-or-stdout", false));
    }
    json!({
        "verb":verb,
        "syntax":format!("liris draw {verb} PROJECT ID|@selection --if-revision N{}", if preview {" [--png OUTPUT.png|-]"} else {""}),
        "arguments":[argument("project","project-file",true),argument("id","graphic-symbol-instance-id-or-selection",true)],
        "options":options,
        "behavior":if preview {
            "Review the group, placement and source-to-child IDs without editing. --png compares the proposed and saved stage bytes at frame 0 and writes the matching PNG."
        } else {
            "Replace the root instance with editable artwork at its saved stack position. Its definition and sibling links stay available. Undo restores the instance."
        },
        "limits":"A static one-frame graphic with flat vector layers on the ordinary stage. Timed, protected, nested, effected and dependent artwork is refused. Image review is limited to 4,194,304 stage pixels.",
        "examples":[format!("liris draw {verb} drawing.json second --if-revision 5")],
    })
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, id, flags @ ..] = args else {
        return Err("Provide a project and graphic symbol instance ID".into());
    };
    let mut pairs = flags.chunks_exact(2);
    if !pairs.remainder().is_empty() {
        return Err("Detach options require flag and value pairs".into());
    }
    let (mut revision, mut output) = (None, None);
    for pair in &mut pairs {
        match pair[0].as_str() {
            "--if-revision" if revision.is_none() => {
                revision = Some(pair[1].parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            "--png" if output.is_none() && verb == "preview-detach-symbol" => {
                output = Some(pair[1].as_str())
            }
            _ => return Err(format!("Unknown or repeated option {}", pair[0])),
        }
    }
    let revision = revision.ok_or("Specify --if-revision N")?;
    let project = ProjectFile::new(file);
    let before = project.read().map_err(|error| error.to_string())?;
    if before.revision != revision {
        return Err(liris::ProjectError::Conflict {
            current_revision: before.revision,
        }
        .to_string());
    }
    let mut plan = if let Some(output) = output {
        let (png, mut plan) = before.document.render_detach_symbol_preview(id)?;
        if output == "-" {
            return crate::write_binary_stdout(&png);
        }
        crate::jpeg_cli::check_extension(output, false)?;
        before
            .write_symbol_detach_preview(Path::new(output), &png)
            .map_err(|error| error.to_string())?;
        plan["output"] = json!(output);
        plan["png_bytes"] = json!(png.len());
        plan
    } else {
        before.document.preview_detach_symbol(id)?
    };
    if verb == "detach-symbol" {
        let batch = EditBatch::try_from(vec![json!({"op":"detach_symbol","id":id})])
            .map_err(|error| error.to_string())?;
        let saved = project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?;
        plan["revision"] = json!(saved.revision);
    } else {
        plan["revision"] = json!(revision);
    }
    Ok(Some(plan))
}
