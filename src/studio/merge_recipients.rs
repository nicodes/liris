use super::*;

#[derive(Clone, Copy)]
pub(super) enum Action {
    Fields,
    Preview,
    Finalize,
}

impl Action {
    pub(super) fn from_path(path: &str) -> Option<Self> {
        match path {
            "merge-recipient-fields" => Some(Self::Fields),
            "preview-merge-recipients" => Some(Self::Preview),
            "merge-recipients" => Some(Self::Finalize),
            _ => None,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fields {
    revision: u64,
    sheet: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Preview {
    revision: u64,
    spec: liris::MergeRecipientQuery,
    record: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Finalize {
    revision: u64,
    spec: liris::MergeRecipientQuery,
    review: String,
    format: String,
    from: Option<usize>,
    to: Option<usize>,
}

fn require_revision(snapshot: &liris::Snapshot, expected: u64) -> ApiResult<()> {
    if snapshot.revision != expected {
        return Err(ApiError::edit(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }));
    }
    Ok(())
}

impl Studio {
    pub(super) fn post_merge_recipients(
        &self,
        project: Option<String>,
        action: Action,
        body: Bytes,
    ) -> ApiResult<Reply> {
        let (info, path) = self.map_project(project.as_deref())?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        match action {
            Action::Fields => {
                let request: Fields = decode(&body, "Invalid recipient field request")?;
                require_revision(&snapshot, request.revision)?;
                let mut report = snapshot
                    .document
                    .merge_recipient_fields(&request.sheet)
                    .map_err(render_error)?;
                report["revision"] = json!(snapshot.revision);
                Ok(json_reply(StatusCode::OK, report))
            }
            Action::Preview => {
                let request: Preview = decode(&body, "Invalid recipient review request")?;
                require_revision(&snapshot, request.revision)?;
                let _slot = Arc::clone(&self.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let report = snapshot
                    .document
                    .preview_merge_recipients(&request.spec, request.revision, request.record)
                    .map_err(render_error)?;
                Ok(json_reply(StatusCode::OK, report))
            }
            Action::Finalize => {
                let request: Finalize = decode(&body, "Invalid merged recipient export request")?;
                require_revision(&snapshot, request.revision)?;
                let format = MergeFormat::parse(&request.format).map_err(ApiError::invalid)?;
                let slot = Arc::clone(&self.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let bytes = snapshot
                    .document
                    .export_merge_recipients(
                        &request.spec,
                        request.revision,
                        &request.review,
                        request.from,
                        request.to,
                        format,
                    )
                    .map_err(render_error)?;
                let (media, suffix) = match format {
                    MergeFormat::Docx => (DOCX, "-recipients.docx"),
                    MergeFormat::Txt => (TXT_UTF8, "-recipients.txt"),
                    MergeFormat::Md => (MARKDOWN, "-recipients.md"),
                };
                let name = export_filename(&info.filename, None, suffix);
                attachment(
                    media,
                    Bytes::from_owner(SlottedBody { bytes, _slot: slot }),
                    &name,
                )
            }
        }
    }
}
