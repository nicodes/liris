use std::sync::atomic::{AtomicBool, Ordering};

use liris::punch::{PunchAudioRange, PunchAudition};

use super::{
    ApiError, ApiResult, Bytes, ProjectError, ProjectFile, Reply, SlottedBody, StatusCode, Studio,
    WAV, response, revision_query_fields,
};

pub(super) struct Request {
    revision: u64,
    edit: PunchAudioRange,
    audition: PunchAudition,
}

impl Request {
    pub(super) fn parse(query: Option<&str>) -> ApiResult<Self> {
        let (revision, mut fields) = revision_query_fields(query, "Punch audition")?;
        let target = fields
            .remove("target")
            .ok_or_else(|| ApiError::invalid("Provide the destination clip"))?;
        let take = fields
            .remove("take")
            .ok_or_else(|| ApiError::invalid("Provide the alternate take"))?;
        let audition = fields
            .remove("output")
            .and_then(|name| serde_json::from_value(serde_json::Value::String(name)).ok())
            .ok_or_else(|| ApiError::invalid("Choose a before or after punch audition"))?;
        let mut sample = |key: &str| {
            fields
                .remove(key)
                .and_then(|number| number.parse::<u32>().ok())
                .ok_or_else(|| ApiError::invalid(format!("Provide sample frame {key}")))
        };
        let edit = PunchAudioRange {
            target,
            take,
            start: sample("start")?,
            end: sample("end")?,
            take_from: sample("take_from")?,
        };
        if !fields.is_empty() {
            return Err(ApiError::invalid("Unknown punch audition option"));
        }
        Ok(Self {
            revision,
            edit,
            audition,
        })
    }

    pub(super) fn run(
        self,
        studio: &Studio,
        project: Option<&str>,
        slot: tokio::sync::OwnedSemaphorePermit,
        cancelled: &AtomicBool,
    ) -> ApiResult<Reply> {
        let (_, path) = studio.map_project(project)?;
        let file = ProjectFile::new(path);
        let pinned = || {
            let snapshot = file.read().map_err(ApiError::edit)?;
            if snapshot.revision != self.revision {
                return Err(ApiError::edit(ProjectError::Conflict {
                    current_revision: snapshot.revision,
                }));
            }
            Ok(snapshot)
        };
        let snapshot = pinned()?;
        let bytes = snapshot
            .document
            .audition_punch_audio_range(&self.edit, self.audition, || {
                cancelled.load(Ordering::Relaxed)
            })
            .map_err(ApiError::invalid)?;
        pinned()?;
        Ok(response(
            StatusCode::OK,
            WAV,
            Bytes::from_owner(SlottedBody { bytes, _slot: slot }),
        ))
    }
}
