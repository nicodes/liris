//! One rule for each file that Liris exports: an existing file stays as it is,
//! unless the caller of the program allowed its replacement.
//!
//! Some files are never replaced, because nobody can make them again: a project, a file that the
//! same command reads, and a recording or a picture that a project of the command links to.

use std::{
    fs::{self, File},
    io::{self, BufReader},
    path::{Path, PathBuf},
    sync::OnceLock,
};

use serde::{Deserialize, de::IgnoredAny};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::episode::graphics::unpack_scene;

/// Linked pictures are smaller than this.
const MAX_PICTURE_BYTES: u64 = 64 * 1024 * 1024;

static COMMAND: OnceLock<Command> = OnceLock::new();

struct Command {
    /// The existing files and folders that the command names, one entry for each mention.
    named: Vec<PathBuf>,
    replaces_exports: bool,
    links: OnceLock<Vec<ProjectLinks>>,
}

/// The files outside a project that it needs.
struct ProjectLinks {
    project: PathBuf,
    links: Vec<Link>,
    /// The media folders that the project keeps.
    folders: Vec<PathBuf>,
}

#[derive(Debug, PartialEq)]
enum Link {
    /// The path starts at a media folder.
    Recording {
        path: String,
        sha256: String,
        bytes: u64,
    },
    /// The project does not know the folder of the picture.
    Picture { name: String, sha256: String },
}

/// Writes a file that another program made to the disk.
///
/// Windows does this only for a file that is open for writing.
pub(crate) fn sync(path: &Path) -> io::Result<()> {
    File::options().write(true).open(path)?.sync_all()
}

/// Tells the exports of this process the words of its command, and if they can replace files.
pub fn set_export_command(words: &[String], replaces_exports: bool) {
    let _ = COMMAND.set(Command::new(named_files(words), replaces_exports));
}

impl Command {
    fn new(named: Vec<PathBuf>, replaces_exports: bool) -> Self {
        Self {
            named,
            replaces_exports,
            links: OnceLock::new(),
        }
    }

    /// Whether the command names this file as its output and also as something to read.
    fn reads(&self, path: &Path) -> bool {
        fs::canonicalize(path)
            .is_ok_and(|path| self.named.iter().filter(|named| **named == path).count() > 1)
    }

    /// The project of this command that links to the file.
    fn linked_by(&self, path: &Path) -> io::Result<Option<&Path>> {
        let path = fs::canonicalize(path)?;
        let projects = self.links.get_or_init(|| {
            let projects = self.named.iter().filter_map(|project| {
                let project = project.clone();
                project_links(&project)
            });
            projects.collect()
        });
        let mut digest = None;
        for ProjectLinks {
            project,
            links,
            folders,
        } in projects
        {
            let media_root = std::env::var_os("LIRIS_MEDIA_ROOT").map(PathBuf::from);
            let folders: Vec<_> = self
                .named
                .iter()
                .map(PathBuf::as_path)
                .chain(media_root.as_deref())
                .chain(project.parent())
                .chain(folders.iter().map(PathBuf::as_path))
                .collect();
            for link in links {
                if link.names(&path, &folders)
                    || link.can_equal(fs::metadata(&path)?.len())
                        && link.sha256() == file_digest(&path, &mut digest)?
                {
                    return Ok(Some(project));
                }
            }
        }
        Ok(None)
    }

    fn protects(&self, path: &Path) -> io::Result<bool> {
        Ok(self.reads(path) || self.linked_by(path)?.is_some())
    }
}

impl Link {
    fn names(&self, file: &Path, folders: &[&Path]) -> bool {
        match self {
            Self::Recording { path, .. } => folders
                .iter()
                .any(|folder| fs::canonicalize(folder.join(path)).is_ok_and(|path| path == file)),
            Self::Picture { name, .. } => {
                file.file_name().is_some_and(|file| file == name.as_str())
            }
        }
    }

    fn can_equal(&self, length: u64) -> bool {
        match self {
            Self::Recording { bytes, .. } => *bytes == length,
            Self::Picture { .. } => length <= MAX_PICTURE_BYTES,
        }
    }

