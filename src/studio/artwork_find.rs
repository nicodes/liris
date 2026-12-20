use liris::artwork_find::{Replacement, Search};

use super::*;

pub(super) const MAX_BODY: usize = 48 * 1024;

pub(super) enum Action {
    Find,
    Preview,
    Replace,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Find {
    revision: u64,
    search: Search,
    occurrence: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Preview {
    revision: u64,
    request: Replacement,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Apply {
    revision: u64,
    request: Replacement,
    plan: String,
}

pub(super) fn post(
    studio: &Studio,
    id: Option<&str>,
    bytes: &[u8],
    action: Action,
) -> ApiResult<Reply> {
    let (_, path) = studio.map_project(id)?;
    let project = ProjectFile::new(path);
    match action {
        Action::Find => {
            let request: Find = decode(bytes, "Expected a search and its saved revision")?;
            let result = project
                .find_artwork_text(Some(request.revision), &request.search, request.occurrence)
                .map_err(ApiError::edit)?;
            Ok(json_reply(StatusCode::OK, result))
        }
        Action::Preview => {
            let request: Preview = decode(
                bytes,
                "Expected a replacement request and its saved revision",
            )?;
            let result = project
                .preview_artwork_replace(request.revision, &request.request)
                .map_err(ApiError::edit)?;
            Ok(json_reply(StatusCode::OK, result))
        }
        Action::Replace => {
            let request: Apply = decode(
                bytes,
                "Expected a reviewed replacement plan and its saved revision",
            )?;
            let saved = project
                .replace_artwork_text(request.revision, request.request, request.plan)
                .map_err(ApiError::edit)?;
            Ok(json_reply(
                StatusCode::OK,
                json!({"revision":saved.revision}),
            ))
        }
    }
}
