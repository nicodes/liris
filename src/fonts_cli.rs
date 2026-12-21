pub(crate) mod activation;
pub(crate) mod labels;

use std::{
    collections::BTreeMap,
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read, Write as _},
    path::{Path, PathBuf},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{
    FONT_DEFAULT_SAMPLE, FONT_MAX_BYTES, FONT_SAMPLE_MAX_CHARS, inspect_font,
    preview_font_with_axes, validate_font_sample,
};
use serde_json::{Value, json};

use crate::Result;

pub(crate) const VERBS: &[&str] = &["scan-fonts", "inspect-font", "preview-font"];
const MAX_DEPTH: usize = 8;
const MAX_ENTRIES: usize = 4096;
const MAX_FILES: usize = 128;
const MAX_TOTAL_BYTES: usize = 64 * 1024 * 1024;

pub(crate) fn help() -> Value {
    json!({
        "scope":"Read-only standalone commands. Preview outlines eligible static and variable TrueType fonts. Inspect also describes valid unsupported faces and why they cannot be used. Use licensed fonts via Canvas add-text or set-text to embed the chosen face.",
        "sample":{"default":FONT_DEFAULT_SAMPLE,"minimum_scalars":1,"maximum_scalars":FONT_SAMPLE_MAX_CHARS,"controls_allowed":false},
        "preview_axes":crate::typography_cli::axes_help(),
        "limits":{"maximum_file_bytes":FONT_MAX_BYTES,"maximum_scan_bytes":MAX_TOTAL_BYTES,
            "maximum_files":MAX_FILES,"maximum_entries":MAX_ENTRIES,"maximum_subdirectory_depth":MAX_DEPTH},
        "scan":"Scans an explicit folder for .ttf and .otf, ignoring hidden entries, symbolic links and special files. Faces with identical bytes share one identity and list every matching path. Invalid candidates appear in errors; exceeding a scan limit stops the command.",
        "response":{"scan":{"families":[{"family":"name","faces":[{"id":"sha256","paths":["relative path"]}]}],
            "errors":[{"path":"relative path","error":"message"}]},"inspect":["id","family","style","postscript_name","weight","width","italic","glyph_count","units_per_em","axes","usable","reason","coverage"]}
    })
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let positional_count = if verb == "preview-font" { 2 } else { 1 };
    let (positionals, options) = args
        .split_at_checked(positional_count)
        .ok_or_else(|| format!("Run liris canvas {verb} --help for usage"))?;
    if !options.len().is_multiple_of(2) {
        return Err(format!("Expected a value for each {verb} option"));
    }
    let mut sample = None;
    let mut axes = None;
    for pair in options.chunks_exact(2) {
        match pair[0].as_str() {
            "--sample" if sample.is_none() => sample = Some(pair[1].as_str()),
            "--axes" if verb == "preview-font" && axes.is_none() => {
                axes = Some(crate::typography_cli::parse_axes(&pair[1])?);
            }
            flag => return Err(format!("Unexpected or repeated option {flag} for {verb}")),
        }
    }
    let sample = sample.unwrap_or(FONT_DEFAULT_SAMPLE);
    validate_font_sample(sample)?;
    let source = &positionals[0];
    if verb == "scan-fonts" {
        return scan(Path::new(source), sample).map(Some);
    }
    let font = if source == "-" {
        crate::read_source(source, FONT_MAX_BYTES, "Font")?
    } else {
        let path = Path::new(source);
        let before =
            fs::symlink_metadata(path).map_err(|error| format!("Cannot open {source}: {error}"))?;
        let file = checked_file(path, &before)
            .map_err(|error| format!("Cannot open {source}: {error}"))?;
        read_bounded(file, FONT_MAX_BYTES)
            .map_err(|error| format!("Cannot read {source}: {error}"))?
    };
    if verb == "inspect-font" {
        return inspect_font(&font, sample).map(Some);
    }
    let target = &positionals[1];
    if target != "-"
        && !Path::new(target)
            .extension()
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case("svg"))
    {
        return Err("Font preview output must be .svg or -".into());
    }
    let svg = preview_font_with_axes(&font, sample, &axes.unwrap_or_default())?;
    if target == "-" {
        return crate::write_binary_stdout(svg.as_bytes());
    }
    let mut file =
        File::create_new(target).map_err(|error| format!("Cannot create {target}: {error}"))?;
    file.write_all(svg.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|error| format!("Cannot write {target}: {error}"))?;
    Ok(Some(
        json!({"output":target,"bytes":svg.len(),"format":"svg"}),
    ))
}

