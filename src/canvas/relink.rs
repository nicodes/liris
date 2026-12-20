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
