use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{
    ProjectEdit, ProjectError, ProjectFile, Snapshot,
    episode::brand::{
        BRAND_ASSET_MAX_BYTES, BRAND_KIT_MAX_BYTES, BrandEdit, BrandOverrides, BrandSpec,
        PreparedBrandKit,
    },
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option, write_binary_stdout};

pub(crate) const VERBS: &[&str] = &[
    "pack-brand-kit",
    "read-brand-kit",
    "preview-brand-kit",
    "apply-brand-kit",
    "set-brand-overrides",
    "clear-brand-kit",
    "export-brand-kit",
];
const MAX_SPEC_BYTES: usize = 64 * 1024;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Request {
    Read,
    Pack {
        spec: BrandSpec,
        font: Option<String>,
        logo: Option<String>,
    },
    Preview {
        kit: String,
        #[serde(default)]
        replace: bool,
    },
    Apply {
        kit: String,
        #[serde(default)]
        replace: bool,
    },
    Overrides {
        overrides: BrandOverrides,
    },
    Clear,
    Export,
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let (syntax, behavior, example) = match verb {
        "pack-brand-kit" => (
            "OUTPUT.json|- --input SPEC.json|- [--logo LOGO.png] [--font FONT.ttf]",
            "Package a channel palette and layout presets with optional explicitly supplied logo and editable font.",
            "channel-kit.json --input channel-style.json --logo logo.png",
        ),
        "read-brand-kit" => (
            "PROJECT [--if-revision N]",
            "Read the resolved channel style and project-local overrides.",
            "channel.json --if-revision 1",
        ),
        "preview-brand-kit" => (
            "PROJECT KIT.json|- [--if-revision N] [--replace]",
            "Compare a portable kit with the current style, retaining local overrides for a newer version of the same kit.",
            "channel.json channel-kit.json --if-revision 0",
        ),
        "apply-brand-kit" => (
            "PROJECT KIT.json|- --if-revision N [--replace]",
            "Install a kit or update a newer version of the same kit in one undoable edit.",
            "channel.json channel-kit.json --if-revision 0",
        ),
        "set-brand-overrides" => (
            "PROJECT --input OVERRIDES.json|- --if-revision N",
            "Replace project-local color and layout overrides. An embedded project font can also override the kit font.",
            "channel.json --input local-overrides.json --if-revision 1",
        ),
        "clear-brand-kit" => (
            "PROJECT --if-revision N",
            "Remove this project's installed channel kit.",
            "channel.json --if-revision 2",
        ),
        _ => (
            "PROJECT OUTPUT.json|- [--if-revision N]",
            "Export the original installed kit with its assets for another project.",
            "channel.json portable-kit.json --if-revision 2",
        ),
    };
    let mut options = Vec::new();
    let mut positions = if verb == "pack-brand-kit" {
        options.extend([
            option("input", "kit-spec-json-file-or-stdin", true),
            option("logo", "local-png", false),
            option("font", "local-ttf", false),
        ]);
        vec![argument("output", "brand-kit-json-file-or-stdout", true)]
    } else {
        options.push(option(
            "if-revision",
            "nonnegative-integer",
            matches!(
                verb,
                "apply-brand-kit" | "set-brand-overrides" | "clear-brand-kit"
            ),
        ));
        vec![argument("project", "project-file", true)]
    };
    if matches!(verb, "preview-brand-kit" | "apply-brand-kit") {
        positions.push(argument("kit", "brand-kit-json-file-or-stdin", true));
        options.push(json!({"name":"--replace","type":"switch","required":false}));
    } else if verb == "set-brand-overrides" {
        options.push(option("input", "overrides-json-file-or-stdin", true));
    } else if verb == "export-brand-kit" {
        positions.push(argument("output", "brand-kit-json-file-or-stdout", true));
    }
    Some(json!({
        "verb":verb,"syntax":format!("liris canvas {verb} {syntax}"),
        "arguments":positions,"options":options,"behavior":behavior,
        "examples":[format!("liris canvas {verb} {example}")],
        "spec_example":{"id":"channel","version":1,"palette":{"foreground":"#ffffff","background":"#171a24","accent":"#e79b43"}},
        "limits":{"kit_bytes":BRAND_KIT_MAX_BYTES,"asset_bytes":BRAND_ASSET_MAX_BYTES,"logo_side":1024},
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let invalid = || format!("Invalid arguments. Run liris canvas describe {verb}");
    let [first, rest @ ..] = args else {
        return Err(invalid());
    };
    if verb == "pack-brand-kit" {
        return pack(first, rest);
    }
    let needs_path = matches!(
        verb,
        "preview-brand-kit" | "apply-brand-kit" | "export-brand-kit"
    );
    if needs_path && rest.is_empty() {
        return Err(invalid());
    }
    let (other, flags) = if needs_path {
        (rest.first(), &rest[1..])
    } else {
        (None, rest)
    };
    let mut flags = flags.iter();
    let mut revision = None;
    let mut overrides = None;
    let mut replace = false;
    while let Some(flag) = flags.next() {
        match flag.as_str() {
            "--if-revision" if revision.is_none() => {
                revision = Some(
                    flags
                        .next()
                        .ok_or_else(invalid)?
                        .parse()
                        .map_err(|_| invalid())?,
                );
            }
            "--replace" if !replace && matches!(verb, "preview-brand-kit" | "apply-brand-kit") => {
                replace = true
            }
            "--input" if overrides.is_none() && verb == "set-brand-overrides" => {
                let bytes = input(flags.next().ok_or_else(invalid)?, MAX_SPEC_BYTES)?;
                overrides = Some(
                    serde_json::from_slice(&bytes)
                        .map_err(|error| format!("Invalid brand overrides ({error})"))?,
                );
            }
            _ => return Err(invalid()),
        }
    }
    let project = ProjectFile::new(first);
    if let ("export-brand-kit", Some(output)) = (verb, other) {
        let snapshot = guarded_snapshot(&project, revision).map_err(|error| error.to_string())?;
        if output == "-" {
            return write_binary_stdout(&snapshot.document.export_brand_kit()?);
        }
        snapshot
            .document
            .write_brand_kit(Path::new(output))
            .map_err(|error| error.to_string())?;
        return Ok(Some(json!({"revision":snapshot.revision,"output":output})));
    }
    let kit = |path: &str| {
        String::from_utf8(input(path, BRAND_KIT_MAX_BYTES)?)
            .map_err(|_| "Brand kit JSON must be UTF-8".to_owned())
    };
    let request = match (verb, other) {
        ("read-brand-kit", None) => Request::Read,
        ("preview-brand-kit", Some(path)) => Request::Preview {
            kit: kit(path)?,
            replace,
        },
        ("apply-brand-kit", Some(path)) => Request::Apply {
            kit: kit(path)?,
            replace,
        },
        ("set-brand-overrides", None) => Request::Overrides {
            overrides: overrides.ok_or_else(invalid)?,
        },
        ("clear-brand-kit", None) => Request::Clear,
        _ => return Err(invalid()),
    };
    execute(&project, revision, request)
        .map(Some)
        .map_err(|error| error.to_string())
}

fn pack(output: &str, flags: &[String]) -> Result<Option<Value>> {
    if !flags.len().is_multiple_of(2) {
        return Err("Provide --input, optional --logo and optional --font".into());
    }
    let mut spec = None;
    let mut logo = None;
    let mut font = None;
    for pair in flags.chunks_exact(2) {
        match pair[0].as_str() {
            "--input" if spec.is_none() => {
                spec = Some(
                    serde_json::from_slice(&input(&pair[1], MAX_SPEC_BYTES)?)
                        .map_err(|error| format!("Invalid brand specification ({error})"))?,
                );
            }
            "--logo" if logo.is_none() && pair[1] != "-" => {
                logo = Some(input(&pair[1], BRAND_ASSET_MAX_BYTES)?)
            }
            "--font" if font.is_none() && pair[1] != "-" => {
                font = Some(input(&pair[1], BRAND_ASSET_MAX_BYTES)?)
            }
            _ => return Err("Provide --input, optional --logo and optional --font".into()),
        }
    }
    let kit = PreparedBrandKit::create(
        spec.ok_or("Choose a brand specification with --input")?,
        font,
        logo,
    )?;
    if output == "-" {
        return write_binary_stdout(&kit.encode()?);
    }
    kit.write(Path::new(output))
        .map_err(|error| error.to_string())?;
    Ok(Some(json!({"output":output})))
}

fn input(path: &str, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    if path == "-" {
        io::stdin()
            .lock()
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)
    } else {
        File::open(path).and_then(|file| file.take(limit as u64 + 1).read_to_end(&mut bytes))
    }
    .map_err(|error| format!("Cannot read brand input ({error})"))?;
    if bytes.len() > limit {
        return Err("Brand input exceeds its byte limit".into());
    }
    Ok(bytes)
}

fn decode(asset: Option<String>) -> Result<Option<Vec<u8>>> {
    asset
        .map(|encoded| {
            if encoded.len()
                > base64::encoded_len(BRAND_ASSET_MAX_BYTES, true).expect("bounded asset")
            {
                return Err("Brand assets can use up to 1 MiB".into());
            }
            STANDARD
                .decode(encoded)
                .map_err(|_| "Invalid base64 brand asset".into())
        })
        .transpose()
}

fn guarded_snapshot(
    project: &ProjectFile,
    revision: Option<u64>,
) -> std::result::Result<Snapshot, ProjectError> {
    let snapshot = project.read()?;
    if revision.is_some_and(|revision| revision != snapshot.revision) {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        });
    }
    Ok(snapshot)
}

