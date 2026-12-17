//! Bounded AAF Studio upload envelopes. The server receives bytes, never paths.
use std::collections::BTreeMap;

use liris::{
    AAF_EXCHANGE_MAX_BYTES, AAF_MAX_MEDIA_BYTES, AafOptions, ProjectEdit, ProjectFile,
    read_aaf_exchange, resolve_aaf_exchange,
};
use serde::Deserialize;

use super::{
    ApiError, ApiResult, Reply, StatusCode, Studio, decode, decode_form_query_field,
    imported_title, json, json_reply, render_error, required_revision,
};

const MAX_HEADER: usize = 64 * 1024;
const MAX_MEDIA: usize = 64;
pub(super) const MAX_UPLOAD: usize = 4 + MAX_HEADER + AAF_EXCHANGE_MAX_BYTES + AAF_MAX_MEDIA_BYTES;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    options: AafOptions,
    aaf_bytes: usize,
    media: Vec<Media>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Media {
    id: String,
    bytes: usize,
}

pub(super) enum Request {
    Inspect(Option<String>),
    Open,
    Place {
        project: Option<String>,
        revision: u64,
    },
}

impl Request {
    pub(super) fn global(path: &str, query: Option<&str>) -> Option<ApiResult<Self>> {
        match path {
            "/read-aaf" => Some(composition(query).map(Self::Inspect)),
            "/import-aaf" => Some(if query.is_none() {
                Ok(Self::Open)
            } else {
                Err(ApiError::invalid(
                    "AAF project import does not take query arguments",
                ))
            }),
            _ => None,
        }
    }

    pub(super) fn place(project: Option<&str>, query: Option<&str>) -> ApiResult<Self> {
        let revision = required_revision(query, "AAF placement")?;
        Ok(Self::Place {
            project: project.map(str::to_owned),
            revision,
        })
    }

    pub(super) fn media_limit(&self) -> (&'static str, usize, &'static str) {
        let limit = if matches!(self, Self::Inspect(_)) {
            AAF_EXCHANGE_MAX_BYTES
        } else {
            MAX_UPLOAD
        };
        (
            "application/octet-stream",
            limit,
            "Choose a bounded AAF file and its explicitly mapped media",
        )
    }

    pub(super) fn handle(self, studio: &Studio, body: &[u8], filename: &str) -> ApiResult<Reply> {
        if let Self::Inspect(composition) = self {
            let report = read_aaf_exchange(body, composition.as_deref()).map_err(render_error)?;
            return Ok(json_reply(StatusCode::OK, report));
        }
        let (manifest, aaf, media) = unpack(body)?;
        let ids = media.keys().cloned().collect::<Vec<_>>();
        let import = resolve_aaf_exchange(aaf, manifest.options, &ids, |source| {
            let bytes = media[source.id.as_str()];
            if bytes.len() > source.maximum_bytes {
                return Err("AAF mapped media exceeds its source byte limit".into());
            }
            Ok(bytes.to_vec())
        })
        .map_err(render_error)?;
        match self {
            Self::Open => {
                let (document, report) = import.new_document().map_err(render_error)?;
                let project = studio
                    .library
                    .create(imported_title(filename, ".aaf"), document)?;
                Ok(json_reply(
                    StatusCode::CREATED,
                    json!({"project":project,"report":report}),
                ))
            }
            Self::Place { project, revision } => {
                let (_, path) = studio.map_project(project.as_deref())?;
                let mut report = import.summary();
                let saved = ProjectFile::new(path)
                    .update(Some(revision), ProjectEdit::PlaceAaf(Box::new(import)))
                    .map_err(ApiError::edit)?;
                report["revision"] = json!(saved.revision);
                Ok(json_reply(StatusCode::OK, report))
            }
            Self::Inspect(_) => unreachable!(),
        }
    }
}

fn composition(query: Option<&str>) -> ApiResult<Option<String>> {
    let Some(query) = query else {
        return Ok(None);
    };
    let value = query
        .strip_prefix("composition=")
        .filter(|value| !value.contains('&'))
        .ok_or_else(|| ApiError::invalid("AAF inspection accepts one composition ID"))?;
    decode_form_query_field(value, "AAF composition").map(Some)
}

type Payload<'a> = (Envelope, &'a [u8], BTreeMap<String, &'a [u8]>);

