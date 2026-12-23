use liris::{
    ASSET_VARIANT_MAX_BYTES, AssetLinkEdit, AssetVariant, PreparedLinkedAsset, ProjectEdit,
    ProjectFile, SMART_SOURCE_MAX_BYTES, SlotEdit,
};

use super::{
    ApiError, ApiResult, JSON, Reply, StatusCode, Studio, json, json_reply, render_error,
    revision_query_fields,
};

const BINARY: &str = "application/octet-stream";

pub(super) enum Operation {
    Place {
        layer: String,
        source_id: String,
        x: f64,
        y: f64,
    },
    Compare {
        layer: String,
    },
    Relink {
        layer: String,
    },
    Refresh {
        layer: String,
        sha256: String,
    },
    Embed {
        layer: String,
    },
    Variant {
        preview: bool,
    },
}

pub(super) struct Request {
    project: Option<String>,
    revision: u64,
    operation: Operation,
}

impl Request {
    pub(super) fn parse(
        project: Option<&str>,
        endpoint: &str,
        query: Option<&str>,
    ) -> Option<ApiResult<Self>> {
        if !matches!(
            endpoint,
            "asset-link/place"
                | "asset-link/compare"
                | "asset-link/relink"
                | "asset-link/refresh"
                | "asset-link/embed"
                | "asset-variant/preview"
                | "asset-variant/apply"
        ) {
            return None;
        }
        Some((|| {
            let (revision, mut fields) = revision_query_fields(query, "Asset links")?;
            let invalid =
                || ApiError::invalid("asset link request has missing or unexpected options");
            let mut take = |name| fields.remove(name).ok_or_else(invalid);
            let operation = match endpoint {
                "asset-variant/preview" | "asset-variant/apply" => Operation::Variant {
                    preview: endpoint.ends_with("preview"),
                },
                _ => {
                    let layer = take("layer")?;
                    match endpoint {
                        "asset-link/place" => Operation::Place {
                            layer,
                            source_id: take("source_id")?,
                            x: fields
                                .remove("x")
                                .map(|v| v.parse::<f64>())
                                .transpose()
                                .map_err(|_| invalid())?
                                .unwrap_or(0.0),
                            y: fields
                                .remove("y")
                                .map(|v| v.parse::<f64>())
                                .transpose()
                                .map_err(|_| invalid())?
                                .unwrap_or(0.0),
                        },
                        "asset-link/compare" => Operation::Compare { layer },
                        "asset-link/relink" => Operation::Relink { layer },
                        "asset-link/refresh" => Operation::Refresh {
                            layer,
                            sha256: take("source_sha256")?,
                        },
                        _ => Operation::Embed { layer },
                    }
                }
            };
            if !fields.is_empty() {
                return Err(invalid());
            }
            Ok(Self {
                project: project.map(str::to_owned),
                revision,
                operation,
            })
        })())
    }

    pub(super) fn limits(&self) -> (&'static str, usize, &'static str) {
        match self.operation {
            Operation::Embed { .. } => (JSON, 64, "Expected an empty JSON object"),
            Operation::Variant { .. } => (
                JSON,
                ASSET_VARIANT_MAX_BYTES,
                "Expected a JSON visibility variant up to 32 KiB",
            ),
            _ => (
                BINARY,
                SMART_SOURCE_MAX_BYTES,
                "Choose a local PNG or JPEG of at most 8 MiB",
            ),
        }
    }

    pub(super) fn run(self, studio: &Studio, body: &[u8], filename: &str) -> ApiResult<Reply> {
        let (_, path) = studio.map_project(self.project.as_deref())?;
        let file = ProjectFile::new(path);
        if let Operation::Variant { preview } = self.operation {
            let variant = AssetVariant::read(body).map_err(render_error)?;
            let result = file
                .apply_asset_variant(self.revision, &variant, preview)
                .map_err(ApiError::edit)?;
            return Ok(json_reply(StatusCode::OK, json!(result)));
        }
        let snapshot = file
            .linked_asset_snapshot(self.revision)
            .map_err(ApiError::edit)?;
        let decoded = super::percent_decode_str(filename)
            .decode_utf8()
            .map_err(ApiError::invalid)?;
        let from_file =
            |id: &str| PreparedLinkedAsset::read(body, id, &decoded).map_err(render_error);
        let existing = |layer: &str| {
            snapshot
                .document
                .asset_source_id(layer)
                .map_err(render_error)
        };
        let edit = match self.operation {
            Operation::Place {
                layer,
                source_id,
                x,
                y,
            } => AssetLinkEdit::Place {
                source: from_file(&source_id)?,
                layer,
                x,
                y,
                slot: SlotEdit::default(),
            },
            Operation::Compare { layer } => {
                let source = from_file(existing(&layer)?)?;
                let review = snapshot
                    .document
                    .review_asset_link(self.revision, &layer, Some(&source), false)
                    .map_err(render_error)?;
                return Ok(json_reply(StatusCode::OK, json!(review)));
            }
            Operation::Relink { layer } => AssetLinkEdit::Relink {
                source: from_file(existing(&layer)?)?,
                layer,
            },
            Operation::Refresh { layer, sha256 } => AssetLinkEdit::Refresh {
                source: from_file(existing(&layer)?)?,
                layer,
                expected_source: Some(sha256),
                slot: SlotEdit::default(),
            },
            Operation::Embed { layer } => {
                if !serde_json::from_slice::<serde_json::Value>(body)
                    .is_ok_and(|value| value.as_object().is_some_and(|object| object.is_empty()))
                {
                    return Err(ApiError::invalid("Expected an empty JSON object"));
                }
                AssetLinkEdit::Embed { layer }
            }
            Operation::Variant { .. } => unreachable!(),
        };
        let saved = file
            .update(Some(self.revision), ProjectEdit::AssetLink(Box::new(edit)))
            .map_err(ApiError::edit)?;
        Ok(json_reply(
            StatusCode::OK,
            json!({"revision":saved.revision,"links":saved.document.linked_assets()}),
        ))
    }
}

pub(super) fn list(
    studio: &Studio,
    project: Option<&str>,
    query: Option<&str>,
) -> ApiResult<Reply> {
    let (_, path) = studio.map_project(project)?;
    let revision = super::required_revision(query, "Asset links")?;
    let snapshot = ProjectFile::new(path)
        .linked_asset_snapshot(revision)
        .map_err(ApiError::edit)?;
    Ok(json_reply(
        StatusCode::OK,
        json!({"revision":snapshot.revision,"links":snapshot.document.linked_assets()}),
    ))
}
