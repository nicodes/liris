use liris::{
    EditBatch, PHOTO_MAX_DEVELOP_VARIANTS, PHOTO_MAX_LIBRARY_DEVELOP_VARIANTS, ProjectEdit,
    ProjectError, ProjectFile,
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

const LIST: &str = "list-develop-variants";
const SAVE: &str = "save-develop-variant";
const PREVIEW: &str = "preview-develop-variant";
const RESTORE: &str = "restore-develop-variant";
const RENAME: &str = "rename-develop-variant";
const REMOVE: &str = "remove-develop-variant";

pub(crate) const VERBS: &[&str] = &[LIST, SAVE, PREVIEW, RESTORE, RENAME, REMOVE];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let behavior = match verb {
        LIST => "List saved develop variant IDs and names for one catalog entry.",
        SAVE => "Save the photo's current development as a named variant.",
        PREVIEW => {
            "Compare the saved settings and predicted output size and image digest with the current photo."
        }
        RESTORE => "Restore the saved development of the specified photo in one undoable edit.",
        RENAME => "Rename the saved variant, preserving its ID and development settings.",
        REMOVE => "Remove the saved variant without changing the current development.",
        _ => return None,
    };
    let mut arguments = vec![
        argument("project", "project-file", true),
        argument("photo", "catalog-photo-id", true),
    ];
    let mut example = format!("liris photo {verb} catalog.json cedar");
    if verb != LIST {
        arguments.push(argument("variant", "develop-variant-id", true));
        example.push_str(" warm");
    }
    if matches!(verb, SAVE | RENAME) {
        arguments.push(argument("name", "display-name", true));
        example.push_str(" 'Warm exposure'");
    }
    example.push_str(" --if-revision 6");
    let usage = match verb {
        LIST => "PROJECT PHOTO [--if-revision N]",
        SAVE | RENAME => "PROJECT PHOTO VARIANT NAME --if-revision N",
        _ => "PROJECT PHOTO VARIANT --if-revision N",
    };
    Some(json!({
        "syntax":format!("liris photo {verb} {usage}"),
        "verb":verb,"arguments":arguments,"options":[option("if-revision","nonnegative-integer",verb!=LIST)],
        "examples":[example],"behavior":behavior,
        "scope":"Exposure, white balance, master tone curve, local masks, manual optics and crop. Restores use the retained originals. Catalog metadata, other photos and previously placed layers stay independent.",
        "limits":{"per_photo":PHOTO_MAX_DEVELOP_VARIANTS,"per_library":PHOTO_MAX_LIBRARY_DEVELOP_VARIANTS}
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let positions = match verb {
        LIST => 2,
        SAVE | RENAME => 4,
        _ => 3,
    };
    let help = "Expected project, photo ID, and where applicable variant ID and display name, followed by --if-revision N";
    if args.len() < positions {
        return Err(help.into());
    }
    let revision = match &args[positions..] {
        [] if verb == LIST => None,
        [flag, revision] if flag == "--if-revision" => Some(
            revision
                .parse::<u64>()
                .map_err(|_| "--if-revision requires a nonnegative integer")?,
        ),
        _ => return Err(help.into()),
    };
    let path = ProjectFile::new(&args[0]);
    let photo = &args[1];
    let read = matches!(verb, LIST | PREVIEW);
    let mut report = if read {
        let snapshot = path.read().map_err(|error| error.to_string())?;
        if revision.is_some_and(|revision| revision != snapshot.revision) {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        let mut report = if verb == LIST {
            snapshot.document.photo_develop_variants(photo)?
        } else {
            snapshot.document.preview_edit(json!({
                "op":"photo_develop_variant","action":"restore","photo":photo,"id":args[2]
            }))?
        };
        report["revision"] = json!(snapshot.revision);
        report
    } else {
        let action = match verb {
            SAVE => "save",
            RESTORE => "restore",
            RENAME => "rename",
            REMOVE => "remove",
            _ => return Err("Unknown develop variant command".into()),
        };
        let mut change =
            json!({"op":"photo_develop_variant","action":action,"photo":photo,"id":args[2]});
        if matches!(verb, SAVE | RENAME) {
            change["name"] = json!(args[3]);
        }
        let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
        let snapshot = path
            .update(revision, ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?;
        json!({"photo":photo,"id":args[2],"action":action,"revision":snapshot.revision})
    };
    report["command"] = json!(verb);
    Ok(Some(report))
}
