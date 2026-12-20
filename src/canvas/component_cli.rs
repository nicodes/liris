use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use super::publication::{Command, Options};
use crate::Result;

type Flag = (&'static str, &'static str, bool, &'static [&'static str]);
const COMPONENT: (&str, &str) = ("component", "canvas-component-id");
const INSTANCE: (&str, &str) = ("instance", "canvas-component-instance-id");
const ROOT: (&str, &str) = ("root", "top-level-layer-or-group-id");
const ROLE: (&str, &str) = ("role", "stable-source-role-id");
const VARIANT: Flag = ("variant", "variant-id", false, &[]);
const NAME: Flag = ("name", "text", false, &[]);
const X: Flag = ("x", "pixels", false, &[]);
const Y: Flag = ("y", "pixels", false, &[]);
const BOOL: &[&str] = &["true", "false"];

const ROLES: Flag = ("roles", "comma-separated-role-ids", false, &[]);
const FIELDS: Flag = ("fields", "comma-separated-fields", false, &[]);

pub(super) fn requires_revision(verb: &str) -> bool {
    matches!(
        verb,
        "preview-component-overrides" | "reset-component-overrides" | "promote-component-overrides"
    )
}

pub(super) const COMMANDS: &[Command] = &[
    Command {
        verb: "read-components",
        action: "read",
        arguments: &[],
        flags: &[("instance", "instance-id", false, &[])],
        example: "design.json --instance reserve --if-revision 12",
    },
    Command {
        verb: "create-component",
        action: "create",
        arguments: &[COMPONENT, ROOT],
        flags: &[VARIANT, NAME, ("variant-name", "text", false, &[])],
        example: "design.json button primary-art --name 'Ferry button' --variant primary --if-revision 5",
    },
    Command {
        verb: "add-component-variant",
        action: "add_variant",
        arguments: &[COMPONENT, ("variant", "variant-id"), ROOT],
        flags: &[NAME],
        example: "design.json button quiet quiet-art --name Quiet --if-revision 6",
    },
    Command {
        verb: "place-component",
        action: "place",
        arguments: &[COMPONENT, INSTANCE],
        flags: &[
            VARIANT,
            NAME,
            ("x", "pixels", true, &[]),
            ("y", "pixels", true, &[]),
            ("parent", "group-or-frame-id", false, &[]),
        ],
        example: "design.json button reserve --variant primary --x 36 --y 52 --if-revision 7",
    },
    Command {
        verb: "set-component-instance",
        action: "set_instance",
        arguments: &[INSTANCE],
        flags: &[VARIANT, NAME, X, Y],
        example: "design.json reserve --variant quiet --if-revision 8",
    },
    Command {
        verb: "set-component-override",
        action: "set_override",
        arguments: &[INSTANCE, ROLE],
        flags: &[
            ("text", "unicode-text", false, &[]),
            ("fill", "hex-or-none", false, &[]),
            ("stroke", "hex-or-none", false, &[]),
            ("visible", "boolean", false, BOOL),
            ("opacity", "fraction", false, &[]),
        ],
        example: "design.json reserve button-caption --text 'Book two seats' --if-revision 9",
    },
    Command {
        verb: "clear-component-override",
        action: "clear_override",
        arguments: &[INSTANCE, ROLE],
        flags: &[(
            "field",
            "enum",
            false,
            &["text", "fill", "stroke", "visible", "opacity"],
        )],
        example: "design.json reserve button-caption --field text --if-revision 10",
    },
    Command {
        verb: "preview-component-overrides",
        action: "preview_transfer",
        arguments: &[INSTANCE],
        flags: &[("mode", "enum", true, &["reset", "promote"]), ROLES, FIELDS],
        example: "design.json reserve --mode promote --roles button-caption --fields text --if-revision 10",
    },
    Command {
        verb: "reset-component-overrides",
        action: "reset_transfer",
        arguments: &[INSTANCE],
        flags: &[ROLES, FIELDS],
        example: "design.json reserve --fields opacity --if-revision 10",
    },
    Command {
        verb: "promote-component-overrides",
        action: "promote_transfer",
        arguments: &[INSTANCE],
        flags: &[ROLES, FIELDS],
        example: "design.json reserve --roles button-caption --fields text --if-revision 10",
    },
    Command {
        verb: "detach-component-instance",
        action: "detach",
        arguments: &[INSTANCE],
        flags: &[],
        example: "design.json reserve --if-revision 11",
    },
];

pub(crate) fn help() -> Value {
    json!({
        "commands":COMMANDS.iter().map(|command| command.verb).collect::<Vec<_>>(),
        "model":"A component references static top-level source artwork. Compatible variant trees share stable roles from the default source. Place materializes a linked group, retaining native artwork and its layout. Update the source artwork to propagate changes.",
        "overrides":"Set or clear local text, fill, stroke, visibility or opacity by instance and role ID. Inspect each role's source, local override and effective values. The selection of named variants and local overrides is independent for each instance.",
        "role_transfer":"Preview, reset or promote saved local overrides with a required revision and optional role/field filters (text, fill, stroke, visible, opacity). Promotion updates the active variant source and retains competing overrides. Reset affects only the selected instance's local fields.",
        "limits":"Shapes, point text and embedded static raster artwork are supported, including nested ordinary groups and frames. Sources cannot include linked components, Smart Objects or time-based artwork. Component source role trees remain stable while linked.",
        "exchange":"SVG and raster outputs contain the effective artwork. The native project retains links, overrides and named variants. Prototype links attached to instance layers retain the same layer IDs after switching or detaching.",
        "batch":{"op":"component","edit":{"action":"set_override","id":"reserve","role":"button-caption","fields":{"text":"Book two seats"}}},
    })
}

