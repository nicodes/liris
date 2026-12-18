use liris::ProjectFile;
use serde::Deserialize;
use serde_json::json;

use super::{
    ApiError, ApiResult, Reply, StatusCode, Studio, decode, json_reply, required_revision,
};

pub(super) fn read(
    studio: &Studio,
    project: Option<&str>,
    query: Option<&str>,
) -> ApiResult<Reply> {
    let expected = query
        .map(|query| required_revision(Some(query), "Handoff note"))
        .transpose()?;
    let (_, path) = studio.map_project(project)?;
    let note = ProjectFile::new(path)
        .read_handoff(expected)
        .map_err(ApiError::edit)?;
    Ok(json_reply(StatusCode::OK, json!(note)))
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Set { revision: u64, note: String },
    Clear { revision: u64 },
}

pub(super) fn update(studio: &Studio, project: Option<&str>, body: &[u8]) -> ApiResult<Reply> {
    let (revision, note) = match decode(body, "Invalid handoff note request")? {
        Request::Set { revision, note } => (revision, Some(note)),
        Request::Clear { revision } => (revision, None),
    };
    let (_, path) = studio.map_project(project)?;
    let note = ProjectFile::new(path)
        .edit_handoff(revision, note)
        .map_err(ApiError::edit)?;
    Ok(json_reply(StatusCode::OK, json!(note)))
}