fn scan(root: &Path, sample: &str) -> Result<Value> {
    let root: PathBuf = std::path::absolute(root)
        .map_err(|error| error.to_string())?
        .components()
        .collect();
    check_directories(&root)?;
    let mut visited = 0;
    let mut pending = vec![(root.clone(), 0)];
    let mut candidates = BTreeMap::new();
    while let Some((directory, depth)) = pending.pop() {
        check_directories(&directory)?;
        for entry in fs::read_dir(&directory)
            .map_err(|error| format!("Cannot scan {}: {error}", directory.display()))?
        {
            visited += 1;
            if visited > MAX_ENTRIES {
                return Err(format!("Font scan exceeds {MAX_ENTRIES} directory entries"));
            }
            let entry = entry.map_err(|error| error.to_string())?;
            if entry.file_name().as_encoded_bytes().starts_with(b".") {
                continue;
            }
            let path = entry.path();
            let metadata = fs::symlink_metadata(&path).map_err(|error| error.to_string())?;
            if link_or_reparse(&metadata) {
                continue;
            }
            if metadata.is_dir() {
                if depth == MAX_DEPTH {
                    return Err(format!("Font scan exceeds {MAX_DEPTH} subdirectory levels"));
                }
                pending.push((path, depth + 1));
            } else if metadata.is_file() && has_font_suffix(&path) {
                if candidates.len() == MAX_FILES {
                    return Err(format!("Font scan exceeds {MAX_FILES} files"));
                }
                let relative = relative_name(&root, &path)?;
                candidates.insert(relative, (path, metadata));
            }
        }
    }
    let mut faces: BTreeMap<String, (Value, Vec<String>)> = BTreeMap::new();
    let mut errors = Vec::new();
    let mut remaining = MAX_TOTAL_BYTES;
    for (relative, (path, metadata)) in candidates {
        if metadata.len() > FONT_MAX_BYTES as u64 {
            return Err(format!(
                "Font scan file {relative:?} exceeds the {FONT_MAX_BYTES} byte file limit"
            ));
        }
        if metadata.len() > remaining as u64 {
            return Err(format!("Font scan exceeds {MAX_TOTAL_BYTES} total bytes"));
        }
        let file = match check_directories(path.parent().expect("candidate has parent"))
            .and_then(|()| checked_file(&path, &metadata).map_err(|error| error.to_string()))
        {
            Ok(file) => file,
            Err(error) => {
                errors.push(json!({"path":relative,"error":error}));
                continue;
            }
        };
        // Always charge bytes read, including duplicates and malformed fonts.
        let limit = remaining.min(FONT_MAX_BYTES);
        let bytes = match read_bounded(file, limit) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::FileTooLarge => {
                return Err(format!(
                    "Font scan file {relative:?} exceeds the remaining {limit} byte limit"
                ));
            }
            Err(error) => return Err(format!("Cannot read font {relative:?}: {error}")),
        };
        remaining -= bytes.len();
        match inspect_font(&bytes, sample) {
            Ok(info) => {
                let id = info["id"]
                    .as_str()
                    .expect("font inspection includes identity")
                    .to_owned();
                faces
                    .entry(id)
                    .or_insert_with(|| (info, Vec::new()))
                    .1
                    .push(relative);
            }
            Err(error) => errors.push(json!({"path":relative,"error":error})),
        }
    }
    let mut families: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for (_, (mut face, paths)) in faces {
        let family = face["family"]
            .as_str()
            .expect("font inspection includes family")
            .to_owned();
        face["paths"] = json!(paths);
        families.entry(family).or_default().push(face);
    }
    let families: Vec<_> = families
        .into_iter()
        .map(|(family, mut faces)| {
            faces.sort_by(|a, b| {
                a["style"]
                    .as_str()
                    .cmp(&b["style"].as_str())
                    .then_with(|| a["weight"].as_u64().cmp(&b["weight"].as_u64()))
                    .then_with(|| a["width"].as_u64().cmp(&b["width"].as_u64()))
                    .then_with(|| a["id"].as_str().cmp(&b["id"].as_str()))
            });
            json!({"family":family,"faces":faces})
        })
        .collect();
    Ok(json!({"families":families,"errors":errors}))
}