pub(super) fn run(
    source: &ProjectFile,
    command: &Command,
    args: &[String],
    mut flags: Options<'_>,
    revision: Option<u64>,
) -> Result<Option<Value>> {
    for &(name, _, required, _) in command.flags {
        if required && !flags.contains_key(format!("--{name}").as_str()) {
            return Err(format!("missing --{name}"));
        }
    }
    if let Some(flag) = flags.keys().find(|key| {
        !command
            .flags
            .iter()
            .any(|(name, _, _, _)| key.strip_prefix("--") == Some(*name))
    }) {
        return Err(format!("unexpected component option {flag:?}"));
    }
    if requires_revision(command.verb) && revision.is_none() {
        return Err("component override transfer requires --if-revision".into());
    }
    if command.action == "read" {
        let snapshot = source.read().map_err(|error| error.to_string())?;
        if revision.is_some_and(|revision| revision != snapshot.revision) {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        let mut output = snapshot.document.canvas_components()?;
        if let Some(id) = flags.remove("--instance") {
            let instances = output["instances"]
                .as_array_mut()
                .expect("component instances");
            instances.retain(|item| item["id"] == id);
            if instances.is_empty() {
                return Err(format!("unknown component instance {id:?}"));
            }
        }
        output["revision"] = json!(snapshot.revision);
        return Ok(Some(output));
    }
    let edit = edit(command.action, args, &mut flags)?;
    if command.action == "preview_transfer" {
        let snapshot = source.read().map_err(|error| error.to_string())?;
        if revision != Some(snapshot.revision) {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        let mut output = snapshot
            .document
            .preview_edit(json!({"op":"component","edit":edit}))?;
        output["revision"] = json!(snapshot.revision);
        return Ok(Some(output));
    }
    let id = edit["id"].clone();
    let batch = EditBatch::try_from(vec![json!({"op":"component","edit":edit})])
        .map_err(|error| error.to_string())?;
    let saved = source
        .update(revision, ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"action":command.verb,"id":id,"revision":saved.revision}),
    ))
}

fn edit(action: &str, args: &[String], flags: &mut Options<'_>) -> Result<Value> {
    let mut output = json!({"action":action,"id":args[0]});
    match action {
        "create" => {
            output["root"] = json!(args[1]);
            output["name"] = json!(flags.remove("--name").unwrap_or(&args[0]));
            output["variant"] = json!(flags.remove("--variant").unwrap_or("default"));
            if let Some(name) = flags.remove("--variant-name") {
                output["variant_name"] = json!(name);
            }
        }
        "add_variant" => {
            output["variant"] = json!(args[1]);
            output["root"] = json!(args[2]);
            output["name"] = json!(flags.remove("--name").unwrap_or(&args[1]));
        }
        "place" | "set_instance" => {
            if action == "place" {
                output["component"] = json!(args[0]);
                output["id"] = json!(args[1]);
                if let Some(parent) = flags.remove("--parent") {
                    output["parent"] = json!(parent);
                }
            }
            for (flag, key) in [("--variant", "variant"), ("--name", "name")] {
                if let Some(value) = flags.remove(flag) {
                    output[key] = json!(value);
                }
            }
            for (flag, key) in [("--x", "x"), ("--y", "y")] {
                if let Some(value) = flags.remove(flag) {
                    output[key] = json!(number(value, flag)?);
                }
            }
        }
        "set_override" => {
            output["role"] = json!(args[1]);
            let mut fields = json!({});
            for (flag, key) in [
                ("--text", "text"),
                ("--fill", "fill"),
                ("--stroke", "stroke"),
            ] {
                if let Some(value) = flags.remove(flag) {
                    fields[key] = json!(value);
                }
            }
            if let Some(value) = flags.remove("--visible") {
                fields["visible"] = json!(
                    value
                        .parse::<bool>()
                        .map_err(|_| "--visible requires true or false")?
                );
            }
            if let Some(value) = flags.remove("--opacity") {
                fields["opacity"] = json!(number(value, "--opacity")?);
            }
            output["fields"] = fields;
        }
        "clear_override" => {
            output["role"] = json!(args[1]);
            if let Some(field) = flags.remove("--field") {
                output["field"] = json!(field);
            }
        }
        "preview_transfer" | "reset_transfer" | "promote_transfer" => {
            output["action"] = json!("transfer_overrides");
            output["mode"] = json!(match action {
                "preview_transfer" => flags.remove("--mode").ok_or("missing --mode")?,
                "reset_transfer" => "reset",
                _ => "promote",
            });
            for key in ["roles", "fields"] {
                if let Some(csv) = flags.remove(format!("--{key}").as_str()) {
                    let items: Vec<_> = csv.split(',').map(str::trim).collect();
                    if items.iter().any(|item| item.is_empty()) {
                        return Err(format!("--{key} requires comma-separated values"));
                    }
                    output[key] = json!(items);
                }
            }
        }
        "detach" => {}
        _ => return Err("unknown component command".into()),
    }
    Ok(output)
}

fn number(raw: &str, flag: &str) -> Result<f64> {
    raw.parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("{flag} requires a finite number"))
}
