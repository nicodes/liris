use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read},
};

use liris::{
    AAF_MAX_BYTES, AAF_MAX_MEDIA_BYTES, AafDestination, AafOptions, AafSelection, ProjectEdit,
    ProjectFile, read_aaf,
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["read-aaf", "import-aaf", "place-aaf"];

pub(crate) fn describe(workspace: &str, verb: &str) -> Option<Value> {
    let scope = "Reads Compound File AAF with flat timeline cuts. Supports 16-bit and 24-bit PCM at 44.1 or 48 kHz, mono or stereo, through explicit local mappings or bounded embedded essence. Video can also map Motion JPEG MOV picture. Source locators are never opened. Unsupported editorial structures are listed per track during inspection.";
    let mut flags = vec![option("composition", "aaf-composition-id", false)];
    let mut args = vec![argument("source", "aaf-file-or-stdin", true)];
    let (syntax, example) = match verb {
        "read-aaf" => (
            "SOURCE.aaf|- [--composition ID]".into(),
            "editorial.aaf".into(),
        ),
        "import-aaf" | "place-aaf" => {
            let unit = if workspace == "audio" {
                "samples"
            } else {
                "frames"
            };
            args.insert(0, argument("project", "project-file", true));
            flags.extend([
                option("tracks", "comma-separated-track-ids", true),
                option("media", "source-id=local-file (repeatable)", false),
                option("prefix", "project-id", false),
                option(&format!("offset-{unit}"), "signed-integer", false),
            ]);
            let guard = if verb == "place-aaf" {
                flags.push(option("if-revision", "nonnegative-integer", false));
                " [--if-revision N]"
            } else {
                ""
            };
            (
                format!(
                    "PROJECT SOURCE.aaf|- --tracks IDS [--composition ID] [--media SOURCE-ID=FILE]... [--prefix ID] [--offset-{unit} N]{guard}"
                ),
                format!("edit.json editorial.aaf --tracks 4 --offset-{unit} 0"),
            )
        }
        _ => return None,
    };
    Some(json!({
        "verb":verb,"syntax":format!("liris {workspace} {verb} {syntax}"),"arguments":args,
        "options":flags, "examples":[format!("liris {workspace} {verb} {example}")],
        "scope":scope,"maximum_aaf_bytes":AAF_MAX_BYTES,"maximum_selected_media_bytes":AAF_MAX_MEDIA_BYTES,
        "media":"Use the exact IDs listed under sources in read-aaf. A mapping is required for every selected external source. Embedded and unselected sources do not accept external mappings.",
    }))
}

pub(crate) fn run(workspace: &str, verb: &str, args: &[String]) -> Result<Option<Value>> {
    if verb == "read-aaf" {
        let (source, rest) = args.split_first().ok_or("missing AAF source")?;
        let composition = match rest {
            [] => None,
            [flag, value] if flag == "--composition" => Some(value.as_str()),
            _ => return Err("read-aaf accepts only --composition ID".into()),
        };
        return Ok(Some(read_aaf(&read(source, AAF_MAX_BYTES)?, composition)?));
    }
    let [target, input, flags @ ..] = args else {
        return Err("expected PROJECT SOURCE.aaf|- --tracks IDS".into());
    };
    let project = ProjectFile::new(target);
    if verb == "import-aaf" {
        project
            .check_new_destination()
            .map_err(|error| error.to_string())?;
    }
    let audio = workspace == "audio";
    let destination = if audio {
        AafDestination::Audio
    } else {
        AafDestination::Video
    };
    let offset_flag = if audio {
        "--offset-samples"
    } else {
        "--offset-frames"
    };
    if !flags.len().is_multiple_of(2) {
        return Err("provide a value for each AAF import option".into());
    }
    let mut values = BTreeMap::new();
    let mut media = BTreeMap::new();
    for pair in flags.chunks_exact(2) {
        let flag = pair[0].as_str();
        let value = pair[1].as_str();
        match flag {
            "--media" => {
                let (id, path) = value
                    .split_once('=')
                    .ok_or("--media requires SOURCE-ID=LOCAL-FILE")?;
                if id.is_empty() || path.is_empty() || media.insert(id.to_owned(), path).is_some() {
                    return Err("invalid or duplicate AAF media mapping".into());
                }
            }
            "--composition" | "--tracks" | "--prefix" | "--if-revision" => {
                if values.insert(flag, value).is_some() {
                    return Err(format!("duplicate AAF option {flag}"));
                }
            }
            flag if flag == offset_flag => {
                if values.insert(flag, value).is_some() {
                    return Err(format!("duplicate AAF option {flag}"));
                }
            }
            _ => return Err(format!("unknown AAF option {flag}")),
        }
    }
    let expected = values
        .remove("--if-revision")
        .map(str::parse::<u64>)
        .transpose()
        .map_err(|_| "invalid project revision")?;
    if expected.is_some() && verb == "import-aaf" {
        return Err("--if-revision applies to place-aaf".into());
    }
    let tracks = values
        .remove("--tracks")
        .ok_or("AAF import requires --tracks IDS")?
        .split(',')
        .map(str::parse::<u32>)
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|_| "--tracks requires comma-separated numeric track IDs")?;
    let options = AafOptions {
        destination,
        tracks,
        composition: values.remove("--composition").map(str::to_owned),
        prefix: values.remove("--prefix").unwrap_or("aaf").into(),
        offset: values
            .remove(offset_flag)
            .map(str::parse::<i64>)
            .transpose()
            .map_err(|_| "invalid AAF import offset")?
            .unwrap_or(0),
    };
    let bytes = read(input, AAF_MAX_BYTES)?;
    let selection = AafSelection::new(&bytes, options)?;
    let supplied = media.keys().cloned().collect::<Vec<_>>();
    let import = selection.resolve(&supplied, |source| {
        let path = media[source.id.as_str()];
        if path == "-" || path.contains("://") || path.starts_with("//") || path.starts_with("\\\\")
        {
            return Err("AAF media requires an explicit local regular file".into());
        }
        read(path, source.maximum_bytes)
    })?;
    let (saved, mut report) = if verb == "import-aaf" {
        let (document, report) = import.new_document()?;
        (
            project
                .create(document)
                .map_err(|error| error.to_string())?,
            report,
        )
    } else {
        let report = import.summary();
        let saved = project
            .update(expected, ProjectEdit::PlaceAaf(Box::new(import)))
            .map_err(|error| error.to_string())?;
        (saved, report)
    };
    report["revision"] = json!(saved.revision);
    report["action"] = json!(verb);
    Ok(Some(report))
}

fn read(path: &str, limit: usize) -> Result<Vec<u8>> {
    let source: Box<dyn Read> = if path == "-" {
        Box::new(io::stdin().lock())
    } else {
        let metadata =
            fs::symlink_metadata(path).map_err(|error| format!("Cannot read {path}: {error}"))?;
        if !metadata.is_file() {
            return Err("AAF input requires a regular local file without a symbolic link".into());
        }
        if metadata.len() > limit as u64 {
            return Err(format!("AAF input exceeds the {limit} byte limit"));
        }
        Box::new(File::open(path).map_err(|error| format!("Cannot read {path}: {error}"))?)
    };
    let mut bytes = Vec::new();
    source
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > limit {
        return Err(format!("AAF input exceeds the {limit} byte limit"));
    }
    Ok(bytes)
}
