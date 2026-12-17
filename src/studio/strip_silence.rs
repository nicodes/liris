use super::*;
use liris::strip_silence::StripSilenceOptions;

pub(super) const MAX_BODY: usize = 8 * 1024;

pub(super) struct Request {
    project: Option<String>,
    apply: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Options {
    revision: u64,
    options: StripSilenceOptions,
}

impl Request {
    pub(super) fn parse(
        project: Option<&str>,
        endpoint: &str,
        query: Option<&str>,
    ) -> ApiResult<Self> {
        if query.is_some() {
            return Err(ApiError::invalid("Strip silence takes a JSON request body"));
        }
        Ok(Self {
            project: project.map(str::to_owned),
            apply: endpoint == "strip-silence",
        })
    }

    pub(super) fn execute(self, studio: &Studio, bytes: &[u8]) -> ApiResult<Reply> {
        let request: Options = decode(bytes, "Expected strip silence settings and revision")?;
        let (_, path) = studio.map_project(self.project.as_deref())?;
        let file = ProjectFile::new(path);
        let _slot = Arc::clone(&studio.wav_bounces)
            .try_acquire_owned()
            .map_err(|_| {
                ApiError::unavailable("Studio is processing another audio request. Try again.")
            })?;
        let report = if self.apply {
            let saved = file
                .update(
                    Some(request.revision),
                    ProjectEdit::StripSilence(request.options),
                )
                .map_err(ApiError::edit)?;
            json!({"revision":saved.revision,"changed":request.revision!=saved.revision})
        } else {
            let saved = pinned(&file, request.revision)?;
            let plan = saved
                .document
                .preview_strip_silence(&request.options)
                .map_err(ApiError::invalid)?;
            json!({"revision":saved.revision,"options":request.options,"plan":plan})
        };
        Ok(json_reply(StatusCode::OK, report))
    }
}

pub(super) fn tracks(studio: &Studio, id: Option<&str>, query: Option<&str>) -> ApiResult<Reply> {
    let (revision, options) = revision_query_fields(query, "strip silence tracks")?;
    if !options.is_empty() {
        return Err(ApiError::invalid("Unexpected strip silence track options"));
    }
    let (_, path) = studio.map_project(id)?;
    let saved = pinned(&ProjectFile::new(path), revision)?;
    let mut report = saved
        .document
        .strip_silence_tracks()
        .map_err(ApiError::invalid)?;
    report["revision"] = json!(revision);
    Ok(json_reply(StatusCode::OK, report))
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
