use super::{
    ApiError, ApiResult, Arc, Bytes, PathBuf, ProjectError, ProjectFile, ProjectInfo, Reply,
    SlottedBody, StatusCode, Studio, attachment, export_filename, json, json_reply, render_error,
    revision_query_fields,
};
use liris::{DepthExport, DepthFormat};

pub(super) fn matches(endpoint: &str) -> bool {
    matches!(
        endpoint,
        "photo-depth.json" | "depth-export.json" | "depth-image"
    )
}

pub(super) fn get(
    studio: &Studio,
    endpoint: &str,
    query: Option<&str>,
    info: &ProjectInfo,
    path: PathBuf,
) -> ApiResult<Reply> {
    let (revision, mut fields) = revision_query_fields(query, "High-depth Photo")?;
    let options = if endpoint == "photo-depth.json" {
        None
    } else {
        let format = fields
            .remove("format")
            .ok_or_else(|| ApiError::invalid("Specify a high-depth output format"))?;
        let depth = fields
            .remove("depth")
            .map(|raw| raw.parse::<u8>())
            .transpose()
            .map_err(|_| ApiError::invalid("Invalid output depth"))?;
        let quality = fields
            .remove("quality")
            .map(|raw| raw.parse::<u8>())
            .transpose()
            .map_err(|_| ApiError::invalid("Invalid JPEG quality"))?;
        let format = DepthFormat::parse(&format).map_err(ApiError::invalid)?;
        if quality.is_some() && format != DepthFormat::Jpeg {
            return Err(ApiError::invalid("Quality applies to JPEG only"));
        }
        let allow_loss = if endpoint == "depth-image" {
            fields
                .remove("allow_loss")
                .map(|raw| raw.parse::<bool>())
                .transpose()
                .map_err(|_| ApiError::invalid("allow_loss expects true or false"))?
                .unwrap_or(false)
        } else {
            false
        };
        Some(DepthExport {
            format,
            depth,
            quality: quality.unwrap_or(94),
            allow_loss,
        })
    };
    if !fields.is_empty() {
        return Err(ApiError::invalid("Unknown high-depth Photo option"));
    }

    let slot = Arc::clone(&studio.png_exports)
        .try_acquire_owned()
        .map_err(|_| ApiError::unavailable("Studio is rendering another export. Try again."))?;
    let snapshot = ProjectFile::new(path)
        .read()
        .map_err(ApiError::unavailable)?;
    if revision != snapshot.revision {
        return Err(ApiError::edit(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }));
    }
    let Some(options) = options else {
        let mut report = snapshot
            .document
            .photo_depth_state()
            .map_err(render_error)?;
        report["revision"] = json!(revision);
        return Ok(json_reply(StatusCode::OK, report));
    };
    if endpoint == "depth-export.json" {
        let mut report = snapshot
            .document
            .depth_export_report(&options)
            .map_err(render_error)?;
        report["revision"] = json!(revision);
        return Ok(json_reply(StatusCode::OK, report));
    }
    let bytes = snapshot
        .document
        .export_depth_photo(&options)
        .map_err(render_error)?;
    let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
    attachment(
        options.format.media_type(),
        body,
        &export_filename(
            &info.filename,
            None,
            &format!(".{}", options.format.extension()),
        ),
    )
}
