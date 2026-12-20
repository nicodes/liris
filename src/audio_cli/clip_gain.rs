use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "read-clip-gain",
    "edit-clip-gain",
    "preview-render-clip-gain",
    "render-clip-gain",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let mut options = vec![option("if-revision", "nonnegative-integer", true)];
    let edit = verb == "edit-clip-gain";
    if edit {
        options.extend([
            option("db", "finite-gain-db", false),
            option("delta-db", "finite-delta-db", false),
            option("bypass", "true|false", false),
        ]);
    }
    Some(json!({
        "verb":verb,"syntax":format!("liris audio {verb} PROJECT ID{} --if-revision N",
            if edit {" (--db VALUE|--delta-db VALUE|--bypass true|false)"}else{""}),
        "arguments":[argument("project","project-file",true),argument("id","audio-clip-id",true)],
        "options":options,
        "behavior":if edit {
            "Set, nudge or bypass the saved clip gain. Bypass uses unity clip gain without discarding the saved value."
        } else {
            "Review the saved clip gain or preview and render its active gain into a new native float32 source. Render preserves the full source's sample positions, the clip trim, both fades, and track processing. The original asset stays embedded."
        },
        "limits":"Gain from -144 to 36 dB. Render requires nonzero, enabled gain on an unlocked, unlinked clip without a retimed or approved effect source. Native float32 WAV limit 16 MiB.",
        "examples":[format!("liris audio {verb} session.json voice{} --if-revision 6",if edit{" --delta-db -1"}else{""})],
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, id, flags @ ..] = args else {
        return Err("Provide a project and clip ID".into());
    };
    let mut fields = super::plugin_bounce::flags(flags)?;
    let revision = fields
        .remove("--if-revision")
        .ok_or("Specify --if-revision N")?
        .parse::<u64>()
        .map_err(|_| "Invalid revision")?;
    let db = fields.remove("--db");
    let delta = fields.remove("--delta-db");
    let bypass = fields.remove("--bypass");
    super::plugin_bounce::no_leftover(fields)?;
    let project = ProjectFile::new(file);
    let before = project.read().map_err(|error| error.to_string())?;
    if revision != before.revision {
        return Err(ProjectError::Conflict {
            current_revision: before.revision,
        }
        .to_string());
    }
    let mut report = match (verb, db, delta, bypass) {
        ("read-clip-gain", None, None, None) => before.document.read_clip_gain(id)?,
        ("preview-render-clip-gain", None, None, None) => {
            before.document.preview_render_clip_gain(id)?
        }
        ("render-clip-gain", None, None, None) => {
            let plan = before.document.preview_render_clip_gain(id)?;
            let saved = apply(&project, revision, json!({"op":"render_clip_gain","id":id}))?;
            let mut report = plan;
            report["revision"] = json!(saved.revision);
            report["resulting_asset"] = saved.document.read_clip_gain(id)?["asset"].clone();
            return Ok(Some(report));
        }
        ("edit-clip-gain", db, delta, bypass) => {
            let edit = match (db, delta, bypass) {
                (Some(db), None, None) => {
                    json!({"action":"set","id":id,"db":crate::finite_number(db,"--db")?})
                }
                (None, Some(db), None) => {
                    json!({"action":"adjust","id":id,"delta_db":crate::finite_number(db,"--delta-db")?})
                }
                (None, None, Some("true" | "false")) => {
                    json!({"action":"bypass","id":id,"bypassed":bypass==Some("true")})
                }
                _ => {
                    return Err(
                        "Specify exactly one of --db, --delta-db, or --bypass true|false".into(),
                    );
                }
            };
            let saved = apply(
                &project,
                revision,
                json!({"op":"edit_clip_gain","edit":edit}),
            )?;
            let mut report = saved.document.read_clip_gain(id)?;
            report["revision"] = json!(saved.revision);
            return Ok(Some(report));
        }
        _ => return Err("Gain values are only accepted by edit-clip-gain".into()),
    };
    report["revision"] = json!(revision);
    Ok(Some(report))
}

fn apply(project: &ProjectFile, revision: u64, change: Value) -> Result<liris::Snapshot> {
    let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
    project
        .update(Some(revision), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())
}
