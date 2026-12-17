use liris::{ProjectFile, SyncError, SyncGuard};
use serde::Deserialize;

use super::{ApiError, ApiResult, Reply, StatusCode, Studio, decode, json, json_reply};

pub(super) struct Request {
    project: Option<String>,
    operation: Operation,
}

enum Operation {
    Compare,
    Publish,
    Pull,
}

impl Request {
    pub(super) fn parse(
        project: Option<&str>,
        endpoint: &str,
        query: Option<&str>,
    ) -> Option<ApiResult<Self>> {
        let operation = match endpoint {
            "project-sync/compare" => Operation::Compare,
            "project-sync/publish" => Operation::Publish,
            "project-sync/pull" => Operation::Pull,
            _ => return None,
        };
        Some(if query.is_some() {
            Err(ApiError::invalid(
                "Project sync takes JSON and no query options",
            ))
        } else {
            Ok(Self {
                project: project.map(str::to_owned),
                operation,
            })
        })
    }

    pub(super) fn run(self, studio: &Studio, body: &[u8]) -> ApiResult<Reply> {
        let folder = studio.sync_folder.as_ref().ok_or_else(|| {
            ApiError::not_found("Project sync is disabled. Launch Studio with --sync-root DIR.")
        })?;
        let (_, path) = studio.map_project(self.project.as_deref())?;
        let file = ProjectFile::new(path);
        let view = match self.operation {
            Operation::Compare => {
                let request: Compare = decode(body, "Invalid project sync comparison")?;
                json!(folder.compare(&file, &request.channel).map_err(error)?)
            }
            Operation::Publish | Operation::Pull => {
                let request: Change = decode(body, "Invalid project sync request")?;
                let result = match self.operation {
                    Operation::Publish => folder.publish(&file, &request.channel, request.guard),
                    _ => folder.pull(&file, &request.channel, request.guard),
                };
                json!(result.map_err(error)?)
            }
        };
        Ok(json_reply(StatusCode::OK, view))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Compare {
    channel: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    channel: String,
    guard: SyncGuard,
}

pub(super) fn discovery(studio: &Studio, query: Option<&str>) -> ApiResult<Reply> {
    if query.is_some() {
        return Err(ApiError::invalid("Sync discovery takes no query options"));
    }
    Ok(json_reply(
        StatusCode::OK,
        json!({
            "enabled":studio.sync_folder.is_some(),
            "compare":"POST [PROJECT_PREFIX]/project-sync/compare",
            "publish":"POST [PROJECT_PREFIX]/project-sync/publish",
            "pull":"POST [PROJECT_PREFIX]/project-sync/pull",
            "compare_body":{"channel":"project-channel"},
            "write_body":{"channel":"project-channel","guard":{"if_revision":0,"if_head":"empty"}},
            "publish_requires_allow_history":true
        }),
    ))
}

pub(super) fn error(error: SyncError) -> ApiError {
    match error {
        SyncError::Project(error) => ApiError::edit(error),
        SyncError::HeadConflict { .. } | SyncError::RequiresResolution(_) => {
            ApiError::new(StatusCode::CONFLICT, error)
        }
        SyncError::SharedIo(_) => ApiError::unavailable(error),
        _ => ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, error),
    }
}
