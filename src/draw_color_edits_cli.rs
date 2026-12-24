use liris::{DrawColorEdit, EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-color-edit", "edit-colors"];

pub(crate) fn describe(verb: &str) -> Value {
    let edit = json!({"ids":["badge","caption-outline"],"fill":true,"stroke":false,
        "operation":{"kind":"balance","red":21,"green":-13,"blue":4}});
    let blend_example = format!(
        r#"liris draw {verb} poster.json --spec '{{"ids":["left","middle","right"],"fill":true,"stroke":false,"operation":{{"kind":"blend","direction":"horizontal"}}}}' --if-revision 4"#
    );
    let group_example = format!(
        r#"liris draw {verb} poster.json --spec '{{"ids":["left","motifs","right"],"fill":true,"stroke":false,"operation":{{"kind":"blend","direction":"horizontal","expand_groups":true}}}}' --if-revision 4"#
    );
    json!({
        "verb":verb,"syntax":format!("liris draw {verb} PROJECT --spec JSON --if-revision N"),
        "arguments":[argument("project","project-file",true)],
        "options":[option("spec","literal-solid-color-edit-json",true),option("if-revision","nonnegative-integer",true)],
        "requires_revision":true,"read_only":verb==VERBS[0],
        "examples":[format!("liris draw {verb} poster.json --spec '{edit}' --if-revision 4"),blend_example,group_example],
        "operation_examples":[{"kind":"balance","red":21,"green":-13,"blue":4},
            {"kind":"saturate","intensity":-30},{"kind":"invert"},{"kind":"grayscale"},
            {"kind":"blend","direction":"front-to-back"},{"kind":"blend","direction":"horizontal"},{"kind":"blend","direction":"vertical"}],
        "blend":"To blend, set fill true and stroke false. Select at least three ordinary solid-filled shapes. Preserve the two endpoint fills. Interpolate the rest by their rank in front-to-back paint order, left-to-right world-space geometry centers, or top-to-bottom centers. Equal centers use back-to-front paint order. Spacing, selection order and strokes are independent.",
        "behavior":"Preview exact before and after sRGB literals for up to 128 named objects. Fill and stroke are independent. RGB balance adds the signed percentage of the 8-bit range to each channel. Saturation keeps HSV value; grayscale uses weighted RGB luma. Apply eligible changes together in one Undo step.",
        "group_blend":"For a blend only, set operation.expand_groups to true to include eligible descendants of selected ordinary groups. The preview lists traversed and skipped groups. Duplicate descendant selections count once. Hidden, locked and protected art is preserved. The default treats groups as skipped targets. Expansion is bounded to 128 leaf objects and 256 visited objects.",
        "scope":"Literal solid paints on ordinary rectangles, ellipses and paths. Locked, hidden, linked, empty and special paints or objects are reported and preserved. Groups require opt-in expansion for blends. Opacity, geometry, stroke width and other artwork stay unchanged.",
    })
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [path, flags @ ..] = args else {
        return Err("Provide a Draw project and options".into());
    };
    if let Some(flag) = flags
        .iter()
        .step_by(2)
        .find(|flag| !matches!(flag.as_str(), "--spec" | "--if-revision"))
    {
        return Err(format!(
            "Unknown option {flag}. This command has --spec and --if-revision"
        ));
    }
    if flags.len() != 4 {
        return Err("Provide --spec JSON and --if-revision N".into());
    }
    let mut spec = None;
    let mut revision = None;
    for flag in flags.chunks_exact(2) {
        match flag[0].as_str() {
            "--spec" if spec.is_none() => spec = Some(&flag[1]),
            "--if-revision" if revision.is_none() => {
                revision = Some(flag[1].parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            _ => return Err("Provide --spec and --if-revision once each".into()),
        }
    }
    let revision = revision.ok_or("--if-revision is required")?;
    let spec = spec.ok_or("--spec is required")?;
    if spec.len() > 32_768 {
        return Err("Draw color edit specification exceeds 32 KiB".into());
    }
    let edit: DrawColorEdit =
        serde_json::from_str(spec).map_err(|error| format!("Invalid Draw color edit: {error}"))?;
    let project = ProjectFile::new(path);
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let review = snapshot.document.preview_draw_color_edit(&edit)?;
    let revision = if verb == VERBS[0] {
        revision
    } else {
        let change = json!({"op":"edit_draw_colors","edit":edit});
        let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
        project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
            .revision
    };
    Ok(Some(json!({"revision":revision,"review":review})))
}
