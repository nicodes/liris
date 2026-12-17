use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};

pub(super) struct Request {
    kind: Kind,
    format: liris::DrawAnimationFormat,
    folder: bool,
    scene: usize,
    fps: Option<f64>,
    frame: u32,
    allow_loss: bool,
}

enum Kind {
    Inspect,
    Create,
    Replace(Option<String>, u64),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Folder {
    files: Vec<Part>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Part {
    path: String,
    base64: String,
}

impl Request {
    pub(super) fn global(path: &str, query: Option<&str>) -> ApiResult<Self> {
        let mut fields = BTreeMap::new();
        if let Some(query) = query {
            for pair in query.split('&') {
                let (key, value) = pair
                    .split_once('=')
                    .ok_or_else(|| ApiError::invalid("expected Draw animation import options"))?;
                let key = decode_form_query_field(key, "Draw animation import")?;
                let value = decode_form_query_field(value, "Draw animation import")?;
                if fields.insert(key, value).is_some() {
                    return Err(ApiError::invalid("duplicate Draw animation import option"));
                }
            }
        }
        let kind = if path == "/inspect-draw-animation" {
            Kind::Inspect
        } else {
            Kind::Create
        };
        Self::parse(kind, fields)
    }

    pub(super) fn replace(project: Option<&str>, query: Option<&str>) -> ApiResult<Self> {
        let (revision, fields) = revision_query_fields(query, "Draw animation replacement")?;
        Self::parse(Kind::Replace(project.map(str::to_owned), revision), fields)
    }

    fn parse(kind: Kind, mut fields: BTreeMap<String, String>) -> ApiResult<Self> {
        let format = fields
            .remove("format")
            .as_deref()
            .and_then(liris::DrawAnimationFormat::parse)
            .ok_or_else(|| ApiError::invalid("Draw animation format must be fla, xfl or svg"))?;
        let folder = boolean(&mut fields, "folder")?;
        if folder && format != liris::DrawAnimationFormat::Xfl {
            return Err(ApiError::invalid("only XFL uses a folder source"));
        }
        let scene = fields
            .remove("scene")
            .map(|scene| {
                scene
                    .parse::<usize>()
                    .ok()
                    .filter(|value| *value > 0)
                    .ok_or_else(|| ApiError::invalid("scene must be a one-based number"))
            })
            .transpose()?
            .unwrap_or(1);
        let fps = fields
            .remove("fps")
            .map(|fps| crate::finite_number(&fps, "fps").map_err(ApiError::invalid))
            .transpose()?;
        if fps.is_some() && format != liris::DrawAnimationFormat::Svg {
            return Err(ApiError::invalid("only SVG uses a separate frame rate"));
        }
        let inspect = matches!(kind, Kind::Inspect);
        let frame = if inspect {
            fields
                .remove("frame")
                .map(|frame| {
                    frame
                        .parse::<u32>()
                        .map_err(|_| ApiError::invalid("frame must be zero-based"))
                })
                .transpose()?
                .unwrap_or(0)
        } else {
            0
        };
        let allow_loss = if inspect {
            false
        } else {
            boolean(&mut fields, "allow_loss")?
        };
        if !fields.is_empty() {
            return Err(ApiError::invalid("unknown Draw animation import option"));
        }
        Ok(Self {
            kind,
            format,
            folder,
            scene,
            fps,
            frame,
            allow_loss,
        })
    }

    pub(super) fn media(&self) -> (&'static str, usize, &'static str) {
        if self.folder {
            (JSON, 24 * 1024 * 1024, "Choose a bounded XFL folder")
        } else {
            (
                "application/octet-stream",
                liris::DRAW_ANIMATION_MAX_BYTES,
                "Choose FLA, XFL or SVG of at most 16 MiB",
            )
        }
    }

    fn read(&self, body: &Bytes) -> ApiResult<liris::PreparedDrawAnimation> {
        if !self.folder {
            return liris::PreparedDrawAnimation::read(body, self.format, self.scene, self.fps)
                .map_err(render_error);
        }
        let wire: Folder = decode(body, "Expected XFL folder XML parts")?;
        if wire.files.len() > 256 {
            return Err(ApiError::invalid("XFL has too many XML parts"));
        }
        let mut total = 0usize;
        let mut parts = Vec::new();
        for part in wire.files {
            let bytes = STANDARD
                .decode(part.base64)
                .map_err(|_| ApiError::invalid("invalid XFL XML part encoding"))?;
            total = total
                .checked_add(bytes.len())
                .ok_or_else(|| ApiError::invalid("XFL folder size overflow"))?;
            if total > liris::DRAW_ANIMATION_MAX_BYTES {
                return Err(ApiError::invalid("XFL folder exceeds 16 MiB of XML"));
            }
            parts.push((part.path, bytes));
        }
        liris::PreparedDrawAnimation::read_xfl_parts(parts, self.scene).map_err(render_error)
    }

    pub(super) fn run(self, studio: &Studio, body: Bytes, filename: &str) -> ApiResult<Reply> {
        let source = self.read(&body)?;
        let report = source.report().clone();
        match self.kind {
            Kind::Inspect => {
                let svg = source.preview_svg(self.frame).map_err(render_error)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"report":report,"svg":svg,"frame":self.frame}),
                ))
            }
            Kind::Create => {
                let suffix = format!(".{}", self.format.name());
                let project = studio.library.create(
                    imported_title(filename, &suffix),
                    source
                        .into_document(self.allow_loss)
                        .map_err(render_error)?,
                )?;
                Ok(json_reply(
                    StatusCode::CREATED,
                    json!({"report":report,"project":project}),
                ))
            }
            Kind::Replace(project, revision) => {
                let (_, path) = studio.map_project(project.as_deref())?;
                let artwork = source
                    .into_document(self.allow_loss)
                    .map_err(render_error)?;
                let saved = ProjectFile::new(path)
                    .update(
                        Some(revision),
                        ProjectEdit::ReplaceDrawAnimation(Box::new(artwork)),
                    )
                    .map_err(ApiError::edit)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"report":report,"revision":saved.revision}),
                ))
            }
        }
    }
}

fn boolean(fields: &mut BTreeMap<String, String>, key: &str) -> ApiResult<bool> {
    match fields.remove(key).as_deref() {
        None | Some("false") => Ok(false),
        Some("true") => Ok(true),
        _ => Err(ApiError::invalid(format!("{key} must be true or false"))),
    }
}