    fn sha256(&self) -> &str {
        match self {
            Self::Recording { sha256, .. } | Self::Picture { sha256, .. } => sha256,
        }
    }
}

fn file_digest<'a>(path: &Path, digest: &'a mut Option<String>) -> io::Result<&'a str> {
    if digest.is_none() {
        let mut hash = Sha256::new();
        io::copy(&mut File::open(path)?, &mut hash)?;
        *digest = Some(format!("{:x}", hash.finalize()));
    }
    Ok(digest.as_deref().expect("the digest is ready"))
}

/// Everything that a project, its saved versions and its Undo steps link to.
fn project_links(path: &Path) -> Option<ProjectLinks> {
    if !path.is_file() || !is_project(path).ok()? {
        return None;
    }
    let project: Value = serde_json::from_reader(BufReader::new(File::open(path).ok()?)).ok()?;
    let mut found = ProjectLinks {
        project: path.to_owned(),
        links: Vec::new(),
        folders: Vec::new(),
    };
    collect_links(&project, &mut found);
    Some(found)
}

fn collect_links(value: &Value, found: &mut ProjectLinks) {
    match value {
        Value::Array(values) => values.iter().for_each(|value| collect_links(value, found)),
        Value::Object(fields) => {
            let text = |name: &str| fields.get(name)?.as_str().map(str::to_owned);
            let link = text("sha256").and_then(|sha256| {
                if let (Some(path), Some(bytes)) = (
                    text("path"),
                    fields.get("byte_length").and_then(Value::as_u64),
                ) {
                    return Some(Link::Recording {
                        path,
                        sha256,
                        bytes,
                    });
                }
                text("source_id")?;
                Some(Link::Picture {
                    name: text("name")?,
                    sha256,
                })
            });
            if let Some(link) = link
                && !found.links.contains(&link)
            {
                found.links.push(link);
            }
            if let Some(folder) = text("media_root")
                && let Some(project) = found.project.parent()
            {
                let folder = project.join(folder);
                if !found.folders.contains(&folder) {
                    found.folders.push(folder);
                }
            }
            // The project keeps its scenes packed. Their media folders are relative to it too.
            if let Some(scenes) = fields.get("scenes").and_then(Value::as_object) {
                for (id, packed) in scenes {
                    let packed = packed.as_str().unwrap_or_default();
                    // A scene that cannot be read must not hide the other links.
                    if let Ok(bytes) = unpack_scene(id, packed)
                        && let Ok(scene) = serde_json::from_slice(&bytes)
                    {
                        collect_links(&scene, found);
                    }
                }
            }
            fields
                .values()
                .for_each(|value| collect_links(value, found));
        }
        _ => {}
    }
}

/// Whether the file is in a folder where Liris keeps the sounds or the renders of a project.
fn in_project_folder(path: &Path) -> bool {
    fs::canonicalize(path).is_ok_and(|path| {
        path.ancestors()
            .skip(1)
            .filter_map(Path::extension)
            .any(|extension| extension == "liris-media" || extension == "liris-episodes")
    })
}

fn named_files(words: &[String]) -> Vec<PathBuf> {
    words
        .iter()
        .filter_map(|word| fs::canonicalize(word).ok())
        .collect()
}

pub(crate) fn is_allowed() -> bool {
    COMMAND
        .get()
        .is_some_and(|command| command.replaces_exports)
}

pub(crate) fn exists_message(path: &Path) -> String {
    let name = path.display();
    if is_project(path).unwrap_or(false) {
        format!("{name} is a Liris project, and an export cannot replace it. Choose another name")
    } else if COMMAND.get().is_some_and(|command| command.reads(path)) {
        format!(
            "{name} is a source of this command, and its export cannot replace it. Choose another name"
        )
    } else if let Some(project) = COMMAND
        .get()
        .and_then(|command| command.linked_by(path).ok()?)
    {
        format!(
            "The project {} links to the file {name}, and an export cannot replace it. Choose another name",
            project.display()
        )
    } else if in_project_folder(path) {
        format!(
            "{name} belongs to a Liris project, and an export cannot replace it. Choose another name"
        )
    } else if !is_allowed() && path.is_file() {
        format!("{name} already exists. Add --overwrite true to replace it")
    } else {
        format!("{name} already exists. Choose another name")
    }
}

