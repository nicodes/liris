use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read},
    path::Path,
};

use liris::{
    ProjectEdit, ProjectError, ProjectFile,
    inspection::{self, CaptureMode, Evidence, HypothesisEdit, Tolerance},
};
use serde_json::{Value, json};

use crate::Result;

const VERBS: &[&str] = &[
    "sample",
    "capture",
    "inspect",
    "edit-hypothesis",
    "handoff",
    "verify",
    "compare-images",
];

pub(crate) fn help() -> Value {
    json!({
        "usage":"liris inspect-app VERB",
        "commands": VERBS,
        "discover":"liris inspect-app describe VERB",
        "example_payload":"liris inspect-app sample",
        "scope":"Capture manually approved observations and inline screenshots from an owned local sample. Record independent predictions and outcomes. Handoff packages contain plain data.",
    })
}

fn describe(verb: &str) -> Result<Value> {
    let (syntax, example, note) = match verb {
        "sample" => (
            "sample",
            "liris inspect-app sample > observation.json",
            "Write a complete version 1 observation file with inline PNGs.",
        ),
        "capture" => (
            "capture PROJECT INPUT.json|- --approve-owned true [--mode new|append|replace] [--if-revision N]",
            "liris inspect-app capture project.json observation.json --approve-owned true --if-revision 0",
            "New creates the first capture, append preserves scope and unique IDs, replace overwrites the saved capture. Append and replace require an expected revision.",
        ),
        "inspect" => (
            "inspect PROJECT [--if-revision N]",
            "liris inspect-app inspect project.json",
            "Read saved observations, hypotheses and SHA-256 screenshot metadata.",
        ),
        "edit-hypothesis" => (
            "edit-hypothesis PROJECT EDIT_JSON|- --if-revision N",
            r#"liris inspect-app edit-hypothesis project.json '{"action":"add","id":"waiting","prediction":"The card begins in Waiting.","observations":["open"]}' --if-revision 1"#,
            "Add or update a saved plain-text prediction and outcome. Observation IDs must come from the saved owned capture. Updates preserve fields you omit.",
        ),
        "handoff" => (
            "handoff PROJECT OUTPUT.zip|- [--if-revision N]",
            "liris inspect-app handoff project.json review.zip --if-revision 1",
            "Package a task manifest and referenced PNGs for an external agent.",
        ),
        "compare-images" => (
            "compare-images PROJECT BASELINE COMPARISON --if-revision N [--channel-tolerance N] [--pixel-tolerance N] [--output json|png]",
            "liris inspect-app compare-images project.json open review --if-revision 1 --channel-tolerance 2",
            "Compare two saved screenshots from explicitly approved observations in the same local capture.",
        ),
        "verify" => (
            "verify PROJECT CANDIDATE.json|- [--if-revision N] [--channel-tolerance N] [--pixel-tolerance N]",
            "liris inspect-app verify project.json candidate.json --if-revision 1",
            "Read a JSON report with a passed boolean. Tolerances default to exact. Channel error is measured on premultiplied RGBA; pixel tolerance is a count per screenshot.",
        ),
        _ => return Err(format!("unknown inspect-app verb {verb:?}")),
    };
    let mut description = json!({"verb":verb,"usage":format!("liris inspect-app {syntax}"),"examples":[example],"scope":note});
    if verb == "compare-images" {
        description["arguments"] = json!([
            crate::argument("project", "project-file", true),
            crate::argument("baseline", "saved-screenshot-observation-id", true),
            crate::argument("comparison", "saved-screenshot-observation-id", true)
        ]);
        description["options"] = json!([
            crate::option("if-revision", "nonnegative-integer", true),
            crate::option("channel-tolerance", "integer-0-to-255", false),
            crate::option("pixel-tolerance", "integer-0-to-2073600", false),
            crate::option("output", "json|png", false)
        ]);
        description["read_only"] = json!(true);
        description["pixel_rule"] = json!(
            "Premultiply sRGB byte values with alpha and round to the nearest byte. Include alpha in maximum channel error. Count pixels strictly exceeding the channel tolerance. A comparable image passes when this count is at most the pixel budget. Bounds are [left,top,right,bottom) in screenshot pixels."
        );
        description["image_output"] = json!(
            "PNG on stdout. The mask is transparent except for over-threshold pixels. Identical images produce a fully transparent mask. Unequal dimensions return JSON diagnostics and have no mask."
        );
    }
    if verb == "edit-hypothesis" {
        description["arguments"] = json!([
            {"name":"project","type":"project-file","required":true},
            {"name":"edit","type":"inspection-hypothesis-edit-json-or-stdin","required":true}
        ]);
        description["options"] =
            json!([{"name":"--if-revision","type":"nonnegative-integer","required":true}]);
        description["statuses"] = json!(["proposed", "testing", "recorded", "abandoned"]);
        description["limits"] = json!({"hypotheses":64,"observation_links_per_hypothesis":8,"prediction_bytes":600,"notes_bytes":2000,"outcome_bytes":2000});
        description["examples"].as_array_mut().expect("examples array").push(json!(
            r#"liris inspect-app edit-hypothesis project.json '{"action":"update","id":"waiting","status":"recorded","outcome":"The authored card began in Waiting."}' --if-revision 2"#
        ));
    }
    Ok(description)
}