fn unpack(body: &[u8]) -> ApiResult<Payload<'_>> {
    let invalid = || ApiError::invalid("Invalid AAF upload envelope");
    let (length, rest) = body.split_first_chunk::<4>().ok_or_else(invalid)?;
    let length = u32::from_le_bytes(*length) as usize;
    if length == 0 || length > MAX_HEADER {
        return Err(invalid());
    }
    let (header, remaining) = rest.split_at_checked(length).ok_or_else(invalid)?;
    let manifest: Envelope = decode(header, "Invalid AAF upload metadata")?;
    if manifest.media.len() > MAX_MEDIA
        || !(1..=AAF_EXCHANGE_MAX_BYTES).contains(&manifest.aaf_bytes)
    {
        return Err(invalid());
    }
    let (aaf, mut remaining) = remaining
        .split_at_checked(manifest.aaf_bytes)
        .ok_or_else(invalid)?;
    if remaining.len() > AAF_MAX_MEDIA_BYTES {
        return Err(ApiError::invalid(
            "AAF media upload exceeds the aggregate byte limit",
        ));
    }
    let mut media = BTreeMap::new();
    for entry in &manifest.media {
        let (file, tail) = remaining
            .split_at_checked(entry.bytes)
            .ok_or_else(invalid)?;
        if file.is_empty() || entry.id.len() != 64 || media.insert(entry.id.clone(), file).is_some()
        {
            return Err(ApiError::invalid("Invalid or duplicate AAF media mapping"));
        }
        remaining = tail;
    }
    if !remaining.is_empty() {
        return Err(invalid());
    }
    Ok((manifest, aaf, media))
}

pub(super) struct ExportRequest {
    revision: u64,
    destination: liris::AafDestination,
    linked_audio: bool,
    allow_loss: bool,
}

impl ExportRequest {
    pub(super) fn parse(query: Option<&str>, download: bool) -> ApiResult<Self> {
        let invalid = || {
            ApiError::invalid(
                "Provide AAF revision, destination and optional linked_audio=true or allow_loss=true",
            )
        };
        let mut revision = None;
        let mut destination = None;
        let mut linked_audio = false;
        let mut allow_loss = false;
        for field in query.unwrap_or_default().split('&') {
            let (key, value) = field.split_once('=').ok_or_else(invalid)?;
            match (key, value) {
                ("revision", value) if revision.is_none() => {
                    revision = Some(value.parse().map_err(|_| invalid())?)
                }
                ("destination", "video") if destination.is_none() => {
                    destination = Some(liris::AafDestination::Video)
                }
                ("destination", "audio") if destination.is_none() => {
                    destination = Some(liris::AafDestination::Audio)
                }
                ("linked_audio", "true") if !linked_audio => linked_audio = true,
                ("allow_loss", "true") if download && !allow_loss => allow_loss = true,
                _ => return Err(invalid()),
            }
        }
        Ok(Self {
            revision: revision.ok_or_else(invalid)?,
            destination: destination.ok_or_else(invalid)?,
            linked_audio,
            allow_loss,
        })
    }

    pub(super) fn handle(
        self,
        studio: &Studio,
        project: Option<&str>,
        download: Option<(super::OwnedSemaphorePermit, &std::sync::atomic::AtomicBool)>,
    ) -> ApiResult<Reply> {
        let (info, path) = studio.map_project(project)?;
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(ApiError::unavailable)?;
        if self.revision != snapshot.revision {
            return Err(ApiError::edit(liris::ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        if let Some((slot, cancelled)) = download {
            let (bytes, _) = snapshot
                .document
                .export_aaf(self.destination, self.allow_loss, self.linked_audio, || {
                    cancelled.load(std::sync::atomic::Ordering::Relaxed)
                })
                .map_err(render_error)?;
            let (media, extension) =
                if self.destination == liris::AafDestination::Audio && !self.linked_audio {
                    ("application/octet-stream", ".aaf")
                } else {
                    ("application/zip", ".aaf.zip")
                };
            return super::attachment(
                media,
                super::Bytes::from_owner(super::SlottedBody { bytes, _slot: slot }),
                &super::export_filename(&info.filename, None, extension),
            );
        }
        let mut report = snapshot
            .document
            .read_aaf_export(self.destination, self.linked_audio)
            .map_err(render_error)?;
        report["revision"] = json!(snapshot.revision);
        Ok(json_reply(StatusCode::OK, report))
    }
}
