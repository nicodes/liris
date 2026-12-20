use super::*;

pub(super) struct Request {
    revision: u64,
    project: Option<String>,
    target: Option<String>,
    output: Output,
}

enum Output {
    List,
    Report,
    Png,
}

impl Request {
    pub(super) fn parse(
        project: Option<&str>,
        endpoint: &str,
        query: Option<&str>,
    ) -> ApiResult<Self> {
        let (revision, mut fields) = revision_query_fields(query, "Photo Layer Comp request")?;
        let (output, target) = if endpoint == "layer-comps" {
            (Output::List, None)
        } else {
            let id = fields
                .remove("id")
                .filter(|id| !id.is_empty())
                .ok_or_else(|| ApiError::invalid("Specify the Layer Comp ID or @working"))?;
            let output = if endpoint.ends_with(".png") {
                Output::Png
            } else {
                Output::Report
            };
            (output, (id != "@working").then_some(id))
        };
        if !fields.is_empty() {
            return Err(ApiError::invalid("Unexpected Layer Comp request fields"));
        }
        Ok(Self {
            revision,
            project: project.map(str::to_owned),
            target,
            output,
        })
    }

    pub(super) async fn serve(self, studio: Arc<Studio>) -> ApiResult<Reply> {
        let slots = if matches!(self.output, Output::Png) {
            &studio.png_exports
        } else {
            &studio.asset_reads
        };
        let slot = Arc::clone(slots).try_acquire_owned().map_err(|_| {
            ApiError::unavailable("Studio is preparing another preview. Try again.")
        })?;
        blocking(move || self.read(&studio, slot)).await
    }

    fn read(self, studio: &Studio, slot: OwnedSemaphorePermit) -> ApiResult<Reply> {
        let (_, path) = studio.map_project(self.project.as_deref())?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if self.revision != snapshot.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        let id = self.target.as_deref();
        match self.output {
            Output::List => {
                let mut data = snapshot.document.read_layer_comps();
                data["revision"] = json!(snapshot.revision);
                Ok(json_reply(StatusCode::OK, data))
            }
            Output::Report => {
                let report = snapshot
                    .document
                    .preview_layer_comp(id)
                    .map_err(render_error)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":snapshot.revision,"report":report}),
                ))
            }
            Output::Png => {
                let bytes = snapshot
                    .document
                    .preview_layer_comp_png(id)
                    .map_err(render_error)?;
                Ok(response(
                    StatusCode::OK,
                    PNG,
                    Bytes::from_owner(SlottedBody { bytes, _slot: slot }),
                ))
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportRequest {
    revision: u64,
    #[serde(default)]
    options: liris::LayerCompExportOptions,
    output: ExportOutput,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum ExportOutput {
    Plan,
    Image,
    Zip,
}

pub(super) fn export(
    studio: &Studio,
    project: Option<&str>,
    body: &[u8],
    cancelled: &AtomicBool,
) -> ApiResult<Reply> {
    let request: ExportRequest = decode(body, "Invalid Layer Comp export request")?;
    let (info, path) = studio.map_project(project)?;
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("Compositions")
        .to_owned();
    let snapshot = ProjectFile::new(path)
        .read()
        .map_err(ApiError::unavailable)?;
    if request.revision != snapshot.revision {
        return Err(ApiError::edit(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }));
    }
    if matches!(request.output, ExportOutput::Plan) {
        let files = snapshot
            .document
            .plan_layer_comp_export(&request.options, &stem)
            .map_err(render_error)?;
        return Ok(json_reply(
            StatusCode::OK,
            json!({"revision":snapshot.revision,"files":files}),
        ));
    }
    let slot = Arc::clone(&studio.png_exports)
        .try_acquire_owned()
        .map_err(|_| ApiError::unavailable("Studio is preparing another export. Try again."))?;
    match request.output {
        ExportOutput::Image => {
            let (entry, bytes) = snapshot
                .document
                .export_layer_comp_image(&request.options, &stem)
                .map_err(render_error)?;
            let media = match request.options.format {
                liris::LayerCompImageFormat::Png => PNG,
                liris::LayerCompImageFormat::Jpeg => JPEG,
            };
            let name = entry.filename;
            let fallback: String = name
                .chars()
                .map(|ch| if ch.is_ascii() { ch } else { '_' })
                .collect();
            let mut reply = attachment(
                media,
                Bytes::from_owner(SlottedBody { bytes, _slot: slot }),
                &fallback,
            )?;
            let encoded =
                percent_encoding::utf8_percent_encode(&name, percent_encoding::NON_ALPHANUMERIC);
            let disposition = HeaderValue::from_str(&format!(
                "attachment; filename=\"{fallback}\"; filename*=UTF-8''{encoded}"
            ))
            .map_err(ApiError::unavailable)?;
            reply.headers_mut().insert(CONTENT_DISPOSITION, disposition);
            Ok(reply)
        }
        ExportOutput::Zip => {
            let bytes = snapshot
                .document
                .export_layer_comp_zip(&request.options, &stem, || {
                    cancelled.load(Ordering::Relaxed)
                })
                .map_err(render_error)?;
            attachment(
                "application/zip",
                Bytes::from_owner(SlottedBody { bytes, _slot: slot }),
                &export_filename(&info.filename, None, "-layer-comps.zip"),
            )
        }
        ExportOutput::Plan => unreachable!("handled before acquiring render slot"),
    }
}
