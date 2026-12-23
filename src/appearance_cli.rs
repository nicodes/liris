use std::collections::BTreeMap;

use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::Result;

const COMMANDS: &[(&str, &str, &str, &str)] = &[
    ("read-appearance", "read", "[NODE]", "panel"),
    ("reverse-gradient", "reverse_gradient", "LAYER", "panel"),
    (
        "create-pattern",
        "create_pattern",
        "PATTERN MEMBER... [--name TEXT] [--width PX] [--height PX] [--origin X,Y] [--layout grid|brick-row|brick-column] [--offset FRACTION]",
        "petals petal berry --width 64 --height 48 --layout brick-row",
    ),
    (
        "set-pattern",
        "set_pattern",
        "PATTERN [--name TEXT] [--width PX] [--height PX] [--layout grid|brick-row|brick-column] [--offset FRACTION]",
        "petals --width 72",
    ),
    (
        "replace-pattern-art",
        "replace_pattern_art",
        "PATTERN MEMBER... [--origin X,Y]",
        "petals petal berry",
    ),
    (
        "place-pattern-art",
        "place_pattern_art",
        "PATTERN GROUP --x PX --y PX",
        "petals editable-tile --x 16 --y 24",
    ),
    (
        "bind-pattern",
        "bind_pattern",
        "LAYER PATTERN [--matrix A,B,C,D,E,F]",
        "panel petals --matrix 1,0,0,1,12,8",
    ),
    ("clear-pattern", "clear_pattern", "LAYER", "panel"),
    ("remove-pattern", "remove_pattern", "PATTERN", "petals"),
    (
        "add-live-effect",
        "add_effect",
        "NODE --kind drop-shadow|gaussian-blur|outline [--x PX] [--y PX] [--blur PX] [--width PX] [--color HEX] [--opacity FRACTION] [--radius PX] [--linear BOOL]",
        "panel --kind drop-shadow --x 6 --y 8 --blur 12 --color '#30204a' --opacity 0.4",
    ),
    (
        "set-live-effect",
        "set_effect",
        "NODE INDEX --kind drop-shadow|gaussian-blur|outline [--x PX] [--y PX] [--blur PX] [--width PX] [--color HEX] [--opacity FRACTION] [--radius PX] [--linear BOOL]",
        "panel 0 --kind gaussian-blur --radius 4",
    ),
    (
        "enable-live-effect",
        "set_effect_enabled",
        "NODE INDEX BOOL",
        "panel 0 false",
    ),
    (
        "move-live-effect",
        "move_effect",
        "NODE INDEX TO",
        "panel 1 0",
    ),
    (
        "remove-live-effect",
        "remove_effect",
        "NODE INDEX",
        "panel 0",
    ),
];

pub(crate) fn verbs() -> impl Iterator<Item = &'static str> {
    COMMANDS.iter().map(|command| command.0)
}

