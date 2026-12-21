use super::*;
use liris::stereo_review::{DEFAULT_WINDOW_MS, check_window_ms};

pub(super) struct Request {
    revision: u64,
    start: u32,
    end: u32,
    window_ms: u32,
    mono: bool,
}

impl Request {
    pub(super) fn parse(query: Option<&str>, mono: bool) -> ApiResult<Self> {
        let (revision, mut fields) = revision_query_fields(query, "Stereo mix review")?;
        let mut sample = |name| {
            fields
                .remove(name)
                .and_then(|value| value.parse::<u32>().ok())
                .ok_or_else(|| ApiError::invalid(format!("Provide a nonnegative {name} sample")))
        };
        let start = sample("start")?;
        let end = sample("end")?;
        let window_ms = if mono {
            DEFAULT_WINDOW_MS
        } else {
            fields
                .remove("window_ms")
                .map(|value| value.parse::<u32>())
                .transpose()
                .map_err(ApiError::invalid)?
                .unwrap_or(DEFAULT_WINDOW_MS)
        };
        check_window_ms(window_ms).map_err(ApiError::invalid)?;
        if !fields.is_empty() {
            return Err(ApiError::invalid(
                "Unexpected stereo mix review query arguments",
            ));
        }
        Ok(Self {
            revision,
            start,
            end,
            window_ms,
            mono,
        })
    }

    pub(super) fn run(
        self,
        studio: &Studio,
        project: Option<&str>,
        slot: OwnedSemaphorePermit,
        cancelled: &AtomicBool,
    ) -> ApiResult<Reply> {
        let (_, path) = studio.map_project(project)?;
        let file = ProjectFile::new(path);
        let pinned = || {
            let snapshot = file.read().map_err(ApiError::unavailable)?;
            if snapshot.revision != self.revision {
                return Err(ApiError::edit(ProjectError::Conflict {
                    current_revision: snapshot.revision,
                }));
            }
            Ok(snapshot)
        };
        let snapshot = pinned()?;
        let cancelled = || cancelled.load(Ordering::Relaxed);
        if self.mono {
            let bytes = snapshot
                .document
                .render_mono_review(self.start, self.end, cancelled)
                .map_err(render_error)?;
            pinned()?;
            return Ok(response(
                StatusCode::OK,
                WAV,
                Bytes::from_owner(SlottedBody { bytes, _slot: slot }),
            ));
        }
        let review = snapshot
            .document
            .review_stereo_mix(self.start, self.end, self.window_ms, cancelled)
            .map_err(render_error)?;
        pinned()?;
        Ok(json_reply(
            StatusCode::OK,
            json!({"revision":self.revision,"review":review}),
        ))
    }
}
