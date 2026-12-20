use std::collections::BTreeMap;

use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::Result;

const COMMANDS: &[(&str, &str, &str)] = &[
    ("read-envelope", "ID", "drawing.json badge"),
    (
        "add-envelope-pin",
        "ID PIN --u U --v V",
        "drawing.json badge anchor --u 0.25 --v 0.5 --if-revision 2",
    ),
    (
        "move-envelope-pin",
        "ID PIN --x X --y Y",
        "drawing.json badge anchor --x 44 --y 34 --if-revision 3",
    ),
    (
        "remove-envelope-pin",
        "ID PIN",
        "drawing.json badge anchor --if-revision 4",
    ),
    (
        "make-envelope",
        "ID [--rows N] [--columns N]",
        "drawing.json badge --rows 2 --columns 2",
    ),
    (
        "set-envelope-point",
        "ID INDEX --x X --y Y [--handle right|left|down|up]",
        "drawing.json badge 1 --x 90 --y 14",
    ),
    (
        "release-envelope",
        "ID [--outline NEW_ID]",
        "drawing.json badge --outline badge-frame",
    ),
    ("expand-envelope", "ID", "drawing.json badge"),
];

pub(crate) fn verbs() -> impl Iterator<Item = &'static str> {
    COMMANDS.iter().map(|(verb, _, _)| *verb)
}

pub(crate) fn help() -> Value {
    json!({"commands":verbs().collect::<Vec<_>>(),"rows":{"minimum":1,"maximum":4,"default":2},
        "columns":{"minimum":1,"maximum":4,"default":2},
        "scope":"A static solid-filled rectangle, ellipse or vector path without strokes or effects.",
        "pins":{"maximum":liris::MAX_ENVELOPE_PINS,"source":"Strictly interior U and V in the original artwork bounds. A new pin holds the evaluated position at its source.","target":"Same pre-transform drawing units as mesh controls. Read returns both target and actual. Targets stay fixed when other pins move. The evaluated perimeter may bend.","scope":"Static vector envelopes. Pin writes require a revision and reject invalid sources, unstable interpolation and folding."},
        "control_space":"Zero-based row-major control indices. X and Y are drawing units before the layer and group matrices. Move a handle endpoint with right, left, down or up.",
        "source":"Normal path editing changes the source without removing the envelope. The inspection response includes both the source and its projected path. SVG and PNG include the projected artwork.",
        "release":"Restore the same editable source. Optionally keep the perimeter as a separate outline.",
        "expand":"Replace the live envelope and its source with the projected editable path.",
        "batch":{"op":"envelope","edit":{"action":"create","id":"badge","rows":2,"columns":2}}})
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let (_, syntax, example) = COMMANDS.iter().find(|(name, _, _)| *name == verb)?;
    let mut arguments = vec![
        crate::argument("project", "project-file", true),
        crate::argument("id", "layer-id", true),
    ];
    let pin_edit = matches!(
        verb,
        "add-envelope-pin" | "move-envelope-pin" | "remove-envelope-pin"
    );
    let mut options = vec![crate::option(
        "if-revision",
        "nonnegative-integer",
        pin_edit,
    )];
    if pin_edit {
        arguments.push(crate::argument("pin", "envelope-pin-id", true));
    }
    match verb {
        "make-envelope" => {
            options.extend([
                crate::option("rows", "integer-1-through-4", false),
                crate::option("columns", "integer-1-through-4", false),
            ]);
        }
        "set-envelope-point" => {
            arguments.push(crate::argument("index", "zero-based-point-index", true));
            options.extend([crate::option("x", "number", true), crate::option("y", "number", true),
                json!({"name":"--handle","type":"enum","values":["right","left","down","up"],"required":false})]);
        }
        "add-envelope-pin" => options.extend([
            crate::option("u", "number-strictly-between-0-and-1", true),
            crate::option("v", "number-strictly-between-0-and-1", true),
        ]),
        "move-envelope-pin" => options.extend([
            crate::option("x", "number", true),
            crate::option("y", "number", true),
        ]),
        "release-envelope" => options.push(crate::option("outline", "new-layer-id", false)),
        _ => {}
    }
    Some(
        json!({"verb":verb,"syntax":if pin_edit { format!("PROJECT {syntax} --if-revision N") }
            else { format!("PROJECT {syntax} [--if-revision N]") },"arguments":arguments,"options":options,
        "examples":[format!("liris draw {verb} {example}")],"envelopes":help()}),
    )
}

