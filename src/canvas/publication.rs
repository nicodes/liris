use std::{collections::BTreeMap, path::Path};

use liris::{EditBatch, ProjectEdit, ProjectFile, PublicationProofOptions};
use serde_json::{Value, json};

use crate::Result;

pub(super) type Options<'a> = BTreeMap<&'a str, &'a str>;

type Argument = (&'static str, &'static str);
type Flag = (&'static str, &'static str, bool, &'static [&'static str]);

pub(super) struct Command {
    pub(super) verb: &'static str,
    pub(super) action: &'static str,
    pub(super) arguments: &'static [Argument],
    pub(super) flags: &'static [Flag],
    pub(super) example: &'static str,
}

const ID: Argument = ("id", "publication-id");
const PAGE: Argument = ("page", "publication-page-id");
const ROOT: Argument = ("root", "inherited-layer-or-group-id");
const WIDTH: Flag = ("width-mm", "millimeters", true, &[]);
const HEIGHT: Flag = ("height-mm", "millimeters", true, &[]);
const SIDES: Flag = ("start-side", "enum", false, &["left", "right"]);
const LAYOUT: Flag = ("layout", "enum", false, &["facing", "single"]);
const START_NUMBER: Flag = ("start-number", "positive-integer", false, &[]);
const MARGINS: Flag = ("margins", "top-bottom-inside-outside-mm", false, &[]);
const PARENT: Flag = ("parent", "publication-parent-id-or-none", false, &[]);
const NAME: Flag = ("name", "text", false, &[]);
const REQUIRED_NAME: Flag = ("name", "text", true, &[]);
const FOLIOS: Flag = ("folios", "boolean", false, &["true", "false"]);

const COMMANDS: &[Command] = &[
    Command {
        verb: "start-publication",
        action: "start",
        arguments: &[],
        flags: &[WIDTH, HEIGHT, LAYOUT, SIDES, START_NUMBER, MARGINS],
        example: "document.json --width-mm 210 --height-mm 297",
    },
    Command {
        verb: "read-publication",
        action: "inspect",
        arguments: &[],
        flags: &[],
        example: "document.json",
    },
    Command {
        verb: "set-publication-layout",
        action: "set-layout",
        arguments: &[],
        flags: &[LAYOUT, SIDES, START_NUMBER, MARGINS],
        example: "document.json --layout facing --margins 12,15,18,12",
    },
    Command {
        verb: "add-parent",
        action: "add-parent",
        arguments: &[ID],
        flags: &[REQUIRED_NAME, FOLIOS],
        example: "document.json inside --name 'Interior'",
    },
    Command {
        verb: "set-parent",
        action: "set-parent",
        arguments: &[ID],
        flags: &[NAME, FOLIOS],
        example: "document.json parent-a --folios false",
    },
    Command {
        verb: "add-page",
        action: "add-page",
        arguments: &[PAGE],
        flags: &[
            REQUIRED_NAME,
            PARENT,
            ("at", "one-based-page-position", false, &[]),
        ],
        example: "document.json page-2 --name 'Interior' --parent parent-a",
    },
    Command {
        verb: "set-page",
        action: "set-page",
        arguments: &[PAGE],
        flags: &[
            NAME,
            PARENT,
            ("folio", "auto-hidden-or-positive-integer", false, &[]),
            (
                "margins",
                "top-bottom-inside-outside-mm-or-inherit",
                false,
                &[],
            ),
        ],
        example: "document.json page-1 --folio hidden",
    },
    Command {
        verb: "move-page",
        action: "move-page",
        arguments: &[PAGE, ("position", "one-based-page-position")],
        flags: &[],
        example: "document.json page-2 1",
    },
    Command {
        verb: "remove-page",
        action: "remove-page",
        arguments: &[PAGE],
        flags: &[],
        example: "document.json page-2",
    },
    Command {
        verb: "override-item",
        action: "override-item",
        arguments: &[PAGE, ROOT],
        flags: &[],
        example: "document.json page-1 header",
    },
    Command {
        verb: "revert-item",
        action: "revert-item",
        arguments: &[PAGE, ROOT],
        flags: &[],
        example: "document.json page-1 header",
    },
    Command {
        verb: "detach-page",
        action: "detach-page",
        arguments: &[PAGE],
        flags: &[],
        example: "document.json page-1",
    },
    Command {
        verb: "revert-page",
        action: "revert-page",
        arguments: &[PAGE],
        flags: &[],
        example: "document.json page-1",
    },
    Command {
        verb: "read-text-wrap",
        action: "inspect-wrap",
        arguments: &[],
        flags: &[],
        example: "document.json --if-revision 8",
    },
    Command {
        verb: "set-text-wrap",
        action: "set-text-wrap",
        arguments: &[ROOT],
        flags: &[
            ("mode", "enum", true, &["off", "bounds", "jump"]),
            (
                "side",
                "enum",
                false,
                &[
                    "both",
                    "left",
                    "right",
                    "largest",
                    "toward_spine",
                    "away_from_spine",
                ],
            ),
            (
                "offset-mm",
                "uniform-or-top-left-bottom-right-mm",
                false,
                &[],
            ),
            ("apply-to-inherited", "boolean", false, &["true", "false"]),
        ],
        example: "document.json photo --mode bounds --side both --offset-mm 4,3,4,3 --if-revision 8",
    },
    Command {
        verb: "clear-text-wrap",
        action: "clear-text-wrap",
        arguments: &[ROOT],
        flags: &[],
        example: "document.json photo --if-revision 9",
    },
    Command {
        verb: "export-proof",
        action: "proof",
        arguments: &[("output", "pdf-file-or-stdout")],
        flags: &[
            ("layout", "enum", false, &["pages", "spreads"]),
            ("scale", "integer", false, &["1", "2", "3"]),
            ("allow-overset", "boolean", false, &["true", "false"]),
        ],
        example: "document.json proof.pdf --layout spreads --scale 2",
    },
];

