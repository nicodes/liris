use std::collections::BTreeMap;

use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(super) const VERBS: &[&str] = &["read-slide-comments", "edit-slide-comments"];

pub(super) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let mut options = vec![option("if-revision", "nonnegative-integer", true)];
    let (syntax, example) = if verb == "read-slide-comments" {
        options.extend([
            option("slide", "stable-slide-id", false),
            option("from", "stable-comment-id", false),
            option("direction", "next-or-previous", false),
        ]);
        (
            "FILE [--slide ID] [--from ID --direction next|previous]",
            "deck.json --slide harbor --if-revision 4",
        )
    } else {
        options.push(option("edit", "slide-comment-edit-json", true));
        (
            "FILE --edit JSON",
            r#"deck.json --edit '{"action":"add","id":"roster","slide":"harbor","point":[320,140],"author":"Mira","text":"Verify the roster."}' --if-revision 4"#,
        )
    };
    Some(json!({
        "verb":verb, "syntax":format!("liris docs {verb} {syntax} --if-revision N"),
        "arguments":[argument("file","project-file",true)], "options":options,
        "examples":[format!("liris docs {verb} {example}")], "requires_revision":true,
        "model":"Local review uses stable slide and thread IDs. Pin coordinates are in slide points from the top left, in a 960×540 frame. Navigation includes resolved threads and hidden slides in the chosen scope, in deck order and then insertion order, with null beyond either end.",
        "edits":{
            "add":{"action":"add","id":"roster","slide":"harbor","point":[320,140],"author":"Mira","text":"Verify the roster."},
            "reply":{"action":"reply","id":"roster","author":"Parker","text":"Confirmed."},
            "resolve":{"action":"set-resolved","id":"roster","resolved":true},
            "reopen":{"action":"set-resolved","id":"roster","resolved":false},
            "move":{"action":"move-pin","id":"roster","point":[400,140]},
            "remove":{"action":"remove","id":"roster"}
        }
    }))
}

pub(super) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    if args.is_empty() || !(args.len() - 1).is_multiple_of(2) {
        return Err(format!(
            "Run liris docs describe {verb} for expected arguments."
        ));
    }
    let mut flags = BTreeMap::new();
    for pair in args[1..].chunks_exact(2) {
        if flags.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("Repeated option {}", pair[0]));
        }
    }
    let revision = flags
        .remove("--if-revision")
        .ok_or("--if-revision is required")?
        .parse::<u64>()
        .map_err(|_| "Invalid revision")?;
    let project = ProjectFile::new(&args[0]);
    if verb == "read-slide-comments" {
        let slide = flags.remove("--slide");
        let navigation = match (flags.remove("--from"), flags.remove("--direction")) {
            (None, None) => None,
            (Some(id), Some("next")) => Some((id, true)),
            (Some(id), Some("previous")) => Some((id, false)),
            _ => return Err("Supply --from ID with --direction next or previous".into()),
        };
        unknown(&flags)?;
        let snapshot = project.read().map_err(|error| error.to_string())?;
        if snapshot.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        let mut report = snapshot.document.read_slide_comments(slide, navigation)?;
        report["revision"] = json!(revision);
        return Ok(Some(report));
    }
    let input = flags.remove("--edit").ok_or("--edit is required")?;
    unknown(&flags)?;
    if input.len() > 16 * 1024 {
        return Err("slide comment edit exceeds 16 KiB".into());
    }
    let edit = serde_json::from_str::<Value>(input)
        .map_err(|error| format!("Invalid slide comment edit: {error}"))?;
    let batch = EditBatch::try_from(vec![json!({"op":"edit_slide_comments","edit":edit})])
        .map_err(|error| error.to_string())?;
    let saved = project
        .update(Some(revision), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(Some(json!({"revision":saved.revision,"action":verb})))
}

fn unknown(flags: &BTreeMap<&str, &str>) -> Result<()> {
    if let Some(flag) = flags.keys().next() {
        return Err(format!("Unknown slide comment option {flag}"));
    }
    Ok(())
}