pub(crate) fn run(verb: &str, project: &ProjectFile, args: &[String]) -> Result<Option<Value>> {
    let positions = args
        .iter()
        .take_while(|word| !word.starts_with("--"))
        .count();
    let (positional, tail) = args.split_at(positions);
    let mut flags = BTreeMap::new();
    if !tail.len().is_multiple_of(2) {
        return Err("expected a value for every envelope option".into());
    }
    for pair in tail.chunks_exact(2) {
        if !pair[0].starts_with("--") || flags.insert(pair[0].as_str(), pair[1].as_str()).is_some()
        {
            return Err("invalid or repeated Draw envelope option".into());
        }
    }
    let revision = flags
        .remove("--if-revision")
        .map(str::parse::<u64>)
        .transpose()
        .map_err(|_| "--if-revision requires a nonnegative integer")?;
    if let ("read-envelope", [id]) = (verb, positional)
        && flags.is_empty()
    {
        let snapshot = project.read().map_err(|error| error.to_string())?;
        if revision.is_some_and(|value| value != snapshot.revision) {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        let mut result = snapshot.document.draw_envelope(id)?;
        result["revision"] = json!(snapshot.revision);
        return Ok(Some(result));
    }
    let coordinate = |flags: &mut BTreeMap<&str, &str>, key: &str| -> Result<f64> {
        flags
            .remove(key)
            .ok_or_else(|| format!("{key} is required"))?
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .ok_or_else(|| format!("{key} must be finite"))
    };
    if matches!(
        verb,
        "add-envelope-pin" | "move-envelope-pin" | "remove-envelope-pin"
    ) && revision.is_none()
    {
        return Err("Envelope pin edits require --if-revision".into());
    }
    let edit = match (verb, positional) {
        ("add-envelope-pin", [id, pin]) => json!({"action":"add_pin","id":id,"pin":pin,
            "u":coordinate(&mut flags,"--u")?,"v":coordinate(&mut flags,"--v")?}),
        ("move-envelope-pin", [id, pin]) => json!({"action":"move_pin","id":id,"pin":pin,
            "x":coordinate(&mut flags,"--x")?,"y":coordinate(&mut flags,"--y")?}),
        ("remove-envelope-pin", [id, pin]) => json!({"action":"remove_pin","id":id,"pin":pin}),
        ("make-envelope", [id]) => {
            let axis = |value: Option<&str>| {
                value
                    .unwrap_or("2")
                    .parse::<usize>()
                    .map_err(|_| "envelope axes require a positive integer")
            };
            let rows = axis(flags.remove("--rows"))?;
            let columns = axis(flags.remove("--columns"))?;
            json!({"action":"create","id":id,"rows":rows,"columns":columns})
        }
        ("set-envelope-point", [id, index]) => {
            let (x, y) = (
                coordinate(&mut flags, "--x")?,
                coordinate(&mut flags, "--y")?,
            );
            json!({"action":"set_point","id":id,"index":index.parse::<usize>().map_err(|_| "INDEX must be a nonnegative integer")?,
                "x":x,"y":y,"handle":flags.remove("--handle")})
        }
        ("release-envelope", [id]) => {
            json!({"action":"release","id":id,"outline":flags.remove("--outline")})
        }
        ("expand-envelope", [id]) => json!({"action":"expand","id":id}),
        _ => {
            return Err(format!(
                "Run liris draw {verb} --help for the expected arguments"
            ));
        }
    };
    if let Some(flag) = flags.keys().next() {
        return Err(format!("unknown Draw envelope option {flag:?}"));
    }
    let batch = EditBatch::try_from(vec![json!({"op":"envelope","edit":edit})])
        .map_err(|error| error.to_string())?;
    let snapshot = project
        .update(revision, ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"action":verb,"revision":snapshot.revision,"selection":snapshot.document.inspect()["selection"]}),
    ))
}