pub(crate) fn verbs() -> impl Iterator<Item = &'static str> {
    COMMANDS
        .iter()
        .chain(super::stories::COMMANDS)
        .chain(super::idml::COMMANDS)
        .chain(super::tables::COMMANDS)
        .chain(super::penpot::COMMANDS)
        .chain(super::component_cli::COMMANDS)
        .map(|command| command.verb)
}

fn command(verb: &str) -> Option<&'static Command> {
    COMMANDS
        .iter()
        .chain(super::stories::COMMANDS)
        .chain(super::idml::COMMANDS)
        .chain(super::tables::COMMANDS)
        .chain(super::penpot::COMMANDS)
        .chain(super::component_cli::COMMANDS)
        .find(|command| command.verb == verb)
}

fn syntax(command: &Command) -> String {
    command
        .arguments
        .iter()
        .map(|(name, _)| name.to_ascii_uppercase())
        .chain(command.flags.iter().map(|(name, kind, required, values)| {
            let value = if values.is_empty() {
                kind.to_ascii_uppercase()
            } else {
                values.join("|")
            };
            let flag = format!("--{name} {value}");
            if *required { flag } else { format!("[{flag}]") }
        }))
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let command = command(verb)?;
    let arguments: Vec<_> = std::iter::once(("file", "project-file"))
        .filter(|_| !matches!(verb, "inspect-idml" | "inspect-penpot"))
        .chain(command.arguments.iter().copied())
        .map(|(name, kind)| crate::argument(name, kind, true))
        .collect();
    let options: Vec<_> = command
        .flags
        .iter()
        .copied()
        .chain(
            [(
                "if-revision",
                "nonnegative-integer",
                verb == "place-penpot",
                &[][..],
            )]
            .into_iter()
            .filter(|_| {
                !matches!(
                    verb,
                    "inspect-idml" | "import-idml" | "inspect-penpot" | "import-penpot"
                )
            }),
        )
        .map(|(name, kind, required, values)| {
            let mut field = crate::option(name, kind, required);
            if !values.is_empty() {
                field["values"] = json!(values);
            }
            field
        })
        .collect();
    Some(json!({
        "verb":verb,"syntax":syntax(command),"arguments":arguments,"options":options,
        "examples":[format!("liris canvas {verb} {}",command.example)],
        "publication":help(),
        "stories":super::stories::help(),
        "idml":super::idml::help(),
        "tables":super::tables::help(),
        "penpot":super::penpot::help(),
        "components":super::component_cli::help()
    }))
}

