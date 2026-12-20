use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use liris::plugin_bounce::{
    PLUGIN_AUTOMATION_MAX_BYTES, PLUGIN_BOUNCE_MAX_PACKAGE, PLUGIN_BOUNCE_MAX_WAV,
    PluginAutomation, PreparedPluginBounce, ReviewedPluginBounce,
};

pub(super) const MAX_BODY: usize =
    PLUGIN_BOUNCE_MAX_PACKAGE.div_ceil(3) * 4 + PLUGIN_BOUNCE_MAX_WAV.div_ceil(3) * 4 + 4096;

pub(super) struct Import {
    project: Option<String>,
    action: ReturnAction,
}

#[derive(PartialEq)]
enum ReturnAction {
    Inspect,
    Import,
    Audition,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AuditionUpload {
    revision: u64,
    packet_base64: String,
    take_base64: String,
    #[serde(default)]
    from: u32,
    to: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Upload {
    revision: u64,
    id: String,
    plugin: String,
    packet_base64: String,
    take_base64: String,
    #[serde(default)]
    approved: bool,
}

impl Import {
    pub(super) fn parse(
        project: Option<&str>,
        endpoint: &str,
        query: Option<&str>,
    ) -> ApiResult<Self> {
        if query.is_some() {
            return Err(ApiError::invalid(
                "External bounce takes a JSON request body",
            ));
        }
        Ok(Self {
            project: project.map(str::to_owned),
            action: match endpoint {
                "plugin-bounce-audition" => ReturnAction::Audition,
                "plugin-bounce-import" => ReturnAction::Import,
                _ => ReturnAction::Inspect,
            },
        })
    }

    pub(super) fn execute(self, studio: &Studio, bytes: &[u8]) -> ApiResult<Reply> {
        if bytes.len() > MAX_BODY {
            return Err(ApiError::invalid(
                "External bounce upload exceeds its size limit",
            ));
        }
        if self.action == ReturnAction::Audition {
            return audition(studio, self.project.as_deref(), bytes);
        }
        let request: Upload = serde_json::from_slice(bytes).map_err(ApiError::invalid)?;
        if self.action == ReturnAction::Import && !request.approved {
            return Err(ApiError::invalid(
                "Approve the returned external take before importing",
            ));
        }
        let (_, path) = studio.map_project(self.project.as_deref())?;
        let project = ProjectFile::new(path);
        let saved = pinned(&project, request.revision)?;
        let _slot = Arc::clone(&studio.wav_bounces)
            .try_acquire_owned()
            .map_err(|_| {
                ApiError::unavailable("Studio is preparing another audio render. Try again.")
            })?;
        let packet = decode(&request.packet_base64, PLUGIN_BOUNCE_MAX_PACKAGE)?;
        let wet = decode(&request.take_base64, PLUGIN_BOUNCE_MAX_WAV)?;
        let take = PreparedPluginBounce::read(
            &packet,
            &wet,
            &request.id,
            &request.plugin,
            request.revision,
        )
        .map_err(ApiError::invalid)?;
        let report = take
            .inspect(&saved.document, request.revision)
            .map_err(ApiError::invalid)?;
        if self.action == ReturnAction::Inspect {
            return Ok(json_reply(StatusCode::OK, report));
        }
        let edited = project
            .update(
                Some(request.revision),
                ProjectEdit::ImportPluginBounce(Box::new(take), request.approved),
            )
            .map_err(ApiError::edit)?;
        Ok(json_reply(
            StatusCode::OK,
            json!({"revision":edited.revision,"imported":report}),
        ))
    }
}

fn audition(studio: &Studio, project: Option<&str>, bytes: &[u8]) -> ApiResult<Reply> {
    let request: AuditionUpload = serde_json::from_slice(bytes).map_err(ApiError::invalid)?;
    let (_, path) = studio.map_project(project)?;
    let project = ProjectFile::new(path);
    let saved = pinned(&project, request.revision)?;
    let _slot = Arc::clone(&studio.wav_bounces)
        .try_acquire_owned()
        .map_err(|_| {
            ApiError::unavailable("Studio is preparing another audio render. Try again.")
        })?;
    let packet = decode(&request.packet_base64, PLUGIN_BOUNCE_MAX_PACKAGE)?;
    let wet = decode(&request.take_base64, PLUGIN_BOUNCE_MAX_WAV)?;
    let reviewed = ReviewedPluginBounce::read(&packet, &saved.document, request.revision)
        .map_err(ApiError::invalid)?;
    let audition = reviewed
        .audition(&wet, request.from, request.to)
        .map_err(ApiError::invalid)?;
    let mut result = audition.report(request.revision);
    result["dry_base64"] = json!(STANDARD.encode(&audition.dry));
    result["processed_base64"] = json!(STANDARD.encode(&audition.processed));
    pinned(&project, request.revision)?;
    Ok(json_reply(StatusCode::OK, result))
}

pub(super) fn get(
    studio: &Studio,
    project: Option<&str>,
    endpoint: &str,
    args: Option<&str>,
) -> ApiResult<Reply> {
    let (revision, mut fields) = revision_query_fields(args, "external plug-in bounce")?;
    let (_, path) = studio.map_project(project)?;
    let snapshot = pinned(&ProjectFile::new(path), revision)?;
    if endpoint == "plugin-bounce-tracks" && fields.is_empty() {
        let mut data = snapshot
            .document
            .plugin_bounce_tracks()
            .map_err(ApiError::invalid)?;
        data["revision"] = json!(revision);
        return Ok(json_reply(StatusCode::OK, data));
    }
    if endpoint != "plugin-bounce.zip" {
        return Err(ApiError::invalid("Unexpected external bounce options"));
    }
    let track = fields
        .remove("track")
        .ok_or_else(|| ApiError::invalid("Select the audio track for external bounce"))?;
    let start = frame(&mut fields, "from")?;
    let end = frame(&mut fields, "to")?;
    if !fields.is_empty() {
        return Err(ApiError::invalid("Unexpected external bounce options"));
    }
    let _slot = Arc::clone(&studio.wav_bounces)
        .try_acquire_owned()
        .map_err(|_| {
            ApiError::unavailable("Studio is preparing another audio render. Try again.")
        })?;
    let bytes = snapshot
        .document
        .export_plugin_bounce(revision, &track, start, end)
        .map_err(ApiError::invalid)?;
    attachment("application/zip", bytes, "external-plugin-request.zip")
}

fn frame(fields: &mut BTreeMap<String, String>, name: &str) -> ApiResult<u32> {
    fields
        .remove(name)
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| ApiError::invalid(format!("External bounce requires sample frame {name}")))
}
fn pinned(project: &ProjectFile, revision: u64) -> ApiResult<liris::Snapshot> {
    let saved = project.read().map_err(ApiError::unavailable)?;
    if saved.revision != revision {
        return Err(ApiError::edit(ProjectError::Conflict {
            current_revision: saved.revision,
        }));
    }
    Ok(saved)
}
pub(super) fn decode(value: &str, limit: usize) -> ApiResult<Vec<u8>> {
    if value.len() > limit.div_ceil(3) * 4 {
        return Err(ApiError::invalid(
            "External bounce upload exceeds its size limit",
        ));
    }
    let bytes = STANDARD.decode(value).map_err(ApiError::invalid)?;
    if bytes.len() > limit {
        return Err(ApiError::invalid(
            "External bounce upload exceeds its size limit",
        ));
    }
    Ok(bytes)
}

pub(super) const MAX_AUTOMATION_UPLOAD: usize = PLUGIN_BOUNCE_MAX_PACKAGE.div_ceil(3) * 4 + 4096;

pub(super) struct Automation {
    project: Option<String>,
    read: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AutomationUpload {
    revision: u64,
    packet_base64: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AutomationExport {
    revision: u64,
    track: String,
    start: u32,
    end: u32,
    automation: PluginAutomation,
}

impl Automation {
    pub(super) fn parse(
        project: Option<&str>,
        endpoint: &str,
        query: Option<&str>,
    ) -> ApiResult<Self> {
        if query.is_some() {
            return Err(ApiError::invalid(
                "External bounce automation takes a JSON request body",
            ));
        }
        Ok(Self {
            project: project.map(str::to_owned),
            read: endpoint == "plugin-automation-read",
        })
    }

    pub(super) fn body_limit(&self) -> usize {
        if self.read {
            MAX_AUTOMATION_UPLOAD
        } else {
            PLUGIN_AUTOMATION_MAX_BYTES + 4096
        }
    }

    pub(super) fn execute(self, studio: &Studio, bytes: &[u8]) -> ApiResult<Reply> {
        if bytes.len() > self.body_limit() {
            return Err(ApiError::invalid(
                "External bounce automation exceeds its size limit",
            ));
        }
        let (_, path) = studio.map_project(self.project.as_deref())?;
        let project = ProjectFile::new(path);
        let _slot = Arc::clone(&studio.wav_bounces)
            .try_acquire_owned()
            .map_err(|_| {
                ApiError::unavailable("Studio is preparing another audio render. Try again.")
            })?;
        if self.read {
            let request: AutomationUpload =
                serde_json::from_slice(bytes).map_err(ApiError::invalid)?;
            let snapshot = pinned(&project, request.revision)?;
            let packet = decode(&request.packet_base64, PLUGIN_BOUNCE_MAX_PACKAGE)?;
            let reviewed =
                ReviewedPluginBounce::read(&packet, &snapshot.document, request.revision)
                    .map_err(ApiError::invalid)?;
            let (track, start, end) = reviewed.range();
            return Ok(json_reply(
                StatusCode::OK,
                json!({
                    "track":track,"start":start,"end":end,"automation":reviewed.automation(),
                }),
            ));
        }
        let request: AutomationExport = serde_json::from_slice(bytes).map_err(ApiError::invalid)?;
        let snapshot = pinned(&project, request.revision)?;
        let packet = snapshot
            .document
            .export_plugin_bounce_with_automation(
                request.revision,
                &request.track,
                request.start,
                request.end,
                Some(request.automation),
            )
            .map_err(ApiError::invalid)?;
        attachment("application/zip", packet, "external-plugin-request.zip")
    }
}
