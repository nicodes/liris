use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read},
    path::Path,
};

use liris::{
    AAF_EXCHANGE_MAX_BYTES, AAF_MAX_BYTES, AAF_MAX_MEDIA_BYTES, AafDestination, AafOptions,
    ProjectEdit, ProjectFile, read_aaf_exchange, resolve_aaf_exchange,
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "read-aaf",
    "import-aaf",
    "place-aaf",
    "read-aaf-export",
    "export-aaf",
];

pub(crate) fn describe(workspace: &str, verb: &str) -> Option<Value> {
    if matches!(verb, "read-aaf-export" | "export-aaf") {
        let extension = if workspace == "audio" {
            ".aaf"
        } else {
            ".aaf.zip"
        };
        let writing = verb == "export-aaf";
        let syntax = if writing && workspace == "audio" {
            "PROJECT (OUT.aaf | OUT.aaf.zip --linked-audio) [--allow-loss] [--if-revision N]".into()
        } else if writing {
            format!("PROJECT OUT{extension} [--linked-audio] [--allow-loss] [--if-revision N]")
        } else {
            "PROJECT [--linked-audio] [--if-revision N]".into()
        };
        let mut arguments = vec![argument("project", "project-file", true)];
        let mut options = vec![
            option("if-revision", "nonnegative-integer", false),
            option("linked-audio", "switch", false),
        ];
        if writing {
            let output = if workspace == "audio" {
                ".aaf|.aaf.zip"
            } else {
                extension
            };
            arguments.push(argument("output", output, true));
            options.push(option("allow-loss", "switch", false));
        }
        let example = if writing {
            format!("scene.json exchange{extension}")
        } else {
            "scene.json".into()
        };
        let mut examples = vec![format!("liris {workspace} {verb} {example}")];
        if writing && workspace == "audio" {
            examples
                .push("liris audio export-aaf scene.json exchange.aaf.zip --linked-audio".into());
        }
        return Some(json!({
            "syntax":format!("liris {workspace} {verb} {syntax}"),"verb":verb,"arguments":arguments,"options":options,
            "examples":examples,
            "scope":"Exports standard AAF with editable straight cuts, track names and full source handles. Sound defaults to embedded integer PCM. With --linked-audio, use OUT.aaf.zip with portable WAV assets. Video ZIP contains timeline.aaf and MOV picture sources with relative locators. Unpack locally before opening elsewhere.",
            "losses":"Inspect before saving. Loss approval only permits listed omissions. Unsupported sound processing, overlapping cuts and non-source picture layers are rejected."
        }));
    }

    let scope = "Reads Compound File AAF with timeline cuts and bounded nested slot expansion. Accepts AAF ZIP with safe local media entries. Supports 16-bit and 24-bit PCM at 44.1 or 48 kHz, mono or stereo, through explicit local mappings, bounded embedded essence or portable ZIP entries. A compatible mapped Motion JPEG MOV may supply its declared PCM sound. Video can also map Motion JPEG MOV picture. Source locators are never opened. Unsupported editorial structures are listed per track during inspection.";
    let mut flags = vec![option("composition", "aaf-composition-id", false)];
    let mut args = vec![argument("source", "aaf-or-aaf-zip-or-stdin", true)];
    let (syntax, example) = match verb {
        "read-aaf" => (
            "SOURCE.aaf|SOURCE.aaf.zip|- [--composition ID]".into(),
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
                json!({"name":"--media","type":"source-id=local-file","required":false,"repeatable":true}),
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
                    "PROJECT SOURCE.aaf|SOURCE.aaf.zip|- --tracks IDS [--composition ID] [--media SOURCE-ID=FILE]... [--prefix ID] [--offset-{unit} N]{guard}"
                ),
                format!("edit.json editorial.aaf --tracks 4 --offset-{unit} 0"),
            )
        }
        _ => return None,
    };
    Some(json!({
        "verb":verb,"syntax":format!("liris {workspace} {verb} {syntax}"),"arguments":args,
        "options":flags, "examples":[format!("liris {workspace} {verb} {example}")],
        "scope":scope,"maximum_aaf_bytes":AAF_MAX_BYTES,"maximum_package_bytes":AAF_EXCHANGE_MAX_BYTES,"maximum_selected_media_bytes":AAF_MAX_MEDIA_BYTES,
        "media":"For raw AAF, use the exact source IDs from read-aaf for every selected external source. Embedded and unselected sources never take mappings. AAF ZIP resolves only its portable local entries.",
    }))
}

pub(crate) fn run(workspace: &str, verb: &str, args: &[String]) -> Result<Option<Value>> {
    if matches!(verb, "read-aaf-export" | "export-aaf") {
        return export(workspace, verb, args).map(Some);
    }

    if verb == "read-aaf" {
        let (source, rest) = args.split_first().ok_or("missing AAF source")?;
        let composition = match rest {
            [] => None,
            [flag, value] if flag == "--composition" => Some(value.as_str()),
            _ => return Err("read-aaf accepts only --composition ID".into()),
        };
        return Ok(Some(read_aaf_exchange(
            &read(source, AAF_EXCHANGE_MAX_BYTES)?,
            composition,
        )?));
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
    let bytes = read(input, AAF_EXCHANGE_MAX_BYTES)?;
    let supplied = media.keys().cloned().collect::<Vec<_>>();
    let import = resolve_aaf_exchange(&bytes, options, &supplied, |source| {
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

fn export(workspace: &str, verb: &str, args: &[String]) -> Result<Value> {
    let (target, rest) = args.split_first().ok_or("provide an AAF project")?;
    let (output, mut flags) = if verb == "export-aaf" {
        let (output, flags) = rest.split_first().ok_or("provide a new AAF output path")?;
        (Some(output), flags)
    } else {
        (None, rest)
    };
    let mut expected = None;
    let mut allow_loss = false;
    let mut linked_audio = false;
    while let Some((flag, tail)) = flags.split_first() {
        match (flag.as_str(), tail) {
            ("--linked-audio", tail) if !linked_audio => {
                linked_audio = true;
                flags = tail;
            }
            ("--allow-loss", tail) if output.is_some() && !allow_loss => {
                allow_loss = true;
                flags = tail;
            }
            ("--if-revision", [value, tail @ ..]) if expected.is_none() => {
                expected = Some(value.parse::<u64>().map_err(|_| "invalid AAF revision")?);
                flags = tail;
            }
            _ => {
                return Err(format!(
                    "unexpected, duplicate or incomplete AAF export option {flag}"
                ));
            }
        }
    }
    let snapshot = ProjectFile::new(target)
        .read()
        .map_err(|error| error.to_string())?;
    if let Some(expected) = expected
        && snapshot.revision != expected
    {
        return Err(format!(
            "project revision conflict: expected {expected}, current {}",
            snapshot.revision
        ));
    }
    let destination = if workspace == "audio" {
        AafDestination::Audio
    } else {
        AafDestination::Video
    };
    if let Some(output) = output {
        let extension = if destination == AafDestination::Audio && !linked_audio {
            ".aaf"
        } else {
            ".aaf.zip"
        };
        if !output.to_ascii_lowercase().ends_with(extension) {
            return Err(format!("AAF output must end in {extension}"));
        }
        return snapshot
            .write_aaf(Path::new(output), destination, allow_loss, linked_audio)
            .map_err(|error| error.to_string());
    }
    let mut report = snapshot
        .document
        .read_aaf_export(destination, linked_audio)?;
    report["revision"] = json!(snapshot.revision);
    Ok(report)
}