pub(crate) fn run(args: &[String]) -> Result<Option<Value>> {
    match args {
        [] => return Ok(Some(help())),
        [verb] if matches!(verb.as_str(), "help" | "--help" | "-h") => return Ok(Some(help())),
        [command, verb] if command == "describe" => return describe(verb).map(Some),
        [verb, flag] if matches!(flag.as_str(), "--help" | "-h") => {
            return describe(verb).map(Some);
        }
        [verb] if verb == "sample" => return inspection::sample().map(Some),
        _ => {}
    }
    let [verb, path, args @ ..] = args else {
        return Err("run liris inspect-app help".into());
    };
    if verb == "compare-images" {
        return compare_images(path, args);
    }
    let uses_file = matches!(
        verb.as_str(),
        "capture" | "edit-hypothesis" | "handoff" | "verify"
    );
    if !uses_file && verb != "inspect" {
        return Err(format!("unknown inspect-app verb {verb:?}"));
    }
    let (file, args) = if uses_file {
        let Some((file, args)) = args.split_first() else {
            return Err("inspection command requires an input or output".into());
        };
        (file.as_str(), args)
    } else {
        ("", args)
    };
    let mut flags = parse_flags(args)?;
    let expected = parse::<u64>(flags.remove("--if-revision"), "revision")?;
    let project = ProjectFile::new(path);
    if verb == "capture" {
        let approved = flags.remove("--approve-owned") == Some("true");
        let mode = CaptureMode::parse(flags.remove("--mode").unwrap_or("new"))?;
        no_leftover(flags)?;
        if !approved {
            return Err("capture requires --approve-owned true for an owned local sample".into());
        }
        if mode != CaptureMode::New && expected.is_none() {
            return Err("append and replace require --if-revision".into());
        }
        let input = Box::new(read(file)?);
        let saved = project
            .update(
                expected,
                ProjectEdit::CaptureInspection(input, mode, approved),
            )
            .map_err(|error| error.to_string())?;
        let evidence = saved.document.inspection().expect("capture saves evidence");
        return Ok(Some(
            json!({"revision":saved.revision,"evidence":evidence.summary()?}),
        ));
    }
    if verb == "edit-hypothesis" {
        no_leftover(flags)?;
        let revision = expected.ok_or("editing a hypothesis requires --if-revision")?;
        let edit = if file == "-" {
            HypothesisEdit::read(&crate::read_source(
                "-",
                inspection::MAX_EDIT_BYTES,
                "inspection hypothesis edit",
            )?)?
        } else {
            HypothesisEdit::read(file.as_bytes())?
        };
        let snapshot = project
            .update(Some(revision), ProjectEdit::EditInspectionHypothesis(edit))
            .map_err(|error| error.to_string())?;
        return Ok(Some(json!({
            "revision":snapshot.revision,
            "evidence":snapshot.document.inspection().expect("hypothesis updates saved evidence").summary()?
        })));
    }
    let options = if verb == "verify" {
        tolerance(&mut flags)?
    } else {
        Tolerance::default()
    };
    no_leftover(flags)?;
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if expected.is_some_and(|pin| snapshot.revision != pin) {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let evidence = snapshot
        .document
        .inspection()
        .ok_or("no inspection evidence is saved")?;
    match verb.as_str() {
        "inspect" => Ok(Some(
            json!({"revision":snapshot.revision,"evidence":evidence.summary()?}),
        )),
        "handoff" if file == "-" => {
            crate::write_binary_stdout(&evidence.handoff(snapshot.revision)?)
        }
        "handoff" => {
            let path = Path::new(file);
            if !path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
            {
                return Err("inspection handoff requires a .zip filename or - for stdout".into());
            }
            let bytes = snapshot
                .write_inspection(path)
                .map_err(|error| error.to_string())?;
            Ok(Some(
                json!({"revision":snapshot.revision,"output":file,"bytes":bytes}),
            ))
        }
        "verify" => {
            let mut report = evidence.verify(&read(file)?, options)?;
            report["revision"] = json!(snapshot.revision);
            Ok(Some(report))
        }
        _ => Err("run liris inspect-app help".into()),
    }
}

fn compare_images(path: &str, args: &[String]) -> Result<Option<Value>> {
    let [baseline, comparison, args @ ..] = args else {
        return Err("Choose two saved screenshot observation IDs".into());
    };
    let mut flags = parse_flags(args)?;
    let revision = parse::<u64>(flags.remove("--if-revision"), "revision")?
        .ok_or("Comparing screenshots requires --if-revision")?;
    let output = flags.remove("--output").unwrap_or("json");
    if !matches!(output, "json" | "png") {
        return Err("Choose json or png output".into());
    }
    let tolerance = tolerance(&mut flags)?;
    no_leftover(flags)?;
    let snapshot = ProjectFile::new(path)
        .read()
        .map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let evidence = snapshot
        .document
        .inspection()
        .ok_or("no inspection evidence is saved")?;
    let result = evidence.compare_saved_images(baseline, comparison, tolerance, output == "png")?;
    if output == "png" {
        let png = result
            .png
            .ok_or("No difference mask for screenshots with unequal dimensions")?;
        crate::write_binary_stdout(&png)
    } else {
        Ok(Some(
            json!({"revision":revision,"comparison":result.report}),
        ))
    }
}

fn parse_flags(args: &[String]) -> Result<BTreeMap<&str, &str>> {
    let mut flags = BTreeMap::new();
    let mut pairs = args.chunks_exact(2);
    for pair in &mut pairs {
        if flags.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("duplicate inspection flag {:?}", pair[0]));
        }
    }
    if !pairs.remainder().is_empty() {
        return Err("inspection flags require values".into());
    }
    Ok(flags)
}

