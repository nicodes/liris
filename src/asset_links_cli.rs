use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read},
    path::Path,
};

use liris::{
    ASSET_VARIANT_MAX_BYTES, AssetLinkEdit, AssetVariant, PreparedLinkedAsset, ProjectEdit,
    ProjectFile, SMART_SOURCE_MAX_BYTES,
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "list-asset-links",
    "place-asset-link",
    "compare-asset-link",
    "relink-asset-link",
    "refresh-asset-link",
    "embed-asset-link",
    "preview-asset-variant",
    "apply-asset-variant",
];

pub(crate) fn describe(workspace: &str, verb: &str) -> Option<Value> {
    let file = argument("file", "project-file", true);
    let layer = |required| argument("layer", "layer-id", required);
    let source = |required| argument("source", "local-image-file", required);
    let variant = argument("variant", "json-file-or-stdin", true);
    let (positions, arguments, mut options, example, behavior) = match verb {
        "list-asset-links" => (
            "FILE",
            vec![file],
            vec![],
            "book.json",
            "Lists unchecked portable sources and the available embedded fallbacks.",
        ),
        "place-asset-link" => (
            "FILE LAYER SOURCE --source-id ID [--x X] [--y Y]",
            vec![file, layer(true), source(true)],
            vec![
                option("source-id", "source-id", true),
                option("x", "pixels", false),
                option("y", "pixels", false),
            ],
            "book.json cover cover.png --source-id cover-photo",
            "Places an explicitly chosen local PNG or JPEG with an embedded fallback and portable source identity.",
        ),
        "compare-asset-link" => (
            "FILE LAYER [SOURCE]",
            vec![file, layer(true), source(false)],
            vec![],
            "book.json cover moved.png",
            "Reports unchecked, missing, same or differing input and every layer copy that a relink or refresh would affect.",
        ),
        "relink-asset-link" => (
            "FILE LAYER SOURCE",
            vec![file, layer(true), source(true)],
            vec![],
            "book.json cover moved.png",
            "Updates the local source name across all linked copies when the explicitly selected file matches the saved fingerprint.",
        ),
        "refresh-asset-link" => (
            "FILE LAYER SOURCE --source-sha256 HASH",
            vec![file, layer(true), source(true)],
            vec![option("source-sha256", "sha256", true)],
            "book.json cover revised.png --source-sha256 HASH",
            "Updates the fallback for every linked copy using the candidate fingerprint from compare. Preserves layer placement.",
        ),
        "embed-asset-link" => (
            "FILE LAYER",
            vec![file, layer(true)],
            vec![],
            "book.json cover",
            "Retains the current embedded contents and removes portable link provenance across all linked copies.",
        ),
        "preview-asset-variant" | "apply-asset-variant" => (
            "FILE VARIANT",
            vec![file, variant],
            vec![],
            "book.json variant.json",
            "Applies source-ID visibility values to matching linked artwork. Preview validates without writing, and apply makes one undoable edit.",
        ),
        _ => return None,
    };
    let required = verb != "list-asset-links";
    options.push(option("if-revision", "nonnegative-integer", required));
    let guard = if required {
        " --if-revision N"
    } else {
        " [--if-revision N]"
    };
    let example_guard = if required { " --if-revision 2" } else { "" };
    Some(
        json!({"verb":verb,"syntax":format!("liris {workspace} {verb} {positions}{guard}"),"arguments":arguments,
        "options":options,"examples":[format!("liris {workspace} {verb} {example}{example_guard}")],"behavior":behavior}),
    )
}

fn bounded(mut input: impl Read, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    (&mut input)
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > limit {
        return Err(format!("asset input exceeds {limit} bytes"));
    }
    Ok(bytes)
}

fn local_file(source: &str) -> Result<Option<(File, &str)>> {
    if source.contains("://") || source.starts_with("//") || source.starts_with("\\\\") {
        return Err("choose a local file without a network URL or share".into());
    }
    let path = Path::new(source);
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("choose a local file with a valid name")?;
    match fs::metadata(path) {
        Ok(info) if info.is_file() => {}
        Ok(_) => return Err("asset inputs must be regular local files".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("cannot read the selected asset: {error}")),
    }
    let file =
        File::open(path).map_err(|error| format!("cannot open the selected asset: {error}"))?;
    if !file
        .metadata()
        .map_err(|error| error.to_string())?
        .is_file()
    {
        return Err("asset inputs must be regular local files".into());
    }
    Ok(Some((file, name)))
}

fn prepare(source: &str, id: &str) -> Result<Option<PreparedLinkedAsset>> {
    local_file(source)?
        .map(|(file, name)| {
            PreparedLinkedAsset::read(&bounded(file, SMART_SOURCE_MAX_BYTES)?, id, name)
        })
        .transpose()
}

