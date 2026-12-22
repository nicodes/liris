use liris::transients::{DEFAULT_SENSITIVITY, TransientRequest};

use super::{
    ApiError, ApiResult, ProjectError, ProjectFile, Reply, StatusCode, Studio, json, json_reply,
    revision_query_fields,
};

pub(super) fn review(studio: &Studio, id: Option<&str>, query: Option<&str>) -> ApiResult<Reply> {
    let (revision, mut fields) = revision_query_fields(query, "PCM transient review")?;
    let clip = fields
        .remove("clip")
        .ok_or_else(|| ApiError::invalid("Choose a saved PCM clip"))?;
    let mut sample = |key| {
        fields
            .remove(key)
            .and_then(|value| value.parse::<u32>().ok())
            .ok_or_else(|| ApiError::invalid(format!("Provide a nonnegative {key} sample")))
    };
    let from = sample("from")?;
    let to = sample("to")?;
    let sensitivity = fields
        .remove("sensitivity")
        .map(|value| value.parse())
        .transpose()
        .map_err(ApiError::invalid)?
        .unwrap_or(DEFAULT_SENSITIVITY);
    if !fields.is_empty() {
        return Err(ApiError::invalid("Unexpected PCM transient review options"));
    }
    let (_, path) = studio.map_project(id)?;
    let _slot = studio.wav_bounces.try_acquire().map_err(|_| {
        ApiError::unavailable("Studio is processing another audio request. Try again.")
    })?;
    let snapshot = ProjectFile::new(path).read().map_err(ApiError::edit)?;
    if snapshot.revision != revision {
        return Err(ApiError::edit(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }));
    }
    let report = snapshot
        .document
        .find_transients(&TransientRequest {
            clip,
            from,
            to,
            sensitivity,
            seek: None,
        })
        .map_err(ApiError::invalid)?;
    Ok(json_reply(
        StatusCode::OK,
        json!({"revision":revision,"report":report}),
    ))
}
