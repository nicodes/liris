use std::{collections::BTreeMap, path::Path};

use liris::{
    EditBatch, PRESS_PROFILE_MAX_BYTES, ProjectEdit, ProjectFile, PublicationEditionFormat,
    PublicationEditionOptions, PublicationPressOptions, PublicationProofOptions,
};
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
const EDITION_FLAGS: &[Flag] = &[
    ("format", "enum", false, &["epub", "fixed-epub", "pptx"]),
    ("title", "text", false, &[]),
    ("author", "text", false, &[]),
    ("language", "language-tag", false, &[]),
    ("pages", "one-based-positions", false, &[]),
    ("allow-loss", "boolean", false, &["true", "false"]),
];
const PRESS_FLAGS: &[Flag] = &[
    ("profile", "cmyk-icc-file", true, &[]),
    ("condition", "text", false, &[]),
    ("title", "text", false, &[]),
    (
        "bleed-mm",
        "uniform-or-top-right-bottom-left-mm",
        false,
        &[],
    ),
    ("scale", "integer", false, &["1", "2", "3"]),
    ("crop-marks", "boolean", false, &["true", "false"]),
    ("bleed-marks", "boolean", false, &["true", "false"]),
    ("allow-overset", "boolean", false, &["true", "false"]),
];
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
    Command {
        verb: "inspect-publication-export",
        action: "edition-report",
        arguments: &[],
        flags: EDITION_FLAGS,
        example: "document.json --format pptx --pages 1-3 --if-revision 4",
    },
    Command {
        verb: "export-publication",
        action: "edition",
        arguments: &[("output", "epub-pptx-file-or-stdout")],
        flags: EDITION_FLAGS,
        example: "document.json harbor.epub --format fixed-epub --title Harbor --if-revision 4",
    },
    Command {
        verb: "inspect-press-pdf",
        action: "press-report",
        arguments: &[],
        flags: PRESS_FLAGS,
        example: "document.json --profile printer.icc --bleed-mm 3 --crop-marks true --if-revision 4",
    },
    Command {
        verb: "export-press-pdf",
        action: "press",
        arguments: &[("output", "pdf-file-or-stdout")],
        flags: PRESS_FLAGS,
        example: "document.json harbor.pdf --profile printer.icc --bleed-mm 3 --crop-marks true --if-revision 4",
    },
];

pub(crate) fn verbs() -> impl Iterator<Item = &'static str> {
    COMMANDS
        .iter()
        .chain(super::stories::COMMANDS)
        .chain(super::index::COMMANDS)
        .chain(super::relink::COMMANDS)
        .chain(super::idml::COMMANDS)
        .chain(super::tables::COMMANDS)
        .chain(super::penpot::COMMANDS)
        .chain(super::sketch_design::COMMANDS)
        .chain(super::component_cli::COMMANDS)
        .map(|command| command.verb)
        .chain(super::booklet::VERBS.iter().copied())
        .chain(super::relink::BATCH_VERBS.iter().copied())
        .chain(super::relink::CACHED_VERBS.iter().copied())
        .chain(super::relink::NATIVE_BATCH_VERBS.iter().copied())
        .chain(super::package::VERBS.iter().copied())
        .chain(super::numbering::VERBS.iter().copied())
}

fn command(verb: &str) -> Option<&'static Command> {
    COMMANDS
        .iter()
        .chain(super::stories::COMMANDS)
        .chain(super::index::COMMANDS)
        .chain(super::relink::COMMANDS)
        .chain(super::idml::COMMANDS)
        .chain(super::tables::COMMANDS)
        .chain(super::penpot::COMMANDS)
        .chain(super::sketch_design::COMMANDS)
        .chain(super::component_cli::COMMANDS)
        .find(|command| command.verb == verb)
}

