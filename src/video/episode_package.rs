use std::path::Path;

use liris::{
    ProjectError, ProjectFile,
    recordings::RecordingRoot,
    render_queue::episode::{EpisodePackageOptions, EpisodeRenderQueue},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["inspect-episode-package", "export-episode-package"];

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Action {
    Inspect,
    Export,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    pub action: Action,
    pub id: String,
    pub folder: String,
    pub thumbnail: Option<Thumbnail>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Thumbnail {
    pub project: String,
    pub revision: u64,
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let behavior = if verb == "inspect-episode-package" {
        "Inspect the public package files, verified master identity, original availability and incomplete items without creating a folder."
    } else {
        "Verify and atomically create a new local folder beside the project. Use the pinned approved render revision and include only publication assets."
    };
    Some(json!({
        "verb":verb,
        "syntax":format!("liris video {verb} PROJECT JOB_ID FOLDER --if-revision N [--media-root DIR] [--thumbnail PROJECT --thumbnail-revision N]"),
        "behavior":behavior,
        "arguments":[argument("project","project-file",true),argument("job_id","completed-episode-render-job-id",true),
            argument("folder","plain-new-folder-name-beside-the-project",true)],
        "options":[option("if-revision","current-saved-video-project-revision",true),
            option("media-root","local-directory (defaults to LIRIS_MEDIA_ROOT)",false),
            option("thumbnail","saved-approved-thumbnail-project",false),
            option("thumbnail-revision","required with --thumbnail",false)],
        "examples":[format!("liris video {verb} episode.json JOB_ID YouTube-review --if-revision 22")],
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let invalid = || format!("Invalid arguments. Run liris video describe {verb}");
    let [project, id, folder, flags @ ..] = args else {
        return Err(invalid());
    };
    if !flags.len().is_multiple_of(2) {
        return Err(invalid());
    }
    let mut revision = None;
    let mut root = None;
    let mut thumbnail = None;
    let mut thumbnail_revision = None;
    for flag in flags.chunks_exact(2) {
        match flag[0].as_str() {
            "--if-revision" if revision.is_none() => {
                revision = Some(flag[1].parse::<u64>().map_err(|_| invalid())?)
            }
            "--media-root" if root.is_none() => root = Some(Path::new(&flag[1])),
            "--thumbnail" if thumbnail.is_none() => thumbnail = Some(Path::new(&flag[1])),
            "--thumbnail-revision" if thumbnail_revision.is_none() => {
                thumbnail_revision = Some(flag[1].parse::<u64>().map_err(|_| invalid())?)
            }
            _ => return Err(invalid()),
        }
    }
    let thumbnail = match (thumbnail, thumbnail_revision) {
        (Some(path), Some(revision)) => Some((path, revision)),
        (None, None) => None,
        _ => {
            return Err(
                "Supply both --thumbnail and --thumbnail-revision to include a thumbnail".into(),
            );
        }
    };
    execute(
        Path::new(project),
        revision.ok_or_else(invalid)?,
        id,
        folder,
        root,
        thumbnail,
        verb == "export-episode-package",
        &mut || false,
    )
    .map(Some)
    .map_err(|error| error.to_string())
}

#[expect(
    clippy::too_many_arguments,
    reason = "explicit paths, revision and cancellation at the command boundary"
)]
pub(crate) fn execute(
    project: &Path,
    revision: u64,
    id: &str,
    folder: &str,
    root: Option<&Path>,
    thumbnail: Option<(&Path, u64)>,
    export: bool,
    cancelled: &mut impl FnMut() -> bool,
) -> std::result::Result<Value, ProjectError> {
    let current_revision = ProjectFile::new(project).read()?.revision;
    if current_revision != revision {
        return Err(ProjectError::Conflict { current_revision });
    }
    let root = match root {
        Some(path) => RecordingRoot::new(path),
        None => RecordingRoot::from_env(),
    }
    .map_err(ProjectError::InvalidEdit)?;
    let thumbnail = thumbnail.map(|(path, revision)| {
        let saved = ProjectFile::new(path).read()?;
        if saved.revision != revision {
            return Err(ProjectError::InvalidEdit(
                format!("The selected thumbnail changed to revision {}. Review it and select that revision explicitly.", saved.revision)));
        }
        Ok((saved.document, revision))
    }).transpose()?;
    let options = EpisodePackageOptions {
        job: id,
        folder,
        revision,
        thumbnail: thumbnail
            .as_ref()
            .map(|(document, revision)| (document, *revision)),
    };
    let result = EpisodeRenderQueue::new(project)
        .map_err(ProjectError::InvalidEdit)?
        .package_episode(options, &root, export, cancelled)?;
    serde_json::to_value(result).map_err(ProjectError::InvalidProject)
}
