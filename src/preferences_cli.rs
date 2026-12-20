use std::collections::BTreeMap;

use liris::{
    ProjectEdit, ProjectError, ProjectFile,
    preferences::{
        self, HostPatch, HostProfile, ProjectPreferences,
        shortcuts::{self, ShortcutChange},
    },
};
use serde_json::{Value, json};

use crate::Result;

pub(crate) fn help() -> Value {
    json!({"usage":"liris preferences show|set|reset host|project|shortcuts", "commands":["show","set","reset"],"scopes":["host","project","shortcuts"],
        "describe":"liris preferences describe show|set|reset|host|project|shortcuts|session",
        "profile":"LIRIS_PREFERENCES_FILE overrides the native host profile with an absolute filename.",
        "session":"Studio grid overrides apply to the currently open view. Use the Preferences dialog to return to the project grid."})
}

fn describe(scope: &str) -> Result<Value> {
    match scope {
        "show" | "set" | "reset" => {
            let host = describe("host")?;
            let project = describe("project")?;
            let shortcuts = describe("shortcuts")?;
            let examples = match scope {
                "show" => [
                    "liris preferences show host",
                    "liris preferences show project example.json",
                ],
                "set" => [
                    "liris preferences set host --if-revision 0 --motion reduce",
                    "liris preferences set project example.json --if-revision 0 --show-grid false",
                ],
                _ => [
                    "liris preferences reset host --if-revision 1",
                    "liris preferences reset project example.json --if-revision 1",
                ],
            };
            Ok(
                json!({"verb":scope, "examples":examples, "usage":[host[scope],project[scope],shortcuts[scope]],
                "scopes":["host","project","shortcuts"],"requires_revision":scope != "show"}),
            )
        }
        "host" => Ok(json!({"scope":"host",
            "show":"liris preferences show host [--if-revision N]",
            "set":"liris preferences set host --if-revision N [--startup-workspace auto|canvas|draw|photo|video|audio|docs|sculpt] [--motion system|reduce]",
            "reset":"liris preferences reset host --if-revision N",
            "example":"liris preferences set host --if-revision 0 --startup-workspace canvas --motion reduce"})),
        "project" => Ok(json!({"scope":"project",
            "show":"liris preferences show project PROJECT [--if-revision N]",
            "set":"liris preferences set project PROJECT --if-revision N --show-grid true|false",
            "reset":"liris preferences reset project PROJECT --if-revision N",
            "example":"liris preferences set project example.json --if-revision 0 --show-grid false"})),
        "shortcuts" => Ok(json!({
            "verb":"shortcuts","scope":"shortcuts",
            "show":"liris preferences show shortcuts [--if-revision N]",
            "set":"liris preferences set shortcuts --id ACTION --key KEY --if-revision N",
            "reset":"liris preferences reset shortcuts [--id ACTION] --if-revision N",
            "examples":["liris preferences show shortcuts",
                "liris preferences set shortcuts --id draw.pen --key q --if-revision 0",
                "liris preferences reset shortcuts --id draw.pen --if-revision 1"],
            "behavior":"Uses the host profile revision. Omitting --id on shortcut reset restores all shortcut defaults and retains other host settings."
        })),
        "session" => Ok(
            json!({"scope":"session", "studio":"Use Toggle grid in the editor. Preferences → Use project grid restores the saved default. A fresh view starts from the project."}),
        ),
        _ => Err("preferences scope must be host, project, shortcuts, or session".into()),
    }
}

pub(crate) fn run(args: &[String]) -> Result<Option<Value>> {
    match args {
        [] => return Ok(Some(help())),
        [verb] if matches!(verb.as_str(), "help" | "-h" | "--help") => return Ok(Some(help())),
        [verb, scope] if verb == "describe" => return describe(scope).map(Some),
        [scope, flag] if matches!(flag.as_str(), "help" | "-h" | "--help") => {
            return describe(scope).map(Some);
        }
        _ => {}
    }
    let [first, second, rest @ ..] = args else {
        return Err("run liris preferences help".into());
    };
    let (action, scope) = match first.as_str() {
        "host" | "project" | "shortcuts" => (second, first),
        _ => (first, second),
    };
    if !matches!(action.as_str(), "show" | "set" | "reset") {
        return Err("preferences action must be show, set, or reset".into());
    }
    let (path, args) = match scope.as_str() {
        "host" | "shortcuts" => (None, rest),
        "project" => {
            let (path, args) = rest
                .split_first()
                .ok_or("project preferences require a project filename")?;
            (Some(path), args)
        }
        _ => return Err("preferences scope must be host, project, or shortcuts".into()),
    };
    let mut pairs = args.chunks_exact(2);
    let mut flags = BTreeMap::new();
    for pair in &mut pairs {
        if flags.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("duplicate preferences flag {:?}", pair[0]));
        }
    }
    if !pairs.remainder().is_empty() {
        return Err("preferences flags take explicit values".into());
    }
    let revision = flags
        .remove("--if-revision")
        .map(|value| {
            value
                .parse::<u64>()
                .map_err(|_| "invalid preferences revision".to_string())
        })
        .transpose()?;
    if action != "show" && revision.is_none() {
        return Err("saving or resetting preferences requires --if-revision".into());
    }
    let response = if scope == "shortcuts" {
        shortcut_preferences(action, revision, flags)?
    } else if let Some(path) = path {
        project(path, action, revision, flags)?
    } else {
        host(action, revision, flags)?
    };
    Ok(Some(response))
}

