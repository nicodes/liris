//! One rule for each file that Liris exports: an existing file stays as it is,
//! unless the caller of the program allowed its replacement.
//!
//! A project is never an export target. Its history cannot be made again.

use std::{
    fs::{self, File},
    io::{self, BufReader},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

use serde::{Deserialize, de::IgnoredAny};

static REPLACE: AtomicBool = AtomicBool::new(false);

/// Allows exports of this process to replace existing files.
pub fn allow_replacing_exports() {
    REPLACE.store(true, Ordering::Relaxed);
}

pub(crate) fn is_allowed() -> bool {
    REPLACE.load(Ordering::Relaxed)
}

pub(crate) fn exists_message(path: &Path) -> String {
    let name = path.display();
    if is_project(path).unwrap_or(false) {
        format!("{name} is a Liris project, and an export cannot replace it. Choose another name")
    } else if !is_allowed() && path.is_file() {
        format!("{name} already exists. Add --overwrite true to replace it")
    } else {
        format!("{name} already exists. Choose another name")
    }
}

fn may_replace(path: &Path, allowed: bool) -> io::Result<bool> {
    Ok(allowed && fs::symlink_metadata(path)?.is_file() && !is_project(path)?)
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
}