pub(crate) fn help() -> Value {
    json!({
        "commands":verbs().collect::<Vec<_>>(),
        "pattern":"Copy current solid vector artwork into a swatch. Original artwork and placed tile copies are independent. Replace the swatch artwork to update its existing bindings.",
        "layout":["grid","brick-row","brick-column"],
        "effects":{
            "scope":"One effect works on everything that a layer, a picture, a symbol instance or a group draws. An effect on a group sees one silhouette.",
            "drop-shadow":{"x":4,"y":4,"blur":8,"color":"#000000","opacity":0.35},
            "gaussian-blur":{"radius":4,"linear":false},
            "outline":{"width":4,"color":"#ffffff","opacity":1}
        },
        "gradient":"Set authored repeats and a midpoint on a left stop through draw set --gradient. Reverse positions and interval midpoints with reverse-gradient.",
        "limits":{"swatches":liris::MAX_DRAW_PATTERNS,"effects_per_node":liris::MAX_DRAW_EFFECTS},
        "effect_index":"zero-based, in rendering order",
        "batch":{"op":"appearance","edit":{"action":"bind_pattern","id":"panel","pattern":"petals"}}
    })
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    use crate::{argument, option};
    let (_, action, syntax, example) = COMMANDS.iter().find(|command| command.0 == verb)?;
    let mut arguments = vec![argument("project", "project-file", true)];
    let mut options = vec![option("if-revision", "nonnegative-integer", false)];
    if syntax.starts_with("PATTERN") {
        arguments.push(argument("pattern", "pattern-id", true));
    } else if syntax.contains("NODE") {
        arguments.push(argument("node", "layer-or-group-id", *action != "read"));
    } else {
        arguments.push(argument("layer", "layer-id", true));
    }
    if syntax.contains("MEMBER...") {
        arguments.push(json!({"name":"members","type":"layer-or-group-id","required":true,"variadic":true,"repeatable":true,"maximum":24}));
    }
    match *action {
        "place_pattern_art" => arguments.push(argument("group", "new-group-id", true)),
        "bind_pattern" => arguments.push(argument("pattern", "pattern-id", true)),
        "set_effect" | "set_effect_enabled" | "move_effect" | "remove_effect" => {
            arguments.push(argument("index", "zero-based-effect-index", true));
        }
        _ => {}
    }
    if *action == "move_effect" {
        arguments.push(argument("to", "zero-based-effect-index", true));
    }
    if *action == "set_effect_enabled" {
        arguments.push(argument("enabled", "boolean", true));
    }
    for (name, kind) in [
        ("name", "text"),
        ("width", "positive-pixels"),
        ("height", "positive-pixels"),
        ("origin", "comma-separated-point"),
        ("layout", "grid|brick-row|brick-column"),
        ("offset", "fraction"),
        ("x", "pixels"),
        ("y", "pixels"),
        ("matrix", "comma-separated-svg-matrix"),
        ("kind", "drop-shadow|gaussian-blur|outline"),
        ("blur", "pixels"),
        ("color", "hex-color"),
        ("opacity", "fraction"),
        ("radius", "pixels"),
        ("linear", "boolean"),
    ] {
        if syntax
            .split_ascii_whitespace()
            .any(|word| word.trim_start_matches('[').strip_prefix("--") == Some(name))
        {
            let required = name == "kind" || *action == "place_pattern_art";
            options.push(option(name, kind, required));
        }
    }
    Some(json!({
        "verb":verb,"syntax":format!("PROJECT {syntax} [--if-revision N]"),
        "arguments":arguments,"options":options,
        "examples":[format!("liris draw {verb} drawing.json {example}")],
        "appearance":help()
    }))
}

fn numeric(value: Option<&str>) -> Result<Option<f64>> {
    value
        .map(|value| {
            value
                .parse::<f64>()
                .ok()
                .filter(|number| number.is_finite())
                .ok_or_else(|| format!("expected a finite number, got {value:?}"))
        })
        .transpose()
}

fn coordinates<const N: usize>(value: Option<&str>) -> Result<Option<[f64; N]>> {
    value
        .map(|value| {
            value
                .split(',')
                .map(|part| numeric(Some(part)).map(Option::unwrap))
                .collect::<Result<Vec<_>>>()?
                .try_into()
                .map_err(|_| format!("expected {N} comma-separated coordinates"))
        })
        .transpose()
}

fn index(text: &str) -> Result<usize> {
    text.parse()
        .map_err(|_| "expected a zero-based effect index".into())
}

fn boolean(text: &str) -> Result<bool> {
    text.parse().map_err(|_| "expected true or false".into())
}

/// The options of a command, without its revision.
type Flags<'a> = BTreeMap<&'a str, &'a str>;

fn read_words<'a>(
    verb: &str,
    input: &'a [String],
) -> Result<(&'a [String], Flags<'a>, Option<u64>)> {
    let start = input
        .iter()
        .position(|word| word.starts_with("--"))
        .unwrap_or(input.len());
    let (positions, tail) = input.split_at(start);
    let mut flags = BTreeMap::new();
    if !tail.len().is_multiple_of(2) {
        return Err(expected(verb));
    }
    for pair in tail.chunks_exact(2) {
        if !pair[0].starts_with("--") || flags.insert(pair[0].as_str(), pair[1].as_str()).is_some()
        {
            return Err("invalid or repeated Draw appearance option".into());
        }
    }
    let revision = flags
        .remove("--if-revision")
        .map(str::parse::<u64>)
        .transpose()
        .map_err(|_| "--if-revision requires a nonnegative integer")?;
    Ok((positions, flags, revision))
}

fn expected(verb: &str) -> String {
    let syntax = COMMANDS
        .iter()
        .find(|command| command.0 == verb)
        .map_or("", |command| command.2);
    format!("Expected liris draw {verb} PROJECT {syntax}")
}

pub(crate) fn run(verb: &str, project: &ProjectFile, input: &[String]) -> Result<Option<Value>> {
    let (positions, flags, revision) = read_words(verb, input)?;
    if verb == "read-appearance" {
        if positions.len() > 1 || !flags.is_empty() {
            return Err(expected(verb));
        }
        let snapshot = project.read().map_err(|error| error.to_string())?;
        if revision.is_some_and(|expected| expected != snapshot.revision) {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        let mut result = snapshot
            .document
            .draw_appearance(positions.first().map(String::as_str))?;
        result["revision"] = json!(snapshot.revision);
        return Ok(Some(result));
    }
    let batch =
        EditBatch::try_from(vec![change(verb, input)?]).map_err(|error| error.to_string())?;
    let saved = project
        .update(revision, ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"action":verb,"revision":saved.revision,"selection":saved.document.inspect()["selection"]}),
    ))
}

