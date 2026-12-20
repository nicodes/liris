//! Local, explicitly approved render-and-audition jobs.
use super::*;
use crate::audio::offline_clap::approved::ApprovedEffect;
use base64::{Engine, engine::general_purpose::STANDARD};
use liris::plugin_bounce::PLUGIN_BOUNCE_MAX_PACKAGE;
use std::{cell::Cell, time::Instant};
use uuid::Uuid;

const RESERVATION_TIME: Duration = Duration::from_secs(30);
const SOURCE_CHECK_INTERVAL: Duration = Duration::from_millis(100);
const RENDER_BODY: usize = PLUGIN_BOUNCE_MAX_PACKAGE.div_ceil(3) * 4 + 4096;
pub(super) const STATUS: &str = "/approved-plugin-audition";
const RESERVE: &str = "reserve-plugin-audition";
const RENDER: &str = "render-plugin-audition";
const CANCEL: &str = "cancel-plugin-audition";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Reserve,
    Render,
    Cancel,
}

pub(super) struct Request {
    project: Option<String>,
    action: Action,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Approval {
    revision: u64,
    execute: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JobKey {
    revision: u64,
    job: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Render {
    revision: u64,
    job: String,
    packet_base64: String,
    #[serde(default)]
    from: u32,
    to: Option<u32>,
}

#[derive(Default)]
pub(super) struct Slot(Mutex<Option<Job>>);

struct Job {
    key: JobKey,
    project: Option<String>,
    path: PathBuf,
    identity: HeaderValue,
    expires: Instant,
    running: bool,
    cancelled: Arc<AtomicBool>,
}

impl Job {
    fn matches(&self, project: Option<&str>, key: &JobKey) -> bool {
        self.project.as_deref() == project
            && self.key.revision == key.revision
            && self.key.job == key.job
    }
}

struct Lease<'a> {
    slot: &'a Slot,
    id: String,
    path: PathBuf,
    identity: HeaderValue,
    cancelled: Arc<AtomicBool>,
}

impl Lease<'_> {
    fn finish(&self) -> ApiResult<()> {
        let mut slot = self.slot.lock()?;
        if self.cancelled.load(Ordering::Acquire) {
            return Err(cancelled());
        }
        if slot.as_ref().is_none_or(|job| job.key.job != self.id) {
            return Err(job_unavailable());
        }
        *slot = None;
        Ok(())
    }
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        if let Ok(mut job) = self.slot.0.lock()
            && job.as_ref().is_some_and(|job| job.key.job == self.id)
        {
            *job = None;
        }
    }
}

impl Slot {
    fn lock(&self) -> ApiResult<std::sync::MutexGuard<'_, Option<Job>>> {
        self.0
            .lock()
            .map_err(|_| ApiError::unavailable("The offline plug-in job slot is unavailable"))
    }

    fn reserve(&self, mut job: Job, now: Instant) -> ApiResult<String> {
        let mut slot = self.lock()?;
        if slot
            .as_ref()
            .is_some_and(|current| current.running || current.expires > now)
        {
            return Err(ApiError::unavailable(
                "A plug-in audition is already reserved or rendering.",
            ));
        }
        let id = Uuid::new_v4().simple().to_string();
        job.key.job = id.clone();
        job.expires = now + RESERVATION_TIME;
        *slot = Some(job);
        Ok(id)
    }

    fn begin(&self, project: Option<&str>, key: &JobKey, now: Instant) -> ApiResult<Lease<'_>> {
        let mut slot = self.lock()?;
        let job = slot
            .as_mut()
            .filter(|job| job.matches(project, key) && !job.running && job.expires > now)
            .ok_or_else(job_unavailable)?;
        job.running = true;
        Ok(Lease {
            slot: self,
            id: key.job.clone(),
            path: job.path.clone(),
            identity: job.identity.clone(),
            cancelled: Arc::clone(&job.cancelled),
        })
    }

    fn cancel(&self, project: Option<&str>, key: &JobKey) -> ApiResult<()> {
        let mut slot = self.lock()?;
        let job = slot
            .as_ref()
            .filter(|job| job.matches(project, key))
            .ok_or_else(job_unavailable)?;
        if job.running {
            job.cancelled.store(true, Ordering::Release);
        } else {
            *slot = None;
        }
        Ok(())
    }
}

fn job_unavailable() -> ApiError {
    ApiError::not_found("The offline plug-in job is unavailable or expired.")
}

fn source_changed() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "The saved source changed. Prepare a request for the current project.",
    )
}

fn cancelled() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "The offline plug-in render was cancelled.",
    )
}

