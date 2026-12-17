use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read},
    path::Path,
};

use crate::{Result, argument, option};
use liris::{EXTENSION_MAX_BYTES, ExtensionManifest, ExtensionRegistry, ExtensionRun, ProjectFile};
use serde_json::{Value, json};

pub(crate) const VERBS: &[&str] = &[
    "inspect-extension",
    "list-extensions",
    "install-extension",
    "uninstall-extension",
    "clear-last-extension",
    "preview-extension",
    "run-extension",
    "preview-last-extension",
    "run-last-extension",
];

pub(crate) fn describe(workspace: &str, verb: &str) -> Option<Value> {
    let library = option("library", "local-library-directory", true);
    let guard = option("registry-revision", "nonnegative-integer", true);
    let digest = option("digest", "sha256", true);
    let manifest = argument("manifest", "manifest-file-or-stdin", true);
    let extension = argument("extension", "extension-id", true);
    let mut options = vec![library];
    let (position, flags, example, arguments, behavior) = match verb {
        "inspect-extension" => (
            "MANIFEST",
            "",
            "sample.json",
            vec![manifest],
            "Inspects a declarative manifest and its requested permission without registering or running it.",
        ),
        "list-extensions" => (
            "",
            " --library DIR",
            "--library projects",
            vec![],
            "Reads a local extension registry, its write revision, installed digests and last successful command.",
        ),
        "install-extension" => (
            "MANIFEST",
            " --library DIR --registry-revision N --digest HASH --allow-edit true [--replace true]",
            "sample.json --library projects --registry-revision 0 --digest HASH --allow-edit true",
            vec![manifest],
            "Registers an explicitly reviewed manifest. Replacement requires --replace true and a new reviewed digest.",
        ),
        "uninstall-extension" => (
            "EXTENSION",
            " --library DIR --registry-revision N --digest HASH",
            "coastal --library projects --registry-revision 1 --digest HASH",
            vec![extension],
            "Removes one reviewed installed extension and any last-run record for it.",
        ),
        "clear-last-extension" => (
            "",
            " --library DIR --registry-revision N",
            "--library projects --registry-revision 2",
            vec![],
            "Clears the remembered command and its non-text inputs.",
        ),
        "preview-extension" | "run-extension" | "preview-last-extension" | "run-last-extension" => {
            let last = verb.contains("-last-");
            let mut args = vec![argument("file", "project-file", true)];
            if !last {
                args.extend([extension, argument("command", "command-id", true)]);
            }
            (
                if last {
                    "FILE"
                } else {
                    "FILE EXTENSION COMMAND"
                },
                " --library DIR --registry-revision N --digest HASH --if-revision N [--params JSON|-] [--map JSON]",
                if last {
                    "fresh.json --library projects --registry-revision 2 --digest HASH --if-revision 1"
                } else {
                    "drawing.json coastal mark --library projects --registry-revision 1 --digest HASH --if-revision 2"
                },
                args,
                "Uses the installed safe recipe engine. Preview never writes. Run makes one undoable edit. Run Last asks again for earlier text overrides.",
            )
        }
        _ => return None,
    };
    if verb == "inspect-extension" {
        options.clear();
    }
    if !matches!(verb, "inspect-extension" | "list-extensions") {
        options.push(guard);
    }
    if !matches!(
        verb,
        "inspect-extension" | "list-extensions" | "clear-last-extension"
    ) {
        options.push(digest);
    }
    if verb == "install-extension" {
        options.extend([
            option("allow-edit", "true", true),
            option("replace", "true-or-false", false),
        ]);
    }
    if verb.starts_with("run-") || verb.starts_with("preview-") {
        options.extend([
            option("if-revision", "nonnegative-integer", true),
            option("params", "parameter-json-or-stdin", false),
            option("map", "target-map-json", false),
        ]);
    }
    let sep = if position.is_empty() { "" } else { " " };
    Some(
        json!({"verb":verb,"syntax":format!("liris {workspace} {verb}{sep}{position}{flags}"),
        "arguments":arguments,"options":options,"examples":[format!("liris {workspace} {verb} {example}")],"behavior":behavior}),
    )
}

fn parse_bytes(input: impl Read, max: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    input
        .take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > max {
        return Err(format!("extension input exceeds {max} bytes"));
    }
    Ok(bytes)
}

