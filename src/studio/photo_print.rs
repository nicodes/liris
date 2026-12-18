use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use hyper::{StatusCode, body::Bytes};
use liris::{ProjectError, ProjectFile, Snapshot};
use serde::Deserialize;
use serde_json::json;

use super::{
    ApiError, ApiResult, Reply, SlottedBody, Studio, attachment, decode, export_filename,
    json_reply, render_error, revision_query_fields,
};

fn check_revision(snapshot: &Snapshot, revision: u64) -> ApiResult<()> {
    if snapshot.revision != revision {
        return Err(ApiError::edit(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }));
    }
    Ok(())
}

pub(super) fn read(
    studio: &Studio,
    project: Option<&str>,
    endpoint: &str,
    query: Option<&str>,
) -> ApiResult<Reply> {
    let (revision, mut fields) = revision_query_fields(query, "Photo print")?;
    let id = fields.remove("id");
    if !fields.is_empty() || id.is_some() != (endpoint == "photo-print-template") {
        return Err(ApiError::invalid(
            "A template requires its ID; a layout requires only a revision",
        ));
    }
    let (_, path) = studio.map_project(project)?;
    let snapshot = ProjectFile::new(path)
        .read()
        .map_err(ApiError::unavailable)?;
    check_revision(&snapshot, revision)?;
    let view = if let Some(id) = id {
        let template = snapshot
            .document
            .photo_print_template(&id)
            .map_err(render_error)?;
        json!({"revision":revision,"template":template})
    } else {
        let mut view = snapshot.document.photo_print_view().map_err(render_error)?;
        view["revision"] = json!(revision);
        view
    };
    Ok(json_reply(StatusCode::OK, view))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    revision: u64,
    page: Option<u16>,
}

pub(super) fn render(
    studio: &Studio,
    project: Option<&str>,
    pdf: bool,
    body: &[u8],
    cancelled: &AtomicBool,
) -> ApiResult<Reply> {
    let request: Request = decode(body, "Invalid Photo print request")?;
    if request.page.is_some() == pdf {
        return Err(ApiError::invalid(
            "Specify one page for PNG or omit the page to export the complete PDF",
        ));
    }
    let (info, path) = studio.map_project(project)?;
    let snapshot = ProjectFile::new(path)
        .read()
        .map_err(ApiError::unavailable)?;
    check_revision(&snapshot, request.revision)?;
    let slot = Arc::clone(&studio.docs_exports)
        .try_acquire_owned()
        .map_err(|_| ApiError::unavailable("Studio is exporting another document. Try again."))?;
    let cancelled = || cancelled.load(Ordering::Relaxed);
    let (bytes, media, suffix) = if let Some(page) = request.page {
        (
            snapshot
                .document
                .render_photo_print_page_cancellable(page, cancelled),
            "image/png",
            format!("-print-page-{page}.png"),
        )
    } else {
        (
            snapshot.document.export_photo_print_cancellable(cancelled),
            "application/pdf",
            "-print.pdf".into(),
        )
    };
    let bytes = bytes.map_err(render_error)?;
    attachment(
        media,
        Bytes::from_owner(SlottedBody { bytes, _slot: slot }),
        &export_filename(&info.filename, None, &suffix),
    )
}
