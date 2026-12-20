use super::*;
use liris::preferences::{
    self, HostPatch, HostProfile, ProjectPreferences,
    shortcuts::{self, ShortcutChange},
};

pub(super) const MAX_BODY: usize = 8192;

pub(super) enum Request {
    Host,
    Shortcuts,
    Project(Option<String>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update<T> {
    revision: u64,
    changes: Option<T>,
    #[serde(default)]
    reset: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectPatch {
    show_grid: bool,
}

impl Request {
    pub(super) fn new(
        id: Option<&str>,
        endpoint: &str,
        query: Option<&str>,
    ) -> Option<ApiResult<Self>> {
        let request = match endpoint {
            "preferences-host" if id.is_none() => Self::Host,
            "preferences-shortcuts" if id.is_none() => Self::Shortcuts,
            "preferences-project" => Self::Project(id.map(str::to_owned)),
            _ => return None,
        };
        Some(if query.is_none() {
            Ok(request)
        } else {
            Err(ApiError::invalid("Preferences take no query arguments"))
        })
    }

    pub(super) fn read(self, studio: &Studio) -> ApiResult<Reply> {
        match self {
            Self::Host => {
                let path = preferences::host_path().map_err(ApiError::edit)?;
                let profile = HostProfile::read(&path).map_err(ApiError::edit)?;
                Ok(host_reply(profile))
            }
            Self::Shortcuts => {
                let path = preferences::host_path().map_err(ApiError::edit)?;
                let profile = HostProfile::read(&path).map_err(ApiError::edit)?;
                Ok(shortcuts_reply(profile))
            }
            Self::Project(id) => {
                let (_, path) = studio.map_project(id.as_deref())?;
                let saved = ProjectFile::new(path).read().map_err(ApiError::edit)?;
                Ok(project_reply(saved))
            }
        }
    }

    pub(super) fn update(self, studio: &Studio, bytes: &[u8]) -> ApiResult<Reply> {
        if bytes.len() > MAX_BODY {
            return Err(ApiError::invalid("Preferences JSON exceeds 8 KiB"));
        }
        match self {
            Self::Host => {
                let (revision, patch) = parse::<HostPatch>(bytes)?;
                let path = preferences::host_path().map_err(ApiError::edit)?;
                Ok(host_reply(
                    HostProfile::update(&path, revision, patch).map_err(ApiError::edit)?,
                ))
            }
            Self::Shortcuts => {
                let (revision, change) = parse::<ShortcutChange>(bytes)?;
                let path = preferences::host_path().map_err(ApiError::edit)?;
                let patch = HostPatch {
                    shortcut: Some(change.unwrap_or(ShortcutChange::ResetAll)),
                    ..HostPatch::default()
                };
                Ok(shortcuts_reply(
                    HostProfile::update(&path, revision, Some(patch)).map_err(ApiError::edit)?,
                ))
            }
            Self::Project(id) => {
                let (revision, patch) = parse::<ProjectPatch>(bytes)?;
                let (_, path) = studio.map_project(id.as_deref())?;
                let settings =
                    patch.map_or_else(ProjectPreferences::default, |patch| ProjectPreferences {
                        show_grid: patch.show_grid,
                    });
                let saved = ProjectFile::new(path)
                    .update(Some(revision), ProjectEdit::Preferences(settings))
                    .map_err(ApiError::edit)?;
                Ok(project_reply(saved))
            }
        }
    }
}

fn parse<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> ApiResult<(u64, Option<T>)> {
    let request: Update<T> = serde_json::from_slice(bytes).map_err(ApiError::invalid)?;
    if request.reset == request.changes.is_some() {
        return Err(ApiError::invalid(
            "Provide revised settings or reset, with the current revision",
        ));
    }
    Ok((request.revision, request.changes))
}

fn host_reply(profile: HostProfile) -> Reply {
    json_reply(
        StatusCode::OK,
        json!({"scope":"host","revision":profile.revision,"settings":profile.settings}),
    )
}
fn project_reply(snapshot: liris::Snapshot) -> Reply {
    json_reply(
        StatusCode::OK,
        json!({"scope":"project","revision":snapshot.revision,"settings":snapshot.document.project_preferences()}),
    )
}

fn shortcuts_reply(profile: HostProfile) -> Reply {
    json_reply(
        StatusCode::OK,
        shortcuts::report(profile.revision, &profile.settings.shortcut_overrides),
    )
}
