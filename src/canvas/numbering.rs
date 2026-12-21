use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile, PublicationSectionEdit};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(super) const VERBS: &[&str] = &[
    "read-publication-numbering",
    "preview-publication-numbering",
    "apply-publication-numbering",
];

pub(super) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let read = verb == VERBS[0];
    let mut options = vec![option("if-revision", "nonnegative-integer", true)];
    let edit = json!({"kind":"set","page":"page-1","section":{"start":1,"style":"lower-roman","prefix":"F-","include_prefix":true,"marker":"Front matter"}});
    let (syntax, example) = if read {
        (String::new(), String::new())
    } else {
        options.push(option("edit", "section-edit-json", true));
        (" --edit JSON".into(), format!(" --edit '{edit}'"))
    };
    let mut result = json!({
        "verb":verb, "syntax":format!("liris canvas {verb} PROJECT{syntax} --if-revision N"),
        "arguments":[argument("project","project-file",true)], "options":options,
        "examples":[format!("liris canvas {verb} book.json{example} --if-revision 6")],
        "behavior":"Read saved page labels and rendered folios, preview or change one stable page-anchored numbering section. A null start continues the preceding numeric sequence. A set replaces that section's complete settings; remove restores the preceding numbering. Apply is one Undo.",
        "limits":"Arabic, upper/lower Roman, repeated upper/lower letters, and Arabic widths 2–4. Roman falls back to Arabic above 3999. Letter labels stop at 208. Prefixes accept up to 8 printable ASCII characters excluding plus and comma. Sections change labels independently of saved paper side and facing layout. Chapter numbering and Kanji are outside the supported section styles.",
        "edit_examples":[edit,{"kind":"remove","page":"page-1"}],
        "route":"GET [PROJECT_PREFIX]/publication-numbering?revision=N[&edit=JSON]",
    });
    if !read {
        result["batch_example"] = json!([{"op":"edit_publication_numbering","edit":edit}]);
    }
    Some(result)
}

pub(super) fn run(project: &ProjectFile, verb: &str, args: &[String]) -> Result<Option<Value>> {
    if !args.len().is_multiple_of(2) {
        return Err("Provide values for the numbering options".into());
    }
    let mut revision = None;
    let mut edit: Option<PublicationSectionEdit> = None;
    for pair in args.chunks_exact(2) {
        match pair[0].as_str() {
            "--if-revision" if revision.is_none() => {
                revision = Some(
                    pair[1]
                        .parse::<u64>()
                        .map_err(|_| "Expected a nonnegative revision")?,
                );
            }
            "--edit" if edit.is_none() && verb != VERBS[0] && pair[1].len() <= 4096 => {
                edit = Some(
                    serde_json::from_str(&pair[1])
                        .map_err(|error| format!("Invalid section edit: {error}"))?,
                );
            }
            flag => return Err(format!("Unexpected, repeated or oversized option {flag}")),
        }
    }
    let revision = revision.ok_or("Publication numbering requires --if-revision")?;
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if revision != snapshot.revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    if verb == VERBS[0] {
        return Ok(Some(
            json!({"revision":revision,"numbering":snapshot.document.read_publication_numbering()?}),
        ));
    }
    let edit = edit.ok_or("Provide --edit with a section edit JSON object")?;
    let numbering = snapshot
        .document
        .preview_publication_numbering(edit.clone())?;
    let revision = if verb == VERBS[2] {
        let batch =
            EditBatch::try_from(vec![json!({"op":"edit_publication_numbering","edit":edit})])
                .map_err(|error| error.to_string())?;
        project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
            .revision
    } else {
        revision
    };
    Ok(Some(json!({"revision":revision,"numbering":numbering})))
}