pub(crate) fn help() -> Value {
    json!({
        "usage":"liris canvas VERB PROJECT [arguments] [--if-revision N]",
        "commands":COMMANDS.iter().map(|command| (command.verb,syntax(command))).collect::<BTreeMap<_,_>>(),
        "units":"Publication dimensions and margins use millimeters. Page and parent artboards in inspection use CSS pixels at 96 pixels per inch. Position is one-based.",
        "behavior":"Parent artwork on a parent board appears below page artwork. Override a top-level inherited item to edit a local copy while inheriting siblings. Detach a page to copy all parent artwork. Revert removes only generated copies. The default parent has automatic outside-edge folios.",
        "text_wrap":"Set live wrap on top-level publication artwork. Parent rules affect local overrides by default. Use --apply-to-inherited true to wrap on all pages that inherit a parent item. Bounds wrap keeps available line segments; jump skips intersecting rows. Off disables the parent rule on a local override. Clear restores the inherited rule or removes the explicit rule. Signed offsets use millimeters and apply in top, left, bottom and right order. IDML export requires consent to omit wrap rules.",
        "proof":"PDF proof exports single trim pages or facing spreads at actual size with lossless RGB artwork. Scale controls raster resolution at 96, 192 or 288 pixels per inch. Proofs refuse overset stories unless --allow-overset true is given. Native SVG and PNG render artwork by explicit page board ID.",
        "batch":{"op":"publication","edit":{"action":"add_page","id":"page-2","name":"Page 2","parent":"parent-a"}}
    })
}

