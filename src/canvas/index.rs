use liris::{EditBatch, ProjectEdit, ProjectFile};
use serde_json::{Value, json};

use super::publication::{Command, Options};
use crate::Result;

const REFERENCE: (&str, &str) = ("id", "index-reference-id");

pub(super) const COMMANDS: &[Command] = &[
    Command {
        verb: "read-publication-index",
        action: "inspect",
        arguments: &[],
        flags: &[],
        example: "document.json --if-revision 6",
    },
    Command {
        verb: "set-index-reference",
        action: "set_reference",
        arguments: &[REFERENCE],
        flags: &[
            ("story", "story-id", true, &[]),
            ("offset", "zero-based-unicode-scalar", true, &[]),
            ("topic", "text", true, &[]),
        ],
        example: "document.json field --story article --offset 0 --topic 'Field data' --if-revision 4",
    },
    Command {
        verb: "remove-index-reference",
        action: "remove_reference",
        arguments: &[REFERENCE],
        flags: &[],
        example: "document.json field --if-revision 5",
    },
    Command {
        verb: "generate-publication-index",
        action: "generate",
        arguments: &[("story", "new-story-id"), ("frame", "new-frame-id")],
        flags: &[
            ("page", "publication-page-id", true, &[]),
            ("rect-mm", "x,y,width,height[,padding]", true, &[]),
            ("title", "text", true, &[]),
        ],
        example: "document.json index index-frame --page page-2 --rect-mm 20,20,170,245 --title 'Subject index' --if-revision 6",
    },
    Command {
        verb: "refresh-publication-index",
        action: "refresh",
        arguments: &[],
        flags: &[],
        example: "document.json --if-revision 7",
    },
];

pub(super) fn help() -> Value {
    json!({
        "references":"Offsets are zero-based Unicode scalar positions pointing at non-whitespace story characters. Replace a reference with the same ID to retarget it. Remove references before deleting a source story or replacing text across an anchor.",
        "numbers":"Resolve each marker against its current composed page. Explicit folios override numbering. A page without a visible folio uses its position plus the publication starting number.",
        "output":"Create one editable index story and frame. Lowercase topic keys sort and group duplicates. Pages are sorted numerically and deduplicated. Overset or unplaced references prevent generation or refresh.",
        "refresh":"Refresh replaces the index story text and preserves its frame placement. Generated text remains standard editable publication content. References themselves are native project data.",
        "batch":{"op":"publication_index","edit":{"action":"set_reference","id":"field","story":"article","offset":0,"topic":"Field data"}}
    })
}

pub(super) fn run(
    project: &ProjectFile,
    command: &Command,
    args: &[String],
    mut options: Options<'_>,
    revision: Option<u64>,
) -> Result<Option<Value>> {
    let value = |options: &mut Options<'_>, name: &str| {
        options
            .remove(name)
            .map(str::to_owned)
            .ok_or_else(|| format!("missing {name}"))
    };
    let edit = match command.action {
        "inspect" => {
            let snapshot = project.read().map_err(|error| error.to_string())?;
            if revision.is_some_and(|revision| snapshot.revision != revision) {
                return Err(liris::ProjectError::Conflict {
                    current_revision: snapshot.revision,
                }
                .to_string());
            }
            let mut result = snapshot.document.publication_index()?;
            result["revision"] = json!(snapshot.revision);
            return Ok(Some(result));
        }
        "set_reference" => json!({
            "action":command.action, "id":args[0],
            "story":value(&mut options, "--story")?,
            "offset":value(&mut options, "--offset")?.parse::<usize>().map_err(|_| "--offset requires a nonnegative character position")?,
            "topic":value(&mut options, "--topic")?,
        }),
        "remove_reference" => json!({"action":command.action,"id":args[0]}),
        "generate" => json!({
            "action":command.action, "story":args[0], "frame":args[1],
            "page":value(&mut options, "--page")?,
            "rect":super::stories::rect(&value(&mut options, "--rect-mm")?)?,
            "title":value(&mut options, "--title")?,
        }),
        "refresh" => json!({"action":command.action}),
        _ => return Err("Unknown publication index operation".into()),
    };
    let batch = EditBatch::try_from(vec![json!({"op":"publication_index","edit":edit})])
        .map_err(|error| error.to_string())?;
    let saved = project
        .update(revision, ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"action":command.verb,"revision":saved.revision}),
    ))
}
