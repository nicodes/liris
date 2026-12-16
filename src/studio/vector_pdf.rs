use super::*;

pub(super) enum Import {
    Inspect {
        page: usize,
    },
    New {
        page: usize,
        allow_loss: bool,
    },
    Place {
        project: Option<String>,
        page: usize,
        revision: u64,
        id: String,
        x: f64,
        y: f64,
        allow_loss: bool,
    },
}

fn take_page(fields: &mut BTreeMap<String, String>) -> ApiResult<usize> {
    fields
        .remove("page")
        .map(|value| {
            value
                .parse::<usize>()
                .ok()
                .filter(|page| *page > 0)
                .ok_or_else(|| ApiError::invalid("PDF page must be a one-based number"))
        })
        .transpose()
        .map(|page| page.unwrap_or(1))
}

fn boolean(fields: &mut BTreeMap<String, String>, key: &str) -> ApiResult<bool> {
    match fields.remove(key).as_deref() {
        None | Some("false") => Ok(false),
        Some("true") => Ok(true),
        _ => Err(ApiError::invalid(format!("{key} must be true or false"))),
    }
}

fn complete(fields: &BTreeMap<String, String>) -> ApiResult<()> {
    if fields.is_empty() {
        Ok(())
    } else {
        Err(ApiError::invalid("unknown Draw PDF option"))
    }
}

pub(super) fn source(operation: &str, query: Option<&str>) -> ApiResult<Import> {
    let mut fields = query_fields(query, "Draw PDF import")?;
    let page = take_page(&mut fields)?;
    let mode = if operation == "/inspect-vector-pdf" {
        Import::Inspect { page }
    } else {
        Import::New {
            page,
            allow_loss: boolean(&mut fields, "allow_loss")?,
        }
    };
    complete(&fields)?;
    Ok(mode)
}

pub(super) fn place(project: Option<&str>, query: Option<&str>) -> ApiResult<Import> {
    let (revision, mut fields) = revision_query_fields(query, "Draw PDF placement")?;
    let page = take_page(&mut fields)?;
    let allow_loss = boolean(&mut fields, "allow_loss")?;
    let id = fields
        .remove("id")
        .ok_or_else(|| ApiError::invalid("Draw PDF placement requires a group ID"))?;
    let position = |fields: &mut BTreeMap<String, String>, key| {
        fields
            .remove(key)
            .map(|value| crate::finite_number(&value, key).map_err(ApiError::invalid))
            .transpose()
            .map(|value| value.unwrap_or(0.0))
    };
    let x = position(&mut fields, "x")?;
    let y = position(&mut fields, "y")?;
    complete(&fields)?;
    Ok(Import::Place {
        project: project.map(str::to_owned),
        page,
        revision,
        id,
        x,
        y,
        allow_loss,
    })
}

pub(super) fn import(
    studio: &Studio,
    request: Import,
    body: Bytes,
    filename: &str,
) -> ApiResult<Reply> {
    let page = match &request {
        Import::Inspect { page } | Import::New { page, .. } | Import::Place { page, .. } => *page,
    };
    let source = liris::PreparedVectorPdf::read(body.to_vec(), page).map_err(render_error)?;
    let report = source.report().clone();
    match request {
        Import::Inspect { .. } => {
            let svg = source.preview_svg().map_err(render_error)?;
            Ok(json_reply(
                StatusCode::OK,
                json!({"report":report,"svg":svg}),
            ))
        }
        Import::New { allow_loss, .. } => {
            let extension = if filename.to_ascii_lowercase().ends_with(".ai") {
                ".ai"
            } else {
                ".pdf"
            };
            let artwork = source.into_document(allow_loss).map_err(render_error)?;
            let project = studio
                .library
                .create(imported_title(filename, extension), artwork)?;
            Ok(json_reply(
                StatusCode::CREATED,
                json!({"report":report,"project":project}),
            ))
        }
        Import::Place {
            project,
            revision,
            id,
            x,
            y,
            allow_loss,
            ..
        } => {
            let (_, path) = studio.map_project(project.as_deref())?;
            let saved = ProjectFile::new(path)
                .update(
                    Some(revision),
                    ProjectEdit::PlaceVectorPdf(Box::new(source), id.clone(), x, y, allow_loss),
                )
                .map_err(ApiError::edit)?;
            Ok(json_reply(
                StatusCode::OK,
                json!({"report":report,"revision":saved.revision,"group":id}),
            ))
        }
    }
}

pub(super) struct Export {
    revision: u64,
    board: Option<String>,
    all: bool,
    output: Option<(&'static str, bool)>,
}

pub(super) fn export_request(endpoint: &str, query: Option<&str>) -> ApiResult<Export> {
    let (revision, mut fields) = revision_query_fields(query, "Draw PDF export")?;
    let board = fields.remove("board");
    let all = boolean(&mut fields, "all")?;
    let output = match endpoint {
        "vector-pdf-info" => None,
        "export-vector.pdf" => Some((".pdf", boolean(&mut fields, "allow_loss")?)),
        _ => Some((".ai", boolean(&mut fields, "allow_loss")?)),
    };
    complete(&fields)?;
    Ok(Export {
        revision,
        board,
        all,
        output,
    })
}

pub(super) fn export(
    studio: &Studio,
    project: Option<&str>,
    request: Export,
    slot: OwnedSemaphorePermit,
) -> ApiResult<Reply> {
    let (info, path) = studio.map_project(project)?;
    let snapshot = ProjectFile::new(path)
        .read()
        .map_err(ApiError::unavailable)?;
    if snapshot.revision != request.revision {
        return Err(ApiError::edit(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }));
    }
    let (bytes, mut report) = snapshot
        .document
        .export_vector_pdf(request.board.as_deref(), request.all)
        .map_err(render_error)?;
    if let Some((extension, allow_loss)) = request.output {
        crate::vector_pdf_cli::require_export_consent(&report, allow_loss).map_err(render_error)?;
        let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
        attachment(
            "application/pdf",
            body,
            &export_filename(&info.filename, request.board.as_deref(), extension),
        )
    } else {
        report["revision"] = json!(snapshot.revision);
        Ok(json_reply(StatusCode::OK, report))
    }
}

fn query_fields(query: Option<&str>, operation: &str) -> ApiResult<BTreeMap<String, String>> {
    let Some(query) = query else {
        return Ok(BTreeMap::new());
    };
    let mut fields = BTreeMap::new();
    for pair in query.split('&') {
        let (key, value) = pair
            .split_once('=')
            .ok_or_else(|| ApiError::invalid("expected Draw PDF query fields"))?;
        let key = decode_form_query_field(key, operation)?;
        let value = decode_form_query_field(value, operation)?;
        if fields.insert(key, value).is_some() {
            return Err(ApiError::invalid("duplicate Draw PDF query field"));
        }
    }
    Ok(fields)
}