/// The batch operation that a command stands for.
#[allow(clippy::too_many_lines)]
pub(crate) fn change(verb: &str, input: &[String]) -> Result<Value> {
    let (_, action, ..) = COMMANDS
        .iter()
        .find(|command| command.0 == verb)
        .ok_or("unknown Draw appearance command")?;
    let (positions, mut flags, _) = read_words(verb, input)?;
    let [id, rest @ ..] = positions else {
        return Err(expected(verb));
    };
    let mut edit = json!({"action":action,"id":id});
    match (*action, rest) {
        ("reverse_gradient" | "clear_pattern" | "remove_pattern", []) => {}
        ("create_pattern", members) if !members.is_empty() => {
            edit["members"] = json!(members);
            edit["origin"] = json!(coordinates::<2>(flags.remove("--origin"))?);
            edit["name"] = json!(flags.remove("--name"));
            edit["width"] = json!(numeric(flags.remove("--width"))?);
            edit["height"] = json!(numeric(flags.remove("--height"))?);
            edit["layout"] = json!(flags.remove("--layout").unwrap_or("grid"));
            edit["offset"] = json!(numeric(flags.remove("--offset"))?.unwrap_or(0.5));
        }
        ("set_pattern", []) => {
            edit["name"] = json!(flags.remove("--name"));
            edit["width"] = json!(numeric(flags.remove("--width"))?);
            edit["height"] = json!(numeric(flags.remove("--height"))?);
            edit["layout"] = json!(flags.remove("--layout"));
            edit["offset"] = json!(numeric(flags.remove("--offset"))?);
        }
        ("replace_pattern_art", members) if !members.is_empty() => {
            edit["members"] = json!(members);
            edit["origin"] = json!(coordinates::<2>(flags.remove("--origin"))?);
        }
        ("place_pattern_art", [group]) => {
            edit["pattern"] = json!(id);
            edit["id"] = json!(group);
            edit["x"] = json!(numeric(flags.remove("--x"))?.ok_or("--x is required")?);
            edit["y"] = json!(numeric(flags.remove("--y"))?.ok_or("--y is required")?);
        }
        ("bind_pattern", [pattern]) => {
            edit["pattern"] = json!(pattern);
            edit["transform"] = json!(coordinates::<6>(flags.remove("--matrix"))?);
        }
        ("add_effect", []) | ("set_effect", [_]) => {
            if let Some(position) = rest.first() {
                edit["index"] = json!(index(position)?);
            }
            edit["effect"] = match flags.remove("--kind") {
                Some("drop-shadow") => json!({"kind":"drop-shadow",
                    "x":numeric(flags.remove("--x"))?.unwrap_or(4.0),
                    "y":numeric(flags.remove("--y"))?.unwrap_or(4.0),
                    "blur":numeric(flags.remove("--blur"))?.unwrap_or(8.0),
                    "color":flags.remove("--color").unwrap_or("#000000"),
                    "opacity":numeric(flags.remove("--opacity"))?.unwrap_or(0.35)}),
                Some("gaussian-blur") => json!({"kind":"gaussian-blur",
                    "radius":numeric(flags.remove("--radius"))?.unwrap_or(4.0),
                    "linear":flags.remove("--linear").map(boolean).transpose()?.unwrap_or(false)}),
                Some("outline") => json!({"kind":"outline",
                    "width":numeric(flags.remove("--width"))?.unwrap_or(4.0),
                    "color":flags.remove("--color").unwrap_or("#ffffff"),
                    "opacity":numeric(flags.remove("--opacity"))?.unwrap_or(1.0)}),
                _ => return Err("--kind must be drop-shadow, gaussian-blur or outline".into()),
            };
        }
        ("set_effect_enabled", [at, enable]) => {
            edit["index"] = json!(index(at)?);
            edit["enabled"] = json!(boolean(enable)?);
        }
        ("move_effect", [at, to]) => {
            edit["index"] = json!(index(at)?);
            edit["to"] = json!(index(to)?);
        }
        ("remove_effect", [at]) => {
            edit["index"] = json!(index(at)?);
        }
        _ => return Err(expected(verb)),
    }
    if let Some(flag) = flags.keys().next() {
        return Err(format!("unknown Draw appearance option {flag:?}"));
    }
    Ok(json!({"op":"appearance","edit":edit}))
}
