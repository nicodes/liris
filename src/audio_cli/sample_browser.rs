use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path},
};

use liris::{
    BeatSampleOptions, ProjectEdit, ProjectFile, SamplePlayback, WAV_IMPORT_MAX_BYTES,
    audition_sample,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "browse-samples",
    "favorite-sample",
    "inspect-sample",
    "preview-sample",
    "place-sample",
];

const MAX_VISITED: usize = 2048;
const MAX_RESULTS: usize = 512;
const MAX_DEPTH: usize = 8;
const MAX_FAVORITES_BYTES: usize = 128 * 1024;

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let file = || argument("sample", "local-wav-or-bwf", true);
    let folder = || argument("folder", "explicit-local-folder", true);
    let favorites = || option("favorites", "portable-sample-favorites-json", false);
    let (usage, arguments, options, example) = match verb {
        "browse-samples" => (
            "FOLDER [--query TEXT] [--favorites FILE.json] [--favorites-only BOOL]",
            vec![folder()],
            vec![
                option("query", "string", false),
                favorites(),
                option("favorites-only", "boolean", false),
            ],
            "./Kit --query kick",
        ),
        "favorite-sample" => (
            "FOLDER RELATIVE --on BOOL [--favorites FILE.json] [--output NEW.json]",
            vec![folder(), argument("relative", "relative-sample-name", true)],
            vec![
                option("on", "boolean", true),
                favorites(),
                option("output", "new-file-or-stdout", false),
            ],
            "./Kit drums/kick.wav --on true --output favorites.json",
        ),
        "inspect-sample" => ("SAMPLE.wav", vec![file()], vec![], "./Kit/kick.wav"),
        "preview-sample" => (
            "SAMPLE.wav OUTPUT.wav|-",
            vec![file(), argument("output", "new-wave-or-stdout", true)],
            vec![],
            "./Kit/kick.wav -",
        ),
        "place-sample" => (
            "PROJECT SAMPLE.wav (--id ID --start FRAME | --voice VOICE [--root-key NOTE] [--name NAME]) --if-revision N",
            vec![argument("project", "project-file", true), file()],
            vec![
                option("id", "clip-id", false),
                option("start", "sample-frame", false),
                option("voice", "beat-instrument-voice", false),
                option("root-key", "midi-note", false),
                option("name", "sampler-name", false),
                option("if-revision", "nonnegative-integer", true),
            ],
            "session.json ./Kit/kick.wav --id kick --start 0 --if-revision 2",
        ),
        _ => return None,
    };
    let mut description = json!({
        "verb":verb,"syntax":format!("liris audio {verb} {usage}"),
        "arguments":arguments,"options":options,"examples":[format!("liris audio {verb} {example}")],
        "formats":["wav","bwf"],"limits":{"visited":MAX_VISITED,"results":MAX_RESULTS,"depth":MAX_DEPTH},
        "favorites":"Portable JSON with a favorites array of forward-slash paths relative to the selected folder.",
    });
    if verb == "place-sample" {
        description["required_option_groups"] = json!([["--id", "--start"], ["--voice"]]);
        description["mutually_exclusive"] = json!(["--id", "--voice"]);
    }
    Some(description)
}

#[derive(Default, Serialize)]
struct Favorites {
    favorites: BTreeSet<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FavoriteInput {
    favorites: Vec<String>,
}

#[derive(Serialize)]
struct Entry {
    path: String,
    name: String,
    kind: &'static str,
    bytes: Option<u64>,
    favorite: bool,
}

fn audio(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("wav") || ext.eq_ignore_ascii_case("bwf"))
}

fn link(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    metadata.file_type().is_symlink()
}

fn relative(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 1024
        && name.split('/').all(|part| {
            !matches!(part, "" | "." | "..")
                && !part.contains(['\\', ':'])
                && !part.chars().any(char::is_control)
        })
        && Path::new(name)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

fn directory(path: &Path) -> Result<()> {
    let metadata = path.symlink_metadata().map_err(io_error)?;
    if metadata.is_dir() && !link(&metadata) {
        Ok(())
    } else {
        Err("Choose an ordinary local sample folder".into())
    }
}

fn selected_path(path: &Path) -> Result<std::path::PathBuf> {
    let absolute = std::path::absolute(path).map_err(io_error)?;
    #[cfg(target_os = "macos")]
    let absolute = macos_system_path(absolute);
    let ancestors: Vec<_> = absolute.ancestors().skip(1).collect();
    for ancestor in ancestors.into_iter().rev() {
        directory(ancestor)?;
    }
    Ok(absolute)
}

#[cfg(target_os = "macos")]
fn macos_system_path(absolute: std::path::PathBuf) -> std::path::PathBuf {
    for (alias, target) in [("/var", "/private/var"), ("/tmp", "/private/tmp")] {
        if let Ok(suffix) = absolute.strip_prefix(alias)
            && let Ok(link) = fs::read_link(alias)
            && (link == Path::new(target) || link == Path::new(&target[1..]))
        {
            return Path::new(target).join(suffix);
        }
    }
    absolute
}

fn regular(path: &Path) -> Result<File> {
    let metadata = path.symlink_metadata().map_err(io_error)?;
    if !metadata.is_file() || link(&metadata) {
        return Err("Choose an ordinary local file".into());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000);
    }
    let file = options.open(path).map_err(io_error)?;
    let metadata = file.metadata().map_err(io_error)?;
    if !metadata.is_file() || link(&metadata) {
        return Err("Choose an ordinary local file".into());
    }
    Ok(file)
}

