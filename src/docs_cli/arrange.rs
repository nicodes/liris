use liris::{
    EditBatch, ProjectEdit, ProjectError, ProjectFile, SlideArrangeTarget, SlideArrangement,
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-slide-arrangement", "apply-slide-arrangement"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    Some(json!({
        "verb":verb,
        "syntax":format!("liris docs {verb} PROJECT SLIDE --objects ID[,ID…] (--align left|right|center|top|middle|bottom | --distribute horizontal|vertical) --to selection|slide --if-revision N"),
        "arguments":[argument("project","project-file",true),argument("slide","stable-slide-id",true)],
        "options":[option("objects","comma-separated-slide-object-ids",true),
            option("align","left|right|center|top|middle|bottom",false),
            option("distribute","horizontal|vertical",false),
            option("to","selection|slide",true),option("if-revision","nonnegative-integer",true)],
        "behavior":"Align saved editable objects against the selected bounds or slide edges and centers. Distribution equalizes edge gaps, including negative gaps for overlap, sorting by leading edge and using object ID input order for ties. With 1 or 2 objects, distribution uses the slide. Return exact native before/after bounds, effective target and changed count. Apply saves one Undo.",
        "limits":"1–32 pictures, rectangles, charts or tables in one slide. An object must stay within the 960 × 540 point page. Text placeholders, master artwork, and media clips are separate from editable objects. Apply refuses an unchanged arrangement.",
        "examples":[format!("liris docs {verb} deck.json north --objects logo,chart,last --distribute horizontal --to selection --if-revision 7")],
        "batch_example":[{"op":"arrange_slide_objects","slide":"north","objects":["logo","chart","last"],"operation":{"kind":"distribute","axis":"horizontal"},"target":"selection"}],
        "route":"GET [PROJECT_PREFIX]/slide-arrangement?revision=N&slide=ID&objects=ID,ID&to=selection|slide&align=EDGE or distribute=AXIS",
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, slide, flags @ ..] = args else {
        return Err("Provide PROJECT and SLIDE".into());
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Provide a value for each slide arrangement option".into());
    }
    let mut objects = None;
    let mut operation: Option<SlideArrangement> = None;
    let mut target: Option<SlideArrangeTarget> = None;
    let mut expected = None;
    for pair in flags.chunks_exact(2) {
        let value = &pair[1];
        match pair[0].as_str() {
            "--objects" if objects.is_none() && value.len() <= 4096 => {
                objects = Some(value.split(',').map(str::to_owned).collect::<Vec<_>>());
            }
            "--align" if operation.is_none() => {
                operation = Some(
                    serde_json::from_value(json!({"kind":"align","edge":value}))
                        .map_err(|_| "Expected an alignment edge")?,
                );
            }
            "--distribute" if operation.is_none() => {
                operation = Some(
                    serde_json::from_value(json!({"kind":"distribute","axis":value}))
                        .map_err(|_| "Expected horizontal or vertical distribution")?,
                );
            }
            "--to" if target.is_none() => {
                target = Some(
                    serde_json::from_value(json!(value))
                        .map_err(|_| "Expected --to slide or selection")?,
                );
            }
            "--if-revision" if expected.is_none() => {
                expected = Some(
                    value
                        .parse::<u64>()
                        .map_err(|_| "Expected a nonnegative revision")?,
                );
            }
            flag => return Err(format!("Unexpected, repeated, or oversized option {flag}")),
        }
    }
    let objects = objects.ok_or("Provide --objects ID,ID")?;
    let operation = operation.ok_or("Provide --align or --distribute")?;
    let target = target.ok_or("Provide --to selection or slide")?;
    let expected = expected.ok_or("Slide arrangement requires --if-revision")?;
    let file = ProjectFile::new(file);
    let snapshot = file.read().map_err(|error| error.to_string())?;
    if snapshot.revision != expected {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let plan = snapshot
        .document
        .preview_slide_arrangement(slide, &objects, operation, target)?;
    let revision = if verb == VERBS[1] {
        let edit = EditBatch::try_from(vec![json!({
            "op":"arrange_slide_objects","slide":slide,"objects":objects,"operation":operation,"target":target,
        })]).map_err(|error| error.to_string())?;
        file.update(Some(expected), ProjectEdit::Batch(edit))
            .map_err(|error| error.to_string())?
            .revision
    } else {
        expected
    };
    Ok(Some(json!({"revision":revision,"plan":plan})))
}
