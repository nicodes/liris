use std::{collections::BTreeMap, path::PathBuf};

use serde::Serialize;
use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization;

use super::{ApiError, Library, NewProject, ProjectInfo, library_targets};
use crate::{Result, argument, option};

pub(super) const LIST: &str = "list-projects";
pub(super) const CREATE: &str = "create-project";

#[derive(Serialize)]
struct LocalProject {
    #[serde(flatten)]
    info: ProjectInfo,
    path: PathBuf,
    primary: bool,
}

pub(super) fn help() -> Value {
    json!({(LIST):describe(LIST),(CREATE):describe(CREATE),
        "scope":"Local CLI only. Run with the same primary project and library as Studio. The project paths are absent from picker HTTP responses."
    })
}

fn describe(verb: &str) -> Value {
    let mut options = vec![option("library", "existing-directory-or-new-child", false)];
    if verb == LIST {
        options.extend([
            option("filter", "project-name-substring", false),
            option("title", "primary-project-display-name", false),
        ]);
    } else {
        options.extend([
            option("name", "project-name", true),
            option("width", "canvas-width-in-pixels", false),
            option("height", "canvas-height-in-pixels", false),
            option("background", "photo-background", false),
        ]);
    }
    json!({
        "verb":verb,
        "syntax":if verb==LIST {"liris studio list-projects PRIMARY [--library DIR] [--filter TEXT] [--title NAME]"}
            else {"liris studio create-project PRIMARY --name NAME [--library DIR] [--width PX] [--height PX] [--background COLOR]"},
        "arguments":[argument("primary","primary-project-file",true)],
        "options":options,
        "examples":if verb==LIST {["liris studio list-projects primary.json --library ./projects --filter cue"]}
            else {["liris studio create-project primary.json --library ./projects --name 'Cue sheet' --width 960 --height 540"]},
        "behavior":if verb==LIST {"Returns the primary project and valid managed projects without creating a missing library."}
            else {"Creates a project in the picker library with a unique ID. Default size is 1080 × 1080 px. A background creates a Photo project."},
        "identity":"The primary ID is the empty string and its URL is /. Managed projects use stable IDs and root-relative URLs. Duplicate names are allowed; use the returned ID or path.",
    })
}

pub(super) fn dispatch(args: &[String]) -> Option<Result<Value>> {
    match args {
        [verb, command] if verb == "describe" && matches!(command.as_str(), LIST | CREATE) => {
            Some(Ok(describe(command)))
        }
        [verb, flag]
            if matches!(verb.as_str(), LIST | CREATE)
                && matches!(flag.as_str(), "-h" | "--help") =>
        {
            Some(Ok(describe(verb)))
        }
        [verb, rest @ ..] if matches!(verb.as_str(), LIST | CREATE) => Some(run(verb, rest)),
        _ => None,
    }
}

fn run(verb: &str, args: &[String]) -> Result<Value> {
    let [primary, flags @ ..] = args else {
        return Err("Specify the primary project used to launch Studio".into());
    };
    if primary.starts_with("--") || !flags.len().is_multiple_of(2) {
        return Err("Specify a primary project and options with values".into());
    }
    let mut options = BTreeMap::new();
    for pair in flags.chunks_exact(2) {
        if options.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("Repeated option {}", pair[0]));
        }
    }
    let root = options.remove("--library").map(std::path::Path::new);
    let filter = if verb == LIST {
        options.remove("--filter").map(fold)
    } else {
        None
    };
    let title = if verb == LIST {
        options.remove("--title")
    } else {
        None
    };
    let pending = if verb == CREATE {
        let name = options.remove("--name").ok_or("Specify --name")?;
        let mut dimension = |flag, default| {
            let Some(value) = options.remove(flag) else {
                return Ok(default);
            };
            value
                .parse::<f64>()
                .map_err(|_| format!("Invalid dimension for {flag}"))
        };
        let width = dimension("--width", 1080.0)?;
        let height = dimension("--height", 1080.0)?;
        let background = options.remove("--background").map(str::to_owned);
        Some(
            NewProject {
                name: name.to_owned(),
                width,
                height,
                background,
            }
            .prepare()
            .map_err(message)?,
        )
    } else {
        None
    };
    if let Some((name, _)) = options.first_key_value() {
        return Err(format!("Unexpected {verb} option {name}"));
    }
    let (primary_path, primary_info, root) =
        library_targets(std::path::Path::new(primary), root, title).map_err(message)?;
    if primary_path.to_str().is_none() || root.to_str().is_none() {
        return Err("Studio library commands require UTF-8 project and library paths".into());
    }
    if let Some((name, document)) = pending {
        let library = Library::open(root).map_err(message)?;
        let info = library.create(name, document).map_err(message)?;
        let path = library.path().join(&info.id).join("project.json");
        return serde_json::to_value(LocalProject {
            info,
            path,
            primary: false,
        })
        .map_err(|error| error.to_string());
    }
    let mut projects = vec![LocalProject {
        info: primary_info,
        path: primary_path,
        primary: true,
    }];
    if let Some(library) = Library::open_existing(root).map_err(message)? {
        projects.extend(
            library
                .entries()
                .map_err(message)?
                .into_iter()
                .map(|(info, path)| LocalProject {
                    info,
                    path,
                    primary: false,
                }),
        );
    }
    if let Some(filter) = filter {
        projects.retain(|project| fold(&project.info.name).contains(&filter));
    }
    Ok(json!({"projects":projects}))
}

fn fold(name: &str) -> String {
    name.nfc().collect::<String>().to_lowercase()
}

fn message(error: ApiError) -> String {
    error.message
}
