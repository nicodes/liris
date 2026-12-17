use std::collections::BTreeMap;

use liris::{ProjectFile, SyncFolder, SyncGuard, SyncResolution};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["sync-compare", "sync-publish", "sync-pull"];

pub(crate) fn describe(workspace: &str, verb: &str) -> Option<Value> {
    let (behavior, flags) = match verb {
        "sync-compare" => (
            "Reads the local project and reviewed shared head without writes. Use the returned revision and head token for a write.",
            "",
        ),
        "sync-publish" => (
            "Publishes an immutable native snapshot to an explicitly chosen local folder. Publication includes current artwork, Undo/Redo history and their embedded assets. Named versions stay local. The local checkpoint has its own monotonic write revision.",
            " --if-revision N --if-head TOKEN|empty --allow-history true [--resolve keep-local]",
        ),
        "sync-pull" => (
            "Applies reviewed shared content to the local project as one Undo step. Shared history stays in its immutable snapshot. Local named versions are retained. Use --resolve use-shared after reviewing an unpaired copy or conflict.",
            " --if-revision N --if-head TOKEN [--resolve use-shared]",
        ),
        _ => return None,
    };

    let mut options = vec![option("sync-root", "existing-local-directory", true)];
    if verb != "sync-compare" {
        options.extend([
            option("if-revision", "nonnegative-integer", true),
            option("if-head", "shared-head-token-or-empty", true),
            option(
                "resolve",
                if verb == "sync-publish" {
                    "keep-local"
                } else {
                    "use-shared"
                },
                false,
            ),
        ]);
    }
    if verb == "sync-publish" {
        options.push(option("allow-history", "true", true));
    }
    Some(json!({
        "verb":verb,
        "syntax":format!("liris {workspace} {verb} FILE CHANNEL --sync-root DIR{flags}"),
        "arguments":[argument("file", "project-file", true), argument("channel", "sync-channel", true)],
        "options":options,
        "behavior":behavior,
        "examples":[format!("liris {workspace} {verb} flyer.json print-team --sync-root shared{}", match verb {
            "sync-compare" => "",
            "sync-publish" => " --if-revision 1 --if-head empty --allow-history true",
            _ => " --if-revision 0 --if-head REVIEWED_TOKEN --resolve use-shared",
        })],
        "states":["empty","matched","local-only","shared-only","both-changed","unpaired"],
        "note":"Previously published snapshots remain in the selected folder. Local revision comments, file paths and sync checkpoints stay local."
    }))
}

pub(crate) fn run(verb: &str, input: &[String]) -> Result<Option<Value>> {
    let [file, channel, options @ ..] = input else {
        return Err("Expected FILE CHANNEL --sync-root DIR".into());
    };
    if file.starts_with("--") || channel.starts_with("--") || !options.len().is_multiple_of(2) {
        return Err("Expected FILE CHANNEL followed by options with values".into());
    }
    let mut flags = BTreeMap::new();
    for pair in options.chunks_exact(2) {
        if flags.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("Repeated sync option {}", pair[0]));
        }
    }
    let root = flags
        .remove("--sync-root")
        .ok_or("Choose a local directory with --sync-root")?;
    let file = ProjectFile::new(file);
    let guard = if verb == "sync-compare" {
        None
    } else {
        let if_revision = flags
            .remove("--if-revision")
            .and_then(|value| value.parse::<u64>().ok())
            .ok_or("Expected the reviewed --if-revision")?;
        let if_head = flags
            .remove("--if-head")
            .ok_or("Expected the reviewed --if-head")?
            .to_owned();
        let resolve = match flags.remove("--resolve") {
            Some("keep-local") if verb == "sync-publish" => Some(SyncResolution::KeepLocal),
            Some("use-shared") if verb == "sync-pull" => Some(SyncResolution::UseShared),
            None => None,
            Some(_) => return Err("Choose keep-local with publish or use-shared with pull".into()),
        };
        let allow_history = if verb == "sync-publish" {
            match flags.remove("--allow-history") {
                Some("true") => true,
                None => false,
                Some(_) => {
                    return Err(
                        "Use --allow-history true to approve sharing project history".into(),
                    );
                }
            }
        } else {
            false
        };
        Some(SyncGuard {
            if_revision,
            if_head,
            resolve,
            allow_history,
        })
    };
    if let Some(flag) = flags.keys().next() {
        return Err(format!("Unexpected sync option {flag}"));
    }
    let folder = SyncFolder::open(root).map_err(|error| error.to_string())?;
    let response = match guard {
        None => json!(
            folder
                .compare(&file, channel)
                .map_err(|error| error.to_string())?
        ),
        Some(guard) if verb == "sync-publish" => {
            json!(
                folder
                    .publish(&file, channel, guard)
                    .map_err(|error| error.to_string())?
            )
        }
        Some(guard) => json!(
            folder
                .pull(&file, channel, guard)
                .map_err(|error| error.to_string())?
        ),
    };
    Ok(Some(response))
}