pub(crate) fn run(verb: &str, input: &[String]) -> Result<Option<Value>> {
    let [path, tail @ ..] = input else {
        return Err("expected a project file".into());
    };
    let flag = tail
        .iter()
        .position(|value| value.starts_with("--"))
        .unwrap_or(tail.len());
    let (args, options) = tail.split_at(flag);
    if !options.len().is_multiple_of(2) {
        return Err("asset link options require values".into());
    }
    let mut flags = BTreeMap::new();
    for pair in options.chunks_exact(2) {
        if flags.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("duplicate option {}", pair[0]));
        }
    }
    let revision = flags
        .remove("--if-revision")
        .map(|value| value.parse::<u64>())
        .transpose()
        .map_err(|_| "invalid expected revision")?;
    let file = ProjectFile::new(path);
    if verb == "list-asset-links" {
        if !args.is_empty() || !flags.is_empty() {
            return Err("unexpected list-asset-links arguments".into());
        }
        let snapshot = if let Some(revision) = revision {
            file.linked_asset_snapshot(revision)
        } else {
            file.read()
        }
        .map_err(|error| error.to_string())?;
        return Ok(Some(
            json!({"revision":snapshot.revision,"links":snapshot.document.linked_assets()}),
        ));
    }
    let revision = revision.ok_or("asset link command requires --if-revision N")?;
    if matches!(verb, "preview-asset-variant" | "apply-asset-variant") {
        let [source] = args else {
            return Err("expected one variant file or stdin".into());
        };
        if !flags.is_empty() {
            return Err("unexpected asset variant options".into());
        }
        let bytes = if source == "-" {
            bounded(io::stdin().lock(), ASSET_VARIANT_MAX_BYTES)?
        } else {
            bounded(
                local_file(source)?.ok_or("variant file is missing")?.0,
                ASSET_VARIANT_MAX_BYTES,
            )?
        };
        let variant = AssetVariant::read(&bytes)?;
        let report = file
            .apply_asset_variant(revision, &variant, verb == "preview-asset-variant")
            .map_err(|error| error.to_string())?;
        return Ok(Some(json!(report)));
    }

    let snapshot = file
        .linked_asset_snapshot(revision)
        .map_err(|error| error.to_string())?;
    let (layer, edit) = match (verb, args) {
        ("place-asset-link", [layer, source]) => {
            let id = flags
                .remove("--source-id")
                .ok_or("place-asset-link requires --source-id")?;
            let mut position = |flag| {
                flags
                    .remove(flag)
                    .unwrap_or("0")
                    .parse::<f64>()
                    .map_err(|_| "invalid asset link position")
            };
            let x = position("--x")?;
            let y = position("--y")?;
            let source = prepare(source, id)?.ok_or("selected source file is missing")?;
            (
                layer,
                AssetLinkEdit::Place {
                    source,
                    layer: layer.clone(),
                    x,
                    y,
                },
            )
        }
        ("compare-asset-link", [layer] | [layer, _]) => {
            if !flags.is_empty() {
                return Err("unexpected compare options".into());
            }
            let id = snapshot.document.asset_source_id(layer)?;
            let candidate = args
                .get(1)
                .map(|input| prepare(input, id))
                .transpose()?
                .flatten();
            let report = snapshot.document.review_asset_link(
                revision,
                layer,
                candidate.as_ref(),
                args.len() == 2 && candidate.is_none(),
            )?;
            return Ok(Some(json!(report)));
        }
        ("relink-asset-link" | "refresh-asset-link", [layer, source]) => {
            let id = snapshot.document.asset_source_id(layer)?;
            let source = prepare(source, id)?.ok_or(
                "selected source file is missing; the embedded fallback is still available",
            )?;
            let edit = if verb == "relink-asset-link" {
                AssetLinkEdit::Relink {
                    source,
                    layer: layer.clone(),
                }
            } else {
                AssetLinkEdit::Refresh {
                    source,
                    layer: layer.clone(),
                    expected_source: flags
                        .remove("--source-sha256")
                        .ok_or("refresh requires the fingerprint from compare-asset-link")?
                        .to_owned(),
                }
            };
            (layer, edit)
        }
        ("embed-asset-link", [layer]) => (
            layer,
            AssetLinkEdit::Embed {
                layer: layer.clone(),
            },
        ),
        _ => return Err(format!("invalid arguments for {verb}")),
    };
    if !flags.is_empty() {
        return Err("unexpected asset link options".into());
    }
    let copies = snapshot
        .document
        .linked_assets()
        .into_iter()
        .find(|link| link.copies.contains(layer))
        .map(|link| link.copies);
    let saved = file
        .update(Some(revision), ProjectEdit::AssetLink(Box::new(edit)))
        .map_err(|error| error.to_string())?;
    let link = saved
        .document
        .linked_assets()
        .into_iter()
        .find(|link| link.copies.contains(layer));
    Ok(Some(
        json!({"revision":saved.revision,"action":verb,"link":link,"affected":copies.unwrap_or_else(||vec![layer.clone()])}),
    ))
}
