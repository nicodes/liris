use std::collections::BTreeMap;

use liris::ActionRecipe;
use serde::Deserialize;
use serde_json::Value;

use super::{
    ApiError, ApiResult, ProjectFile, Reply, StatusCode, Studio, decode, json, json_reply,
};

pub(super) enum Request {
    Inspect,
    Preview(Option<String>),
    Replay(Option<String>),
}

impl Request {
    pub(super) fn parse(
        project: Option<&str>,
        endpoint: &str,
        query: Option<&str>,
    ) -> Option<ApiResult<Self>> {
        let request = match endpoint {
            "inspect-action" => Self::Inspect,
            "preview-action" => Self::Preview(project.map(str::to_owned)),
            "replay-action" => Self::Replay(project.map(str::to_owned)),
            _ => return None,
        };
        Some(if query.is_some() {
            Err(ApiError::invalid(
                "Action requests take JSON and no query options",
            ))
        } else {
            Ok(request)
        })
    }

    pub(super) fn run(self, studio: &Studio, body: &[u8]) -> ApiResult<Reply> {
        if matches!(self, Self::Inspect) {
            let recipe = ActionRecipe::read(body).map_err(ApiError::edit)?;
            return Ok(json_reply(
                StatusCode::OK,
                json!(recipe.info().map_err(ApiError::edit)?),
            ));
        }
        let request: UseAction = decode(body, "Invalid action request")?;
        let (project, replay) = match self {
            Self::Preview(project) => (project, false),
            Self::Replay(project) => (project, true),
            Self::Inspect => unreachable!(),
        };
        let recipe = serde_json::to_vec(&request.recipe).map_err(ApiError::invalid)?;
        let recipe = ActionRecipe::read(&recipe).map_err(ApiError::edit)?;
        let (_, path) = studio.map_project(project.as_deref())?;
        let file = ProjectFile::new(path);
        let result = if replay {
            file.replay_action(request.revision, &recipe, &request.targets)
        } else {
            file.preview_action(request.revision, &recipe, &request.targets)
        }
        .map_err(ApiError::edit)?;
        Ok(json_reply(StatusCode::OK, json!(result)))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UseAction {
    revision: u64,
    recipe: Value,
    #[serde(default)]
    targets: BTreeMap<String, String>,
}