pub(crate) fn run(project: &ProjectFile, verb: &str, args: &[String]) -> Result<Option<Value>> {
    let command = command(verb).ok_or("unknown Canvas publication verb")?;
    let action = command.action;
    let positions = command.arguments.len();
    if args.len() < positions || !(args.len() - positions).is_multiple_of(2) {
        return Err(format!(
            "Expected {verb} PROJECT {} [--if-revision N]",
            syntax(command)
        ));
    }
    let (positionals, flags) = args.split_at(positions);
    let mut options = Options::new();
    for entry in flags.chunks_exact(2) {
        if !entry[0].starts_with("--") || options.insert(&entry[0], &entry[1]).is_some() {
            return Err(format!(
                "invalid or repeated publication option {:?}",
                entry[0]
            ));
        }
    }
    let revision = optional_number::<u64>(&mut options, "--if-revision")?;
    if super::penpot::COMMANDS.iter().any(|item| item.verb == verb) {
        return super::penpot::run(project, command, positionals, options, revision);
    }
    if super::idml::COMMANDS.iter().any(|item| item.verb == verb) {
        if command.action == "preflight" && !options.is_empty() {
            return Err("IDML export inspection accepts only --if-revision".into());
        }
        return super::idml::run(project, command, positionals, options, revision);
    }
    if super::tables::COMMANDS.iter().any(|item| item.verb == verb) {
        return super::tables::run(project, command, positionals, options, revision);
    }
    if super::component_cli::COMMANDS
        .iter()
        .any(|item| item.verb == verb)
    {
        return super::component_cli::run(project, command, positionals, options, revision);
    }
    if super::stories::COMMANDS
        .iter()
        .any(|item| item.verb == verb)
    {
        for &(flag, _, required, _) in command.flags {
            if required && !options.contains_key(format!("--{flag}").as_str()) {
                return Err(format!("missing --{flag}"));
            }
        }
        if let Some(flag) = options.keys().find(|name| {
            !command
                .flags
                .iter()
                .any(|(flag, _, _, _)| name.strip_prefix("--") == Some(*flag))
        }) {
            return Err(format!("unexpected story option {flag:?}"));
        }
        return super::stories::run(project, command, positionals, options, revision);
    }
    if matches!(action, "inspect" | "inspect-wrap" | "proof") {
        let snapshot = project.read().map_err(|error| error.to_string())?;
        if revision.is_some_and(|revision| revision != snapshot.revision) {
            return Err(liris::ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        if matches!(action, "inspect" | "inspect-wrap") {
            no_extra_options(&options)?;
            let mut output = if action == "inspect" {
                snapshot.document.publication_info()?
            } else {
                snapshot.document.publication_wrap_info()?
            };
            output["revision"] = json!(snapshot.revision);
            return Ok(Some(output));
        }
        let proof_options = PublicationProofOptions {
            spreads: match options.remove("--layout").unwrap_or("pages") {
                "pages" => false,
                "spreads" => true,
                _ => return Err("PDF --layout must be pages or spreads".into()),
            },
            scale: optional_number(&mut options, "--scale")?.unwrap_or(2),
            allow_overset: options
                .remove("--allow-overset")
                .map(boolean)
                .transpose()?
                .unwrap_or(false),
        };
        no_extra_options(&options)?;
        let target = &positionals[0];
        if target == "-" {
            let (pdf, summary) = snapshot
                .document
                .publication_proof(proof_options, || false)?;
            if summary.overset_characters > 0
                || summary.overset_table_rows > 0
                || summary.overset_table_cells > 0
            {
                crate::diagnostic(
                    json!({"warning":"proof omits overset content","overset_characters":summary.overset_characters,"overset_stories":summary.overset_stories,"overset_table_rows":summary.overset_table_rows,"overset_table_cells":summary.overset_table_cells}),
                );
            }
            return crate::write_binary_stdout(&pdf);
        }
        let (bytes, proof) = snapshot
            .write_publication_proof(Path::new(target), proof_options)
            .map_err(|error| error.to_string())?;
        return Ok(Some(
            json!({"revision":snapshot.revision,"output":target,"bytes":bytes,"proof":proof}),
        ));
    }
    let edit = edit(action, positionals, &mut options)?;
    no_extra_options(&options)?;
    let changes = EditBatch::try_from(vec![json!({"op":"publication","edit":edit})])
        .map_err(|error| error.to_string())?;
    let saved = project
        .update(revision, ProjectEdit::Batch(changes))
        .map_err(|error| error.to_string())?;
    Ok(Some(json!({"revision":saved.revision,"action":verb})))
}

fn edit(action: &str, args: &[String], options: &mut Options<'_>) -> Result<Value> {
    let mut edit = json!({"action":action.replace('-',"_")});
    if matches!(action, "start" | "set-layout") {
        if action == "start" {
            for (flag, name) in [("--width-mm", "width_mm"), ("--height-mm", "height_mm")] {
                edit[name] = json!(
                    optional_number::<f64>(options, flag)?
                        .ok_or_else(|| format!("missing {flag}"))?
                );
            }
        }
        if let Some(layout) = options.remove("--layout") {
            edit["facing"] = json!(facing(layout)?);
        }
        if let Some(side) = options.remove("--start-side") {
            edit["start_side"] = json!(side);
        }
        if let Some(number) = optional_number::<u32>(options, "--start-number")? {
            edit["start_number"] = json!(number);
        }
    } else if matches!(action, "override-item" | "revert-item") {
        edit["page"] = json!(args[0]);
        edit["source"] = json!(args[1]);
    } else {
        edit["id"] = json!(args[0]);
        match action {
            "add-parent" | "set-parent" | "add-page" | "set-page" => {
                if let Some(name) = options.remove("--name") {
                    edit["name"] = json!(name);
                } else if action.starts_with("add-") {
                    return Err("adding a publication item requires --name".into());
                }
                if action.ends_with("-parent") {
                    if let Some(value) = options.remove("--folios") {
                        edit["folios"] = json!(boolean(value)?);
                    }
                } else if let Some(parent) = options.remove("--parent") {
                    if parent == "none" && action == "set-page" {
                        edit["clear_parent"] = json!(true);
                    } else if parent != "none" {
                        edit["parent"] = json!(parent);
                    }
                }
                if action == "add-page"
                    && let Some(at) = optional_number::<usize>(options, "--at")?
                {
                    edit["at"] = json!(at);
                }
                if action == "set-page"
                    && let Some(value) = options.remove("--folio")
                {
                    edit["folio"] = match value {
                        "auto" => json!("inherit"),
                        "hidden" => json!("hidden"),
                        _ => json!({"number":number::<u32>(value,"--folio")?}),
                    };
                }
            }
            "move-page" => edit["at"] = json!(number::<usize>(&args[1], "page position")?),
            "set-text-wrap" => {
                let mode = options
                    .remove("--mode")
                    .ok_or("text wrap requires --mode")?;
                let side = options.remove("--side").unwrap_or("both");
                let offsets = options
                    .remove("--offset-mm")
                    .map(wrap_offsets)
                    .transpose()?
                    .unwrap_or_default();
                let propagate = options
                    .remove("--apply-to-inherited")
                    .map(boolean)
                    .transpose()?
                    .unwrap_or(false);
                edit["rule"] = json!({"mode":mode,"side":side,"offsets_mm":offsets,"apply_to_inherited":propagate});
            }

            _ => {}
        }
    }
    if matches!(action, "start" | "set-layout" | "set-page")
        && let Some(raw) = options.remove("--margins")
    {
        if action == "set-page" && raw == "inherit" {
            edit["inherit_margins"] = json!(true);
        } else {
            let fields: Vec<_> = raw
                .split(',')
                .map(|part| number::<f64>(part, "--margins"))
                .collect::<Result<_>>()?;
            let [top, bottom, inside, outside] = fields[..] else {
                return Err("margins require four comma-separated numbers".into());
            };
            edit["margins"] = json!({"top":top,"bottom":bottom,"inside":inside,"outside":outside});
        }
    }
    Ok(edit)
}

fn wrap_offsets(value: &str) -> Result<[f64; 4]> {
    let parsed = value
        .split(',')
        .map(|part| number::<f64>(part.trim(), "--offset-mm"))
        .collect::<Result<Vec<_>>>()?;
    if parsed.iter().any(|number| !number.is_finite()) {
        return Err("wrap offsets must be finite".into());
    }
    match parsed.as_slice() {
        [all] => Ok([*all; 4]),
        [top, left, bottom, right] => Ok([*top, *left, *bottom, *right]),
        _ => Err("wrap offsets require one value or top,left,bottom,right".into()),
    }
}

fn facing(value: &str) -> Result<bool> {
    match value {
        "facing" => Ok(true),
        "single" => Ok(false),
        _ => Err("publication layout must be facing or single".into()),
    }
}

fn boolean(value: &str) -> Result<bool> {
    match value {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err("expected true or false".into()),
    }
}

fn number<T: std::str::FromStr>(value: &str, field: &str) -> Result<T> {
    value
        .parse()
        .map_err(|_| format!("invalid number for {field}"))
}

fn optional_number<T: std::str::FromStr>(
    options: &mut Options<'_>,
    field: &str,
) -> Result<Option<T>> {
    options
        .remove(field)
        .map(|raw| number(raw, field))
        .transpose()
}

fn no_extra_options(options: &Options<'_>) -> Result<()> {
    if let Some(key) = options.keys().next() {
        return Err(format!("unexpected publication option {key:?}"));
    }
    Ok(())
}
