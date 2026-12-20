use std::path::Path;

use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{
    EditBatch, PUBLICATION_ARTWORK_SOURCE_MAX_BYTES, ProjectEdit, ProjectError, ProjectFile,
};
use serde_json::{Value, json};

use super::publication::Command;
use crate::Result;

const SLOT: (&str, &str) = ("slot", "imported-artwork-slot-id");
const SOURCE: (&str, &str) = ("source", "png-jpeg-file-or-stdin");

pub(super) const COMMANDS: &[Command] = &[
    Command {
        verb: "read-publication-artwork",
        action: "inspect",
        arguments: &[],
        flags: &[],
        example: "book.json --if-revision 0",
    },
    Command {
        verb: "preview-publication-relink",
        action: "preview",
        arguments: &[SLOT, SOURCE, ("output", "png-file-or-stdout")],
        flags: &[],
        example: "book.json imported-graphic-1 replacement.png review.png --if-revision 0",
    },
    Command {
        verb: "relink-publication-artwork",
        action: "apply",
        arguments: &[SLOT, SOURCE],
        flags: &[],
        example: "book.json imported-graphic-1 replacement.png --if-revision 0",
    },
];

pub(super) fn help() -> Value {
    json!({
        "scope":"Review recovered graphic records. Only verified page-local rectangular frames can be resolved. Imported attachment paths and cached proxies are never opened.",
        "placement":"An explicit PNG or JPEG replaces the frame using centered cover, rounded to source pixel boundaries. Verified IDML frame rotation and right-angle image orientation are kept. Original image crop, scale and effects are not reconstructed. Relinking an existing replacement preserves its layer geometry.",
        "limits":{"input_bytes":PUBLICATION_ARTWORK_SOURCE_MAX_BYTES,"source_pixels":4_000_000},
        "preview":"Renders the publication page with the replacement staged. Review and apply the same selected file with the same revision.",
        "export":"Resolved replacements are ordinary editable raster layers in the publication. Use PNG or PDF proof to include the resolved pixels. Editable IDML graphic exchange still requires loss acknowledgement."
    })
}

pub(super) fn run(
    project: &ProjectFile,
    command: &Command,
    args: &[String],
    revision: Option<u64>,
) -> Result<Option<Value>> {
    if command.action != "inspect" && revision.is_none() {
        return Err("Publication artwork preview and relink require --if-revision".into());
    }
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if revision.is_some_and(|expected| expected != snapshot.revision) {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    if command.action == "inspect" {
        let mut report = snapshot.document.publication_imported_artwork()?;
        report["revision"] = json!(snapshot.revision);
        return Ok(Some(report));
    }
    let artwork = crate::read_source(
        &args[1],
        PUBLICATION_ARTWORK_SOURCE_MAX_BYTES,
        "publication artwork replacement",
    )?;
    if command.action == "preview" {
        let png = snapshot
            .document
            .preview_publication_relink(&args[0], &artwork)?;
        if args[2] == "-" {
            return crate::write_binary_stdout(&png);
        }
        let output = Path::new(&args[2]);
        let bytes = snapshot
            .write_publication_relink_preview(output, &png)
            .map_err(|error| error.to_string())?;
        return Ok(Some(
            json!({"output":args[2],"bytes":bytes,"revision":snapshot.revision,"slot":args[0]}),
        ));
    }
    let batch = EditBatch::try_from(vec![json!({
        "op":"relink_publication_artwork","id":args[0],"image_data":STANDARD.encode(artwork)
    })])
    .map_err(|error| error.to_string())?;
    let saved = project
        .update(revision, ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"action":command.verb,"revision":saved.revision,"slot":args[0]}),
    ))
}

pub(super) const BATCH_VERBS: &[&str] = &[
    "preview-publication-relink-batch",
    "apply-publication-relink-batch",
];

