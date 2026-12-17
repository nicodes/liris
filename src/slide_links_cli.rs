use std::collections::BTreeMap;

use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(super) const VERBS: &[&str] = &[
    "read-slide-links",
    "set-slide-link",
    "remove-slide-link",
    "add-slide-rectangle",
];

pub(super) fn describe(verb: &str) -> Option<Value> {
    let mut args = vec![
        argument("file", "project-file", true),
        argument("slide", "slide-id", true),
    ];
    let mut opts = vec![option(
        "if-revision",
        "nonnegative-integer",
        verb != "read-slide-links",
    )];
    if verb != "read-slide-links" {
        args.push(argument("id", "stable-object-or-link-id", true));
    }
    let (syntax, example) = match verb {
        "read-slide-links" => ("FILE SLIDE [--if-revision N]", "pier.json slide-1"),
        "set-slide-link" => {
            opts.extend([
                option("url", "http-or-https-url", false),
                option("destination-slide", "slide-id", false),
                option("text", "placeholder-id", false),
                option("start", "zero-based-scalar-offset", false),
                option("end", "exclusive-scalar-offset", false),
                option("shape", "object-id", false),
                option("tooltip", "text", false),
            ]);
            (
                "FILE SLIDE ID (--url URL | --destination-slide ID) (--text FIELD --start N --end N | --shape ID) [--tooltip TEXT] --if-revision N",
                "pier.json slide-1 map --url https://harbor.example.test/map --text title --start 0 --end 6 --if-revision 4",
            )
        }
        "remove-slide-link" => (
            "FILE SLIDE ID --if-revision N",
            "pier.json slide-1 map --if-revision 5",
        ),
        "add-slide-rectangle" => {
            opts.extend([
                option("bounds", "left,top,width,height-points", true),
                option("fill", "six-digit-rgb-hex", true),
                option("name", "display-name", false),
            ]);
            (
                "FILE SLIDE ID --bounds X,Y,W,H --fill '#RRGGBB' [--name TEXT] --if-revision N",
                "pier.json slide-1 button --bounds 90,180,170,75 --fill '#38617D' --if-revision 3",
            )
        }
        _ => return None,
    };
    let model = match verb {
        "add-slide-rectangle" => {
            "Create a filled rectangle in slide points. Use its ID with set-slide-link --shape to make it a link."
        }
        "remove-slide-link" => {
            "Remove a saved link by ID and leave the underlying shape or text intact."
        }
        "read-slide-links" => {
            "List saved text and shape links with their web addresses or destination slide IDs."
        }
        _ => {
            "Attach a link to one text range or shape. Use one HTTP/HTTPS URL or a saved slide ID. Text positions count Unicode scalar values. Offline slide jumps can target a hidden slide explicitly."
        }
    };
    Some(json!({
        "verb":verb,"syntax":format!("liris docs {verb} {syntax}"),
        "arguments":args,"options":opts,"examples":[format!("liris docs {verb} {example}")],
        "model":model,
    }))
}

pub(super) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let read = verb == "read-slide-links";
    let count = if read { 2 } else { 3 };
    if args.len() < count || !(args.len() - count).is_multiple_of(2) {
        return Err(format!(
            "Run liris docs describe {verb} for expected arguments."
        ));
    }
    let mut flags = BTreeMap::new();
    for pair in args[count..].chunks_exact(2) {
        if flags.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("Repeated option {}", pair[0]));
        }
    }
    let revision = flags
        .remove("--if-revision")
        .map(str::parse::<u64>)
        .transpose()
        .map_err(|_| "Invalid revision")?;
    let project = ProjectFile::new(&args[0]);
    let slide = &args[1];
    let snapshot = if read {
        finish(&flags)?;
        let snapshot = project.read().map_err(|error| error.to_string())?;
        if revision.is_some_and(|revision| revision != snapshot.revision) {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        snapshot
    } else {
        let expected = revision.ok_or_else(|| format!("{verb} requires --if-revision N"))?;
        let id = &args[2];
        let edit = match verb {
            "set-slide-link" => {
                let url = flags.remove("--url");
                let destination = flags.remove("--destination-slide");
                let address = match (url, destination) {
                    (Some(url), None) => ("url", url),
                    (None, Some(slide_id)) => ("slide_id", slide_id),
                    _ => return Err("Specify exactly one --url or --destination-slide".into()),
                };
                let tooltip = flags.remove("--tooltip").unwrap_or_default();
                let target = if let Some(field) = flags.remove("--text") {
                    let start = required(&mut flags, "--start")?
                        .parse::<usize>()
                        .map_err(|_| "Invalid text start")?;
                    let end = required(&mut flags, "--end")?
                        .parse::<usize>()
                        .map_err(|_| "Invalid text end")?;
                    json!({"kind":"text","field":field,"start":start,"end":end})
                } else {
                    json!({"kind":"shape","object":required(&mut flags,"--shape")?})
                };
                let mut link = json!({"id":id,"target":target,"tooltip":tooltip});
                link[address.0] = json!(address.1);
                json!({"action":"set","slide":slide,"link":link})
            }
            "remove-slide-link" => json!({"action":"remove","slide":slide,"id":id}),
            "add-slide-rectangle" => {
                let bounds = required(&mut flags, "--bounds")?
                    .split(',')
                    .map(str::parse::<f32>)
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(|_| "Invalid slide rectangle bounds")?;
                let bounds: [f32; 4] = bounds
                    .try_into()
                    .map_err(|_| "Expected four values in --bounds")?;
                if bounds.iter().any(|value| !value.is_finite()) {
                    return Err("Slide bounds must be finite".into());
                }
                json!({"action":"add-rectangle","slide":slide,"id":id,"name":flags.remove("--name").unwrap_or(id),"bounds":bounds,"fill":required(&mut flags,"--fill")?})
            }
            _ => return Err("Unknown slide link command".into()),
        };
        finish(&flags)?;
        let batch = EditBatch::try_from(vec![json!({"op":"edit_slide_links","edit":edit})])
            .map_err(|error| error.to_string())?;
        project
            .update(Some(expected), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
    };
    let mut view = snapshot.document.slide_web_links(slide)?;
    view["revision"] = json!(snapshot.revision);
    Ok(Some(view))
}

fn required<'a>(flags: &mut BTreeMap<&str, &'a str>, name: &str) -> Result<&'a str> {
    flags.remove(name).ok_or_else(|| format!("Expected {name}"))
}

fn finish(flags: &BTreeMap<&str, &str>) -> Result<()> {
    if let Some(key) = flags.keys().next() {
        return Err(format!("Unexpected option {key}"));
    }
    Ok(())
}
