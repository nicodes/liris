use liris::{PROJECT_HANDOFF_MAX_BYTES, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option, read_source};

pub(crate) const VERBS: &[&str] = &["read-handoff", "set-handoff", "clear-handoff"];

pub(crate) fn describe(workspace: &str, verb: &str) -> Option<Value> {
    let (behavior, example) = match verb {
        "read-handoff" => (
            "Read the current local project handoff note. The note is null if none is saved.",
            "",
        ),
        "set-handoff" => (
            "Replace the current local project handoff note with the supplied text or UTF-8 stdin.",
            " 'Check the title margin' --if-revision 4",
        ),
        "clear-handoff" => (
            "Clear the current local project handoff note.",
            " --if-revision 5",
        ),
        _ => return None,
    };
    let write = verb != "read-handoff";
    let mut arguments = vec![argument("file", "project-file", true)];
    let mut positions = "FILE";
    if verb == "set-handoff" {
        arguments.push(argument("text", "utf8-text-or-stdin", true));
        positions = "FILE TEXT|-";
    }
    let guard = if write {
        "--if-revision N"
    } else {
        "[--if-revision N]"
    };
    Some(json!({
        "verb":verb,
        "syntax":format!("liris {workspace} {verb} {positions} {guard}"),
        "arguments":arguments,
        "options":[option("if-revision","nonnegative-integer",write)],
        "examples":[format!("liris {workspace} {verb} artwork.json{example}")],
        "behavior":behavior,
        "maximum_note_bytes":PROJECT_HANDOFF_MAX_BYTES,
        "text":"Line endings are stored as LF. Empty text clears the note.",
        "response":{"revision":"project revision","note":"current text or null"},
        "scope":"The note is local project metadata, excluded from shared snapshots, embedded Smart Objects and inspection exports. Edits advance the project revision without adding artwork Undo.",
    }))
}

fn revision(value: &str) -> Result<u64> {
    if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
        return value.parse().map_err(|_| "Invalid project revision".into());
    }
    Err("Invalid project revision".into())
}

pub(crate) fn run(project: &ProjectFile, verb: &str, args: &[String]) -> Result<Option<Value>> {
    let (args, expected) = match args {
        [args @ .., flag, value] if flag == "--if-revision" => (args, Some(revision(value)?)),
        args => (args, None),
    };
    let result = match (verb, args) {
        ("read-handoff", []) => project.read_handoff(expected),
        ("set-handoff", [text]) => {
            let expected = expected.ok_or("Set handoff requires --if-revision")?;
            let note = if text == "-" {
                String::from_utf8(read_source(
                    "-",
                    PROJECT_HANDOFF_MAX_BYTES,
                    "project handoff",
                )?)
                .map_err(|_| "The handoff note must use UTF-8")?
            } else {
                text.clone()
            };
            project.edit_handoff(expected, Some(note))
        }
        ("clear-handoff", []) => project.edit_handoff(
            expected.ok_or("Clear handoff requires --if-revision")?,
            None,
        ),
        _ => return Err(format!("Invalid arguments for {verb}. Run {verb} --help.")),
    }
    .map_err(|error| error.to_string())?;
    Ok(Some(json!(result)))
}
