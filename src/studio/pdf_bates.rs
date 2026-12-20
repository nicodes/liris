use liris::pdf_bates::{
    BATES_MAX_DOCUMENTS, BatesInput, BatesSettings, export_bates_set, preview_bates_set,
};
use serde::Deserialize;

use super::{ApiError, ApiResult, Reply, StatusCode, Studio, attachment, json_reply};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub(super) const MAX_BODY: usize = 8 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    settings: BatesSettings,
    documents: Vec<Selection>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    project: String,
    revision: u64,
    output: String,
}

pub(super) fn run(
    studio: &Studio,
    body: &[u8],
    export: bool,
    cancelled: &AtomicBool,
) -> ApiResult<Reply> {
    let _slot = Arc::clone(&studio.docs_exports)
        .try_acquire_owned()
        .map_err(|_| ApiError::unavailable("Studio is exporting another document. Try again."))?;
    let request: Request = serde_json::from_slice(body).map_err(ApiError::invalid)?;
    if !(2..=BATES_MAX_DOCUMENTS).contains(&request.documents.len()) {
        return Err(ApiError::invalid("Select 2–16 distinct PDF projects"));
    }
    let inputs = request
        .documents
        .into_iter()
        .map(|item| {
            let (_, project) =
                studio.map_project((!item.project.is_empty()).then_some(item.project.as_str()))?;
            Ok(BatesInput {
                project,
                revision: item.revision,
                output: item.output,
            })
        })
        .collect::<ApiResult<Vec<_>>>()?;
    if export {
        let (_, bytes) = export_bates_set(&request.settings, &inputs).map_err(ApiError::edit)?;
        if cancelled.load(Ordering::Relaxed) {
            return Err(ApiError::unavailable("Bates export cancelled"));
        }
        attachment("application/zip", bytes, "numbered-pdfs.zip")
    } else {
        let plan = preview_bates_set(&request.settings, &inputs).map_err(ApiError::edit)?;
        Ok(json_reply(StatusCode::OK, plan))
    }
}
