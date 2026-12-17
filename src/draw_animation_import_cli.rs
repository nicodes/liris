use std::{collections::BTreeMap, fs, path::Path};

use liris::{
    DRAW_ANIMATION_MAX_BYTES, DrawAnimationFormat, PreparedDrawAnimation, ProjectEdit, ProjectFile,
};
use serde_json::{Value, json};

use crate::{Result, argument, option, read_source};

pub(crate) const VERBS: &[&str] = &[
    "inspect-draw-animation",
    "import-draw-animation",
    "replace-draw-animation",
];

pub(crate) fn help() -> Value {
    json!({
        "commands":VERBS,
        "sources":["ZIP-based FLA","XFL folder or package","SVG"],
        "inspect":"Read input without saving. Reports source frames, layer names, symbol counts, editable channels and losses. Scene numbers start at one.",
        "apply":"Import creates a new project. Replace is an explicit revision-guarded replacement of a whole native project and supports Undo.",
        "svg":"SVG imports its editable drawing. Supported one-shot SMIL opacity, rectangle position and translation become timeline keys; other animation reports omissions.",
        "fla":"Legacy binary FLA requires conversion to XFL or ZIP-based FLA.",
        "source_limit":DRAW_ANIMATION_MAX_BYTES
    })
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let mut args = Vec::new();
    let mut options = vec![
        option("format", "fla|xfl|svg", false),
        option("scene", "one-based-scene", false),
        option("fps", "svg-frames-per-second", false),
    ];
    let (syntax, example) = match verb {
        "inspect-draw-animation" => (
            "SOURCE [--format FORMAT] [--scene N] [--fps N]",
            "Launch.fla --scene 1",
        ),
        "import-draw-animation" => {
            args.push(argument("project", "new-native-project", true));
            options.push(option("allow-loss", "boolean", false));
            (
                "NEW_PROJECT SOURCE [--format FORMAT] [--scene N] [--fps N] [--allow-loss BOOL]",
                "animation.json Launch.xfl",
            )
        }
        "replace-draw-animation" => {
            args.push(argument("project", "native-project", true));
            options.push(option("allow-loss", "boolean", false));
            options.push(option("if-revision", "nonnegative-integer", true));
            (
                "PROJECT SOURCE --if-revision N [--format FORMAT] [--scene N] [--fps N] [--allow-loss BOOL]",
                "animation.json stage.svg --if-revision 4 --fps 24",
            )
        }
        _ => return None,
    };
    args.push(argument("source", "animation-file-folder-or-stdin", true));
    Some(
        json!({"verb":verb,"syntax":syntax,"arguments":args,"options":options,
        "examples":[format!("liris draw {verb} {example}")],"animation_import":help()}),
    )
}

pub(crate) fn run(verb: &str, input: &[String]) -> Result<Option<Value>> {
    let first_option = input
        .iter()
        .position(|part| part.starts_with("--"))
        .unwrap_or(input.len());
    let (positional, options) = input.split_at(first_option);
    let mut flags = BTreeMap::new();
    if !options.len().is_multiple_of(2) {
        return Err("Draw animation options require flag and value pairs".into());
    }
    for option in options.chunks_exact(2) {
        if !option[0].starts_with("--")
            || flags
                .insert(option[0].as_str(), option[1].as_str())
                .is_some()
        {
            return Err("unknown or duplicate Draw animation option".into());
        }
    }
    let (source, project) = match (verb, positional) {
        ("inspect-draw-animation", [source]) => (source, None),
        ("import-draw-animation" | "replace-draw-animation", [project, source]) => {
            (source, Some(ProjectFile::new(project)))
        }
        _ => {
            return Err(format!(
                "Expected liris draw {verb} {}",
                describe(verb)
                    .and_then(|doc| doc["syntax"].as_str().map(str::to_owned))
                    .unwrap_or_default()
            ));
        }
    };
    let path = Path::new(source);
    let format = if let Some(raw) = flags.remove("--format") {
        DrawAnimationFormat::parse(raw).ok_or("expected fla, xfl or svg format")?
    } else if path.is_dir()
        || path
            .file_name()
            .is_some_and(|name| name == "DOMDocument.xml")
    {
        DrawAnimationFormat::Xfl
    } else {
        path.extension()
            .and_then(|ext| ext.to_str())
            .and_then(DrawAnimationFormat::parse)
            .ok_or("choose .fla, .xfl or .svg, or set --format for stdin")?
    };
    let scene = flags
        .remove("--scene")
        .map(str::parse::<usize>)
        .transpose()
        .map_err(|_| "--scene expects a one-based number")?
        .unwrap_or(1);
    let fps = flags
        .remove("--fps")
        .map(|raw| crate::finite_number(raw, "--fps"))
        .transpose()?;
    let allow_loss = if project.is_some() {
        flags
            .remove("--allow-loss")
            .map(str::parse)
            .transpose()
            .map_err(|_| "--allow-loss expects true or false")?
            .unwrap_or(false)
    } else {
        false
    };
    let revision = if verb == "replace-draw-animation" {
        Some(
            flags
                .remove("--if-revision")
                .ok_or("replacement requires --if-revision")?
                .parse::<u64>()
                .map_err(|_| "--if-revision expects a nonnegative integer")?,
        )
    } else {
        None
    };
    if let Some(option) = flags.keys().next() {
        return Err(format!("unknown Draw animation option {option:?}"));
    }
    if verb == "import-draw-animation"
        && let Some(project) = &project
    {
        project
            .check_new_destination()
            .map_err(|error| error.to_string())?;
    }
    let prepared = load(source, path, format, scene, fps)?;
    let info = prepared.report().clone();
    let Some(project) = project else {
        return Ok(Some(info));
    };
    let document = prepared.into_document(allow_loss)?;
    let result = if let Some(revision) = revision {
        project.update(
            Some(revision),
            ProjectEdit::ReplaceDrawAnimation(Box::new(document)),
        )
    } else {
        project.create(document)
    }
    .map_err(|error| error.to_string())?;
    Ok(Some(json!({"revision":result.revision,"import":info})))
}

