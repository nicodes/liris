use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{CompareGranularity, DOCS_COMPARE_MAX_INPUT_BYTES, DocsCompareFormat};

use super::*;

pub(super) const LIMIT: usize = DOCS_COMPARE_MAX_INPUT_BYTES.div_ceil(3) * 4 + 64 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    revision: u64,
    format: DocsCompareFormat,
    #[serde(default)]
    granularity: CompareGranularity,
    source: String,
    #[serde(default, deserialize_with = "present_string")]
    plan: Option<String>,
    #[serde(default, deserialize_with = "present_changes")]
    changes: Option<Vec<usize>>,
}

fn present_changes<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<usize>>, D::Error> {
    Vec::deserialize(deserializer).map(Some)
}

pub(super) fn post(
    studio: &Studio,
    id: Option<&str>,
    bytes: &[u8],
    accept: bool,
) -> ApiResult<Reply> {
    let request: Request = decode(
        bytes,
        "Choose a revised document and supply a project revision",
    )?;
    if accept != request.plan.is_some() || (!accept && request.changes.is_some()) {
        return Err(ApiError::invalid(
            "Supply a reviewed plan and optional change IDs only when accepting changes.",
        ));
    }
    if request.source.len() > DOCS_COMPARE_MAX_INPUT_BYTES.div_ceil(3) * 4 {
        return Err(ApiError::invalid(
            "The revised document exceeds the comparison input limit.",
        ));
    }
    let source = STANDARD
        .decode(&request.source)
        .map_err(|_| ApiError::invalid("Invalid base64 revised document"))?;
    let (_, path) = studio.map_project(id)?;
    let project = ProjectFile::new(path);
    let revised = request.format.read(&source).map_err(ApiError::invalid)?;
    let result = if let Some(plan) = request.plan {
        let saved = project
            .accept_doc_comparison(
                &revised,
                request.granularity,
                request.revision,
                &plan,
                request.changes.as_deref(),
            )
            .map_err(ApiError::edit)?;
        json!({"revision":saved.revision,"changed":saved.revision!=request.revision})
    } else {
        project
            .compare_docs(&revised, request.granularity, Some(request.revision))
            .map_err(ApiError::edit)?
    };
    Ok(json_reply(StatusCode::OK, result))
}