fn state(snapshot: Snapshot) -> Value {
    json!({
        "revision":snapshot.revision,
        "style":snapshot.document.resolved_brand_style(),
        "overrides":snapshot.document.brand_overrides(),
    })
}

pub(crate) fn execute(
    project: &ProjectFile,
    revision: Option<u64>,
    request: Request,
) -> std::result::Result<Value, ProjectError> {
    let invalid = ProjectError::InvalidEdit;
    let snapshot = guarded_snapshot(project, revision)?;
    let mutation = match request {
        Request::Read => return Ok(state(snapshot)),
        Request::Pack { spec, font, logo } => {
            let kit = PreparedBrandKit::create(
                spec,
                decode(font).map_err(invalid)?,
                decode(logo).map_err(invalid)?,
            )
            .map_err(invalid)?;
            let kit = String::from_utf8(kit.encode().map_err(invalid)?).expect("JSON is UTF-8");
            return Ok(json!({"revision":snapshot.revision,"kit":kit}));
        }
        Request::Preview { kit, replace } => {
            let prepared = PreparedBrandKit::read(kit.as_bytes()).map_err(invalid)?;
            let review = snapshot.document.preview_brand_kit(&prepared, replace);
            return Ok(json!({"revision":snapshot.revision,"preview":review}));
        }
        Request::Export => {
            let kit = snapshot.document.export_brand_kit().map_err(invalid)?;
            return Ok(
                json!({"revision":snapshot.revision,"kit":String::from_utf8(kit).expect("JSON is UTF-8")}),
            );
        }
        Request::Apply { kit, replace } => BrandEdit::Apply {
            kit: Box::new(PreparedBrandKit::read(kit.as_bytes()).map_err(invalid)?),
            replace,
        },
        Request::Overrides { overrides } => BrandEdit::Overrides(overrides),
        Request::Clear => BrandEdit::Clear,
    };
    let revision =
        revision.ok_or_else(|| invalid("Brand edits require an expected revision".into()))?;
    project
        .update(Some(revision), ProjectEdit::EpisodeBrand(mutation))
        .map(state)
}
