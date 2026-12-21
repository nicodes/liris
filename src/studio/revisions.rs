use liris::{ProjectVersionEdit, RevisionLayer};

use super::{
    ApiError, ApiResult, Bytes, PNG, ProjectEdit, ProjectFile, Reply, SlottedBody, StatusCode,
    Studio, attachment, decode, json, json_reply, response, revision_query_fields,
};

pub(super) fn matches(endpoint: &str) -> bool {
    matches!(
        endpoint,
        "revision-history"
            | "revision-diff"
            | "revision-preview.png"
            | "revision-copy.json"
            | "project-versions"
            | "preview-revision-jump"
    )
}

pub(super) fn get(
    studio: &Studio,
    id: Option<&str>,
    endpoint: &str,
    query: Option<&str>,
) -> ApiResult<Reply> {
    let (_, path) = studio.map_project(id)?;
    let file = ProjectFile::new(path);
    let (revision, mut fields) = revision_query_fields(query, "Revision review")?;
    let mut take = |key: &str| {
        fields
            .remove(key)
            .filter(|value| value.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(|value| value.parse::<u64>().ok())
            .ok_or_else(|| ApiError::invalid(format!("Expected a saved revision ID for {key}")))
    };
    let output = match endpoint {
        "project-versions" => {
            if !fields.is_empty() {
                return Err(ApiError::invalid("Unexpected project version options"));
            }
            json!(
                file.named_versions(Some(revision))
                    .map_err(ApiError::edit)?
            )
        }
        "revision-history" => {
            if !fields.is_empty() {
                return Err(ApiError::invalid("Unexpected revision history options"));
            }
            json!(
                file.revision_history(Some(revision))
                    .map_err(ApiError::edit)?
            )
        }
        "preview-revision-jump" => {
            let saved = take("saved")?;
            if !fields.is_empty() {
                return Err(ApiError::invalid("Unexpected revision jump options"));
            }
            json!(
                file.preview_revision_jump(saved, Some(revision))
                    .map_err(ApiError::edit)?
            )
        }
        "revision-diff" => {
            let from = take("from")?;
            let to = take("to")?;
            if !fields.is_empty() {
                return Err(ApiError::invalid("Unexpected revision diff options"));
            }
            json!(
                file.compare_revisions(from, to, Some(revision))
                    .map_err(ApiError::edit)?
            )
        }
        "revision-copy.json" => {
            let saved = take("saved")?;
            if !fields.is_empty() {
                return Err(ApiError::invalid("Unexpected revision copy options"));
            }
            let slot = studio
                .png_exports
                .clone()
                .try_acquire_owned()
                .map_err(|_| ApiError::unavailable("Studio is preparing a download. Try again."))?;
            let bytes = file
                .copy_revision(saved, revision)
                .map_err(ApiError::edit)?;
            let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
            return attachment(super::JSON, body, &format!("revision-{saved}-copy.json"));
        }
        "revision-preview.png" => {
            let saved = take("saved")?;
            if !fields.is_empty() {
                return Err(ApiError::invalid("Unexpected revision preview options"));
            }
            let slot = studio
                .png_exports
                .clone()
                .try_acquire_owned()
                .map_err(|_| ApiError::unavailable("Studio is rendering artwork. Try again."))?;
            let bytes = file
                .render_revision(saved, Some(revision))
                .map_err(ApiError::edit)?;
            let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
            return Ok(response(StatusCode::OK, PNG, body));
        }
        _ => unreachable!(),
    };
    Ok(json_reply(StatusCode::OK, output))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct EditReview {
    revision: u64,
    target: RevisionLayer,
    text: Option<String>,
}

pub(super) fn update(
    studio: &Studio,
    project: Option<&str>,
    comment: bool,
    body: &[u8],
) -> ApiResult<Reply> {
    let request: EditReview = decode(body, "Invalid revision edit")?;
    let (_, path) = studio.map_project(project)?;
    let (action, edit) = match (comment, request.text) {
        (true, Some(text)) => (
            "comment-revision",
            ProjectEdit::CommentRevision(request.target, text),
        ),
        (false, None) => (
            "revert-revision-layer",
            ProjectEdit::RevertRevisionLayer(request.target),
        ),
        _ => {
            return Err(ApiError::invalid(
                "Expected comment text only when adding a revision comment",
            ));
        }
    };
    let saved = ProjectFile::new(path)
        .update(Some(request.revision), edit)
        .map_err(ApiError::edit)?;
    Ok(json_reply(
        StatusCode::OK,
        json!({"revision":saved.revision,"action":action}),
    ))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct EditVersion {
    revision: u64,
    edit: ProjectVersionEdit,
}

pub(super) fn update_version(
    studio: &Studio,
    project: Option<&str>,
    body: &[u8],
) -> ApiResult<Reply> {
    let request: EditVersion = decode(body, "Invalid named version edit")?;
    let (_, path) = studio.map_project(project)?;
    let action = request.edit.action();
    let id = request.edit.id().to_owned();
    let saved = ProjectFile::new(path)
        .update(
            Some(request.revision),
            ProjectEdit::NamedVersion(request.edit),
        )
        .map_err(ApiError::edit)?;
    Ok(json_reply(
        StatusCode::OK,
        json!({"revision":saved.revision,"action":action,"id":id}),
    ))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct JumpRevision {
    revision: u64,
    saved: u64,
}

pub(super) fn jump(studio: &Studio, project: Option<&str>, body: &[u8]) -> ApiResult<Reply> {
    let request: JumpRevision = decode(body, "Invalid revision jump")?;
    let (_, path) = studio.map_project(project)?;
    let saved = ProjectFile::new(path)
        .update(
            Some(request.revision),
            ProjectEdit::JumpRevision(request.saved),
        )
        .map_err(ApiError::edit)?;
    Ok(json_reply(
        StatusCode::OK,
        json!({"revision":saved.revision,"current":request.saved,"action":"jump-revision"}),
    ))
}
