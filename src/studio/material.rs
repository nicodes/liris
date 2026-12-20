use super::*;
use liris::{MaterialApply, MaterialOutput, MaterialPreview, PreviewMesh};

pub(super) enum Read {
    State,
    Map {
        source: Source,
        width: u32,
        height: u32,
        depth: u8,
    },
    Surface(MaterialPreview),
}

pub(super) enum Source {
    Output(MaterialOutput),
    Node(String),
}

impl Read {
    pub(super) fn parse(
        endpoint: &str,
        query: Option<&str>,
    ) -> ApiResult<(u64, Self, Option<String>)> {
        let (revision, mut fields) = revision_query_fields(query, "Material read")?;
        let format = match endpoint {
            "material-graph.json" => Self::State,
            "material-map.png" => {
                let source = match (fields.remove("channel"), fields.remove("node")) {
                    (Some(channel), None) => {
                        Source::Output(MaterialOutput::parse(&channel).map_err(ApiError::invalid)?)
                    }
                    (None, Some(node)) if !node.is_empty() && node.len() <= 48 => {
                        Source::Node(node)
                    }
                    _ => {
                        return Err(ApiError::invalid(
                            "Material map read requires exactly one channel or node",
                        ));
                    }
                };
                let width = field(&mut fields, "width", 256)?;
                let height = field(&mut fields, "height", 256)?;
                let depth = field(&mut fields, "depth", 8)?;
                Self::Map {
                    source,
                    width,
                    height,
                    depth,
                }
            }
            "material-preview.png" => {
                let defaults = MaterialPreview::default();
                let mesh = match fields.remove("mesh").as_deref() {
                    Some("plane") => PreviewMesh::Plane,
                    Some("sphere") | None => PreviewMesh::Sphere,
                    _ => {
                        return Err(ApiError::invalid(
                            "Material preview mesh must be sphere or plane",
                        ));
                    }
                };
                Self::Surface(MaterialPreview {
                    width: field(&mut fields, "width", defaults.width)?,
                    height: field(&mut fields, "height", defaults.height)?,
                    size: field(&mut fields, "size", defaults.size)?,
                    yaw: field(&mut fields, "yaw", defaults.yaw)?,
                    pitch: field(&mut fields, "pitch", defaults.pitch)?,
                    mesh,
                })
            }
            _ => unreachable!("registered material route"),
        };
        let preset = if matches!(&format, Self::State) {
            None
        } else {
            fields.remove("control_preset")
        };
        if !fields.is_empty() {
            return Err(ApiError::invalid("Unknown material read options"));
        }
        Ok((revision, format, preset))
    }
}

fn field<T: std::str::FromStr>(
    fields: &mut BTreeMap<String, String>,
    key: &str,
    default: T,
) -> ApiResult<T> {
    fields.remove(key).map_or(Ok(default), |value| {
        value
            .parse()
            .map_err(|_| ApiError::invalid(format!("Invalid material {key}")))
    })
}

impl Studio {
    pub(super) fn material_read(
        &self,
        project: Option<&str>,
        revision: u64,
        format: Read,
        preset: Option<&str>,
        _slot: OwnedSemaphorePermit,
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
        let projected = preset
            .map(|name| snapshot.document.with_material_control_preset(name))
            .transpose()
            .map_err(render_error)?;
        let document = projected.as_ref().unwrap_or(&snapshot.document);
        let file = |bytes, suffix| {
            attachment(
                "image/png",
                bytes,
                &export_filename(&info.filename, None, suffix),
            )
        };
        match format {
            Read::State => {
                let mut state = document.material_graph_state().map_err(render_error)?;
                state["revision"] = json!(revision);
                Ok(json_reply(StatusCode::OK, state))
            }
            Read::Map {
                source,
                width,
                height,
                depth,
            } => {
                let bytes = match source {
                    Source::Output(channel) => {
                        document.material_map_png(channel, width, height, depth)
                    }
                    Source::Node(id) => document.material_node_png(&id, width, height, depth),
                }
                .map_err(render_error)?;
                file(bytes, "-material-map.png")
            }
            Read::Surface(options) => {
                let bytes = document
                    .material_preview_png(&options)
                    .map_err(render_error)?;
                file(bytes, "-material.png")
            }
        }
    }

    pub(super) fn material_apply(&self, project: Option<&str>, body: &[u8]) -> ApiResult<Reply> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Apply {
            revision: u64,
            options: MaterialApply,
        }
        let request: Apply = decode(body, "Expected material application options")?;
        let (_, path) = self.map_project(project)?;
        let saved = ProjectFile::new(path)
            .update(
                Some(request.revision),
                ProjectEdit::ApplyMaterial(request.options),
            )
            .map_err(ApiError::edit)?;
        Ok(json_reply(
            StatusCode::OK,
            json!({"action":"apply-material","revision":saved.revision}),
        ))
    }
}

pub(super) fn help() -> Value {
    json!({
        "state":"GET [PROJECT_PREFIX]/material-graph.json?revision=N",
        "edit":"POST [PROJECT_PREFIX]/apply, using edit_material",
        "map":"GET [PROJECT_PREFIX]/material-map.png?revision=N&channel=OUTPUT or node=ID[&width=N&height=N&depth=8|16][&control_preset=NAME]",
        "preview":"GET [PROJECT_PREFIX]/material-preview.png?revision=N[&width=N&height=N&size=N&mesh=sphere|plane&yaw=N&pitch=N][&control_preset=NAME]",
        "apply":"POST [PROJECT_PREFIX]/apply-material with {revision, options:{material, tile, size, replace}}",
        "scope":crate::material_cli::help()
    })
}
