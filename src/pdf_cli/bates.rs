use std::path::{Path, PathBuf};

use liris::pdf_bates::{
    BatesInput, BatesSettings, check_bates_destination, preview_bates_set, write_bates_set,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option, read_source};

pub(super) const PREVIEW: &str = "preview-pdf-bates";
pub(super) const EXPORT: &str = "export-pdf-bates";
const MAX_REQUEST: usize = 16 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    settings: BatesSettings,
    documents: Vec<Input>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    project: PathBuf,
    revision: u64,
    output: String,
}

pub(super) fn describe(verb: &str) -> Option<Value> {
    let file = argument("manifest", "local-bates-request-json-or-stdin", true);
    let (syntax, arguments, options) = match verb {
        PREVIEW => (
            "MANIFEST.json|- [--output OUTPUT.zip]",
            vec![file],
            vec![option("output", "new-zip-file", false)],
        ),
        EXPORT => (
            "MANIFEST.json|- OUTPUT.zip",
            vec![file, argument("output", "new-zip-file", true)],
            vec![],
        ),
        _ => return None,
    };
    Some(json!({
        "verb":verb,"syntax":format!("liris docs {verb} {syntax}"),"arguments":arguments,"options":options,
        "request_example":{"settings":{"prefix":"REC-","start":7,"digits":4},
            "documents":[{"project":"evidence-a.json","revision":2,"output":"evidence-a.pdf"},
                         {"project":"evidence-b.json","revision":0,"output":"evidence-b.pdf"}]},
        "examples":[format!("liris docs {verb} set.json{}", if verb==EXPORT { " numbered.zip" } else { " --output numbered.zip" })],
        "scope":"Use 2–16 different saved PDF projects in manifest order. Each committed revision is required. Relative project paths resolve from the manifest directory, or the working directory for stdin. Stamps are visible, searchable, and continue in saved page order.",
        "output":"Preview writes no output. Export creates one new ZIP with separate numbered PDFs and inclusive ranges in manifest.json. Output paths and entry names must be distinct. Existing files and source projects are protected. Pending redactions and unsupported streaming PDF page state are refused."
    }))
}

pub(super) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let (file, target) = match (verb, args) {
        (PREVIEW, [file]) => (file, None),
        (PREVIEW, [file, flag, output]) if flag == "--output" => (file, Some(Path::new(output))),
        (EXPORT, [file, output]) => (file, Some(Path::new(output))),
        _ => return Err(format!("Run liris docs describe {verb} for arguments")),
    };
    if let Some(target) = target {
        check_bates_destination(target).map_err(|error| error.to_string())?;
    }
    let bytes = read_source(file, MAX_REQUEST, "Bates manifest")?;
    let request: Request = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    let folder = if file == "-" {
        Path::new(".")
    } else {
        Path::new(file).parent().unwrap_or(Path::new("."))
    };
    let inputs = request
        .documents
        .into_iter()
        .map(|item| BatesInput {
            project: folder.join(item.project),
            revision: item.revision,
            output: item.output,
        })
        .collect::<Vec<_>>();
    let plan = if verb == EXPORT {
        write_bates_set(target.expect("checked output"), &request.settings, &inputs)
    } else {
        preview_bates_set(&request.settings, &inputs)
    }
    .map_err(|error| error.to_string())?;
    let mut report = serde_json::to_value(plan).map_err(|error| error.to_string())?;
    if verb == EXPORT {
        report["output"] = json!(target);
    }
    Ok(Some(report))
}
