use std::path::Path;

use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{
    EditBatch, NativeArtworkBatchOptions, PUBLICATION_ARTWORK_SOURCE_MAX_BYTES, ProjectEdit,
    ProjectError, ProjectFile,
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
        "placement":"Verified IDML and native raster crops require a replacement of the same source aspect ratio. Native viewports preserve transparent padding. Unsupported native clipping paths are refused. When the source does not prove a supported viewport, centered cover uses rounded source pixels. Read artwork to inspect each fit. Frame rotation and right-angle image orientation are kept where verified. Image effects are unavailable. Relinking an existing replacement preserves its layer geometry.",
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
        crate::option("use", "verified-artwork-slot-id", false),
        crate::option("if-revision", "nonnegative-integer", true),
    ];
    if applying {
        options.push(crate::option("plan", "review-token-from-preview", true));
    } else {
        options.push(crate::option("proof-page", "publication-page-id", false));
        options.push(crate::option("proof-output", "new-png-file", false));
    }
    let inputs = "(--file PATH [--file PATH ...] | --folder DIR)";
    let preview = "liris canvas preview-publication-relink-batch book.json --file assets/front.png --file assets/back.jpg --use imported-graphic-1 --if-revision 4";
    let examples = if applying {
        vec![
            "liris canvas apply-publication-relink-batch book.json --file assets/front.png --file assets/back.jpg --use imported-graphic-1 --if-revision 4 --plan \"$plan\"".into(),
        ]
    } else {
        vec![
            preview.into(),
            format!("{preview} --proof-page page-1 --proof-output proof.png"),
        ]
    };
    Some(json!({
        "verb":verb,"syntax":format!("liris canvas {verb} PROJECT {inputs} [--use SLOT ...] --if-revision N{}", if applying {" --plan TOKEN"} else {" [--proof-page PAGE --proof-output FILE.png]"}),
        "arguments":[crate::argument("project","project-file",true)],"options":options,
        "examples":examples,"repeatable":["--file","--use"],"requires_revision":true,
        "exactly_one_of":["--file","--folder"],
        "behavior":"Match supplied exact basenames to verified missing artwork. Multiple proved placements of the same source may share a file. The default refuses ambiguous or invalid inputs. With repeatable --use SLOT, only the selected, verified placements are staged. Other files and uses stay visible in the report, including remaining missing placements. Ambiguous targets cannot be selected.",
        "review":"Review preview-publication-relink-batch first. Set $plan to the returned plan token, then repeat the same file and placement selection and revision. Apply is one Undo step. Supply both proof options to render the selected page as a PNG without saving the project.",
        "placement":"The page-local frame position, size and verified orientation are preserved. Each placement reports its fit. Verified IDML and native crops require a same-aspect replacement. Native crops can leave transparent padding. Unsupported clipping paths are refused. Unverified transform or bounds evidence keeps centered cover. Image effects are unavailable.",
        "inputs":"An explicit file opens only its own path. A user-selected folder reads immediate regular PNG or JPEG files and lists unsupported entries. Imported paths never open.",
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
    let mut uses = Vec::new();
    let mut proof_page = None;
    let mut proof_output = None;
    for item in &mut chunks {
        match item[0].as_str() {
            "--file" => files.push(std::path::PathBuf::from(&item[1])),
            "--use" => uses.push(item[1].clone()),
            "--proof-page" if !applying && proof_page.is_none() => {
                proof_page = Some(item[1].as_str())
            }
            "--proof-output" if !applying && proof_output.is_none() => {
                proof_output = Some(Path::new(&item[1]))
            }
            "--folder" if folder.is_none() => folder = Some(Path::new(&item[1])),
            "--plan" if applying && token.is_none() => token = Some(item[1].clone()),
            "--if-revision" if revision.is_none() => {
                revision = Some(item[1].parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            _ => return Err("Unknown or repeated publication artwork batch option".into()),
        }
    }
    let revision = revision.ok_or("Artwork batch review and apply require --if-revision")?;
    if proof_page.is_some() != proof_output.is_some() {
        return Err("Supply both --proof-page and --proof-output for an artwork proof".into());
    }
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
    let selection = if uses.is_empty() {
        selection
    } else {
        selection.with_uses(uses)?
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
    let (mut report, proof) = project
        .preview_publication_artwork_page(revision, &selection, proof_page)
        .map_err(|error| error.to_string())?;
    if let Some((output, proof)) = proof_output.zip(proof) {
        let bytes = before
            .write_publication_relink_preview(output, &proof)
            .map_err(|error| error.to_string())?;
        report["proof"] = json!({"page":proof_page,"output":output,"bytes":bytes});
    }
    Ok(Some(report))
}

pub(super) const CACHED_VERBS: &[&str] = &[
    "preview-native-cached-artwork",
    "place-native-cached-artwork",
];

pub(super) fn describe_cached(verb: &str) -> Option<Value> {
    if !CACHED_VERBS.contains(&verb) {
        return None;
    }
    let applying = verb == CACHED_VERBS[1];
    let syntax = if applying {
        "--plan TOKEN"
    } else {
        "[--proof-output FILE.png]"
    };
    let action = if applying {
        "--plan \"$plan\""
    } else {
        "--proof-output review.png"
    };
    Some(json!({
        "verb":verb,
        "syntax":format!("liris canvas {verb} PROJECT SLOT INDD_OR_INDT --if-revision N {syntax}"),
        "arguments":[crate::argument("project","project-file",true),crate::argument("slot",SLOT.1,true),crate::argument("source","original-indd-or-indt-file-or-stdin",true)],
        "options":[crate::option("if-revision","nonnegative-integer",true),if applying {crate::option("plan","review-token",true)} else {crate::option("proof-output","new-png-file",false)}],
        "requires_revision":true,
        "examples":[format!("liris canvas {verb} book.json imported-graphic-1 original.indd --if-revision 0 {action}")],
        "behavior":"After a fresh native Story recovery, review the cached JPEG or supported TIFF belonging to a verified missing artwork frame. Supply the exact original source and revision. Review reports cached and original pixel sizes and whether the cache is reduced. Optional PNG proof shows the verified native viewport with transparent padding or a supported legacy clipping path. JPEG without a verified viewport uses centered cover. Apply repeats the source and uses the returned plan token as one Undo step. TIFF requires a verified crop and uses 8-bit gray/RGB with optional straight RGBA alpha, standard sample order, uncompressed or LZW strips and no custom color profile. It is placed as metadata-free PNG, with up to one row of verified proxy rounding. Linked files are never opened.",
        "maximum_source_bytes":liris::IDML_MAX_BYTES
    }))
}

pub(super) fn run_cached(
    project: &ProjectFile,
    verb: &str,
    args: &[String],
) -> Result<Option<Value>> {
    let [id, path, flags @ ..] = args else {
        return Err(
            "Supply the project, verified artwork slot, original native source and --if-revision"
                .into(),
        );
    };
    let applying = verb == CACHED_VERBS[1];
    let mut revision = None;
    let mut plan = None;
    let mut output = None;
    for pair in flags.chunks(2) {
        match pair {
            [flag, value] if flag == "--if-revision" && revision.is_none() => {
                revision = Some(value.parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            [flag, value] if flag == "--plan" && applying && plan.is_none() => {
                plan = Some(value.as_str())
            }
            [flag, value] if flag == "--proof-output" && !applying && output.is_none() => {
                output = Some(Path::new(value))
            }
            _ => return Err("Invalid or repeated native cached artwork option".into()),
        }
    }
    let revision = revision.ok_or("Native cache review and placement require --if-revision")?;
    if applying
        && plan
            .is_none_or(|token| token.len() != 64 || !token.bytes().all(|c| c.is_ascii_hexdigit()))
    {
        return Err("Supply the native cache plan returned by preview".into());
    }
    let before = project.read().map_err(|error| error.to_string())?;
    if revision != before.revision {
        return Err(ProjectError::Conflict {
            current_revision: before.revision,
        }
        .to_string());
    }
    let source = super::idml::read_source(path)?;
    let (mut report, png) = project
        .publication_cached_artwork(revision, id, &source, plan, output.is_some(), || false)
        .map_err(|error| error.to_string())?;
    if let Some((output, png)) = output.zip(png) {
        let bytes = before
            .write_publication_relink_preview(output, &png)
            .map_err(|error| error.to_string())?;
        report["proof"] = json!({"bytes":bytes,"output":output});
    }
    Ok(Some(report))
}

pub(super) const NATIVE_BATCH_VERBS: &[&str] =
    &["preview-native-cached-batch", "place-native-cached-batch"];

pub(super) fn describe_native_batch(verb: &str) -> Option<Value> {
    if !NATIVE_BATCH_VERBS.contains(&verb) {
        return None;
    }
    let applying = verb == NATIVE_BATCH_VERBS[1];
    let suffix = if applying {
        "--plan TOKEN"
    } else {
        "[--proof-page PAGE --proof-output NEW.png]"
    };
    let mut options = vec![
        crate::option("use", SLOT.1, true),
        crate::option("if-revision", "nonnegative-integer", true),
        crate::option("allow-partial-page", "boolean", false),
    ];
    if applying {
        options.push(crate::option("plan", "review-token", true));
    } else {
        options.extend([
            crate::option("proof-page", "page-id", false),
            crate::option("proof-output", "new-png-file", false),
        ]);
    }
    Some(json!({
        "verb":verb,
        "syntax":format!("liris canvas {verb} PROJECT ORIGINAL_INDD_OR_INDT --use SLOT [--use SLOT …] --if-revision N [--allow-partial-page true] {suffix}"),
        "arguments":[crate::argument("project","project-file",true),crate::argument("source","original-indd-or-indt-file-or-stdin",true)],
        "options":options, "requires_revision":true,
        "behavior":"Review 1–8 explicitly selected artwork slots against the exact original native source. Every selected slot must be ready before you can apply. Restore supported JPEG and TIFF caches together in one Undo step. Placements that cross the page edge require --allow-partial-page true in review and apply. The option crops a verified viewport at the original page edges. Combined proofs show all selected placements on the chosen page. Caches can be reduced. TIFF requires a verified crop and is placed as PNG. Verified viewports retain scale, offset, padding and supported clipping paths. JPEG without a verified viewport uses centered cover.",
        "examples":[format!("liris canvas {verb} book.json original.indt --use imported-graphic-1 --use imported-graphic-2 --if-revision 0 {}",if applying {r#"--plan "$plan""#} else {"--proof-page page-1 --proof-output review.png"})],
        "maximum_source_bytes":liris::IDML_MAX_BYTES,
    }))
}

pub(super) fn run_native_batch(
    project: &ProjectFile,
    verb: &str,
    args: &[String],
) -> Result<Option<Value>> {
    let [source, fields @ ..] = args else {
        return Err("Supply the exact original native source".into());
    };
    let applying = verb == NATIVE_BATCH_VERBS[1];
    let mut ids = Vec::new();
    let (mut revision, mut plan, mut page, mut output) = (None, None, None, None);
    let mut allow_partial_page = None;
    for pair in fields.chunks(2) {
        match pair {
            [flag, value] if flag == "--use" => ids.push(value.clone()),
            [flag, value] if flag == "--if-revision" && revision.is_none() => {
                revision = Some(value.parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            [flag, value] if flag == "--plan" && applying && plan.is_none() => {
                plan = Some(value.as_str())
            }
            [flag, value] if flag == "--proof-page" && !applying && page.is_none() => {
                page = Some(value.as_str())
            }
            [flag, value] if flag == "--proof-output" && !applying && output.is_none() => {
                output = Some(Path::new(value))
            }
            [flag, value] if flag == "--allow-partial-page" && allow_partial_page.is_none() => {
                allow_partial_page = Some(
                    value
                        .parse::<bool>()
                        .map_err(|_| "Use true or false with --allow-partial-page")?,
                )
            }
            _ => return Err("Unknown or repeated native cache batch option".into()),
        }
    }
    let revision = revision.ok_or("Native cache batch requires --if-revision")?;
    if page.is_some() != output.is_some() {
        return Err("Supply both --proof-page and --proof-output for a combined proof".into());
    }
    if applying
        && plan
            .is_none_or(|token| token.len() != 64 || !token.bytes().all(|c| c.is_ascii_hexdigit()))
    {
        return Err("Supply the reviewed native cache batch --plan".into());
    }
    let snapshot = project.read().map_err(|e| e.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let bytes = super::idml::read_source(source)?;
    let (mut report, proof) = project
        .publication_cached_artwork_batch_with_options(
            revision,
            &ids,
            &bytes,
            plan,
            NativeArtworkBatchOptions {
                proof_page: page,
                allow_partial_page: allow_partial_page.unwrap_or(false),
            },
            || false,
        )
        .map_err(|e| e.to_string())?;
    if let Some((path, png)) = output.zip(proof) {
        let bytes = snapshot
            .write_publication_relink_preview(path, &png)
            .map_err(|e| e.to_string())?;
        report["proof"] = json!({"page":page,"output":path,"bytes":bytes});
    }
    Ok(Some(report))
}
