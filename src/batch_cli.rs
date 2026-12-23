//! A batch takes each editing command: its name with underscores, and its arguments and options by
//! name. So a batch can read a font from a file and add a live effect, as the commands do.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use crate::{
    Result, Workspace, appearance_cli, command_verbs, compound_cli, describe, envelope_cli,
    object_blend_cli, steps,
};

/// The places among other objects. An operation that adds an object takes them.
const PLACES: [&str; 4] = ["above", "below", "to", "inside"];

/// Replaces each operation that only the command line knows by the operation of the program.
pub(crate) fn expand(workspace: Workspace, changes: &mut [Value]) -> Result<()> {
    let count = changes.len();
    let mut errors = liris::BatchErrors::default();
    for (index, change) in changes.iter_mut().enumerate() {
        let label = liris::change_label(index, count, change);
        let read = match command_change(workspace, change) {
            Ok(Some(expanded)) => {
                *change = expanded;
                Ok(())
            }
            // All errors that need no project come in one answer.
            Ok(None) => liris::check_operation(change),
            Err(error) => Err(error),
        };
        match read {
            Ok(()) => {}
            Err(error) => {
                errors.add(&label, &error);
                if errors.is_full() {
                    break;
                }
            }
        }
    }
    errors.into_result()
}

fn command_change(workspace: Workspace, change: &mut Value) -> Result<Option<Value>> {
    let Some(name) = change.get("op").and_then(Value::as_str) else {
        return Ok(None);
    };
    let verb = name.replace('_', "-");
    let operation = name.replace('-', "_");
    if operation != name && liris::is_operation(&operation) {
        change["op"] = json!(operation);
    }
    let Some(owner) = owner(workspace, &verb) else {
        return Ok(None);
    };
    if liris::is_operation(&operation) {
        // The program knows this operation. The command helps with a field that only it has.
        let unknown = liris::check_operation(change)
            .err()
            .is_some_and(|error| error.starts_with("unknown field"));
        if !unknown {
            return Ok(None);
        }
        let known = command_fields(owner, &verb)?;
        let fields = change.as_object().expect("an operation with a name");
        if !fields
            .keys()
            .all(|key| known.contains(key) || PLACES.contains(&key.as_str()))
        {
            return Ok(None);
        }
    }
    let mut fields = change
        .as_object()
        .expect("an operation with a name")
        .clone();
    fields.remove("op");
    // Each operation that adds an object takes a place, as it does without this command.
    let mut places = Map::new();
    if liris::is_operation(&operation) {
        for place in PLACES {
            if let Some(target) = fields.remove(place) {
                places.insert(place.into(), target);
            }
        }
    }
    let words = words(owner, &verb, fields)?;
    let mut changes = edits(owner, &verb, &words)?;
    let [expanded] = changes.as_mut_slice() else {
        return Err(format!(
            "{verb} makes {} changes, so use it as a command: liris {} {verb}",
            changes.len(),
            owner.name()
        ));
    };
    for (place, target) in places {
        expanded[place] = target;
    }
    Ok(Some(expanded.take()))
}

/// The workspace whose command has this name: this one, or Draw, whose objects are everywhere.
fn owner(workspace: Workspace, verb: &str) -> Option<Workspace> {
    [workspace, Workspace::Draw]
        .into_iter()
        .find(|workspace| command_verbs(*workspace).any(|name| name == verb))
}

fn edits(workspace: Workspace, verb: &str, words: &[String]) -> Result<Vec<Value>> {
    if workspace == Workspace::Draw {
        let change = if appearance_cli::verbs().any(|name| name == verb) {
            Some(appearance_cli::change(verb, words))
        } else if envelope_cli::verbs().any(|name| name == verb) {
            Some(envelope_cli::change(verb, words))
        } else if compound_cli::verbs().any(|name| name == verb) {
            Some(compound_cli::change(verb, words))
        } else if object_blend_cli::VERBS.contains(&verb) {
            Some(object_blend_cli::change(verb, words))
        } else {
            None
        };
        if let Some(change) = change {
            return Ok(vec![change?]);
        }
    }
    steps(workspace, verb, words).map_err(|error| {
        if error.starts_with("Unknown command or arguments") {
            format!(
                "a batch cannot run {verb}; use it as a command: liris {} {verb}",
                workspace.name()
            )
        } else {
            error
        }
    })
}