pub(super) fn status(studio: &Studio) -> Reply {
    let effect = studio
        .approved_plugin
        .as_ref()
        .map(|effect| json!({"label":effect.label(),"format":effect.format()}));
    json_reply(StatusCode::OK, json!({"effect":effect}))
}

impl Request {
    pub(super) fn parse(
        project: Option<&str>,
        endpoint: &str,
        query: Option<&str>,
    ) -> Option<ApiResult<Self>> {
        let action = match endpoint {
            RESERVE => Action::Reserve,
            RENDER => Action::Render,
            CANCEL => Action::Cancel,
            _ => return None,
        };
        Some(if query.is_some() {
            Err(ApiError::invalid(
                "Offline plug-in audition takes a JSON body",
            ))
        } else {
            Ok(Self {
                project: project.map(str::to_owned),
                action,
            })
        })
    }

    pub(super) fn body_limit(&self) -> usize {
        if self.action == Action::Render {
            RENDER_BODY
        } else {
            1024
        }
    }

    pub(super) fn is_cancel(&self) -> bool {
        self.action == Action::Cancel
    }

    pub(super) fn cancel(&self, studio: &Studio, bytes: &[u8]) -> ApiResult<Reply> {
        approved(studio)?;
        let key: JobKey = serde_json::from_slice(bytes)
            .map_err(|_| ApiError::invalid("Invalid cancellation request"))?;
        studio.plugin_render.cancel(self.project.as_deref(), &key)?;
        Ok(json_reply(
            StatusCode::OK,
            json!({"job":key.job,"revision":key.revision,"cancelled":true}),
        ))
    }

    pub(super) fn execute(
        self,
        studio: &Studio,
        bytes: &[u8],
        disconnected: &AtomicBool,
    ) -> ApiResult<Reply> {
        let effect = approved(studio)?;
        match self.action {
            Action::Reserve => self.reserve(studio, bytes, disconnected),
            Action::Render => self.render(studio, effect, bytes, disconnected),
            Action::Cancel => self.cancel(studio, bytes),
        }
    }

    fn reserve(self, studio: &Studio, bytes: &[u8], disconnected: &AtomicBool) -> ApiResult<Reply> {
        let request: Approval = serde_json::from_slice(bytes)
            .map_err(|_| ApiError::invalid("Invalid approval request"))?;
        if !request.execute {
            return Err(ApiError::invalid(
                "Approve this offline plug-in render before reserving it.",
            ));
        }
        let (_, path) = studio
            .map_project(self.project.as_deref())
            .map_err(|_| source_changed())?;
        let identity = project_etag(&path).ok_or_else(source_changed)?;
        let saved = ProjectFile::new(&path)
            .read()
            .map_err(|_| source_changed())?;
        if saved.revision != request.revision || project_etag(&path).as_ref() != Some(&identity) {
            return Err(source_changed());
        }
        if disconnected.load(Ordering::Acquire) {
            return Err(cancelled());
        }
        let now = Instant::now();
        let id = studio.plugin_render.reserve(
            Job {
                key: JobKey {
                    revision: request.revision,
                    job: String::new(),
                },
                project: self.project,
                path,
                identity,
                expires: now,
                running: false,
                cancelled: Arc::new(AtomicBool::new(false)),
            },
            now,
        )?;
        Ok(json_reply(
            StatusCode::OK,
            json!({"job":id,"revision":request.revision}),
        ))
    }

