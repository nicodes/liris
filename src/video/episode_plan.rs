use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
};

use liris::{
    ProjectFile,
    episode::{EPISODE_PLAN_MAX_BYTES, EpisodePlan},
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["build-episode"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    Some(json!({
        "verb":verb,
        "syntax":"liris video build-episode PROJECT PLAN.json|- [--media-root DIR] [--if-revision N]",
        "behavior":"Make an episode from one file, or change only what differs from the file. The plan is one edit: if a part is wrong, nothing is saved, and the error names the field. All clips of the plan are approved. The answer lists what changed, the length, the problems and the warnings.",
        "arguments":[argument("project","new-or-existing-project-file",true),argument("plan","json-file-or-stdin",true)],
        "options":[option("media-root","local-directory (defaults to media_root in the plan, then to LIRIS_MEDIA_ROOT or the folder of the plan)",false),
            option("if-revision","nonnegative-integer",false)],
        "examples":["liris video build-episode harbor.json harbor-plan.json"],
        "plan":{
            "width":1920,"height":1080,"fps":"30 or \"30000/1001\"",
            "media_root":"footage",
            "recordings":{"harbor":"harbor.mp4"},
            "clips":[
                {"id":"dawn","recording":"harbor","start":0,"end":12.5,"chapter":"Dawn","dissolve":12},
                {"id":"boats","recording":"harbor","start":40,"end":64,"speed":2,"chapter":"The boats leave"}
            ],
            "graphics":[{"id":"title","clip":"dawn","from":0,"to":3,"content":{"kind":"title","title":"A harbor at work"}}],
            "audio":[{"id":"music","file":"music.wav","start":0,"gain_db":-6}],
            "mix":{"mix":{"music":{"track":"music","gain_db":-3},"ducking":{"threshold_db":-30,"ratio":4,"attack_ms":10,"release_ms":300}}},
            "metadata":{"title":"A harbor at work","description":"One morning.","show_notes":"Filmed in one take."},
            "captions_from_graphics":true,
            "brand_kit":"channel-kit.json"
        },
        "rules":[
            "A new project needs width, height, fps and clips. Each other part is optional.",
            "A part that is present replaces that part of the project. A part that is absent stays as it is.",
            "Clip times are seconds in the recording. Without end the clip goes to the end of the recording.",
            "Optional in a clip: speed, chapter, reason, dissolve in frames with blend, dip_to_black in seconds, picture_hold.",
            "To put your own animated drawing over the film, use the content {\"kind\":\"scene\",\"file\":\"name-tag.json\",\"text\":{\"name\":\"Ada\"},\"hold_at\":20}. The file is a Liris project. It can show a recording, also a transparent one: a character from sculpt render-frames, placed with place-recording.",
            "clip, from and to say when a graphic shows: seconds of film from the start of that clip. The graphic follows the clip. Without clip, from and to are seconds of the film. Without to, it stays to the end.",
            "The other fields of a graphic, and anchor in place of clip, from and to, have the form of edit-episode-graphics. The field mix has the form of set-episode-audio. A track in mix can be the id of a sound of the plan.",
            "Files are relative to the folder of the plan, recordings to the media root. media_root is relative to the folder of the plan too, and can start with `..`. Without it, that folder is the media root.",
            "The project keeps the media root, relative to the project file. Each later command finds the recordings without an option.",
            "A dissolve needs pictures of both recordings after the first shot and before the second one, for half of its frames each. A recording without a tag for its color transfer counts as BT.709, and the answer warns about it.",
            "A recording can also be {\"file\":\"harbor.mp4\",\"matrix\":\"bt709\"}. matrix is bt601, bt709 or auto, and wins over the tag of the file. auto takes the tag, or bt601 if there is none. Then the answer warns about it. Without matrix, a choice that the project has stays."
        ],
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let invalid = || format!("Invalid arguments. Run liris video describe {verb}");
    let [project, source, flags @ ..] = args else {
        return Err(invalid());
    };
    if !flags.len().is_multiple_of(2) {
        return Err(invalid());
    }
    let mut root = None;
    let mut revision = None;
    for flag in flags.chunks_exact(2) {
        match flag[0].as_str() {
            "--media-root" if root.is_none() => root = Some(PathBuf::from(&flag[1])),
            "--if-revision" if revision.is_none() => {
                revision = Some(flag[1].parse::<u64>().map_err(|_| invalid())?)
            }
            _ => return Err(invalid()),
        }
    }
    let folder = match source.as_str() {
        "-" => Path::new(""),
        path => Path::new(path).parent().unwrap_or(Path::new("")),
    };
    let bytes = if source == "-" {
        read(io::stdin().lock(), EPISODE_PLAN_MAX_BYTES)?
    } else {
        read_file(Path::new(source), EPISODE_PLAN_MAX_BYTES)?
    };
    let mut plan = EpisodePlan::read(&bytes)?;
    let file = ProjectFile::new(project);
    let current = match file.check_new_destination() {
        Ok(()) => None,
        Err(_) => Some(file.read().map_err(|error| error.to_string())?),
    };
    let document = current.as_ref().map(|snapshot| &snapshot.document);
    plan.prepare(
        document,
        |plan| file.plan_recording_root(plan, document, root.as_deref(), folder),
        &mut |path, limit| read_file(&folder.join(path), limit),
    )?;
    plan.connect_scenes(&file, folder)?;
    let created = current.is_none();
    let opened = plan.opened_media_root().map(Path::to_path_buf);
    let guard = revision.or(current.map(|snapshot| snapshot.revision));
    let (revision, report) = file
        .build_episode(guard, plan)
        .map_err(|error| error.to_string())?;
    let mut result = json!({"revision":revision,"created":created,"episode":report});
    let mut next = format!(
        "liris video render-episode {} FILM.mp4 --draft true",
        super::shell_word(project)
    );
    if let Some(root) = opened {
        let document = file.read().map_err(|error| error.to_string())?.document;
        result["media_root"] = json!(document.media_root().unwrap_or(&root.to_string_lossy()));
        if document.media_root().is_none() {
            // The project cannot name a folder on another drive.
            next.push_str(" --media-root ");
            next.push_str(&super::shell_word(&root.to_string_lossy()));
        }
    }
    result["next"] = json!(next);
    Ok(Some(result))
}

pub(super) fn read_file(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let file = File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    read(file, limit)
}

fn read(source: impl Read, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    source
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > limit {
        return Err(format!("The file is larger than {limit} bytes"));
    }
    Ok(bytes)
}
