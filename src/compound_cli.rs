use std::collections::BTreeMap;

use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::Result;

const MODES: &[&str] = &["add", "subtract", "intersect", "exclude"];

struct Command {
    verb: &'static str,
    action: &'static str,
    syntax: &'static str,
    example: &'static str,
}

const COMMANDS: &[Command] = &[
    Command {
        verb: "read-compounds",
        action: "read",
        syntax: "PROJECT [ID]",
        example: "drawing.json banner",
    },
    Command {
        verb: "make-compound",
        action: "create",
        syntax: "PROJECT ID MEMBER MEMBER... [--mode MODE] [--name NAME]",
        example: "drawing.json banner back cutout accent --mode add --name Banner",
    },
    Command {
        verb: "set-compound-mode",
        action: "set_mode",
        syntax: "PROJECT ID [MEMBER] --mode MODE",
        example: "drawing.json banner cutout --mode subtract --if-revision 4",
    },
    Command {
        verb: "move-compound-member",
        action: "move_member",
        syntax: "PROJECT ID MEMBER POSITION",
        example: "drawing.json banner accent 2 --if-revision 5",
    },
    Command {
        verb: "release-compound",
        action: "release",
        syntax: "PROJECT ID",
        example: "drawing.json banner --if-revision 6",
    },
    Command {
        verb: "expand-compound",
        action: "expand",
        syntax: "PROJECT ID",
        example: "drawing.json banner --if-revision 6",
    },
    Command {
        verb: "divide-shapes",
        action: "divide",
        syntax: "PROJECT ID MEMBER MEMBER...",
        example: "drawing.json tiles back overlap top --if-revision 4",
    },
    Command {
        verb: "trim-shapes",
        action: "trim",
        syntax: "PROJECT ID MEMBER MEMBER...",
        example: "drawing.json visible back overlap top --if-revision 4",
    },
    Command {
        verb: "crop-shapes",
        action: "crop",
        syntax: "PROJECT ID MEMBER MEMBER...",
        example: "drawing.json inside back overlap stencil --if-revision 4",
    },
];

pub(crate) fn verbs() -> impl Iterator<Item = &'static str> {
    COMMANDS.iter().map(|command| command.verb)
}

pub(crate) fn help() -> Value {
    json!({
        "commands":verbs().collect::<Vec<_>>(),
        "modes":MODES,
        "member_count":{"minimum":2,"maximum":8},
        "model":"Live compounds keep original sibling vector layers and their IDs. Operations fold in back-to-front paint order. Select a member by ID to move it, edit its points, or change its paint. Hidden members do not contribute to the result.",
        "order":"Move a member to a one-based position from back to front. The backmost shown member starts the outline; its mode has no effect.",
        "paint":"The frontmost original member supplies paint, even when hidden. If all following members subtract, the backmost original supplies the paint.",
        "pathfinder":"Divide emits the closed coverage regions with the frontmost participating appearance. Trim keeps the visible areas of the inputs without strokes. Crop clips visible lower artwork to the front input and removes strokes.",
        "export":"Native projects retain editable members. SVG and raster outputs carry the current result.",
        "batch":{"op":"compound","edit":{"action":"create","id":"banner","members":["back","accent"],"mode":"add"}}
    })
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let command = COMMANDS.iter().find(|command| command.verb == verb)?;
    let mut arguments = vec![crate::argument("project", "project-file", true)];
    if command.action == "read" {
        arguments.push(crate::argument("id", "compound-or-member-id", false));
    } else {
        arguments.push(crate::argument("id", "compound-id", true));
    }
    match command.action {
        "create" | "divide" | "trim" | "crop" => arguments.push(json!({
            "name":"members","type":"layer-id","required":true,"variadic":true,"repeatable":true,"minimum":2,"maximum":8
        })),
        "move_member" => {
            arguments.push(crate::argument("member","layer-id",true));
            arguments.push(crate::argument("position","one-based-member-index",true));
        }
        "set_mode" => arguments.push(crate::argument("member","layer-id",false)),
        _ => {}
    }
    let mut options = vec![crate::option("if-revision", "nonnegative-integer", false)];
    if matches!(command.action, "create" | "set_mode") {
        options.push(json!({"name":"--mode","values":MODES,"type":"enum","required":command.action=="set_mode"}));
    }
    if command.action == "create" {
        options.push(crate::option("name", "text", false));
    }
    Some(json!({
        "verb":verb,"syntax":format!("{} [--if-revision N]",command.syntax),
        "arguments":arguments,"options":options,"examples":[format!("liris draw {verb} {}",command.example)],
        "compounds":help()
    }))
}