    fn render(
        self,
        studio: &Studio,
        effect: &ApprovedEffect,
        bytes: &[u8],
        disconnected: &AtomicBool,
    ) -> ApiResult<Reply> {
        let request: Render = serde_json::from_slice(bytes)
            .map_err(|_| ApiError::invalid("Invalid offline plug-in render request"))?;
        let key = JobKey {
            revision: request.revision,
            job: request.job,
        };
        let lease = studio
            .plugin_render
            .begin(self.project.as_deref(), &key, Instant::now())?;
        let _slot = Arc::clone(&studio.wav_bounces)
            .try_acquire_owned()
            .map_err(|_| {
                ApiError::unavailable("Studio is preparing another audio render. Try again.")
            })?;
        let interrupted =
            || disconnected.load(Ordering::Acquire) || lease.cancelled.load(Ordering::Acquire);
        let current = || project_etag(&lease.path).as_ref() == Some(&lease.identity);
        if interrupted() {
            return Err(cancelled());
        }
        if !current() {
            return Err(source_changed());
        }
        let last_check = Cell::new(Instant::now());
        let source_lost = Cell::new(false);
        let stop_worker = || {
            if !source_lost.get() && last_check.get().elapsed() >= SOURCE_CHECK_INTERVAL {
                last_check.set(Instant::now());
                source_lost.set(!current());
            }
            interrupted() || source_lost.get()
        };
        let packet =
            super::plugin_bounce::decode(&request.packet_base64, PLUGIN_BOUNCE_MAX_PACKAGE)
                .map_err(|_| {
                    ApiError::invalid("The offline plug-in request package is invalid.")
                })?;
        let audition = effect.audition(
            &ProjectFile::new(&lease.path),
            &packet,
            key.revision,
            request.from,
            request.to,
            &stop_worker,
        );
        if interrupted() {
            return Err(cancelled());
        }
        if source_lost.get() || !current() {
            return Err(source_changed());
        }
        let audition = audition.map_err(|_| ApiError::invalid(
            "Could not verify or render this request with the approved offline effect. Check the request, audition window, and local worker setup."
        ))?;
        let mut result = audition.report(key.revision);
        result["job"] = json!(key.job);
        result["dry_base64"] = json!(STANDARD.encode(&audition.dry));
        result["processed_base64"] = json!(STANDARD.encode(&audition.processed));
        // Serialize before the final checks so cancellation and source replacement
        // can invalidate the result throughout preparation.
        let reply = json_reply(StatusCode::OK, result);
        if interrupted() {
            return Err(cancelled());
        }
        if !current() {
            return Err(source_changed());
        }
        lease.finish()?;
        Ok(reply)
    }
}

fn approved(studio: &Studio) -> ApiResult<&ApprovedEffect> {
    studio.approved_plugin.as_ref().ok_or_else(|| {
        ApiError::not_found("This local Studio instance has no approved offline effect.")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(now: Instant) -> Job {
        Job {
            key: JobKey {
                revision: 7,
                job: String::new(),
            },
            project: Some("first".into()),
            path: PathBuf::from("fixture.json"),
            identity: HeaderValue::from_static("fixture-tag"),
            expires: now,
            running: false,
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }

    #[test]
    fn plugin_render_binds_reservations_and_holds_running_slot_until_cleanup() {
        let now = Instant::now();
        let slot = Slot::default();
        let id = slot.reserve(job(now), now).ok().unwrap();
        assert_eq!(id.len(), 32);
        assert!(slot.reserve(job(now), now).is_err());
        let key = JobKey {
            revision: 7,
            job: id.clone(),
        };
        assert!(slot.begin(Some("second"), &key, now).is_err());
        assert!(slot.cancel(None, &key).is_err());
        let wrong_revision = JobKey {
            revision: 8,
            job: id,
        };
        assert!(slot.begin(Some("first"), &wrong_revision, now).is_err());
        let active = slot.begin(Some("first"), &key, now).ok().unwrap();
        assert!(slot.begin(Some("first"), &key, now).is_err());
        assert!(slot.cancel(Some("first"), &key).is_ok());
        assert!(active.cancelled.load(Ordering::Acquire));
        assert!(active.finish().is_err());
        assert!(slot.reserve(job(now), now + RESERVATION_TIME).is_err());
        drop(active);
        let id = slot.reserve(job(now), now).ok().unwrap();
        assert_ne!(id, key.job);
        let key = JobKey {
            revision: 7,
            job: id,
        };
        assert!(slot.cancel(Some("first"), &key).is_ok());
        assert!(slot.begin(Some("first"), &key, now).is_err());
        assert!(slot.reserve(job(now), now).is_ok());
    }

    #[test]
    fn plugin_render_reservation_is_expiring_and_single_use() {
        let now = Instant::now();
        let slot = Slot::default();
        let key = JobKey {
            revision: 7,
            job: slot.reserve(job(now), now).ok().unwrap(),
        };
        let expired = now + RESERVATION_TIME;
        assert!(slot.begin(Some("first"), &key, expired).is_err());
        let next = JobKey {
            revision: 7,
            job: slot.reserve(job(expired), expired).ok().unwrap(),
        };
        assert!(slot.cancel(Some("first"), &key).is_err());
        let active = slot.begin(Some("first"), &next, expired).ok().unwrap();
        assert!(active.finish().is_ok());
        assert!(slot.cancel(Some("first"), &next).is_err());
        let replacement = JobKey {
            revision: 7,
            job: slot.reserve(job(expired), expired).ok().unwrap(),
        };
        drop(active);
        assert!(slot.begin(Some("first"), &replacement, expired).is_ok());
    }
}
