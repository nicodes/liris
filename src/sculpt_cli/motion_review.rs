use std::path::Path;

use liris::{
    MAX_MOTION_REVIEW_CELL_SIDE, MAX_MOTION_REVIEW_PIXELS, MAX_MOTION_REVIEW_SAMPLES,
    SculptMotionReviewOptions, Snapshot,
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["inspect-motion-sheet", "render-motion-sheet"];
pub(crate) const MAX_SPEC_BYTES: usize = 4096;

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let output = verb == "render-motion-sheet";
    let spec = json!({"camera":"Turntable","from":0,"to":24,"samples":7,"columns":4,"width":192,"height":144,"view":"material"});
    let target = if output { " sheet.png" } else { "" };
    let mut arguments = vec![argument("project", "project-file", true)];
    if output {
        arguments.push(argument("output", "new-png-with-json-sidecar", true));
    }
    Some(json!({
        "verb":verb,
        "syntax":format!("liris sculpt {verb} PROJECT{} --spec JSON|- --if-revision N",if output {" OUTPUT.png"} else {""}),
        "arguments":arguments,
        "options":[option("spec","motion-review-json-or-stdin",true),option("if-revision","nonnegative-integer",true)],
        "requires_revision":true,
        "examples":[format!("liris sculpt {verb} stage.json{target} --spec '{spec}' --if-revision 4")],
        "spec_example":spec,
        "behavior":"Sample a saved camera on the inclusive timeline range. Use the existing native transparent shaded, material, or wireframe renderer at the cell size. Every cell contains unchanged pixels from its sampled frame.",
        "sampling":"Evenly sample including both endpoints. The sample count decreases for a short range rather than repeating frames. Request at least two samples for a multiframe range.",
        "report":"Cell boxes are [x,y,width,height] in the sheet. Visible alpha bounds use the same format within each cell. Empty alpha yields null. Edge touches can indicate possible clipping. Timestamps are exact rational seconds from the project start.",
        "limits":{"samples":MAX_MOTION_REVIEW_SAMPLES,"columns":8,"cell_side":MAX_MOTION_REVIEW_CELL_SIDE,"sheet_pixels":MAX_MOTION_REVIEW_PIXELS},
        "export":if output {"Creates the lossless image and matching JSON sidecar without replacing existing files."}
            else {"Returns the same pixel-derived JSON report without writing files."},
    }))
}

pub(crate) fn run(
    snapshot: &Snapshot,
    verb: &str,
    args: &[String],
    expected: Option<u64>,
) -> Result<Option<Value>> {
    if expected.is_none() {
        return Err("Sculpt motion review requires --if-revision.".into());
    }
    let (target, source) = match (verb, args) {
        ("inspect-motion-sheet", [flag, source]) if flag == "--spec" => (None, source),
        ("render-motion-sheet", [target, flag, source]) if flag == "--spec" => {
            (Some(target), source)
        }
        _ => return Err(format!("Invalid {verb} arguments. Use --spec JSON or -.")),
    };
    let data = if source == "-" {
        crate::read_source(source, MAX_SPEC_BYTES, "Sculpt motion review")?
    } else {
        if source.len() > MAX_SPEC_BYTES {
            return Err("Sculpt motion review settings exceed 4 KiB.".into());
        }
        source.as_bytes().to_vec()
    };
    let options: SculptMotionReviewOptions = serde_json::from_slice(&data)
        .map_err(|error| format!("Invalid Sculpt motion review settings: {error}"))?;
    let report = if let Some(target) = target {
        snapshot
            .write_sculpt_motion_review(Path::new(target), &options)
            .map_err(|error| error.to_string())?
    } else {
        snapshot.sculpt_motion_review(&options, || false)?.report
    };
    serde_json::to_value(report)
        .map(Some)
        .map_err(|error| error.to_string())
}