fn read(file: File, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() > limit {
        return Err("The selected file exceeds its size limit".into());
    }
    Ok(bytes)
}

fn sample(path: &str) -> Result<Vec<u8>> {
    let path = Path::new(path);
    if !audio(path) {
        return Err("Choose a local WAV or BWF sample".into());
    }
    read(regular(&selected_path(path)?)?, WAV_IMPORT_MAX_BYTES)
}

fn load_favorites(path: Option<&str>) -> Result<Favorites> {
    let Some(path) = path else {
        return Ok(Favorites::default());
    };
    let bytes = read(
        regular(&selected_path(Path::new(path))?)?,
        MAX_FAVORITES_BYTES,
    )?;
    let document: FavoriteInput = serde_json::from_str(
        std::str::from_utf8(&bytes).map_err(|_| "Favorites must be valid UTF-8")?,
    )
    .map_err(|_| "Expected a portable sample favorites document")?;
    if document.favorites.len() > MAX_RESULTS
        || document
            .favorites
            .iter()
            .any(|name| !relative(name) || !audio(Path::new(name)))
    {
        return Err("Favorites must contain at most 512 relative WAV or BWF names".into());
    }
    Ok(Favorites {
        favorites: document.favorites.into_iter().collect(),
    })
}

fn browse(root: &Path, query: &str, favorites: Favorites, favorites_only: bool) -> Result<Value> {
    let root = selected_path(root)?;
    directory(&root)?;
    let mut todo = vec![(root, String::new(), 0)];
    let mut entries = Vec::new();
    let mut visited = 0;
    let mut truncated = false;
    'walk: while let Some((folder, prefix, depth)) = todo.pop() {
        directory(&folder)?;
        for item in fs::read_dir(folder).map_err(io_error)? {
            if visited == MAX_VISITED {
                truncated = true;
                break 'walk;
            }
            visited += 1;
            let item = item.map_err(io_error)?;
            let Ok(name) = item.file_name().into_string() else {
                continue;
            };
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if !relative(&path) {
                continue;
            }
            let metadata = item.path().symlink_metadata().map_err(io_error)?;
            if link(&metadata) {
                continue;
            }
            if metadata.is_dir() {
                if query.is_empty() && !favorites_only {
                    entries.push(Entry {
                        path: path.clone(),
                        name,
                        kind: "folder",
                        bytes: None,
                        favorite: false,
                    });
                }
                if depth < MAX_DEPTH {
                    todo.push((item.path(), path, depth + 1));
                } else {
                    truncated = true;
                }
            } else if metadata.is_file()
                && audio(&item.path())
                && path.to_lowercase().contains(query)
            {
                let favorite = favorites.favorites.contains(&path);
                if !favorites_only || favorite {
                    entries.push(Entry {
                        path,
                        name,
                        kind: "audio",
                        bytes: Some(metadata.len()),
                        favorite,
                    });
                }
            }
        }
    }
    entries.sort_by_cached_key(|entry| {
        (
            entry.kind != "folder",
            entry.path.to_lowercase(),
            entry.path.clone(),
        )
    });
    truncated |= entries.len() > MAX_RESULTS;
    entries.truncate(MAX_RESULTS);
    Ok(json!({"entries":entries,"truncated":truncated}))
}

fn favorite(root: &str, name: &str, mut flags: BTreeMap<&str, &str>) -> Result<Value> {
    let on = boolean(required(&mut flags, "--on")?)?;
    let mut document = load_favorites(flags.remove("--favorites"))?;
    let output = flags.remove("--output");
    no_leftover(flags)?;
    if !relative(name) || !audio(Path::new(name)) {
        return Err("Choose a relative WAV or BWF sample name".into());
    }
    if on {
        let mut path = selected_path(Path::new(root))?;
        directory(&path)?;
        let mut parts = name.split('/').peekable();
        while let Some(part) = parts.next() {
            path.push(part);
            if parts.peek().is_some() {
                directory(&path)?;
            }
        }
        regular(&path)?;
        document.favorites.insert(name.to_owned());
    } else {
        document.favorites.remove(name);
    }
    let bytes = serde_json::to_vec_pretty(&document).map_err(|error| error.to_string())?;
    if bytes.len() > MAX_FAVORITES_BYTES || document.favorites.len() > MAX_RESULTS {
        return Err("Sample favorites exceed their size limit".into());
    }
    if let Some(output) = output.filter(|output| *output != "-") {
        write_new(output, &bytes)?;
    }
    Ok(json!(document))
}

