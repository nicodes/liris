use super::{ApiError, ApiResult, Reply, StatusCode, Studio, decode, json, json_reply};
use liris::{
    EXTENSION_MAX_BYTES, ExtensionError, ExtensionManifest, ExtensionRegistry, ExtensionRun,
    ProjectFile,
};
use serde::Deserialize;
use serde_json::Value;

pub(super) enum Request {
    Inspect,
    Install,
    Uninstall,
    Clear,
    Execute {
        project: Option<String>,
        preview: bool,
        last: bool,
    },
}

impl Request {
    pub(super) fn parse(
        project: Option<&str>,
        endpoint: &str,
        query: Option<&str>,
    ) -> Option<ApiResult<Self>> {
        let operation = match endpoint {
            "extensions/inspect" => Self::Inspect,
            "extensions/install" => Self::Install,
            "extensions/uninstall" => Self::Uninstall,
            "extensions/clear-last" => Self::Clear,
            "extensions/preview"
            | "extensions/run"
            | "extensions/preview-last"
            | "extensions/run-last" => Self::Execute {
                project: project.map(str::to_owned),
                preview: endpoint.contains("preview"),
                last: endpoint.ends_with("-last"),
            },
            _ => return None,
        };
        Some(if query.is_some() {
            Err(ApiError::invalid(
                "Extension requests use JSON and no query options",
            ))
        } else {
            Ok(operation)
        })
    }

    pub(super) fn run(self, studio: &Studio, body: &[u8]) -> ApiResult<Reply> {
        let view = match self {
            Self::Inspect => {
                let manifest = ExtensionManifest::read(body).map_err(error)?;
                json!(manifest.describe().map_err(error)?)
            }
            Self::Install => {
                let request: Install = decode(body, "Invalid extension install request")?;
                let bytes = serde_json::to_vec(&request.manifest).map_err(ApiError::invalid)?;
                let manifest = ExtensionManifest::read(&bytes).map_err(error)?;
                json!(
                    registry(studio)?
                        .install(
                            manifest,
                            request.registry_revision,
                            &request.digest,
                            request.allow_edit,
                            request.replace
                        )
                        .map_err(error)?
                )
            }
            Self::Uninstall => {
                let request: Uninstall = decode(body, "Invalid extension removal request")?;
                json!(
                    registry(studio)?
                        .uninstall(&request.id, request.registry_revision, &request.digest)
                        .map_err(error)?
                )
            }
            Self::Clear => {
                let request: Guard = decode(body, "Invalid last command clear request")?;
                json!(
                    registry(studio)?
                        .clear_last(request.registry_revision)
                        .map_err(error)?
                )
            }
            Self::Execute {
                project,
                preview,
                last,
            } => {
                let request: ExtensionRun = decode(body, "Invalid extension run request")?;
                let (_, path) = studio.map_project(project.as_deref())?;
                json!(
                    registry(studio)?
                        .execute(&ProjectFile::new(path), request, preview, last)
                        .map_err(error)?
                )
            }
        };
        Ok(json_reply(StatusCode::OK, view))
    }

    pub(super) fn max_bytes(&self) -> usize {
        match self {
            Self::Inspect => EXTENSION_MAX_BYTES,
            Self::Install => EXTENSION_MAX_BYTES + 4 * 1024,
            Self::Execute { .. } => 32 * 1024,
            _ => 4 * 1024,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Install {
    manifest: Value,
    registry_revision: u64,
    digest: String,
    allow_edit: bool,
    #[serde(default)]
    replace: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Uninstall {
    id: String,
    registry_revision: u64,
    digest: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Guard {
    registry_revision: u64,
}

fn registry(studio: &Studio) -> ApiResult<ExtensionRegistry> {
    ExtensionRegistry::open(studio.library.path()).map_err(error)
}

fn error(error: ExtensionError) -> ApiError {
    match error {
        ExtensionError::RegistryConflict { .. } => ApiError::new(StatusCode::CONFLICT, error),
        ExtensionError::Project(error) => ApiError::edit(error),
        ExtensionError::Io(error) => ApiError::unavailable(error),
        _ => ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, error),
    }
}

pub(super) fn list(studio: &Studio, query: Option<&str>) -> ApiResult<Reply> {
    if query.is_some() {
        return Err(ApiError::invalid(
            "Extension registry takes no query options",
        ));
    }
    Ok(json_reply(
        StatusCode::OK,
        json!(registry(studio)?.list().map_err(error)?),
    ))
}