fn syntax(command: &Command) -> String {
    if command.verb == "export-indd-rendition" {
        return "INPUT|- GRAPHIC_UID OUTPUT|-".into();
    }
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
    if let Some(booklet) = super::booklet::describe(verb) {
        return Some(booklet);
    }
    if let Some(numbering) = super::numbering::describe(verb) {
        return Some(numbering);
    }
    if let Some(package) = super::package::describe(verb) {
        return Some(package);
    }
    if let Some(batch) = super::relink::describe_native_batch(verb) {
        return Some(batch);
    }
    if let Some(cached) = super::relink::describe_cached(verb) {
        return Some(cached);
    }
    if let Some(batch) = super::relink::describe_batch(verb) {
        return Some(batch);
    }
    let command = command(verb)?;
    let arguments: Vec<_> = std::iter::once(("file", "project-file"))
        .filter(|_| {
            !matches!(
                verb,
                "inspect-indd"
                    | "inspect-indd-stories"
                    | "export-indd-preview"
                    | "export-indd-rendition"
                    | "inspect-idml"
                    | "inspect-penpot"
                    | "inspect-sketch"
            )
        })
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
                matches!(
                    verb,
                    "place-penpot"
                        | "refresh-penpot-library"
                        | "place-indd-preview"
                        | "preview-publication-relink"
                        | "relink-publication-artwork"
                ) || super::component_cli::requires_revision(verb),
                &[][..],
            )]
            .into_iter()
            .filter(|_| {
                !matches!(
                    verb,
                    "inspect-indd"
                        | "inspect-indd-stories"
                        | "import-indd-stories"
                        | "export-indd-preview"
                        | "export-indd-rendition"
                        | "inspect-idml"
                        | "import-idml"
                        | "inspect-penpot"
                        | "import-penpot"
                        | "inspect-sketch"
                        | "import-sketch"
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
    let mut description = json!({
        "verb":verb,"syntax":syntax(command),"arguments":arguments,"options":options,
        "examples":[format!("liris canvas {verb} {}",command.example)],
        "publication":help(),
        "stories":super::stories::help(),
        "idml":super::idml::help(),
        "tables":super::tables::help(),
        "penpot":super::penpot::help(),
        "sketch":super::sketch_design::help(),
        "components":super::component_cli::help()
    });
    if super::index::COMMANDS
        .iter()
        .any(|entry| entry.verb == verb)
    {
        description["publication_index"] = super::index::help();
    }
    if super::relink::COMMANDS
        .iter()
        .any(|entry| entry.verb == verb)
    {
        description["publication_relink"] = super::relink::help();
    }
    Some(description)
}

pub(crate) fn help() -> Value {
    json!({
        "usage":"liris canvas VERB PROJECT [arguments] [--if-revision N]",
        "commands":COMMANDS.iter().map(|command| (command.verb,syntax(command))).collect::<BTreeMap<_,_>>(),
        "units":"Publication dimensions and margins use millimeters. Page and parent artboards in inspection use CSS pixels at 96 pixels per inch. Position is one-based.",
        "behavior":"Parent artwork on a parent board appears below page artwork. Override a top-level inherited item to edit a local copy while inheriting siblings. Detach a page to copy all parent artwork. Revert removes only generated copies. The default parent has automatic outside-edge folios.",
        "text_wrap":"Set live wrap on top-level publication artwork. Parent rules affect local overrides by default. Use --apply-to-inherited true to wrap on all pages that inherit a parent item. Bounds wrap keeps available line segments; jump skips intersecting rows. Off disables the parent rule on a local override. Clear restores the inherited rule or removes the explicit rule. Signed offsets use millimeters and apply in top, left, bottom and right order. IDML export requires consent to omit wrap rules.",
        "proof":"PDF proof exports single trim pages or facing spreads at actual size with lossless RGB artwork. Scale controls raster resolution at 96, 192 or 288 pixels per inch. Proofs refuse overset stories unless --allow-overset true is given. Native SVG and PNG render artwork by explicit page board ID.",
        "edition":"EPUB 3 reflows entire stories, including unplaced text. Fixed EPUB renders pages with readable text. PowerPoint uses physical page dimensions, editable shapes and composed text boxes. Inspect before export to see any overset or artwork changes requiring explicit consent.",
        "press":"Press PDF uses PDF/X-4 output intent metadata and the supplied CMYK printer ICC to convert raster artwork. Use a profile approved by the print provider. Preflight checks profile conversion, trim, bleed, marks and overset. It does not validate every PDF/X rule.",
        "batch":{"op":"publication","edit":{"action":"add_page","id":"page-2","name":"Page 2","parent":"parent-a"}}
    })
}

pub(crate) fn run(project: &ProjectFile, verb: &str, args: &[String]) -> Result<Option<Value>> {
    if super::booklet::VERBS.contains(&verb) {
        return super::booklet::run(project, verb, args);
    }
    if super::numbering::VERBS.contains(&verb) {
        return super::numbering::run(project, verb, args);
    }
    if super::package::VERBS.contains(&verb) {
        return super::package::run(project, verb, args);
    }
    if super::relink::NATIVE_BATCH_VERBS.contains(&verb) {
        return super::relink::run_native_batch(project, verb, args);
    }
    if super::relink::CACHED_VERBS.contains(&verb) {
        return super::relink::run_cached(project, verb, args);
    }
    if super::relink::BATCH_VERBS.contains(&verb) {
        return super::relink::run_batch(project, verb, args);
    }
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
    if super::sketch_design::COMMANDS
        .iter()
        .any(|item| item.verb == verb)
    {
        return super::sketch_design::run(project, command, positionals, options, revision);
    }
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
    if super::relink::COMMANDS
        .iter()
        .any(|entry| entry.verb == verb)
    {
        if !options.is_empty() {
            return Err("Publication artwork accepts only --if-revision".into());
        }
        return super::relink::run(project, command, positionals, revision);
    }
    let index = super::index::COMMANDS.iter().any(|item| item.verb == verb);
    if index
        || super::stories::COMMANDS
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
            return Err(format!("unexpected publication text option {flag:?}"));
        }
        return if index {
            super::index::run(project, command, positionals, options, revision)
        } else {
            super::stories::run(project, command, positionals, options, revision)
        };
    }
    if matches!(
        action,
        "inspect"
            | "inspect-wrap"
            | "proof"
            | "edition-report"
            | "edition"
            | "press-report"
            | "press"
    ) {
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
        if matches!(action, "press-report" | "press") {
            let profile_path = options
                .remove("--profile")
                .ok_or("missing --profile CMYK printer ICC file")?;
            let parse_boolean = |options: &mut Options<'_>, name: &str| -> Result<bool> {
                Ok(options
                    .remove(name)
                    .map(boolean)
                    .transpose()?
                    .unwrap_or(false))
            };
            let settings = PublicationPressOptions {
                title: options.remove("--title").unwrap_or("Publication").into(),
                condition: options.remove("--condition").unwrap_or("").into(),
                bleed_mm: PublicationPressOptions::parse_bleed(
                    options.remove("--bleed-mm").unwrap_or("0"),
                )?,
                scale: optional_number(&mut options, "--scale")?.unwrap_or(3),
                crop_marks: parse_boolean(&mut options, "--crop-marks")?,
                bleed_marks: parse_boolean(&mut options, "--bleed-marks")?,
                allow_overset: parse_boolean(&mut options, "--allow-overset")?,
            };
            no_extra_options(&options)?;
            let profile =
                crate::read_source(profile_path, PRESS_PROFILE_MAX_BYTES, "ICC printer profile")?;
            let Some(target) = positionals.first() else {
                let report = snapshot
                    .document
                    .publication_press_report(&settings, &profile)?;
                return Ok(Some(json!({"revision":snapshot.revision,"report":report})));
            };
            if target == "-" {
                let (pdf, _) =
                    snapshot
                        .document
                        .export_publication_press(&settings, &profile, || false)?;
                return crate::write_binary_stdout(&pdf);
            }
            if !Path::new(target)
                .extension()
                .and_then(|value| value.to_str())
                .is_some_and(|value| value.eq_ignore_ascii_case("pdf"))
            {
                return Err("press output requires a .pdf extension".into());
            }
            let (bytes, report) = snapshot
                .write_publication_press(Path::new(target), &settings, &profile)
                .map_err(|error| error.to_string())?;
            return Ok(Some(
                json!({"revision":snapshot.revision,"output":target,"bytes":bytes,"report":report}),
            ));
        }
        if matches!(action, "edition-report" | "edition") {
            let target = positionals.first().map(String::as_str);
            let extension = target.filter(|name| *name != "-").map(|name| {
                Path::new(name)
                    .extension()
                    .and_then(|part| part.to_str())
                    .unwrap_or_default()
            });
            let format =
                PublicationEditionFormat::parse(options.remove("--format").unwrap_or_else(|| {
                    if extension.is_some_and(|value| value.eq_ignore_ascii_case("pptx")) {
                        "pptx"
                    } else {
                        "epub"
                    }
                }))?;
            if extension.is_some_and(|value| !value.eq_ignore_ascii_case(format.extension())) {
                return Err(format!(
                    "publication output requires a .{} extension",
                    format.extension()
                ));
            }
            let settings = PublicationEditionOptions {
                format,
                title: options.remove("--title").unwrap_or("Publication").into(),
                author: options.remove("--author").unwrap_or("").into(),
                language: options.remove("--language").unwrap_or("en").into(),
                pages: options.remove("--pages").map(str::to_owned),
                allow_loss: options
                    .remove("--allow-loss")
                    .map(boolean)
                    .transpose()?
                    .unwrap_or(false),
            };
            no_extra_options(&options)?;
            let Some(target) = target else {
                return Ok(Some(
                    json!({"revision": snapshot.revision, "report": snapshot.document.publication_edition_report(&settings)?}),
                ));
            };
            if target == "-" {
                let (bytes, report) = snapshot.document.export_publication(&settings, || false)?;
                if !report.losses.is_empty() {
                    crate::diagnostic(json!({"losses":report.losses}));
                }
                return crate::write_binary_stdout(&bytes);
            }
            let (bytes, report) = snapshot
                .write_publication_edition(Path::new(target), &settings)
                .map_err(|error| error.to_string())?;
            return Ok(Some(
                json!({"revision":snapshot.revision, "output": target, "bytes":bytes, "report":report}),
            ));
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