fn may_replace(path: &Path, allowed: bool) -> io::Result<bool> {
    Ok(allowed
        && fs::symlink_metadata(path)?.is_file()
        && !in_project_folder(path)
        && !is_project(path)?
        && !COMMAND
            .get()
            .map_or(Ok(false), |command| command.protects(path))?)
}

fn is_project(path: &Path) -> io::Result<bool> {
    #[derive(Deserialize)]
    struct Project {
        #[serde(rename = "format")]
        _format: IgnoredAny,
        #[serde(rename = "revision")]
        _revision: IgnoredAny,
        #[serde(rename = "document")]
        _document: IgnoredAny,
    }
    let mut input = BufReader::new(File::open(path)?);
    if !io::BufRead::fill_buf(&mut input)?.starts_with(b"{") {
        return Ok(false);
    }
    Ok(serde_json::from_reader::<_, Project>(input).is_ok())
}

/// Whether something at `path` stops an export.
pub(crate) fn is_taken(path: &Path) -> io::Result<bool> {
    is_taken_unless(path, is_allowed())
}

fn is_taken_unless(path: &Path, allowed: bool) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => may_replace(path, allowed).map(|may| !may),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Gives a complete file its final name. The file can keep its first name too.
pub(crate) fn publish(complete: &Path, path: &Path) -> io::Result<()> {
    publish_unless(complete, path, is_allowed())
}