fn has_font_suffix(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("ttf") || extension.eq_ignore_ascii_case("otf")
    })
}

fn relative_name(root: &Path, path: &Path) -> Result<String> {
    let relative = path
        .strip_prefix(root)
        .expect("scan entries are below root");
    relative
        .iter()
        .map(|component| {
            component
                .to_str()
                .ok_or_else(|| "Font scan paths must be UTF-8".to_owned())
        })
        .collect::<Result<Vec<_>>>()
        .map(|components| components.join("/"))
}

fn check_directories(path: &Path) -> Result<()> {
    let ancestors: Vec<_> = path
        .ancestors()
        .filter(|part| !part.as_os_str().is_empty())
        .collect();
    for part in ancestors.into_iter().rev() {
        let metadata = fs::symlink_metadata(part)
            .map_err(|error| format!("Cannot inspect directory {}: {error}", part.display()))?;
        if !metadata.is_dir() || link_or_reparse(&metadata) {
            return Err(format!(
                "Expected a directory without symbolic links: {}",
                part.display()
            ));
        }
    }
    Ok(())
}

fn link_or_reparse(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    metadata.file_type().is_symlink()
}

fn checked_file(path: &Path, before: &Metadata) -> io::Result<File> {
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected a regular font file without a symbolic link",
        )
    };
    if !before.is_file() || link_or_reparse(before) {
        return Err(invalid());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    let after = file.metadata()?;
    if !after.is_file() || link_or_reparse(&after) {
        return Err(invalid());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if (before.dev(), before.ino()) != (after.dev(), after.ino()) {
            return Err(invalid());
        }
    }
    Ok(file)
}

fn read_bounded(file: File, limit: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take((limit + 1) as u64).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            format!("Font exceeds the {limit} byte limit"),
        ));
    }
    Ok(bytes)
}

pub(crate) fn collection_help() -> Value {
    json!({
        "scope":"Collections share embedded project fonts across Draw and Canvas. They work before a project has text. Variable axes remain per layer. Choose fonts you have permission to embed.",
        "limits":{
            "maximum_collections":liris::FONT_MAX_COLLECTIONS,
            "maximum_name_characters":liris::FONT_COLLECTION_MAX_NAME_CHARS,
            "maximum_font_bytes":liris::FONT_IMPORT_MAX_BYTES,
            "maximum_project_faces":liris::FONT_MAX_PROJECT_FACES,
            "maximum_project_font_bytes":liris::FONT_MAX_PROJECT_BYTES
        },
        "default_color":liris::FONT_COLLECTION_DEFAULT_COLOR,
        "color":"Six-digit RGB hex",
        "font_sources":{
            "font_data":"standard padded base64 for a new font; CLI --font-file PATH|-",
            "font":"lowercase SHA-256 identity for an existing embedded font; CLI --font SHA256"
        },
        "family":"Add selected faces from one exact metadata family in a single revision-guarded edit. Identical input faces and existing memberships are skipped. Different bytes keep separate face IDs even when style names match. The flat list is retained and families groups it for display.",
        "removal":"Removing membership or a collection preserves fonts that remain in use by a layer or another collection.",
        "batch_examples":{
            "add-font-collection":{"op":"add_font_collection","id":"posters","name":"Posters","color":"#4776cf"},
            "set-font-collection":{"op":"set_font_collection","id":"posters","name":"Display type"},
            "remove-font-collection":{"op":"remove_font_collection","id":"posters"},
            "add-font":{"op":"add_font","collection":"posters","font":"EXISTING_FONT_SHA256"},
            "add-font-family":{"op":"add_font_family","collection":"posters","faces":[{"font_data":"REGULAR_BASE64"},{"font_data":"BOLD_BASE64"}]},
            "remove-font":{"op":"remove_font","collection":"posters","font":"EXISTING_FONT_SHA256"}
        },
        "listing":{"revision":"integer","font_collections":[
            {"id":"collection-id","name":"display name","color":"#rrggbb","fonts":[
                {"font":"sha256","family":"name","style":"name","available_axes":[{"tag":"axis","min":0,"default":0,"max":1}]}
            ],"families":[{"family":"name","identity":"","fonts":[{"font":"sha256","family":"name","style":"name","available_axes":[]}]}]}
        ]}
    })
}

