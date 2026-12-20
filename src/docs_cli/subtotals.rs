use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-group-subtotals", "group-subtotals"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    Some(json!({
        "verb":verb,
        "syntax":format!("liris docs {verb} PROJECT SHEET RANGE --id ID --name NAME --group COLUMN --column COLUMN [--column COLUMN …] [--mode N] [--header] --if-revision N"),
        "arguments":[argument("project","project-file",true),argument("sheet","sheet-id",true),
            argument("range","a1-worksheet-range",true)],
        "options":[option("id","new-sheet-id",true),option("name","new-sheet-name",true),
            option("group","worksheet-column",true),option("column","worksheet-column (repeatable)",true),
            option("mode","subtotal-mode (default 9)",false),option("header","boolean",false),
            option("if-revision","nonnegative-integer",true)],
        "behavior":"Create a separate editable outline worksheet. Each run of matching nonblank group values gets a subtotal and a grand total. Linked detail cells follow their original source addresses; source workbook inputs remain in place. Preview gives each source span, new detail span and calculated summary.",
        "limits":"Up to 4,096 output cells and eight subtotal columns. Grouping is a snapshot, and changing group keys does not regroup. Source visibility does not affect totals. SUBTOTAL(1/2/4/5/9) ignores filtered rows; modes 101/102/104/105/109 also ignore independently hidden rows. Direct nested SUBTOTAL cells are ignored. Supports direct worksheet references only. Outlines and row flags round trip in XLSX.",
        "examples":[format!("liris docs {verb} stock.json sheet-1 A1:B5 --id totals --name 'Zone totals' --group A --column B --header --if-revision 0")],
        "batch_example":[{"op":"group_subtotals","sheet":"sheet-1","range":"A1:B5","id":"totals",
                          "name":"Zone totals","group_by":"A","columns":["B"],"header":true,"mode":9}],
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, sheet, range, rest @ ..] = args else {
        return Err("Provide PROJECT SHEET RANGE and the report definition flags".into());
    };
    let mut options = std::collections::BTreeMap::new();
    let mut columns = Vec::new();
    let mut header = false;
    let mut rest = rest.iter();
    while let Some(flag) = rest.next() {
        match flag.as_str() {
            "--header" if !header => header = true,
            "--column" if columns.len() < 8 => {
                columns.push(rest.next().ok_or("Use --column LETTERS")?)
            }
            "--id" | "--name" | "--group" | "--mode" | "--if-revision"
                if !options.contains_key(flag.as_str()) =>
            {
                options.insert(
                    flag.as_str(),
                    rest.next()
                        .ok_or_else(|| format!("Missing value for {flag}"))?,
                );
            }
            _ => {
                return Err(format!(
                    "Unknown, duplicate or excessive subtotal option {flag}"
                ));
            }
        }
    }
    let required = |key: &str| {
        options
            .get(key)
            .copied()
            .ok_or_else(|| format!("Specify {key}"))
    };
    let id = required("--id")?;
    let name = required("--name")?;
    let group_by = required("--group")?;
    let mode = options
        .get("--mode")
        .map(|value| value.parse::<u32>())
        .transpose()
        .map_err(|_| "Invalid subtotal mode")?
        .unwrap_or(9);
    let revision = required("--if-revision")?
        .parse::<u64>()
        .map_err(|_| "Invalid revision")?;
    let project = ProjectFile::new(file);
    let before = project.read().map_err(|error| error.to_string())?;
    if before.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: before.revision,
        }
        .to_string());
    }
    let mut request = json!({"sheet":sheet,"range":range,"id":id,"name":name,
                            "group_by":group_by,"columns":columns,"header":header,"mode":mode});
    let mut report = before.document.preview_group_subtotals(request.clone())?;
    if verb == "preview-group-subtotals" {
        report["revision"] = json!(revision);
        return Ok(Some(report));
    }
    request["op"] = json!("group_subtotals");
    let batch = EditBatch::try_from(vec![request]).map_err(|error| error.to_string())?;
    let after = project
        .update(Some(revision), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    report["revision"] = json!(after.revision);
    Ok(Some(report))
}
