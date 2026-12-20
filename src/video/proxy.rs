use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

use liris::{
    ProjectError, ProjectFile,
    recordings::{
        RecordingRoot,
        proxy::{OriginalPresence, ProxyCache, ProxyProgress, ProxyResolution},
    },
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "create-recording-proxy",
    "inspect-recording-proxy",
    "rebuild-recording-proxy",
    "recording-proxy-progress",
    "cancel-recording-proxy",
    "remove-recording-proxy",
];

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Action {
    Create,
    Inspect,
    Rebuild,
    Progress,
    Cancel,
    Remove,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    pub action: Action,
    pub id: String,
}

impl Action {
    fn from_verb(verb: &str) -> Option<Self> {
        Some(match verb {
            "create-recording-proxy" => Self::Create,
            "inspect-recording-proxy" => Self::Inspect,
            "rebuild-recording-proxy" => Self::Rebuild,
            "recording-proxy-progress" => Self::Progress,
            "cancel-recording-proxy" => Self::Cancel,
            "remove-recording-proxy" => Self::Remove,
            _ => return None,
        })
    }

    fn builds(self) -> bool {
        matches!(self, Self::Create | Self::Rebuild)
    }

    fn reads_root(self) -> bool {
        self.builds() || matches!(self, Self::Inspect)
    }
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let action = Action::from_verb(verb)?;
    let mut syntax = format!("liris video {verb} PROJECT ID [--proxy-cache DIR] [--if-revision N]");
    let mut options = vec![
        option(
            "proxy-cache",
            "local-directory (defaults to LIRIS_PROXY_CACHE)",
            false,
        ),
        option("if-revision", "nonnegative-integer", false),
    ];
    if action.reads_root() {
        syntax.push_str(" [--media-root DIR]");
        options.push(option(
            "media-root",
            "local-directory (defaults to LIRIS_MEDIA_ROOT)",
            false,
        ));
    }
    if action.builds() {
        syntax.push_str(" [--progress]");
        options.push(json!({"name":"--progress","type":"switch","required":false}));
    }
    let scope = match action {
        Action::Create => "Encode a local recording into a bounded offline cache.",
        Action::Inspect => {
            "Verify a proxy and report its stream metadata and original pathname availability."
        }
        Action::Rebuild => "Replace a proxy only after encoding and verifying its new generation.",
        Action::Progress => "Read progress for the active proxy generation.",
        Action::Cancel => "Request cancellation of the active proxy generation.",
        Action::Remove => "Remove the derived cache entry and free its space.",
    };
    let mut example =
        format!("liris video {verb} edit.json take --proxy-cache ./proxies --if-revision 1");
    if action.reads_root() {
        example.push_str(" --media-root ./footage");
    }
    Some(json!({
        "verb":verb,"syntax":syntax,"examples":[example],
        "arguments":[argument("project","project-file",true),argument("id","recording-id",true)],
        "options":options,"scope":scope,
        "cache":"Use a local directory separate from the original media root. Project revisions and bytes are unchanged.",
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let action = Action::from_verb(verb).expect("recording proxy command");
    let invalid = || format!("Invalid arguments. Run liris video describe {verb}");
    let [project, id, args @ ..] = args else {
        return Err(invalid());
    };
    let mut args = args.iter();
    let mut location = CacheLocation::default();
    let mut revision = None;
    let mut progress = false;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--proxy-cache" if location.cache.is_none() => {
                location.cache = Some(Path::new(args.next().ok_or_else(invalid)?));
            }
            "--media-root" if action.reads_root() && location.root.is_none() => {
                location.root = Some(Path::new(args.next().ok_or_else(invalid)?));
            }
            "--if-revision" if revision.is_none() => {
                revision = Some(
                    args.next()
                        .ok_or_else(invalid)?
                        .parse::<u64>()
                        .map_err(|_| invalid())?,
                );
            }
            "--progress" if action.builds() && !progress => progress = true,
            _ => return Err(invalid()),
        }
    }
    execute(
        &ProjectFile::new(project),
        Request {
            action,
            id: id.clone(),
        },
        revision,
        location,
        &AtomicBool::new(false),
        |update| {
            if progress && let Ok(text) = serde_json::to_string(update) {
                eprintln!("{text}");
            }
        },
    )
    .map(Some)
    .map_err(|error| error.to_string())
}

#[derive(Default)]
pub(crate) struct CacheLocation<'a> {
    root: Option<&'a Path>,
    cache: Option<&'a Path>,
}

pub(crate) fn execute(
    project: &ProjectFile,
    request: Request,
    expected_revision: Option<u64>,
    location: CacheLocation<'_>,
    cancelled: &AtomicBool,
    notify: impl FnMut(&ProxyProgress),
) -> std::result::Result<Value, ProjectError> {
    let snapshot = project.read()?;
    if expected_revision.is_some_and(|expected| snapshot.revision != expected) {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        });
    }
    let invalid = ProjectError::InvalidEdit;
    let source = snapshot.document.recording(&request.id).map_err(invalid)?;
    let cache = match location.cache {
        Some(path) => ProxyCache::new(path),
        None => ProxyCache::from_env(),
    }
    .map_err(invalid)?;
    let root = || match location.root {
        Some(path) => RecordingRoot::new(path),
        None => RecordingRoot::from_env(),
    };
    let data = match request.action {
        Action::Create | Action::Rebuild => {
            let root = root().map_err(invalid)?;
            let metadata = cache
                .build(
                    &root,
                    source,
                    matches!(request.action, Action::Rebuild),
                    || cancelled.load(Ordering::Relaxed),
                    notify,
                )
                .map_err(invalid)?;
            json!({"status":"available","proxy":metadata})
        }
        Action::Inspect => {
            let original =
                if location.root.is_some() || std::env::var_os("LIRIS_MEDIA_ROOT").is_some() {
                    match root() {
                        Ok(root) => ProxyCache::original_presence(Some(&root), source),
                        Err(_) => OriginalPresence::Unsafe,
                    }
                } else {
                    OriginalPresence::RootNotConfigured
                };
            let status = match cache.open(source) {
                ProxyResolution::Ready(proxy) => {
                    json!({"status":"available","proxy":proxy.metadata()})
                }
                ProxyResolution::Missing => json!({"status":"missing"}),
                ProxyResolution::Stale => json!({"status":"stale"}),
                ProxyResolution::Invalid(error) => json!({"status":"invalid","error":error}),
            };
            json!({"cache":status,"original":original,"available_bytes":cache.available_bytes().map_err(invalid)?})
        }
        Action::Progress => json!({"progress":cache.progress(source).map_err(invalid)?}),
        Action::Cancel => json!({"cancellation_requested":cache.cancel(source).map_err(invalid)?}),
        Action::Remove => json!({"removed":cache.remove(source).map_err(invalid)?}),
    };
    Ok(json!({"revision":snapshot.revision,"id":source.id,"result":data}))
}