/// Writes the words of a command as an operation, for `describe`. Gives nothing for a command that
/// has an operation of the program: `describe` shows that one.
pub(crate) fn example(
    workspace: Workspace,
    description: &Value,
    words: &[String],
) -> Option<Value> {
    let verb = description["verb"].as_str()?;
    if workspace != Workspace::Draw
        || !appearance_cli::verbs()
            .chain(envelope_cli::verbs())
            .chain(compound_cli::verbs())
            .chain(object_blend_cli::VERBS.iter().copied())
            .any(|name| name == verb)
    {
        return None;
    }
    let typed = |word: &String| match serde_json::from_str::<Value>(word) {
        Ok(value) if value.is_number() || value.is_boolean() => value,
        _ => json!(word),
    };
    let mut change = json!({"op":verb.replace('-', "_")});
    let count = words
        .iter()
        .take_while(|word| !word.starts_with("--"))
        .count();
    let (mut positions, flags) = words.split_at(count);
    let arguments = description["arguments"].as_array()?;
    let arguments = arguments
        .iter()
        .filter(|argument| argument["type"] != "project-file");
    for (index, argument) in arguments.enumerate() {
        let name = if index == 0 {
            "id".into()
        } else {
            field(&argument["name"])
        };
        if argument["variadic"] == true {
            change[name] = json!(std::mem::take(&mut positions));
        } else if let [word, rest @ ..] = positions {
            change[name] = typed(word);
            positions = rest;
        }
    }
    for pair in flags.chunks_exact(2) {
        change[field(&json!(pair[0]))] = typed(&pair[1]);
    }
    edits(workspace, verb, words).ok()?;
    Some(change)
}

/// The arguments after the project, and the options, as `describe` lists them.
fn syntax(workspace: Workspace, verb: &str) -> Result<(Vec<Value>, Vec<Value>)> {
    let description = describe(workspace, verb)?;
    let list = |name: &str| description[name].as_array().cloned().unwrap_or_default();
    let arguments = list("arguments")
        .into_iter()
        .filter(|argument| argument["type"] != "project-file" && argument["name"] != "project")
        .collect();
    Ok((arguments, list("options")))
}

fn field(name: &Value) -> String {
    name.as_str()
        .unwrap_or_default()
        .trim_start_matches("--")
        .replace('-', "_")
}

fn command_fields(workspace: Workspace, verb: &str) -> Result<BTreeSet<String>> {
    let (arguments, options) = syntax(workspace, verb)?;
    Ok(arguments
        .iter()
        .chain(&options)
        .map(|part| field(&part["name"]))
        .chain(["op".into(), "id".into()])
        .collect())
}

/// Writes the fields of an operation as the words of its command.
fn words(workspace: Workspace, verb: &str, mut fields: Map<String, Value>) -> Result<Vec<String>> {
    let (arguments, options) = syntax(workspace, verb)?;
    let mut words = Vec::new();
    for (index, argument) in arguments.iter().enumerate() {
        let name = field(&argument["name"]);
        // The first argument is the object of the command, so it is always the ID too.
        let value = fields
            .remove(&name)
            .or_else(|| (index == 0).then(|| fields.remove("id")).flatten());
        match value {
            Some(Value::Array(values)) if argument["variadic"] == true => {
                words.extend(values.iter().map(text));
            }
            Some(value) => words.push(text(&value)),
            None if argument["required"] == false => {}
            None => {
                let name = if index == 0 { "id" } else { name.as_str() };
                return Err(format!("missing field {name:?}"));
            }
        }
    }
    for (name, value) in fields {
        let Some(option) = options
            .iter()
            .find(|option| field(&option["name"]) == name.replace('-', "_"))
        else {
            let known: Vec<_> = arguments
                .iter()
                .chain(&options)
                .map(|part| field(&part["name"]))
                .filter(|name| name != "if_revision")
                .collect();
            return Err(format!(
                "unknown field {name:?}. {verb} has {}",
                known.join(", ")
            ));
        };
        let flag = option["name"].as_str().unwrap_or_default();
        if value == "-" {
            return Err(format!("{name} needs a file, not standard input"));
        }
        if option["type"] == "switch" {
            if value == true {
                words.push(flag.into());
            }
            continue;
        }
        let values = match value {
            Value::Null => continue,
            Value::Array(values) if option["repeatable"] == true => values,
            value => vec![value],
        };
        for value in values {
            words.push(flag.into());
            words.push(text(&value));
        }
    }
    Ok(words)
}

/// A value as a person writes it on the command line. A list of numbers is `10,20`.
fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(values)
            if values
                .iter()
                .all(|value| value.is_number() || value.is_string()) =>
        {
            values.iter().map(text).collect::<Vec<_>>().join(",")
        }
        value => value.to_string(),
    }
}