type Words<'a> = (
    &'static Command,
    &'a [String],
    BTreeMap<&'a str, &'a str>,
    Option<u64>,
);

/// A command with its arguments and options, and its revision.
fn read_words<'a>(verb: &str, args: &'a [String]) -> Result<Words<'a>> {
    let command = COMMANDS
        .iter()
        .find(|command| command.verb == verb)
        .ok_or("unknown Draw compound command")?;
    let positions = args
        .split(|word| word.starts_with("--"))
        .next()
        .unwrap_or_default();
    let mut flags = BTreeMap::new();
    let tail = &args[positions.len()..];
    if !tail.len().is_multiple_of(2) {
        return Err(format!("Expected liris draw {verb} {}", command.syntax));
    }
    for fields in tail.chunks_exact(2) {
        if !fields[0].starts_with("--")
            || flags
                .insert(fields[0].as_str(), fields[1].as_str())
                .is_some()
        {
            return Err("invalid or repeated Draw compound option".into());
        }
    }
    let revision = flags
        .remove("--if-revision")
        .map(|value| value.parse::<u64>())
        .transpose()
        .map_err(|_| "--if-revision requires a nonnegative integer")?;
    Ok((command, positions, flags, revision))
}

pub(crate) fn run(verb: &str, project: &ProjectFile, args: &[String]) -> Result<Option<Value>> {
    let (command, positions, flags, revision) = read_words(verb, args)?;
    if command.action == "read" {
        if positions.len() > 1 || !flags.is_empty() {
            return Err(format!("Expected liris draw {verb} {}", command.syntax));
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
            .draw_compounds(positions.first().map(String::as_str))?;
        result["revision"] = json!(snapshot.revision);
        return Ok(Some(result));
    }
    let batch =
        EditBatch::try_from(vec![change(verb, args)?]).map_err(|error| error.to_string())?;
    let saved = project
        .update(revision, ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"action":verb,"revision":saved.revision,"selection":saved.document.inspect()["selection"]}),
    ))
}

/// The batch operation that a command stands for.
pub(crate) fn change(verb: &str, args: &[String]) -> Result<Value> {
    let (command, positions, mut flags, _) = read_words(verb, args)?;
    let action = command.action;
    let [id, rest @ ..] = positions else {
        return Err(format!("Expected liris draw {verb} {}", command.syntax));
    };
    let mode = if matches!(action, "create" | "set_mode") {
        let mode = flags
            .remove("--mode")
            .or((action == "create").then_some("add"))
            .ok_or("--mode is required")?;
        if !MODES.contains(&mode) {
            return Err("mode must be add, subtract, intersect or exclude".into());
        }
        Some(mode)
    } else {
        None
    };
    let edit = match (action, rest) {
        ("create", members) if (2..=8).contains(&members.len()) => {
            json!({"action":"create","id":id,"members":members,"mode":mode,"name":flags.remove("--name")})
        }
        ("set_mode", [] | [_]) => {
            json!({"action":"set_mode","id":id,"member":rest.first(),"mode":mode})
        }
        ("move_member", [member, at]) => json!({
            "action":"move_member","id":id,"member":member,
            "at":at.parse::<usize>().map_err(|_|"POSITION requires a one-based integer")?
        }),
        ("release" | "expand", []) => json!({"action":action,"id":id}),
        ("divide" | "trim" | "crop", members) if (2..=8).contains(&members.len()) => {
            json!({"action":"pathfinder","id":id,"members":members,"mode":action})
        }
        _ => return Err(format!("Expected liris draw {verb} {}", command.syntax)),
    };
    if let Some(flag) = flags.keys().next() {
        return Err(format!("unknown Draw compound option {flag:?}"));
    }
    Ok(json!({"op":"compound","edit":edit}))
}
