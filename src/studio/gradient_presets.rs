use super::*;
use liris::GradientPresetEdit;

pub(super) const MAX_BODY: usize = liris::GRADIENT_PRESET_MAX_BYTES + 4096;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    revision: u64,
    edit: GradientPresetEdit,
}

pub(super) fn post(studio: &Studio, id: Option<&str>, bytes: &[u8]) -> ApiResult<Reply> {
    let request: Edit = decode(bytes, "Expected a gradient preset edit and revision")?;
    let (_, path) = studio.map_project(id)?;
    let saved = ProjectFile::new(path)
        .update(
            Some(request.revision),
            ProjectEdit::GradientPreset(request.edit),
        )
        .map_err(ApiError::edit)?;
    let mut report = saved.document.gradient_presets();
    report["revision"] = json!(saved.revision);
    Ok(json_reply(StatusCode::OK, report))
}

pub(super) fn get(
    studio: &Studio,
    id: Option<&str>,
    query: Option<&str>,
    download: bool,
) -> ApiResult<Reply> {
    let (revision, options) = revision_query_fields(query, "gradient presets")?;
    if !options.is_empty() {
        return Err(ApiError::invalid("Unexpected gradient preset options"));
    }
    let (_, path) = studio.map_project(id)?;
    let saved = ProjectFile::new(path)
        .read()
        .map_err(ApiError::unavailable)?;
    if saved.revision != revision {
        return Err(ApiError::edit(ProjectError::Conflict {
            current_revision: saved.revision,
        }));
    }
    if download {
        let body = saved
            .document
            .export_gradient_presets()
            .map_err(ApiError::invalid)?;
        return attachment(JSON, body, "gradient-presets.json");
    }
    let mut report = saved.document.gradient_presets();
    report["revision"] = json!(saved.revision);
    Ok(json_reply(StatusCode::OK, report))
}