fn tolerance(flags: &mut BTreeMap<&str, &str>) -> Result<Tolerance> {
    Ok(Tolerance {
        channel: parse(flags.remove("--channel-tolerance"), "channel tolerance")?.unwrap_or(0),
        pixels: parse(flags.remove("--pixel-tolerance"), "pixel tolerance")?.unwrap_or(0),
    })
}

fn parse<T: std::str::FromStr>(value: Option<&str>, name: &str) -> Result<Option<T>> {
    value
        .map(|value| {
            value
                .parse()
                .map_err(|_| format!("invalid inspection {name}"))
        })
        .transpose()
}

fn no_leftover(flags: BTreeMap<&str, &str>) -> Result<()> {
    if let Some(flag) = flags.keys().next() {
        return Err(format!("unknown inspection flag {flag:?}"));
    }
    Ok(())
}

fn read(path: &str) -> Result<Evidence> {
    fn receive(source: impl Read) -> Result<Evidence> {
        let mut bytes = Vec::new();
        source
            .take(inspection::MAX_INPUT_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        Evidence::read(&bytes)
    }
    if path == "-" {
        return receive(io::stdin().lock());
    }
    if !std::fs::metadata(path)
        .map_err(|e| e.to_string())?
        .is_file()
    {
        return Err("inspection input must be a regular file or stdin".into());
    }
    receive(File::open(path).map_err(|e| e.to_string())?)
}
