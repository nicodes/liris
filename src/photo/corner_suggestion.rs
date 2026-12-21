use liris::{ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERB: &str = "suggest-repair-corner";

pub(crate) fn describe() -> Value {
    json!({
        "verb":VERB,
        "syntax":"liris photo suggest-repair-corner PROJECT LAYER --spec JSON --if-revision N",
        "arguments":[argument("project","project-file",true),argument("layer","raster-layer-or-@selection",true)],
        "options":[option("spec","single-dab-settings-json",true),option("if-revision","nonnegative-integer",true)],
        "read_only":true,"requires_revision":true,
        "examples":[r#"liris photo suggest-repair-corner corner.json image --spec '{"points":[[42.5,37.5]],"size":16,"context_padding":32}' --if-revision 2"#],
        "behavior":"Analyze surrounding source pixels for two contrasting straight edges. Reports declined with a reason or returns a prevalidated guided-corner change and source-pixel support diagnostics. Inspect the three points and review the candidate repair before explicitly applying it with the returned revision. The command never writes the project.",
        "limits":"One marked dab, 4–32 source pixels in diameter, with context padding of 32–64 source pixels and optional protected_rects. It seeks a single opaque two-tone corner with clean support all around. Curves, clutter, weak edges and ambiguous geometry may decline. There is no automatic damage identification.",
    })
}

pub(crate) fn run(args: &[String]) -> Result<Option<Value>> {
    let [project, id, flags @ ..] = args else {
        return Err("Provide PROJECT and LAYER".into());
    };
    if flags.len() != 4 {
        return Err("Supply --spec JSON and --if-revision N".into());
    }
    let mut spec = None;
    let mut revision = None;
    for pair in flags.chunks_exact(2) {
        match pair[0].as_str() {
            "--spec" if spec.is_none() => spec = Some(pair[1].as_str()),
            "--if-revision" if revision.is_none() => {
                revision = Some(pair[1].parse::<u64>().map_err(|_| "Invalid revision")?);
            }
            _ => return Err("Supply --spec and --if-revision once each".into()),
        }
    }
    let revision = revision.ok_or("--if-revision is required")?;
    let spec = spec.ok_or("--spec is required")?;
    if spec.len() > 4096 {
        return Err("Corner suggestion settings exceed 4 KiB".into());
    }
    let mut change: Value =
        serde_json::from_str(spec).map_err(|error| format!("Invalid spot settings: {error}"))?;
    let fields = change
        .as_object_mut()
        .ok_or("Expected spot settings as a JSON object")?;
    if fields.contains_key("id") || fields.contains_key("op") {
        return Err(
            "Supply the layer as a command argument, without an id or op in the spot settings"
                .into(),
        );
    }
    fields.insert("id".into(), json!(id));
    fields.insert("op".into(), json!("suggest_photo_corner"));
    let snapshot = ProjectFile::new(project)
        .read()
        .map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let mut report = snapshot.document.suggest_photo_repair_corner(change)?;
    report["revision"] = json!(revision);
    Ok(Some(report))
}
