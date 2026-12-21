use std::path::Path;

use liris::{ProjectError, ProjectFile, PublicationBookletOptions};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(super) const VERBS: &[&str] = &["preview-booklet", "export-booklet"];

pub(super) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let export = verb == "export-booklet";
    let mut arguments = vec![argument("project", "project-file", true)];
    let (output, example) = if export {
        arguments.push(argument("output", "pdf-file-or-stdout", true));
        (" OUTPUT.pdf|-", " booklet.pdf")
    } else {
        ("", "")
    };
    Some(json!({
        "verb":verb,
        "syntax":format!("liris canvas {verb} PROJECT{output} [--type saddle-stitch|two-up-consecutive] [--space-between PT] [--scale 1|2|3] [--allow-overset BOOL] --if-revision N"),
        "arguments":arguments,
        "options":[option("type","saddle-stitch|two-up-consecutive",false),option("space-between","finite-points",false),
            option("scale","integer-1-through-3",false), option("allow-overset","true|false",false),
            option("if-revision","nonnegative-integer",true)],
        "behavior":"Lay out saved publication pages into two slots per PDF page. Saddle stitch is the default and pads to a multiple of four, alternating sheet fronts and backs. Consecutive uses pairs in reading order and pads an odd final pair. PDF uses actual trim sizes and lossless RGB artwork. Preview reports left/right IDs, padding and overset.",
        "limits":"Uniform saved publication pages only. Nonpositive space between slots becomes zero. Gutter is capped at 10000 pt. Scale defaults to 2 (192 ppi). Overset requires explicit opt-in to export. Output files must end in .pdf and are never overwritten. Imposition makes no assumptions about the print device or duplex settings.",
        "examples":[format!("liris canvas {verb} field-guide.json{example} --type saddle-stitch --space-between 12.5 --if-revision 7")],
        "route":"GET [PROJECT_PREFIX]/publication-booklet[.pdf]?revision=N[&type=saddle-stitch|two-up-consecutive&space_between=PT&scale=N&allow_overset=BOOL]",
    }))
}

pub(super) fn run(project: &ProjectFile, verb: &str, args: &[String]) -> Result<Option<Value>> {
    let (output, flags) = if verb == "export-booklet" {
        let (output, flags) = args
            .split_first()
            .ok_or("Provide OUTPUT.pdf or - for stdout")?;
        (Some(output.as_str()), flags)
    } else {
        (None, args)
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Provide a value for each booklet option".into());
    }
    let mut options = PublicationBookletOptions::default();
    let mut revision = None;
    let mut seen = std::collections::HashSet::new();
    for pair in flags.chunks_exact(2) {
        let (flag, value) = (pair[0].as_str(), pair[1].as_str());
        if !seen.insert(flag) {
            return Err(format!("Repeated booklet option {flag}"));
        }
        match flag {
            "--type" => {
                options.kind = serde_json::from_value(json!(value))
                    .map_err(|_| "Booklet type must be saddle-stitch or two-up-consecutive")?
            }
            "--space-between" => {
                options.space_between_pt = value
                    .parse()
                    .map_err(|_| "Expected numeric booklet spacing in points")?
            }
            "--scale" => {
                options.scale = value
                    .parse()
                    .map_err(|_| "Expected booklet scale 1, 2 or 3")?
            }
            "--allow-overset" => {
                options.allow_overset = value
                    .parse()
                    .map_err(|_| "--allow-overset requires true or false")?
            }
            "--if-revision" => {
                revision = Some(
                    value
                        .parse::<u64>()
                        .map_err(|_| "Expected a nonnegative revision")?,
                )
            }
            _ => return Err(format!("Unexpected booklet option {flag}")),
        }
    }
    let revision = revision.ok_or("Booklet review and export require --if-revision")?;
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    match output {
        None => {
            let report = snapshot.document.preview_publication_booklet(options)?;
            Ok(Some(json!({"revision":revision,"report":report})))
        }
        Some("-") => {
            let (pdf, report) = snapshot
                .document
                .export_publication_booklet(options, || false)?;
            if report.overset.any() {
                crate::diagnostic(
                    json!({"warning":"booklet omits overset content","overset":report.overset}),
                );
            }
            crate::write_binary_stdout(&pdf)
        }
        Some(output) => {
            let path = Path::new(output);
            if !path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
            {
                return Err("Booklet output requires a .pdf extension".into());
            }
            let (bytes, report) = snapshot
                .write_publication_booklet(path, options)
                .map_err(|error| error.to_string())?;
            Ok(Some(
                json!({"revision":revision,"output":output,"bytes":bytes,"report":report}),
            ))
        }
    }
}