fn load(
    source: &str,
    path: &Path,
    format: DrawAnimationFormat,
    scene: usize,
    fps: Option<f64>,
) -> Result<PreparedDrawAnimation> {
    if source != "-"
        && format == DrawAnimationFormat::Xfl
        && (path.is_dir()
            || path
                .file_name()
                .is_some_and(|name| name == "DOMDocument.xml"))
    {
        if fps.is_some() {
            return Err("XFL projects supply their own frame rate".into());
        }
        let directory = if path.is_dir() {
            path
        } else {
            path.parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
        };
        return directory_project(directory, scene);
    }
    let bytes = read_source(source, DRAW_ANIMATION_MAX_BYTES, "Draw animation")?;
    if source != "-" && format == DrawAnimationFormat::Xfl && bytes.starts_with(b"PROXY-") {
        if fps.is_some() {
            return Err("XFL projects supply their own frame rate".into());
        }
        return directory_project(
            path.parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
            scene,
        );
    }
    PreparedDrawAnimation::read(&bytes, format, scene, fps)
}

fn directory_project(path: &Path, scene: usize) -> Result<PreparedDrawAnimation> {
    let root = path
        .canonicalize()
        .map_err(|error| format!("open XFL folder: {error}"))?;
    let document = root.join("DOMDocument.xml");
    let bytes = bounded_file(&document)?;
    let mut files = vec![("DOMDocument.xml".into(), bytes)];
    let mut bytes = files[0].1.len();
    let library = root.join("LIBRARY");
    let mut entries = 0;
    if library.exists() {
        collect_xml(&root, &library, &mut files, &mut bytes, &mut entries, 0)?;
    }
    PreparedDrawAnimation::read_xfl_parts(files, scene)
}

fn collect_xml(
    root: &Path,
    folder: &Path,
    files: &mut Vec<(String, Vec<u8>)>,
    total: &mut usize,
    entries: &mut usize,
    depth: usize,
) -> Result<()> {
    let meta = fs::symlink_metadata(folder).map_err(|error| error.to_string())?;
    if !meta.is_dir() || meta.file_type().is_symlink() || depth >= 7 {
        return Err("XFL library folder is a symlink or too deeply nested".into());
    }
    for entry in fs::read_dir(folder).map_err(|error| error.to_string())? {
        *entries += 1;
        if *entries > 256 || files.len() >= 256 {
            return Err("XFL library exceeds its entry limit".into());
        }
        let entry = entry.map_err(|error| error.to_string())?;
        let kind = entry.file_type().map_err(|error| error.to_string())?;
        let path = entry.path();
        if kind.is_symlink() {
            return Err("XFL library symlinks are unsupported".into());
        }
        if kind.is_dir() {
            collect_xml(root, &path, files, total, entries, depth + 1)?;
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "xml") {
            let relative = path
                .strip_prefix(root)
                .ok()
                .and_then(Path::to_str)
                .ok_or("XFL XML path must be UTF-8")?;
            let data = bounded_file(&path)?;
            *total = total
                .checked_add(data.len())
                .ok_or("XFL library size overflow")?;
            if *total > DRAW_ANIMATION_MAX_BYTES {
                return Err("XFL project XML exceeds 16 MiB".into());
            }
            files.push((relative.replace(std::path::MAIN_SEPARATOR, "/"), data));
        }
    }
    Ok(())
}

fn bounded_file(path: &Path) -> Result<Vec<u8>> {
    use std::io::Read;
    let metadata = fs::symlink_metadata(path).map_err(|error| format!("read XFL XML: {error}"))?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > 4 * 1024 * 1024
    {
        return Err("XFL input requires ordinary XML files of at most 4 MiB".into());
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options
        .open(path)
        .map_err(|error| format!("open XFL XML: {error}"))?;
    if !file
        .metadata()
        .map_err(|error| error.to_string())?
        .is_file()
    {
        return Err("XFL XML part is no longer a regular file".into());
    }
    let mut data = Vec::new();
    file.take(4 * 1024 * 1024 + 1)
        .read_to_end(&mut data)
        .map_err(|error| format!("read XFL XML: {error}"))?;
    if data.len() > 4 * 1024 * 1024 {
        return Err("XFL XML exceeds 4 MiB".into());
    }
    Ok(data)
}