fn place(project: &str, source: &str, mut flags: BTreeMap<&str, &str>) -> Result<Value> {
    let revision: u64 = required(&mut flags, "--if-revision")?
        .parse()
        .map_err(|_| "Expected a project revision")?;
    let file = ProjectFile::new(project);
    let current = file.read().map_err(|error| error.to_string())?;
    if current.revision != revision {
        return Err(liris::ProjectError::Conflict {
            current_revision: current.revision,
        }
        .to_string());
    }
    let voice = flags.remove("--voice");
    let (edit, mut report) = if let Some(voice) = voice {
        let name = flags.remove("--name").unwrap_or(voice);
        let root_key = flags
            .remove("--root-key")
            .unwrap_or("60")
            .parse()
            .map_err(|_| "Expected a root MIDI note")?;
        no_leftover(flags)?;
        let options = BeatSampleOptions {
            name: name.into(),
            root_key,
            playback: SamplePlayback::Gate,
        };
        (
            ProjectEdit::set_beat_sample(&sample(source)?, voice, options),
            json!({"voice":voice}),
        )
    } else {
        let clip = required(&mut flags, "--id")?;
        let start = super::sample_frame(required(&mut flags, "--start")?)?;
        no_leftover(flags)?;
        (
            ProjectEdit::place_wav(&sample(source)?, clip, start),
            json!({"clip":clip,"start":start}),
        )
    };
    let saved = file
        .update(Some(revision), edit.map_err(|error| error.to_string())?)
        .map_err(|error| error.to_string())?;
    report["revision"] = json!(saved.revision);
    Ok(report)
}

fn write_new(path: &str, bytes: &[u8]) -> Result<()> {
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(io_error)?;
    if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(io_error(error));
    }
    Ok(())
}

fn io_error(error: io::Error) -> String {
    format!("Sample browser: {error}")
}

pub(crate) fn run(input: &[String]) -> Result<Option<Value>> {
    let verb = input[0].as_str();
    let count = if matches!(verb, "favorite-sample" | "preview-sample" | "place-sample") {
        2
    } else {
        1
    };
    let (paths, options) = input[1..]
        .split_at_checked(count)
        .ok_or("Required sample browser arguments are missing")?;
    let mut flags = BTreeMap::new();
    let mut pairs = options.chunks_exact(2);
    for pair in &mut pairs {
        if flags.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err("Duplicate sample browser option".into());
        }
    }
    if !pairs.remainder().is_empty() {
        return Err("Expected a value for each sample browser option".into());
    }
    let value = match verb {
        "browse-samples" => {
            let query = flags.remove("--query").unwrap_or_default().to_lowercase();
            let favorites = load_favorites(flags.remove("--favorites"))?;
            let only = boolean(flags.remove("--favorites-only").unwrap_or("false"))?;
            no_leftover(flags)?;
            browse(Path::new(&paths[0]), &query, favorites, only)?
        }
        "favorite-sample" => favorite(&paths[0], &paths[1], flags)?,
        "inspect-sample" | "preview-sample" => {
            no_leftover(flags)?;
            let (details, wave) = audition_sample(&sample(&paths[0])?)?;
            if verb == "preview-sample" {
                if paths[1] == "-" {
                    return crate::write_binary_stdout(&wave);
                }
                if !Path::new(&paths[1])
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
                {
                    return Err("Choose a new WAV output filename or -".into());
                }
                write_new(&paths[1], &wave)?;
            }
            details
        }
        "place-sample" => place(&paths[0], &paths[1], flags)?,
        _ => return Err("Unknown sample browser verb".into()),
    };
    Ok(Some(value))
}

fn boolean(value: &str) -> Result<bool> {
    value.parse().map_err(|_| "Expected true or false".into())
}

fn required<'a>(flags: &mut BTreeMap<&str, &'a str>, key: &str) -> Result<&'a str> {
    flags
        .remove(key)
        .ok_or_else(|| format!("Sample browser requires {key}"))
}

fn no_leftover(flags: BTreeMap<&str, &str>) -> Result<()> {
    match flags.keys().next() {
        Some(flag) => Err(format!("Unknown sample browser option {flag:?}")),
        None => Ok(()),
    }
}