pub(crate) fn publish_unless(complete: &Path, path: &Path, allowed: bool) -> io::Result<()> {
    match fs::hard_link(complete, path) {
        Err(error)
            if error.kind() == io::ErrorKind::AlreadyExists && may_replace(path, allowed)? =>
        {
            fs::rename(complete, path)
        }
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_export_replaces_a_file_only_with_permission_and_never_a_project() {
        let folder = crate::project::tests::TestDirectory::new();
        let at = |name: &str| folder.0.join(name);
        fs::write(at("new"), "second").unwrap();
        fs::write(at("mix.wav"), "first").unwrap();
        assert!(is_taken_unless(&at("mix.wav"), false).unwrap());
        assert!(!is_taken_unless(&at("absent.wav"), false).unwrap());
        let refused = publish_unless(&at("new"), &at("mix.wav"), false).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(at("mix.wav")).unwrap(), b"first");

        assert!(!is_taken_unless(&at("mix.wav"), true).unwrap());
        publish_unless(&at("new"), &at("mix.wav"), true).unwrap();
        assert_eq!(fs::read(at("mix.wav")).unwrap(), b"second");

        let words = |names: &[&str]| -> Vec<PathBuf> {
            let paths = names.iter().map(|name| at(name).display().to_string());
            named_files(&paths.collect::<Vec<_>>())
        };
        fs::create_dir(at("sub")).unwrap();
        let command = |names: &[&str]| Command::new(words(names), true);
        let once = command(&["absent.wav", "mix.wav"]);
        assert!(!once.protects(&at("mix.wav")).unwrap());
        let twice = command(&["mix.wav", "sub/../mix.wav"]);
        assert!(twice.protects(&at("mix.wav")).unwrap());

        fs::write(at("new"), "third").unwrap();
        let project = r#"{"format":1,"revision":4,"document":{"width":8}}"#;
        fs::write(at("song.json"), project).unwrap();
        fs::write(at("cues.json"), r#"{"format":"cues"}"#).unwrap();
        fs::create_dir(at("frames")).unwrap();
        assert!(is_taken_unless(&at("song.json"), true).unwrap());
        assert!(is_taken_unless(&at("frames"), true).unwrap());
        assert!(!is_taken_unless(&at("cues.json"), true).unwrap());
        assert!(publish_unless(&at("new"), &at("song.json"), true).is_err());
        assert_eq!(fs::read(at("song.json")).unwrap(), project.as_bytes());
    }

    #[test]
    fn an_export_never_replaces_a_file_that_its_project_links_to() {
        let folder = crate::project::tests::TestDirectory::new();
        let at = |name: &str| folder.0.join(name);
        for name in ["work", "media", "other", "work/film.json.liris-media"] {
            fs::create_dir(at(name)).unwrap();
        }
        let files = [
            "media/take.mp4",
            "other/copy.mp4",
            "other/take.mp4",
            "work/logo.png",
            "other/logo-copy.png",
            "work/new.mp4",
            "work/film.json.liris-media/sound.wav",
        ];
        for name in files {
            fs::write(at(name), name).unwrap();
        }
        fs::write(at("other/copy.mp4"), "media/take.mp4").unwrap();
        fs::write(at("other/logo-copy.png"), "work/logo.png").unwrap();
        let digest = |text: &str| format!("{:x}", Sha256::digest(text));
        let recording = serde_json::json!({
            "id":"take", "path":"take.mp4", "sha256":digest("media/take.mp4"), "byte_length":14
        });
        let picture = serde_json::json!({
            "source_id":"logo", "name":"logo.png", "sha256":digest("work/logo.png"), "kind":"png"
        });
        // An Undo step needs its files too.
        let project = serde_json::json!({
            "format":1, "revision":2, "document":{"recordings":[recording]},
            "past":[{"layers":[{"link":picture}]}]
        });
        fs::write(at("work/film.json"), project.to_string()).unwrap();

        let protects = |words: &[&str], name: &str| {
            let words: Vec<_> = words
                .iter()
                .map(|word| at(word).display().to_string())
                .collect();
            Command::new(named_files(&words), true)
                .protects(&at(name))
                .unwrap()
        };
        let film = ["work/film.json", "media"];
        assert!(protects(&film, "media/take.mp4"));
        // Without the media folder, the content says that it is the same file.
        assert!(protects(&film[..1], "media/take.mp4"));
        assert!(protects(&film, "other/copy.mp4"));
        assert!(protects(&film, "work/logo.png"));
        assert!(protects(&film, "other/logo-copy.png"));
        assert!(!protects(&film, "other/take.mp4"));
        assert!(!protects(&film, "work/new.mp4"));
        assert!(!protects(&["media"], "media/take.mp4"));

        // A recording that changed after it was linked is still the source of the project.
        fs::write(at("media/take.mp4"), "a newer take").unwrap();
        assert!(protects(&film, "media/take.mp4"));

        // The project keeps its media folder, so the command does not have to name it.
        assert!(!protects(&film[..1], "media/take.mp4"));
        let mut kept = project;
        kept["document"]["media_root"] = serde_json::json!("../media");
        fs::write(at("work/film.json"), kept.to_string()).unwrap();
        assert!(protects(&film[..1], "media/take.mp4"));

        // A scene is packed text in the project, and the Undo steps have scenes too.
        let scene = serde_json::json!({"format":1, "revision":0, "document":{
            "recordings":[recording], "media_root":"../media"
        }});
        let scene = scene.to_string();
        let packed = crate::episode::graphics::pack_scene(scene.as_bytes()).unwrap();
        let scenes = serde_json::json!({digest(&scene): packed, digest("other"): "not packed"});
        for field in ["document", "past"] {
            let mut film = serde_json::json!({"format":1, "revision":2, "document":{}, "past":[]});
            film[field] = serde_json::json!([{"episode":{"scenes":scenes}}, {"link":picture}]);
            fs::write(at("work/film.json"), film.to_string()).unwrap();
            let film = ["work/film.json"];
            assert!(protects(&film, "media/take.mp4"), "{field}");
            assert!(protects(&film, "other/copy.mp4"), "{field}");
            assert!(protects(&film, "work/logo.png"), "{field}");
            assert!(!protects(&film, "work/new.mp4"), "{field}");
        }

        assert!(is_taken_unless(&at("work/film.json.liris-media/sound.wav"), true).unwrap());
        assert!(!is_taken_unless(&at("work/new.mp4"), true).unwrap());
    }
}