pub(super) fn describe_batch(verb: &str) -> Option<Value> {
    if !BATCH_VERBS.contains(&verb) {
        return None;
    }
    let applying = verb == "apply-publication-relink-batch";
    let mut options = vec![
        crate::option("file", "local-png-or-jpeg-path", false),
        crate::option("folder", "explicit-local-directory", false),
        crate::option("if-revision", "nonnegative-integer", true),
    ];
    if applying {
        options.push(crate::option("plan", "review-token-from-preview", true));
    }
    let inputs = "(--file PATH [--file PATH ...] | --folder DIR)";
    let example = if applying {
        "book.json --folder assets --if-revision 4 --plan \"$REVIEWED_PLAN\""
    } else {
        "book.json --file assets/front.png --file assets/back.jpg --if-revision 4"
    };
    let mut examples = vec![format!("liris canvas {verb} {example}")];
    if applying {
        examples.insert(0,"liris canvas preview-publication-relink-batch book.json --folder assets --if-revision 4".into());
    }
    Some(json!({
        "verb":verb,"syntax":format!("PROJECT {inputs} --if-revision N{}", if applying {" --plan TOKEN"} else {""}),
        "arguments":[crate::argument("project","project-file",true)],"options":options,
        "examples":examples,"repeatable":["--file"],"requires_revision":true,
        "exactly_one_of":["--file","--folder"],
        "behavior":"Match exact filenames to verified missing artwork. Multiple proved placements of the same source may share a file. Different origins, duplicate files and invalid selections block apply. Unmatched uses and unused valid files are listed. Repeat the same selection with the preview plan token. Apply is one Undo step. Folder selection reads only immediate regular PNG or JPEG files and lists unsupported entries.",
        "limits":{"files":liris::ARTWORK_BATCH_MAX_FILES,"input_bytes":liris::ARTWORK_BATCH_MAX_BYTES,"placements":liris::ARTWORK_BATCH_MAX_USES}
    }))
}

pub(super) fn run_batch(
    project: &ProjectFile,
    verb: &str,
    args: &[String],
) -> Result<Option<Value>> {
    let applying = verb == "apply-publication-relink-batch";
    let mut chunks = args.chunks_exact(2);
    if !chunks.remainder().is_empty() {
        return Err("Provide an explicit value for each artwork batch option".into());
    }
    let mut files = Vec::new();
    let mut folder = None;
    let mut token = None;
    let mut revision = None;
    for item in &mut chunks {
        match item[0].as_str() {
            "--file" => files.push(std::path::PathBuf::from(&item[1])),
            "--folder" if folder.is_none() => folder = Some(Path::new(&item[1])),
            "--plan" if applying && token.is_none() => token = Some(item[1].clone()),
            "--if-revision" if revision.is_none() => {
                revision = Some(item[1].parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            _ => return Err("Unknown or repeated publication artwork batch option".into()),
        }
    }
    let revision = revision.ok_or("Artwork batch review and apply require --if-revision")?;
    if applying
        && token.as_ref().is_none_or(|token| {
            token.len() != 64 || !token.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
    {
        return Err("Provide the 64-character plan from the artwork preview".into());
    }
    let before = project.read().map_err(|error| error.to_string())?;
    if before.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: before.revision,
        }
        .to_string());
    }
    let selection = match (folder, files.is_empty()) {
        (Some(path), true) => liris::ArtworkSelection::read_folder(path)?,
        (None, false) => liris::ArtworkSelection::read_files(&files)?,
        _ => return Err("Choose explicit --file paths or one --folder, never both".into()),
    };
    if let Some(token) = token {
        let saved = project
            .update(
                Some(revision),
                ProjectEdit::RelinkPublicationBatch(selection, token),
            )
            .map_err(|error| error.to_string())?;
        let mut report = saved.document.publication_imported_artwork()?;
        report["revision"] = json!(saved.revision);
        report["action"] = json!(verb);
        return Ok(Some(report));
    }
    project
        .preview_publication_artwork_batch(revision, &selection)
        .map(Some)
        .map_err(|error| error.to_string())
}
