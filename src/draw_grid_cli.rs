use std::collections::BTreeMap;

use liris::{
    EditBatch, MAX_DRAW_GRID_AXIS, MAX_DRAW_GRID_CELLS, ProjectEdit, ProjectError, ProjectFile,
};
use serde_json::{Value, json};

use crate::{Result, argument, finite_number, option};

pub(crate) const VERBS: &[&str] = &["preview-split-grid", "split-grid"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let edit = json!({"id":"panel","rows":2,"columns":3,"row_gutter":6,"column_gutter":4,"prefix":"ticket"});
    Some(json!({
        "verb":verb,
        "syntax":format!("liris draw {verb} PROJECT ID --rows N --columns N [--row-gutter PX] [--column-gutter PX] [--prefix ID] --if-revision N"),
        "arguments":[argument("project","project-file",true),argument("id","rectangle-id-or-@selection",true)],
        "options":[option("rows","positive-integer",true),option("columns","positive-integer",true),
            option("row-gutter","nonnegative-document-pixels",false),option("column-gutter","nonnegative-document-pixels",false),
            option("prefix","layer-id-prefix",false),option("if-revision","nonnegative-integer",true)],
        "requires_revision":true,
        "behavior":"Divide one rectangle into equal editable rectangles inside its original geometry bounds. Apply replaces the original at its existing stack position and selects the first cell. Cells keep solid paint, stroke and opacity. A stroke can extend into a gutter.",
        "scope":"One visible, unlocked, untransformed top-level rectangle without rounded corners, effects, animation or protected references. Default gutters are zero.",
        "limits":{"rows_or_columns":MAX_DRAW_GRID_AXIS,"cells":MAX_DRAW_GRID_CELLS,"minimum_cell_dimension_px":1},
        "ids":"Use PREFIX-rROW-cCOLUMN, with row and column numbers starting at 1. The default prefix is the source ID followed by -grid. Conflicting IDs require another prefix.",
        "examples":[format!("liris draw {verb} page.json panel --rows 2 --columns 3 --row-gutter 6 --column-gutter 4 --prefix ticket --if-revision 3")],
        "batch_example":[{"op":"split_draw_grid","edit":edit}],
    }))
}

pub(crate) fn run(project: &ProjectFile, verb: &str, args: &[String]) -> Result<Option<Value>> {
    let (id, flags) = args
        .split_first()
        .ok_or("Provide a rectangle ID or @selection.")?;
    let mut pairs = flags.chunks_exact(2);
    if !pairs.remainder().is_empty() {
        return Err("Grid split flags require values.".into());
    }
    let mut options = BTreeMap::new();
    for pair in &mut pairs {
        if options.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("Repeated grid split option {:?}.", pair[0]));
        }
    }
    let rows = options
        .remove("--rows")
        .ok_or("Specify --rows.")?
        .parse::<usize>()
        .map_err(|_| "Invalid grid row count.")?;
    let columns = options
        .remove("--columns")
        .ok_or("Specify --columns.")?
        .parse::<usize>()
        .map_err(|_| "Invalid grid column count.")?;
    let gutter = |options: &mut BTreeMap<&str, &str>, name| {
        options
            .remove(name)
            .map_or(Ok(0.0), |text| finite_number(text, name))
    };
    let row_gutter = gutter(&mut options, "--row-gutter")?;
    let column_gutter = gutter(&mut options, "--column-gutter")?;
    let prefix = options.remove("--prefix");
    let revision = options
        .remove("--if-revision")
        .ok_or("Specify --if-revision.")?
        .parse::<u64>()
        .map_err(|_| "Invalid revision.")?;
    if let Some(flag) = options.keys().next() {
        return Err(format!("Unknown grid split option {flag}."));
    }
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let change = json!({"op":"split_draw_grid","edit":{
        "id":id,"rows":rows,"columns":columns,"row_gutter":row_gutter,"column_gutter":column_gutter,"prefix":prefix,
    }});
    let plan = snapshot.document.preview_edit(change.clone())?;
    let revision = if verb == "split-grid" {
        let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
        project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
            .revision
    } else {
        revision
    };
    Ok(Some(json!({"action":verb,"revision":revision,"grid":plan})))
}
