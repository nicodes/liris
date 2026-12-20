use std::io::{self, Read};
use std::path::Path;

use liris::{ProjectFile, StencilPrintProofSpec};
use serde_json::{Value, json};

use crate::{Result, argument, option, write_binary_stdout};

const INSPECT: &str = "read-stencil-print-proof";
const EXPORT: &str = "export-stencil-print-proof";
pub(super) const VERBS: &[&str] = &[INSPECT, EXPORT];
pub(crate) const MAX_SPEC_BYTES: usize = 128 * 1024;

pub(super) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let mut arguments = vec![argument("file", "project-file", true)];
    let destination = if verb == EXPORT {
        arguments.push(argument("output", "new-png-file-or-stdout", true));
        " proof.png"
    } else {
        ""
    };
    let output = if verb == EXPORT { " PNG|-" } else { "" };
    Some(json!({
        "syntax":format!("liris sculpt {verb} PROJECT{output} --spec JSON|- --if-revision N"),
        "verb":verb,"arguments":arguments,
        "options":[option("spec","print-proof-json-or-stdin",true), option("if-revision","nonnegative-integer",true)],
        "examples":[format!("liris sculpt {verb} stencil.json{destination} --spec '{{\"paper\":\"letter\",\"dpi\":50,\"bleed_mm\":1.4,\"marks\":true,\"default_color\":\"#984621\"}}' --if-revision 1")],
        "print_proof":{
            "paper":["letter","a4"],"dpi":[50,300],"bleed_mm":[0,5],"margin_mm":4,
            "origin_mm":"Optional [x,y] of the saved sheet, measured from the top left of the physical page. Omit to center.",
            "colors":"Optional [{piece,color}] overrides; get piece IDs from read-stencil. Colors are opaque #RRGGBB.",
            "defaults":{"bleed_mm":0,"marks":false,"default_color":"#222222","colors":[]},
            "scope":"Source artwork at actual size. No kerf, tiling, re-packing, device alignment, or printing. Optional bleed may bridge narrow gaps or shrink holes. Marks are for manual review."
        }
    }))
}

pub(super) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let (project, output, spec, revision) = match (verb, args) {
        (INSPECT, [project, spec_flag, spec, rev_flag, revision])
            if spec_flag == "--spec" && rev_flag == "--if-revision" =>
        {
            (project, None, spec, revision)
        }
        (EXPORT, [project, output, spec_flag, spec, rev_flag, revision])
            if spec_flag == "--spec" && rev_flag == "--if-revision" =>
        {
            (project, Some(output), spec, revision)
        }
        _ => {
            return Err(format!(
                "Supply a project, --spec and --if-revision. Run liris sculpt describe {verb}"
            ));
        }
    };
    let revision = revision
        .parse::<u64>()
        .map_err(|_| "--if-revision requires a nonnegative integer")?;
    let project = ProjectFile::new(project);
    let snapshot = super::pinned(&project, Some(revision))?;
    let mut stdin = Vec::new();
    let bytes = if spec == "-" {
        io::stdin()
            .lock()
            .take(MAX_SPEC_BYTES as u64 + 1)
            .read_to_end(&mut stdin)
            .map_err(|error| format!("Cannot read print proof options: {error}"))?;
        stdin.as_slice()
    } else {
        spec.as_bytes()
    };
    if bytes.len() > MAX_SPEC_BYTES {
        return Err("Print proof options exceed 128 KiB".into());
    }
    let spec: StencilPrintProofSpec = serde_json::from_slice(bytes)
        .map_err(|error| format!("Invalid print proof options: {error}"))?;
    let mut summary = if let Some(output) = output {
        if output != "-"
            && !Path::new(output)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
        {
            return Err("Print proof requires a new .png destination or -".into());
        }
        let (mut review, png) = snapshot.document.export_stencil_print_proof(&spec)?;
        if output == "-" {
            super::pinned(&project, Some(revision))?;
            return write_binary_stdout(&png);
        }
        project
            .write_stencil_print_proof(revision, Path::new(output), &png)
            .map_err(|error| error.to_string())?;
        review["bytes"] = json!(png.len());
        review["output"] = json!(output);
        review
    } else {
        snapshot.document.inspect_stencil_print_proof(&spec)?
    };
    summary["revision"] = json!(revision);
    Ok(Some(summary))
}
