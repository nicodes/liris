//! The `--if-revision` option guards a command against a change of somebody else.
//!
//! Many commands need a revision to work. The caller does not have to know it: if
//! the option is absent, the command works on the revision that the project has now.

use std::{
    fs::File,
    io::{BufReader, ErrorKind},
};

use serde::Deserialize;
use serde_json::Value;

use crate::{Result, Workspace, describe_details};

const FLAG: &str = "--if-revision";

#[derive(Deserialize)]
struct Saved {
    revision: u64,
}

fn saved_revision(project: &str) -> Result<Option<u64>> {
    let file = match File::open(project) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Err(format!("Cannot open {project}: {error}"));
        }
        Err(_) => return Ok(None),
    };
    let saved = serde_json::from_reader::<_, Saved>(BufReader::new(file));
    Ok(saved.ok().map(|saved| saved.revision))
}

fn guard(description: &mut Value) -> Option<&mut Value> {
    description["options"]
        .as_array_mut()?
        .iter_mut()
        .find(|option| option["name"] == FLAG)
}

/// Adds the current revision for a command that needs one and has none. `input`
/// is the verb, the project and the other arguments. A project that is not there
/// ends here: the command would only ask for a revision. A project that cannot be
/// read stays the problem of the command, which explains it better.
pub(crate) fn complete(workspace: Workspace, input: &mut Vec<String>) -> Result<()> {
    let [verb, project, ..] = input.as_slice() else {
        return Ok(());
    };
    if project.starts_with('-') || input.iter().any(|arg| arg == FLAG) {
        return Ok(());
    }
    let Ok(mut description) = describe_details(workspace, verb) else {
        return Ok(());
    };
    if guard(&mut description).is_some_and(|option| option["required"] == true)
        && let Some(revision) = saved_revision(project)?
    {
        input.extend([FLAG.into(), revision.to_string()]);
    }
    Ok(())
}

/// Shows the option as `complete` treats it.
pub(crate) fn describe_as_optional(description: &mut Value) {
    if let Some(option) = guard(description)
        && option["required"] == true
    {
        option["required"] = false.into();
        option["default"] = "the current revision".into();
    }
    if let Some(fields) = description.as_object_mut() {
        fields.remove("requires_revision");
    }
    if let Some(syntax) = description["syntax"].as_str() {
        description["syntax"] = optional_syntax(syntax).into();
    }
}

fn optional_syntax(syntax: &str) -> String {
    for value in ["REVISION", "N", "nonnegative-integer"] {
        let plain = format!(" {FLAG} {value}");
        if let Some(rest) = syntax.strip_suffix(&plain) {
            return format!("{rest} [{FLAG} {value}]");
        }
        if let Some((before, after)) = syntax.split_once(&format!("{plain} ")) {
            return format!("{before} [{FLAG} {value}] {after}");
        }
    }
    syntax.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_revision_is_optional_in_each_syntax() {
        assert_eq!(
            optional_syntax("liris draw x PROJECT ID --if-revision N"),
            "liris draw x PROJECT ID [--if-revision N]"
        );
        assert_eq!(
            optional_syntax("liris draw x PROJECT --if-revision N [--flag]"),
            "liris draw x PROJECT [--if-revision N] [--flag]"
        );
        let optional = "liris draw x PROJECT [--if-revision N]";
        assert_eq!(optional_syntax(optional), optional);
        for workspace in crate::help_cli::ORDER {
            for verb in crate::discovery_cli::verbs(workspace) {
                let description = crate::describe(workspace, verb).unwrap();
                let syntax = description["syntax"].as_str().unwrap();
                assert!(!syntax.contains(" --if-revision"), "{syntax}");
                let options = description["options"].as_array();
                let guard = options
                    .into_iter()
                    .flatten()
                    .find(|option| option["name"] == FLAG);
                assert!(
                    guard.is_none_or(|option| option["required"] != true),
                    "{syntax}"
                );
            }
        }
    }
}