pub(crate) fn collection_change(verb: &str, args: &[String]) -> Result<Value> {
    match (verb, args) {
        ("remove-font-collection", [id]) => Ok(json!({"id":id})),
        ("remove-font", [collection, font]) => Ok(json!({"collection":collection,"font":font})),
        ("add-font-family", [collection, flags @ ..])
            if !flags.is_empty() && flags.len().is_multiple_of(2) =>
        {
            if flags.len() / 2 > liris::FONT_MAX_PROJECT_FACES {
                return Err("Choose at most 32 family faces".into());
            }
            let mut remaining = liris::FONT_MAX_PROJECT_BYTES;
            let mut faces = Vec::new();
            for pair in flags.chunks_exact(2) {
                let source = match pair[0].as_str() {
                    "--font" => json!({"font":pair[1]}),
                    "--font-file" if pair[1] != "-" => {
                        let path = Path::new(&pair[1]);
                        let before = fs::symlink_metadata(path)
                            .map_err(|error| format!("Cannot open {}: {error}", path.display()))?;
                        let file = checked_file(path, &before)
                            .map_err(|error| format!("Cannot open {}: {error}", path.display()))?;
                        let bytes = read_bounded(file, remaining.min(liris::FONT_IMPORT_MAX_BYTES))
                            .map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
                        remaining -= bytes.len();
                        json!({"font_data":STANDARD.encode(bytes)})
                    }
                    _ => {
                        return Err(
                            "Choose explicit --font-file PATH or --font SHA256 options".into()
                        );
                    }
                };
                faces.push(source);
            }
            Ok(json!({"collection":collection,"faces":faces}))
        }
        ("add-font", [collection, flag, value]) => match flag.as_str() {
            "--font" => Ok(json!({"collection":collection,"font":value})),
            "--font-file" => Ok(json!({
                "collection":collection,
                "font_data":crate::typography_cli::embedded_font_data(value)?
            })),
            _ => Err("Choose exactly one of --font-file or --font".into()),
        },
        ("add-font-collection" | "set-font-collection", [id, flags @ ..])
            if !flags.is_empty() && flags.len().is_multiple_of(2) =>
        {
            let mut fields = json!({"id":id});
            for pair in flags.chunks_exact(2) {
                let field = match pair[0].as_str() {
                    "--name" => "name",
                    "--color" => "color",
                    flag => return Err(format!("Unknown font collection option {flag}")),
                };
                if fields.get(field).is_some() {
                    return Err(format!("Repeated option {}", pair[0]));
                }
                fields[field] = json!(pair[1]);
            }
            if verb == "add-font-collection" && fields.get("name").is_none() {
                return Err("add-font-collection requires --name".into());
            }
            Ok(fields)
        }
        _ => Err(format!("Invalid arguments. Run liris canvas {verb} --help")),
    }
}

pub(crate) fn collections(snapshot: &liris::Snapshot, args: &[String]) -> Result<Value> {
    if !args.is_empty() {
        return Err("Expected liris canvas font-collections PROJECT".into());
    }
    Ok(
        json!({"revision":snapshot.revision,"font_collections":snapshot.document.font_collections()}),
    )
}
