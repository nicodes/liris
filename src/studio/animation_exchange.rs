use liris::{ANIMATION_IMPORT_MAX_BYTES, AnimationImport, AnimationImportFormat};

use super::{
    ApiError, ApiResult, Reply, StatusCode, Studio, decode_form_query_field, json, json_reply,
    render_error,
};

pub(super) struct Request {
    format: AnimationImportFormat,
    opening: bool,
    composition: Option<String>,
    allow_loss: bool,
}

impl Request {
    pub(super) fn from_route(path: &str, query: Option<&str>) -> Option<ApiResult<Self>> {
        match path {
            "/read-animation" => Some(Self::parse(false, query)),
            "/import-animation" => Some(Self::parse(true, query)),
            _ => None,
        }
    }

    fn parse(opening: bool, query: Option<&str>) -> ApiResult<Self> {
        let mut format = None;
        let mut composition = None;
        let mut allow_loss = false;
        for field in query.unwrap_or_default().split('&') {
            let Some((name, value)) = field.split_once('=') else {
                return Err(ApiError::invalid("Provide format=aep, aepx or lottie"));
            };
            match name {
                "format" if format.is_none() => {
                    format = Some(value.parse().map_err(ApiError::invalid)?)
                }
                "composition" if opening && composition.is_none() && value.len() <= 100 => {
                    composition = Some(decode_form_query_field(value, "animation composition")?);
                }
                "allow_loss" if opening && !allow_loss && value == "true" => allow_loss = true,
                _ => {
                    return Err(ApiError::invalid(
                        "Invalid or duplicate animation import option",
                    ));
                }
            }
        }
        Ok(Self {
            format: format.ok_or_else(|| ApiError::invalid("Provide an animation format"))?,
            opening,
            composition,
            allow_loss,
        })
    }

    pub(super) fn handle(self, studio: &Studio, bytes: &[u8]) -> ApiResult<Reply> {
        let prepared = AnimationImport::read(bytes, self.format).map_err(render_error)?;
        if self.opening {
            let (document, report) = prepared
                .document(self.composition.as_deref(), self.allow_loss)
                .map_err(render_error)?;
            let title = report["name"].as_str().unwrap_or("Imported animation");
            let title: String = title.chars().take(80).collect();
            let project = studio.library.create(title, document)?;
            Ok(json_reply(
                StatusCode::CREATED,
                json!({"project":project,"report":report}),
            ))
        } else {
            Ok(json_reply(StatusCode::OK, prepared.report()))
        }
    }

    pub(super) fn media_limit() -> (&'static str, usize, &'static str) {
        (
            "application/octet-stream",
            ANIMATION_IMPORT_MAX_BYTES,
            "Choose a bounded AEP, AEPX or Lottie JSON file",
        )
    }
}
