use std::{fs, io, path::Path};

use liris::{
    PHOTO_COLLECTION_MAX_BYTES, PHOTO_COLLECTION_MAX_EDGE, PHOTO_COLLECTION_MAX_OUTPUT_PIXELS,
    PHOTO_COLLECTION_MAX_PHOTOS, PHOTO_COLLECTION_MAX_SOURCE_PIXELS, PhotoCollectionSpec,
    ProjectError, ProjectFile,
};
use serde_json::{Value, json};

use super::export_presets::json_input;
use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-collection-export", "export-collection"];

pub(crate) fn describe(verb: &str) -> Value {
    let preview = verb == "preview-collection-export";
    let example = r#"{"ids":["ridge","harbor"],"prefix":"proof","start":7,"padding":2,"max_edge":1200,"format":"png"}"#;
    json!({
        "verb":verb,
        "syntax":format!("liris photo {verb} PROJECT (--spec JSON|- | --preset ID --ids JSON|-) --if-revision N {}",if preview {"[--directory DIRECTORY [--skip-existing] | --zip OUTPUT.zip|-]"} else {"(--directory DIRECTORY [--skip-existing] | --zip OUTPUT.zip|-)"}),
        "arguments":[argument("project","project-file",true)],
        "options":[option("spec","collection-export-json-or-stdin",false),option("preset","photo-export-preset-id",false),
            option("ids","ordered-photo-ids-json-or-stdin",false),option("if-revision","nonnegative-integer",true),
            option("directory","existing-direct-directory",false),option("zip","new-zip-path-or-stdout",false),
            option("skip-existing","switch",false)],
        "behavior":"Uses the selected IDs in the stated order. Output names use PREFIX-NUMBER and minimum zero padding. The saved developed orientation and aspect ratio carry through. Maximum side only reduces the size. PNG retains transparency; JPEG uses a white matte. Source files and project are untouched.",
        "collision":"Directory exports refuse existing names unless --skip-existing is present. Skipped files retain their allocated number. Files are installed exclusively; an I/O failure can leave earlier files, which the error names. ZIP destinations never replace existing files.",
        "limits":{"photos":PHOTO_COLLECTION_MAX_PHOTOS,"max_edge":PHOTO_COLLECTION_MAX_EDGE,
            "source_pixels":PHOTO_COLLECTION_MAX_SOURCE_PIXELS,"output_pixels":PHOTO_COLLECTION_MAX_OUTPUT_PIXELS,
            "bytes":PHOTO_COLLECTION_MAX_BYTES},
        "examples":[format!("liris photo {verb} library.json --spec '{example}' --if-revision 3 --directory deliveries"),
            format!("liris photo {verb} library.json --preset proof --ids '[\"ridge\",\"harbor\"]' --if-revision 3 --directory deliveries")],
    })
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, flags @ ..] = args else {
        return Err("Provide the catalog project".into());
    };
    let mut flags = flags.iter();
    let (mut preset, mut ids) = (None, None);
    let (mut spec, mut revision, mut directory, mut zip, mut skip) =
        (None, None, None, None, false);
    while let Some(flag) = flags.next() {
        if flag == "--skip-existing" && !skip {
            skip = true;
            continue;
        }
        let value = flags
            .next()
            .ok_or_else(|| format!("Missing value for {flag}"))?;
        match flag.as_str() {
            "--spec" if spec.is_none() => spec = Some(value.as_str()),
            "--preset" if preset.is_none() => preset = Some(value.as_str()),
            "--ids" if ids.is_none() => ids = Some(value.as_str()),
            "--if-revision" if revision.is_none() => {
                revision = Some(value.parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            "--directory" if directory.is_none() => directory = Some(Path::new(value)),
            "--zip" if zip.is_none() => zip = Some(value.as_str()),
            _ => return Err(format!("Unknown or repeated option {flag}")),
        }
    }
    let preview = verb == "preview-collection-export";
    let revision = revision.ok_or("Specify --if-revision N")?;
    if (directory.is_some() && zip.is_some())
        || (skip && directory.is_none())
        || (!preview && directory.is_none() && zip.is_none())
    {
        return Err("Choose an export directory or a ZIP destination. Skip existing applies only to a directory.".into());
    }
    let snapshot = ProjectFile::new(file)
        .read()
        .map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let spec: PhotoCollectionSpec = match (spec, preset, ids) {
        (Some(spec), None, None) => serde_json::from_slice(&json_input(spec)?)
            .map_err(|error| format!("Invalid collection specification: {error}"))?,
        (None, Some(preset), Some(ids)) => {
            let ids = serde_json::from_slice(&json_input(ids)?)
                .map_err(|error| format!("Invalid ordered photo IDs: {error}"))?;
            snapshot
                .document
                .photo_collection_from_preset(preset, ids)?
        }
        _ => return Err("Specify --spec JSON or --preset ID with --ids JSON".into()),
    };
    let as_value = |report| {
        let mut result = serde_json::to_value(report).map_err(|error| error.to_string())?;
        if let Some(preset) = preset {
            result["preset"] = json!(preset);
        }
        Ok::<Value, String>(result)
    };
    let map_error = |error: ProjectError| error.to_string();
    if !preview {
        if let Some(directory) = directory {
            let report = snapshot
                .write_photo_collection_directory(&spec, directory, skip)
                .map_err(map_error)?;
            return as_value(report).map(Some);
        }
        if zip == Some("-") {
            let bytes = snapshot
                .photo_collection_zip(&spec, || false)
                .map_err(map_error)?;
            return crate::write_binary_stdout(&bytes);
        }
    }
    let mut report = snapshot
        .review_photo_collection(&spec, directory, skip)
        .map_err(map_error)?;
    if let Some(zip) = zip.filter(|zip| *zip != "-") {
        let path = Path::new(zip);
        if !path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
        {
            return Err("Collection archive output requires a .zip filename or -".into());
        }
        if !preview {
            let bytes = snapshot
                .write_photo_collection_zip(path, &spec)
                .map_err(map_error)?;
            let mut result = as_value(report)?;
            result["bytes"] = json!(bytes);
            return Ok(Some(result));
        }
        let exists = match fs::symlink_metadata(path) {
            Ok(_) => true,
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => return Err(error.to_string()),
        };
        report.can_export &= !exists;
        let mut result = as_value(report)?;
        result["archive_exists"] = json!(exists);
        return Ok(Some(result));
    }
    as_value(report).map(Some)
}
