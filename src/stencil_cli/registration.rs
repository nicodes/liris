use std::path::Path;

use liris::ProjectFile;
use serde_json::{Value, json};

use crate::{Result, argument, option, write_binary_stdout};

const INSPECT: &str = "inspect-stencil-registration";
const EXPORT: &str = "export-stencil-registration";
pub(super) const VERBS: &[&str] = &[INSPECT, EXPORT];

pub(super) fn scope() -> Value {
    json!({
        "purpose":"Print at 100% or actual size for manual alignment of the original stencil. The 12 mm inset and three printed marks are separate from production sheets.",
        "excludes":["kerf","automatic tiling","manual mats","device registration"],
        "units":"mm"
    })
}

pub(super) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let mut arguments = vec![argument("file", "project-file", true)];
    let destination = if verb == EXPORT {
        arguments.push(argument("output", "new-svg-file-or-stdout", true));
        " registration.svg"
    } else {
        ""
    };
    Some(json!({
        "syntax":format!("liris sculpt {verb} PROJECT{} --if-revision N", if verb == EXPORT { " SVG|-" } else { "" }),
        "verb":verb,"arguments":arguments,"options":[option("if-revision","nonnegative-integer",true)],
        "examples":[format!("liris sculpt {verb} stencil.json{destination} --if-revision 3")],
        "manual_registration":scope(),
    }))
}

pub(super) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let (project, output, revision) = match (verb, args) {
        (INSPECT, [project, flag, revision]) if flag == "--if-revision" => {
            (project, None, revision)
        }
        (EXPORT, [project, output, flag, revision]) if flag == "--if-revision" => {
            (project, Some(output), revision)
        }
        _ => {
            return Err(format!(
                "Supply a stencil project and required --if-revision. Run liris sculpt describe {verb}"
            ));
        }
    };
    let revision = revision
        .parse::<u64>()
        .map_err(|_| "--if-revision requires a nonnegative integer")?;
    let snapshot = super::pinned(&ProjectFile::new(project), Some(revision))?;
    let mut summary = snapshot.document.inspect_stencil_registration()?;
    summary["revision"] = json!(revision);
    if let Some(output) = output {
        if output == "-" {
            return write_binary_stdout(
                snapshot.document.export_stencil_registration()?.as_bytes(),
            );
        }
        let path = Path::new(output);
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
        {
            return Err("Manual registration export requires a new .svg destination or -".into());
        }
        summary["bytes"] = json!(
            snapshot
                .write_stencil_registration(path)
                .map_err(|error| error.to_string())?
        );
        summary["output"] = json!(output);
    }
    Ok(Some(summary))
}
