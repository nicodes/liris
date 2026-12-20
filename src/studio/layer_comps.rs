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