fn manifest(path: &str) -> Result<ExtensionManifest> {
    let bytes = if path == "-" {
        parse_bytes(io::stdin().lock(), EXTENSION_MAX_BYTES)?
    } else {
        if path.starts_with("//")
            || path.starts_with("\\\\")
            || path.contains("://")
            || !fs::metadata(path)
                .map_err(|error| error.to_string())?
                .is_file()
        {
            return Err("choose a regular local extension manifest".into());
        }
        parse_bytes(
            File::open(path).map_err(|error| error.to_string())?,
            EXTENSION_MAX_BYTES,
        )?
    };
    ExtensionManifest::read(&bytes).map_err(|error| error.to_string())
}

pub(crate) fn run(verb: &str, input: &[String]) -> Result<Option<Value>> {
    let start = input
        .iter()
        .position(|value| value.starts_with("--"))
        .unwrap_or(input.len());
    let (args, options) = input.split_at(start);
    if !options.len().is_multiple_of(2) {
        return Err("extension options require values".into());
    }
    let mut flags = BTreeMap::new();
    for pair in options.chunks_exact(2) {
        if flags.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("duplicate extension option {}", pair[0]));
        }
    }
    let no_flags = |flags: &BTreeMap<&str, &str>| {
        if flags.is_empty() {
            Ok(())
        } else {
            Err("unexpected extension option".to_owned())
        }
    };
    if verb == "inspect-extension" {
        let [source] = args else {
            return Err("expected one manifest source".into());
        };
        no_flags(&flags)?;
        return Ok(Some(json!(
            manifest(source)?
                .describe()
                .map_err(|error| error.to_string())?
        )));
    }
    let directory = flags
        .remove("--library")
        .ok_or("choose a local library with --library")?;
    let registry =
        ExtensionRegistry::open(Path::new(directory)).map_err(|error| error.to_string())?;
    if verb == "list-extensions" {
        if !args.is_empty() {
            return Err("list-extensions takes no positional arguments".into());
        }
        no_flags(&flags)?;
        return Ok(Some(json!(
            registry.list().map_err(|error| error.to_string())?
        )));
    }
    let number = |value: Option<&str>, flag: &str| {
        value
            .and_then(|value| value.parse::<u64>().ok())
            .ok_or_else(|| format!("expected a nonnegative {flag}"))
    };
    let registry_revision = number(flags.remove("--registry-revision"), "--registry-revision")?;
    if verb == "clear-last-extension" {
        if !args.is_empty() {
            return Err("clear-last-extension takes no positional arguments".into());
        }
        no_flags(&flags)?;
        return Ok(Some(json!(
            registry
                .clear_last(registry_revision)
                .map_err(|error| error.to_string())?
        )));
    }
    let digest = flags
        .remove("--digest")
        .ok_or("extensions require the reviewed --digest")?;
    let result = match (verb, args) {
        ("install-extension", [source]) => {
            let allow_edit = flags.remove("--allow-edit") == Some("true");
            let replace = match flags.remove("--replace") {
                None | Some("false") => false,
                Some("true") => true,
                _ => return Err("use --replace true or false".into()),
            };
            no_flags(&flags)?;
            json!(
                registry
                    .install(
                        manifest(source)?,
                        registry_revision,
                        digest,
                        allow_edit,
                        replace
                    )
                    .map_err(|error| error.to_string())?
            )
        }
        ("uninstall-extension", [id]) => {
            no_flags(&flags)?;
            json!(
                registry
                    .uninstall(id, registry_revision, digest)
                    .map_err(|error| error.to_string())?
            )
        }
        ("preview-extension" | "run-extension", [filename, _, _])
        | ("preview-last-extension" | "run-last-extension", [filename]) => {
            let (extension, command) = if let [_, extension, command] = args {
                (Some(extension.clone()), Some(command.clone()))
            } else {
                (None, None)
            };
            let revision = number(flags.remove("--if-revision"), "--if-revision")?;
            let parameters = match flags.remove("--params") {
                Some("-") => serde_json::from_slice(&parse_bytes(io::stdin().lock(), 32 * 1024)?)
                    .map_err(|error| error.to_string())?,
                Some(input) => serde_json::from_str(input).map_err(|error| error.to_string())?,
                None => BTreeMap::new(),
            };
            let targets = flags
                .remove("--map")
                .map(serde_json::from_str)
                .transpose()
                .map_err(|error| error.to_string())?
                .unwrap_or_default();
            no_flags(&flags)?;
            let request = ExtensionRun {
                registry_revision,
                digest: digest.to_owned(),
                revision,
                extension,
                command,
                parameters,
                targets,
            };
            json!(
                registry
                    .execute(
                        &ProjectFile::new(filename),
                        request,
                        verb.starts_with("preview-"),
                        verb.contains("-last-")
                    )
                    .map_err(|error| error.to_string())?
            )
        }
        _ => return Err(format!("invalid arguments for {verb}")),
    };
    Ok(Some(result))
}