fn host(action: &str, revision: Option<u64>, mut flags: BTreeMap<&str, &str>) -> Result<Value> {
    let patch = if action == "set" {
        Some(HostPatch {
            startup_workspace: parse(flags.remove("--startup-workspace"), "startup workspace")?,
            motion: parse(flags.remove("--motion"), "motion")?,
            ..HostPatch::default()
        })
    } else {
        None
    };
    remaining(flags)?;
    let path = preferences::host_path().map_err(|error| error.to_string())?;
    let profile = if action == "show" {
        let profile = HostProfile::read(&path).map_err(|error| error.to_string())?;
        guard(revision, profile.revision)?;
        profile
    } else {
        HostProfile::update(&path, revision.expect("write requires revision"), patch)
            .map_err(|error| error.to_string())?
    };
    Ok(json!({"scope":"host","revision":profile.revision,"settings":profile.settings}))
}

fn shortcut_preferences(
    action: &str,
    revision: Option<u64>,
    mut flags: BTreeMap<&str, &str>,
) -> Result<Value> {
    let change = match action {
        "set" => Some(ShortcutChange::Set {
            id: flags.remove("--id").ok_or("Specify --id")?.to_owned(),
            key: flags.remove("--key").ok_or("Specify --key")?.to_owned(),
        }),
        "reset" => Some(flags.remove("--id").map_or(ShortcutChange::ResetAll, |id| {
            ShortcutChange::Reset { id: id.to_owned() }
        })),
        _ => None,
    };
    remaining(flags)?;
    let path = preferences::host_path().map_err(|error| error.to_string())?;
    let profile = if let Some(shortcut) = change {
        HostProfile::update(
            &path,
            revision.expect("write requires revision"),
            Some(HostPatch {
                shortcut: Some(shortcut),
                ..HostPatch::default()
            }),
        )
        .map_err(|error| error.to_string())?
    } else {
        let profile = HostProfile::read(&path).map_err(|error| error.to_string())?;
        guard(revision, profile.revision)?;
        profile
    };
    Ok(shortcuts::report(
        profile.revision,
        &profile.settings.shortcut_overrides,
    ))
}

fn project(
    path: &str,
    action: &str,
    revision: Option<u64>,
    mut flags: BTreeMap<&str, &str>,
) -> Result<Value> {
    let prefs = if action == "set" {
        let show_grid = flags
            .remove("--show-grid")
            .and_then(|value| value.parse::<bool>().ok())
            .ok_or("provide --show-grid true or false")?;
        ProjectPreferences { show_grid }
    } else {
        ProjectPreferences::default()
    };
    remaining(flags)?;
    let project = ProjectFile::new(path);
    let saved = if action == "show" {
        let snapshot = project.read().map_err(|error| error.to_string())?;
        guard(revision, snapshot.revision)?;
        snapshot
    } else {
        project
            .update(revision, ProjectEdit::Preferences(prefs))
            .map_err(|error| error.to_string())?
    };
    Ok(
        json!({"scope":"project","revision":saved.revision,"settings":saved.document.project_preferences()}),
    )
}

fn guard(expected: Option<u64>, revision: u64) -> Result<()> {
    if expected.is_some_and(|expected| expected != revision) {
        return Err(ProjectError::Conflict {
            current_revision: revision,
        }
        .to_string());
    }
    Ok(())
}

fn parse<T: serde::de::DeserializeOwned>(value: Option<&str>, what: &str) -> Result<Option<T>> {
    value
        .map(|value| serde_json::from_value(json!(value)).map_err(|_| format!("invalid {what}")))
        .transpose()
}
fn remaining(flags: BTreeMap<&str, &str>) -> Result<()> {
    if let Some(flag) = flags.keys().next() {
        return Err(format!("unknown preferences flag {flag:?}"));
    }
    Ok(())
}
