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
        "ID [--bend PART] [--rows N] [--columns N]",
        "drawing.json badge --bend 0.25",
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
    json!({"commands":verbs().collect::<Vec<_>>(),"rows":{"minimum":1,"maximum":4,"default":2,"default_with_bend":1},
        "columns":{"minimum":1,"maximum":4,"default":2,"default_with_bend":4},
        "bend":"From -1 to 1. The middle rises by this part of the width and the sides stay upright. A negative number hangs the middle down.",
        "scope":"A shape, live text or a group. One mesh bends all members of a group, also inside inner groups. Text stays editable: new words fill the same bent area. A stroke keeps its width. Pictures, symbols, pattern fills and animated members cannot bend.",
        "pins":{"maximum":liris::MAX_ENVELOPE_PINS,"source":"Strictly interior U and V in the original artwork bounds. A new pin holds the evaluated position at its source.","target":"Same pre-transform drawing units as mesh controls. Read returns both target and actual. Targets stay fixed when other pins move. The evaluated perimeter may bend.","scope":"Pin writes require a revision and reject invalid sources, unstable interpolation and folding."},
        "control_space":"Zero-based row-major control indices. X and Y are drawing units before the layer and group matrices. Move a handle endpoint with right, left, down or up.",
        "source":"Normal path editing changes the source without removing the envelope. The inspection response includes both the source and its projected path. SVG and PNG include the projected artwork.",
        "release":"Restore the same editable source. Optionally keep the perimeter as a separate outline.",
        "expand":"Replace the live envelope and its source with the projected editable path.",
        "batch":{"op":"envelope","edit":{"action":"create","id":"badge","rows":1,"columns":4,"bend":0.25}}})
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
                crate::option("bend", "number-from-minus-1-to-1", false),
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

type Words<'a> = (&'a [String], BTreeMap<&'a str, &'a str>, Option<u64>);

/// The arguments and options of a command, and its revision.
fn read_words(args: &[String]) -> Result<Words<'_>> {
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
    Ok((positional, flags, revision))
}

pub(crate) fn run(verb: &str, project: &ProjectFile, args: &[String]) -> Result<Option<Value>> {
    let (positional, flags, revision) = read_words(args)?;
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
    if matches!(
        verb,
        "add-envelope-pin" | "move-envelope-pin" | "remove-envelope-pin"
    ) && revision.is_none()
    {
        return Err("Envelope pin edits require --if-revision".into());
    }
    let batch =
        EditBatch::try_from(vec![change(verb, args)?]).map_err(|error| error.to_string())?;
    let snapshot = project
        .update(revision, ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"action":verb,"revision":snapshot.revision,"selection":snapshot.document.inspect()["selection"]}),
    ))
}

/// The batch operation that a command stands for.
pub(crate) fn change(verb: &str, args: &[String]) -> Result<Value> {
    let (positional, mut flags, _) = read_words(args)?;
    let coordinate = |flags: &mut BTreeMap<&str, &str>, key: &str| -> Result<f64> {
        flags
            .remove(key)
            .ok_or_else(|| format!("{key} is required"))?
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .ok_or_else(|| format!("{key} must be finite"))
    };
    let edit = match (verb, positional) {
        ("add-envelope-pin", [id, pin]) => json!({"action":"add_pin","id":id,"pin":pin,
            "u":coordinate(&mut flags,"--u")?,"v":coordinate(&mut flags,"--v")?}),
        ("move-envelope-pin", [id, pin]) => json!({"action":"move_pin","id":id,"pin":pin,
            "x":coordinate(&mut flags,"--x")?,"y":coordinate(&mut flags,"--y")?}),
        ("remove-envelope-pin", [id, pin]) => json!({"action":"remove_pin","id":id,"pin":pin}),
        ("make-envelope", [id]) => {
            let bend = flags
                .contains_key("--bend")
                .then(|| coordinate(&mut flags, "--bend"))
                .transpose()?;
            let axis = |value: Option<&str>, standard| {
                value
                    .unwrap_or(standard)
                    .parse::<usize>()
                    .map_err(|_| "envelope axes require a positive integer")
            };
            let rows = axis(
                flags.remove("--rows"),
                if bend.is_some() { "1" } else { "2" },
            )?;
            let columns = axis(
                flags.remove("--columns"),
                if bend.is_some() { "4" } else { "2" },
            )?;
            json!({"action":"create","id":id,"rows":rows,"columns":columns,"bend":bend.unwrap_or(0.0)})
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
    Ok(json!({"op":"envelope","edit":edit}))
}
