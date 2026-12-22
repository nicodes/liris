use std::collections::BTreeMap;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use liris::ActionRecipe;
use serde::Deserialize;
use serde_json::Value;

use super::{
    ApiError, ApiResult, Bytes, JSON, ProjectFile, Reply, SlottedBody, StatusCode, Studio, decode,
    json, json_reply, response,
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
        if request.proof {
            if replay {
                return Err(ApiError::invalid(
                    "Render an artwork recipe proof before replay",
                ));
            }
            let slot = studio
                .png_exports
                .clone()
                .try_acquire_owned()
                .map_err(|_| ApiError::unavailable("Studio is rendering artwork. Try again."))?;
            let (review, before, after) = file
                .preview_artwork_action(
                    request.revision,
                    &recipe,
                    &request.targets,
                    request.board.as_deref(),
                )
                .map_err(ApiError::edit)?;
            let bytes = serde_json::to_vec(&json!({
                "review":review,"before_png":STANDARD.encode(before),"after_png":STANDARD.encode(after)
            })).map_err(ApiError::unavailable)?;
            let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
            return Ok(response(StatusCode::OK, JSON, body));
        }
        if request.board.is_some() {
            return Err(ApiError::invalid(
                "A proof artboard requires a rendered preview",
            ));
        }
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
    proof: bool,
    board: Option<String>,
    #[serde(default)]
    targets: BTreeMap<String, String>,
}
