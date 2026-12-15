use super::*;

pub(super) const MEDIA: &str = "application/xml";

pub(super) fn query(query: Option<&str>, accepts_loss: bool) -> ApiResult<(u64, bool)> {
    if !accepts_loss {
        return required_revision(query, "SBS exchange").map(|revision| (revision, false));
    }
    let (revision, mut fields) = revision_query_fields(query, "SBS exchange")?;
    let loss = fields.remove("allow_loss").map_or(Ok(false), |input| {
        input
            .parse::<bool>()
            .map_err(|_| ApiError::invalid("SBS allow_loss must be true or false"))
    })?;
    if !fields.is_empty() {
        return Err(ApiError::invalid("Unknown SBS exchange options"));
    }
    Ok((revision, loss))
}

impl Studio {
    pub(super) fn read_sbs(
        &self,
        project: Option<&str>,
        revision: u64,
        preview: bool,
        loss: bool,
    ) -> ApiResult<Reply> {
        let (info, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if snapshot.revision != revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        if preview {
            let mut report = snapshot
                .document
                .material_sbs_report()
                .map_err(render_error)?;
            report["revision"] = json!(revision);
            return Ok(json_reply(StatusCode::OK, report));
        }
        let package = snapshot.document.material_sbs(loss).map_err(render_error)?;
        attachment(
            MEDIA,
            package,
            &export_filename(&info.filename, None, "-material.sbs"),
        )
    }

    pub(super) fn import_sbs(
        &self,
        project: Option<&str>,
        revision: u64,
        preview: bool,
        loss: bool,
        body: &[u8],
    ) -> ApiResult<Reply> {
        let (_, path) = self.map_project(project)?;
        let file = ProjectFile::new(path);
        let current = file.read().map_err(ApiError::unavailable)?;
        if current.revision != revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: current.revision,
            }));
        }
        let imported = liris::MaterialSbsImport::read(body).map_err(render_error)?;
        let mut report = imported.report();
        if preview {
            report["revision"] = json!(revision);
        } else {
            let snapshot = file
                .update(
                    Some(revision),
                    ProjectEdit::ImportMaterialSbs(imported, loss),
                )
                .map_err(ApiError::edit)?;
            report["revision"] = json!(snapshot.revision);
            report["action"] = json!("import-sbs");
        }
        Ok(json_reply(StatusCode::OK, report))
    }
}

pub(super) fn help() -> Value {
    json!({
        "media_type":MEDIA,
        "import_preview":"POST [PROJECT_PREFIX]/preview-material.sbs?revision=N",
        "import":"POST [PROJECT_PREFIX]/import-material.sbs?revision=N[&allow_loss=true]",
        "export_preview":"GET [PROJECT_PREFIX]/material-sbs.json?revision=N",
        "export":"GET [PROJECT_PREFIX]/material.sbs?revision=N[&allow_loss=true]",
        "scope":crate::material_sbs_cli::help()
    })
}
