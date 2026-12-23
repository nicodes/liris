use std::{
    collections::{BTreeSet, HashMap},
    sync::OnceLock,
};

use serde::Serialize;
use serde_json::{Value, json};

use crate::{
    Result, Workspace,
    command_search::{self, CommandOption, Entry, Summaries, Summary},
    command_verbs, describe, describe_details, help_cli, option,
};

const SCHEMA_VERSION: u8 = 1;
const DEFAULT_LIMIT: usize = 20;
const MAX_LIMIT: usize = 100;
const DEFAULT_MATCHES: usize = 5;
const MAX_MATCHES: usize = 25;
/// The characters of an option that `find` shows.
const OPTION_LINE: usize = 120;
const MAX_QUERY_BYTES: usize = 160;
const WORKSPACES: [Workspace; 7] = [
    Workspace::Audio,
    Workspace::Canvas,
    Workspace::Docs,
    Workspace::Draw,
    Workspace::Photo,
    Workspace::Sculpt,
    Workspace::Video,
];

#[derive(Serialize)]
struct Command {
    workspace: &'static str,
    verb: &'static str,
    summary: &'static str,
    syntax: String,
    example: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rank: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    studio: Option<StudioDestination>,
}

#[derive(Clone, Copy, Serialize)]
struct StudioDestination {
    control: &'static str,
    label: &'static str,
}

// Entries only identify Studio navigation targets. The editor independently
// checks that its existing opener is available in the current workspace.
struct StudioLink {
    workspaces: &'static [Workspace],
    verbs: &'static [&'static str],
    destination: StudioDestination,
}

impl StudioLink {
    const fn new(
        workspaces: &'static [Workspace],
        verbs: &'static [&'static str],
        control: &'static str,
        label: &'static str,
    ) -> Self {
        Self {
            workspaces,
            verbs,
            destination: StudioDestination { control, label },
        }
    }

    fn includes(&self, workspace: Workspace, verb: &str) -> bool {
        (self.workspaces.is_empty() || self.workspaces.contains(&workspace))
            && self.verbs.contains(&verb)
    }
}

use Workspace::{Audio, Canvas, Docs, Draw, Photo, Sculpt, Video};

const STUDIO_LINKS: &[StudioLink] = &[
    StudioLink::new(
        &[Sculpt],
        &["inspect-motion-sheet", "render-motion-sheet"],
        "sculpt-motion-review",
        "Motion review",
    ),
    StudioLink::new(&[], &["read-handoff"], "handoff", "Handoff note"),
    StudioLink::new(
        &[],
        &[
            "list-revisions",
            "compare-revisions",
            "preview-revision-jump",
            "jump-revision",
            "copy-revision",
        ],
        "revision-history",
        "Revision history",
    ),
    StudioLink::new(&[], &["list-versions"], "named-versions", "Named versions"),
    StudioLink::new(
        &[Audio],
        &["browse-samples"],
        "audio-samples",
        "Sample browser",
    ),
    StudioLink::new(
        &[Audio],
        &["preview-split-placement", "split-placement"],
        "audio-pattern-split",
        "Split pattern placement",
    ),
    StudioLink::new(
        &[Audio],
        &["preview-make-pattern-unique", "make-pattern-unique"],
        "audio-unique-pattern",
        "Make pattern unique",
    ),
    StudioLink::new(
        &[Video],
        crate::video::guides::VERBS,
        "video-guides",
        "Composition guides",
    ),
    StudioLink::new(
        &[Video],
        crate::video::range_edit::VERBS,
        "video-range-edit",
        "Lift / extract",
    ),
    StudioLink::new(
        &[Audio],
        &[crate::audio::editor_report::VERB],
        "audio-editor-report",
        "CLAP editor report",
    ),
    StudioLink::new(
        &[Audio],
        &[
            crate::audio::roundtrip::VERB,
            crate::audio::return_test::VERB,
        ],
        "audio-roundtrip",
        "Measure round-trip delay",
    ),
    StudioLink::new(
        &[Audio],
        &["find-transients"],
        "audio-transients",
        "Find audio transients",
    ),
    StudioLink::new(
        &[Audio],
        &["preview-waveform-sync", "apply-waveform-sync"],
        "audio-waveform-sync",
        "Synchronize waveform",
    ),
    StudioLink::new(
        &[Audio],
        &["preview-consolidate-clips", "consolidate-clips"],
        "audio-consolidate",
        "Consolidate clips",
    ),
    StudioLink::new(
        &[Audio],
        &["preview-strip-silence", "strip-silence"],
        "strip-silence",
        "Strip silence",
    ),
    StudioLink::new(
        &[Audio],
        &["inspect-plugin-bounce"],
        "plugin-bounce",
        "External plug-in bounce",
    ),
    StudioLink::new(
        &[Canvas, Draw],
        &["list-layout-guides", "edit-layout-guides"],
        "layout-guides",
        "Layout guides",
    ),
    StudioLink::new(
        &[Canvas, Draw],
        &["gradient-presets"],
        "gradient-presets",
        "Gradient presets",
    ),
    StudioLink::new(
        &[Canvas],
        &["read-components", "set-component-override"],
        "canvas-components",
        "Components",
    ),
    StudioLink::new(
        &[Canvas],
        &["preview"],
        "prototype-preview",
        "Preview artboard",
    ),
    StudioLink::new(
        &[Canvas],
        &["export-proof"],
        "publication-proof",
        "Publication proof",
    ),
    StudioLink::new(
        &[Canvas],
        &["read-text-wrap", "set-text-wrap"],
        "publication-wrap",
        "Publication text wrap",
    ),
    StudioLink::new(
        &[Canvas],
        &["inspect-publication-export"],
        "publication-export",
        "Export publication",
    ),
    StudioLink::new(
        &[Draw],
        &[
            "read-perspective",
            "preview-perspective",
            "edit-perspective",
        ],
        "draw-perspective",
        "Perspective grid",
    ),
    StudioLink::new(
        &[Draw],
        &["read-appearance", "set-pattern", "set-live-effect"],
        "vector-appearance",
        "Patterns and live effects",
    ),
    StudioLink::new(
        &[Draw],
        &["read-compounds", "set-compound-mode"],
        "vector-compounds",
        "Compounds and Pathfinder",
    ),
    StudioLink::new(
        &[Draw],
        &["preview-simplify-path"],
        "simplify-path",
        "Simplify path",
    ),
    StudioLink::new(
        &[Draw],
        &["preview-insert-path-anchors", "insert-path-anchors"],
        "path-anchors",
        "Insert path anchors",
    ),
    StudioLink::new(
        &[Draw],
        &["preview-split-grid", "split-grid"],
        "split-grid",
        "Split into grid",
    ),
    StudioLink::new(
        &[Draw],
        &["preview-outline-stroke"],
        "outline-stroke",
        "Outline stroke",
    ),
    StudioLink::new(
        &[Docs],
        &["read-table", "set-table"],
        "sheet-tables",
        "Sheet tables",
    ),
    StudioLink::new(
        &[Docs],
        &["read-pivot", "set-pivot"],
        "sheet-pivots",
        "Pivot tables",
    ),
    StudioLink::new(
        &[Docs],
        &["read-chart", "set-chart"],
        "sheet-charts",
        "Sheet charts",
    ),
    StudioLink::new(&[Docs], &["format-range"], "sheet-format", "Format cells"),
    StudioLink::new(
        &[Docs],
        &["preview-outline"],
        "slide-outline",
        "Slide outline",
    ),
    StudioLink::new(&[Docs], &["compare"], "docs-compare", "Compare documents"),
    StudioLink::new(&[Photo], &["photos"], "photo-library", "Photo library"),
    StudioLink::new(
        &[Photo],
        &[
            "read-sampler-points",
            "add-sampler-point",
            "move-sampler-point",
            "delete-sampler-point",
            "clear-sampler-points",
        ],
        "photo-samplers",
        "Color samplers",
    ),
    StudioLink::new(
        &[Photo],
        &["read-dimensions"],
        "photo-dimensions",
        "Image dimensions",
    ),
    StudioLink::new(
        &[Photo],
        &["preview-perspective-crop"],
        "photo-perspective",
        "Perspective crop",
    ),
    StudioLink::new(
        &[Photo],
        &["preview-lens-correction", "lens-correction"],
        "photo-lens",
        "Lens correction",
    ),
    StudioLink::new(
        &[Photo],
        &["layer-comps", "preview-layer-comp"],
        "photo-layer-comps",
        "Layer compositions",
    ),
    StudioLink::new(
        &[Sculpt],
        &["preview-sketch-corner"],
        "sketch-corner",
        "Treat corner",
    ),
    StudioLink::new(
        &[Sculpt],
        &["preview-sketch-offset", "apply-sketch-offset"],
        "sketch-offset",
        "Offset copy",
    ),
    StudioLink::new(
        &[Sculpt],
        &[
            "read-sketch-window",
            "preview-sketch-window-move",
            "apply-sketch-window-move",
        ],
        "sketch-window",
        "Window selection",
    ),
    StudioLink::new(
        &[Sculpt],
        &["preview-sketch-boundary", "apply-sketch-boundary"],
        "sketch-boundary",
        "Trim or extend",
    ),
    StudioLink::new(
        &[Sculpt],
        &["read-stencil", "read-stencil-production"],
        "stencil",
        "Stencil",
    ),
    StudioLink::new(
        &[Sculpt],
        &["read-material"],
        "material-graph",
        "Material graph",
    ),
    StudioLink::new(
        &[Video],
        &["preview-audio-keys"],
        "video-audio-keys",
        "Audio to keyframes",
    ),
    StudioLink::new(
        &[Video],
        &["read-level-controls", "preview-level-control"],
        "level-controls",
        "Audio level controls",
    ),
    StudioLink::new(&[Video], &["set-track"], "video-tracks", "Tracks"),
    StudioLink::new(
        &[Video],
        &["list-markers"],
        "timeline-markers",
        "Timeline markers",
    ),
    StudioLink::new(
        &[Video],
        &["read-compositions"],
        "compositions",
        "Compositions",
    ),
    StudioLink::new(
        &[Video],
        &[
            "read-multicam",
            "preview-flatten-multicam",
            "flatten-multicam",
        ],
        "multicam",
        "Multicam",
    ),
    StudioLink::new(
        &[Video],
        &[
            "read-motion",
            "read-motion-controllers",
            "edit-motion-controller",
        ],
        "motion-effects",
        "Motion effects",
    ),
    StudioLink::new(
        &[Video],
        &["read-expressions"],
        "expressions",
        "Expressions and renders",
    ),
    StudioLink::new(&[Video], &["retime-clip"], "video-speed", "Clip speed"),
];

fn studio_destination(workspace: Workspace, verb: &str) -> Option<StudioDestination> {
    let match_link = STUDIO_LINKS
        .iter()
        .find(|link| link.includes(workspace, verb))?;
    Some(match_link.destination)
}

/// The one-line summaries of all commands.
pub(crate) fn summaries() -> &'static Summaries {
    static SUMMARIES: OnceLock<Summaries> = OnceLock::new();
    SUMMARIES.get_or_init(Summaries::load)
}

pub(crate) fn summary(workspace: Workspace, verb: &'static str) -> Summary {
    summaries()
        .get(workspace.name(), verb)
        .unwrap_or_else(|| panic!("{} {verb} has no line in summaries.txt", workspace.name()))
}

pub(crate) fn verbs(workspace: Workspace) -> BTreeSet<&'static str> {
    command_verbs(workspace).collect()
}

/// The full invocation of a command, with the same first words for all.
pub(crate) fn full_syntax(workspace: Workspace, verb: &str, description: &Value) -> String {
    let short = description["syntax"].as_str().unwrap_or_default();
    let command = format!("liris {} {verb}", workspace.name());
    let mut operands = short.strip_prefix(&command).unwrap_or(short).trim();
    let edits_project = description["arguments"][0]["type"] == "project-file";
    if edits_project {
        operands = operands.strip_prefix("FILE").unwrap_or(operands).trim();
    }
    let mut syntax = command;
    if edits_project
        && !["PROJECT", "EPISODE"]
            .iter()
            .any(|name| operands.starts_with(name))
    {
        syntax.push_str(" PROJECT");
    }
    if !operands.is_empty() {
        syntax.push(' ');
        syntax.push_str(operands);
    }
    let guard = description["options"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|option| option["name"] == "--if-revision");
    if let Some(guard) = guard
        && !syntax.contains("--if-revision")
    {
        syntax.push_str(if guard["required"] == true {
            " --if-revision N"
        } else {
            " [--if-revision N]"
        });
    }
    syntax
}

fn help() -> Value {
    json!({
        "schema_version": SCHEMA_VERSION,
        "usage": "liris commands [--workspace NAME] [--limit N] [--offset N] [--details]",
        "purpose": "List every command as data. To search for a command, use liris find WORDS...",
        "workspaces": WORKSPACES.map(Workspace::name),
        "workspace_aliases": {"vector":"draw"},
        "options": [
            option("workspace", "workspace-name", false),
            option("limit", "positive-integer", false),
            option("offset", "nonnegative-integer", false),
            option("details", "switch", false),
        ],
        "default_limit": DEFAULT_LIMIT,
        "max_limit": MAX_LIMIT,
        "pagination": "Sorts by canonical workspace then verb. total counts all commands, and count counts this page. next_offset is null on the last page. An offset past the end returns an empty page.",
        "result": "Each row includes the canonical workspace, verb, summary, syntax and a complete usage example.",
        "details": "Includes each current result's full workspace describe metadata.",
        "examples": [
            ["liris","commands","--limit","10","--offset","10"],
            ["liris","commands","--workspace","canvas","--limit","3","--details"],
        ],
    })
}

fn find_help() -> Value {
    json!({
        "usage": "liris find WORDS... [--workspace NAME] [--limit N]",
        "purpose": "Search all commands by what they do. The best match is first.",
        "workspaces": WORKSPACES.map(Workspace::name),
        "options": [
            option("workspace", "workspace-name", false),
            option("limit", "positive-integer", false),
        ],
        "default_limit": DEFAULT_MATCHES,
        "max_limit": MAX_MATCHES,
        "matching": "Searches names, summaries, options and related words. A match does not have to contain all words. options lists the options that match. A command that is the same in several workspaces shows one time, with the others in also_in.",
        "next": "liris WORKSPACE describe VERB shows every option of one command.",
        "examples": [
            ["liris","find","fade","out","music"],
            ["liris","find","crop","--workspace","photo"],
        ],
    })
}

struct Options<'a> {
    workspace: Option<Workspace>,
    query: Option<&'a str>,
    limit: usize,
    offset: u64,
    details: bool,
}

impl Default for Options<'_> {
    fn default() -> Self {
        Self {
            workspace: None,
            query: None,
            limit: DEFAULT_LIMIT,
            offset: 0,
            details: false,
        }
    }
}

fn parse_number(flag: &str, value: &str) -> Result<u64> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!("{flag} requires a nonnegative integer"));
    }
    value
        .parse()
        .map_err(|_| format!("{flag} exceeds the supported integer range"))
}

fn parse_limit(flag: &str, value: &str, maximum: usize) -> Result<usize> {
    let limit = parse_number(flag, value)?;
    if !(1..=maximum as u64).contains(&limit) {
        return Err(format!("{flag} requires an integer from 1 to {maximum}"));
    }
    Ok(limit as usize)
}

fn parse_workspace(value: &str) -> Result<Workspace> {
    let name = if value == "vector" { "draw" } else { value };
    WORKSPACES
        .into_iter()
        .find(|workspace| workspace.name() == name)
        .ok_or_else(|| {
            format!(
                "Unknown workspace {value:?}. Use one of {}",
                WORKSPACES.map(Workspace::name).join(", ")
            )
        })
}

fn validate_query(value: &str) -> Result<()> {
    if value.len() > MAX_QUERY_BYTES
        || value.chars().any(|c| c.is_control() && !c.is_whitespace())
        || command_search::words(value).next().is_none()
    {
        return Err(format!(
            "A search needs words, up to {MAX_QUERY_BYTES} bytes in total"
        ));
    }
    Ok(())
}

/// Split the arguments into words and `--flag value` pairs.
type Flags<'a> = Vec<(&'a str, &'a str)>;
fn parse_flags<'a>(
    command: &str,
    args: &'a [String],
    valued: &[&str],
    switches: &[&str],
) -> Result<(Vec<&'a str>, Flags<'a>)> {
    let mut words = Vec::new();
    let mut flags: Flags = Vec::new();
    let mut args = args.iter().map(String::as_str);
    while let Some(flag) = args.next() {
        if !flag.starts_with("--") {
            words.push(flag);
            continue;
        }
        if !valued.contains(&flag) && !switches.contains(&flag) {
            if command == "commands" && flag == "--query" {
                return Err(
                    "liris commands has no --query. To search, run liris find WORDS...".into(),
                );
            }
            return Err(format!(
                "Unknown {command} option {flag:?}. Run liris {command} --help"
            ));
        }
        if flags.iter().any(|(seen, _)| *seen == flag) {
            return Err(format!("Duplicate {command} option {flag}"));
        }
        let value = if switches.contains(&flag) {
            ""
        } else {
            args.next()
                .filter(|value| !value.starts_with("--"))
                .ok_or_else(|| format!("{flag} requires a value"))?
        };
        flags.push((flag, value));
    }
    Ok((words, flags))
}

fn parse_options(args: &[String]) -> Result<Options<'static>> {
    let (words, flags) = parse_flags(
        "commands",
        args,
        &["--workspace", "--limit", "--offset"],
        &["--details"],
    )?;
    if !words.is_empty() {
        return Err(format!(
            "liris commands lists all commands. To search, run liris find {}",
            words.join(" ")
        ));
    }
    let mut options = Options::default();
    for (flag, value) in flags {
        match flag {
            "--workspace" => options.workspace = Some(parse_workspace(value)?),
            "--limit" => options.limit = parse_limit(flag, value, MAX_LIMIT)?,
            "--offset" => options.offset = parse_number(flag, value)?,
            _ => options.details = true,
        }
    }
    Ok(options)
}

fn asks_for_help(args: &[String]) -> bool {
    matches!(args, [flag] if matches!(flag.as_str(), "help" | "--help" | "-h"))
}

pub(crate) fn run(args: &[String]) -> Result<Value> {
    if asks_for_help(args) {
        return Ok(help());
    }
    page(parse_options(args)?, false)
}

/// The options of a command, for `find`. New features are often options of known commands.
fn options(workspace: Workspace, verb: &'static str) -> &'static [CommandOption] {
    type Known = HashMap<(&'static str, &'static str), Vec<CommandOption>>;
    static OPTIONS: OnceLock<Known> = OnceLock::new();
    let read = |workspace, verb| {
        let description = describe_details(workspace, verb).unwrap_or_default();
        let options = description["options"].as_array();
        options
            .into_iter()
            .flatten()
            .filter(|option| option["name"] != "--if-revision")
            .map(|option| {
                let text = ["description", "note", "behavior"]
                    .iter()
                    .find_map(|field| option[*field].as_str());
                CommandOption::new(
                    option["name"].as_str().unwrap_or_default(),
                    text,
                    option["type"].as_str().unwrap_or_default(),
                )
            })
            .collect()
    };
    let known = OPTIONS.get_or_init(|| {
        let mut known = Known::new();
        for workspace in WORKSPACES {
            for verb in verbs(workspace) {
                known.insert((workspace.name(), verb), read(workspace, verb));
            }
        }
        known
    });
    known
        .get(&(workspace.name(), verb))
        .map_or(&[], Vec::as_slice)
}

/// Search in the order that suits a reader: Draw first, because the shared
/// layer commands belong there.
fn search(
    workspace: Option<Workspace>,
    query: &str,
    studio: bool,
) -> Vec<(Workspace, &'static str)> {
    let commands: Vec<_> = help_cli::ORDER
        .into_iter()
        .filter(|item| workspace.is_none_or(|requested| requested == *item))
        .flat_map(|item| verbs(item).into_iter().map(move |verb| (item, verb)))
        .collect();
    let entries: Vec<_> = commands
        .iter()
        .map(|&(workspace, verb)| Entry {
            workspace: workspace.name(),
            verb,
            summary: summary(workspace, verb),
            label: studio
                .then(|| studio_destination(workspace, verb))
                .flatten()
                .map_or("", |item| item.label),
            start: summaries().start(workspace.name()).contains(&verb),
            options: if studio {
                &[]
            } else {
                options(workspace, verb)
            },
        })
        .collect();
    command_search::rank(&entries, query)
        .into_iter()
        .map(|index| commands[index])
        .collect()
}

/// `liris find WORDS...`
pub(crate) fn find(args: &[String]) -> Result<Value> {
    if asks_for_help(args) {
        return Ok(find_help());
    }
    let (words, flags) = parse_flags("find", args, &["--workspace", "--limit"], &[])?;
    let query = words.join(" ");
    if query.is_empty() {
        return Err("Expected liris find WORDS..., such as liris find crop a photo".into());
    }
    validate_query(&query)?;
    let mut workspace = None;
    let mut limit = DEFAULT_MATCHES;
    for (flag, value) in flags {
        match flag {
            "--workspace" => workspace = Some(parse_workspace(value)?),
            _ => limit = parse_limit(flag, value, MAX_MATCHES)?,
        }
    }
    let found = search(workspace, &query, false);
    let mut matches: Vec<(Workspace, &str, Vec<&str>)> = Vec::new();
    for (workspace, verb) in found {
        let same = matches
            .iter_mut()
            .find(|(_, other, _)| *other == verb && summary(workspace, verb).shared);
        match same {
            Some((_, _, also)) => also.push(workspace.name()),
            None => matches.push((workspace, verb, Vec::new())),
        }
    }
    let rows = matches
        .into_iter()
        .take(limit)
        .map(|(workspace, verb, also)| {
            let description = describe(workspace, verb)?;
            let mut row = json!({
                "command": format!("{} {verb}", workspace.name()),
                "summary": description["summary"],
                "syntax": description["syntax"],
                "example": best_example(&description["examples"], &query),
            });
            if !also.is_empty() {
                row["also_in"] = json!(also);
            }
            let entry = Entry {
                workspace: workspace.name(),
                verb,
                summary: summary(workspace, verb),
                label: "",
                start: false,
                options: options(workspace, verb),
            };
            let options: Vec<_> = command_search::options(&entry, &query)
                .into_iter()
                .map(|option| {
                    let mut line = format!("{} {}", option.name, option.text);
                    if line.chars().count() > OPTION_LINE {
                        line = line.chars().take(OPTION_LINE).chain(['…']).collect();
                    }
                    line
                })
                .collect();
            if !options.is_empty() {
                row["options"] = json!(options);
            }
            Ok(row)
        })
        .collect::<Result<Vec<_>>>()?;
    let mut result = json!({"matches": rows});
    if rows.is_empty() {
        result["hint"] = json!(
            "No command matches. Use other words, or read all names in liris WORKSPACE help."
        );
    }
    Ok(result)
}

/// The search that a person wanted, who gave options to `liris help`.
pub(crate) fn search_hint(args: &[String]) -> String {
    let words: Vec<_> = args
        .iter()
        .filter(|arg| !arg.starts_with('-'))
        .map(String::as_str)
        .collect();
    let words = if words.is_empty() {
        "WORDS...".into()
    } else {
        words.join(" ")
    };
    format!("liris help has no options. To search, run liris find {words}")
}

/// The example that has the most words of the query, or the first one.
fn best_example<'a>(examples: &'a Value, query: &str) -> Option<&'a Value> {
    let words: Vec<_> = command_search::words(query)
        .map(str::to_lowercase)
        .collect();
    let score = |example: &Value| {
        let example = example.as_str().unwrap_or_default();
        let found: BTreeSet<_> = command_search::words(example).collect();
        words
            .iter()
            .filter(|word| found.contains(word.as_str()))
            .count()
    };
    let mut best = None;
    for example in examples.as_array()? {
        let score = score(example);
        if best.is_none_or(|(highest, _)| score > highest) {
            best = Some((score, example));
        }
    }
    best.map(|(_, example)| example)
}

/// What to run instead of a verb that does not exist.
pub(crate) fn suggest(workspace: Option<Workspace>, wrong: &str) -> String {
    let commands = help_cli::ORDER
        .into_iter()
        .filter(|item| workspace.is_none_or(|requested| requested == *item))
        .flat_map(|item| verbs(item).into_iter().map(move |verb| (item, verb)));
    let exact: Vec<_> = help_cli::ORDER
        .into_iter()
        .filter(|item| verbs(*item).contains(wrong))
        .map(|item| format!("liris {} {wrong}", item.name()))
        .collect();
    let search = format!(
        "To search, run liris find {}",
        wrong.replace(['-', '_'], " ")
    );
    if !exact.is_empty() {
        return format!("Did you mean {}? {search}", exact.join(" or "));
    }
    let near = command_search::closest(commands.map(|item| item.1), wrong, 3);
    if near.is_empty() {
        return search;
    }
    format!("Did you mean {}? {search}", near.join(" or "))
}

pub(crate) fn studio_search(
    workspace: Option<&str>,
    query: Option<&str>,
    offset: Option<&str>,
) -> Result<Value> {
    let workspace = workspace.map(parse_workspace).transpose()?;
    let query = query.filter(|query| !query.trim().is_empty());
    if let Some(query) = query {
        validate_query(query)?;
    }
    let offset = offset
        .map(|offset| parse_number("offset", offset))
        .transpose()?
        .unwrap_or(0);
    page(
        Options {
            workspace,
            query,
            offset,
            ..Options::default()
        },
        true,
    )
}

fn page(options: Options<'_>, studio: bool) -> Result<Value> {
    let matching: Vec<(Workspace, &'static str)> = match options.query {
        Some(query) => search(options.workspace, query, studio),
        None => WORKSPACES
            .into_iter()
            .filter(|item| options.workspace.is_none_or(|requested| requested == *item))
            .flat_map(|item| verbs(item).into_iter().map(move |verb| (item, verb)))
            .collect(),
    };
    let total = matching.len();
    let start = usize::try_from(options.offset)
        .unwrap_or(usize::MAX)
        .min(total);
    let end = (start + options.limit).min(total);
    let commands = matching[start..end]
        .iter()
        .enumerate()
        .map(|(index, &(workspace, verb))| {
            let description = describe(workspace, verb)?;
            let example = description["examples"][0]
                .as_str()
                .ok_or_else(|| format!("No example for {} {verb}", workspace.name()))?
                .to_owned();
            Ok(Command {
                workspace: workspace.name(),
                verb,
                summary: summary(workspace, verb).text,
                syntax: description["syntax"].as_str().unwrap_or_default().into(),
                example,
                description: options.details.then_some(description),
                rank: studio.then_some(start + index + 1),
                studio: studio
                    .then(|| studio_destination(workspace, verb))
                    .flatten(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let mut page = json!({
        "schema_version": SCHEMA_VERSION,
        "workspaces": WORKSPACES.map(Workspace::name),
        "workspace": options.workspace.map(Workspace::name),
        "limit": options.limit,
        "offset": options.offset,
        "total": total,
        "count": commands.len(),
        "next_offset": (end < total).then_some(end),
        "commands": commands,
    });
    if studio {
        page["query"] = json!(options.query);
    }
    Ok(page)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn discover(args: &[&str]) -> Value {
        run(&args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn command_discovery_studio_links_are_distinct_canonical_commands() {
        let mut controls = BTreeSet::new();
        for link in STUDIO_LINKS {
            assert!(controls.insert(link.destination.control));
            let workspaces = if link.workspaces.is_empty() {
                &WORKSPACES[..]
            } else {
                link.workspaces
            };
            for &workspace in workspaces {
                let verbs: BTreeSet<_> = command_verbs(workspace).collect();
                for &verb in link.verbs {
                    assert!(
                        verbs.contains(verb),
                        "missing canonical command {} {verb}",
                        workspace.name()
                    );
                    assert_eq!(
                        STUDIO_LINKS
                            .iter()
                            .filter(|link| link.includes(workspace, verb))
                            .count(),
                        1
                    );
                }
            }
        }
        assert!(controls.len() >= 30);
    }

    #[test]
    fn command_discovery_pages_include_every_canonical_command_with_exact_help() {
        let mut expected = Vec::new();
        let mut details = 0;
        for workspace in WORKSPACES {
            for verb in verbs(workspace) {
                let details = describe(workspace, verb).unwrap();
                expected.push(json!({
                    "workspace":workspace.name(),
                    "verb":verb,
                    "summary":details["summary"],
                    "syntax":details["syntax"],
                    "example":details["examples"][0],
                }));
            }
            let mut offset = 0;
            loop {
                let page = discover(&[
                    "--workspace",
                    workspace.name(),
                    "--limit",
                    "31",
                    "--details",
                    "--offset",
                    &offset.to_string(),
                ]);
                for row in page["commands"].as_array().unwrap() {
                    let verb = row["verb"].as_str().unwrap();
                    assert_eq!(row["description"], describe(workspace, verb).unwrap());
                    assert_eq!(row["syntax"], row["description"]["syntax"]);
                    assert_eq!(row["example"], row["description"]["examples"][0]);
                    details += 1;
                }
                let Some(next) = page["next_offset"].as_u64() else {
                    break;
                };
                assert!(next > offset);
                offset = next;
            }
        }
        assert_eq!(details, expected.len());
        let mut actual = Vec::new();
        let mut offset = 0;
        loop {
            let page = discover(&["--limit", "73", "--offset", &offset.to_string()]);
            assert_eq!(page["schema_version"], 1);
            assert_eq!(page["workspaces"], json!(WORKSPACES.map(Workspace::name)));
            assert_eq!(page["total"], expected.len());
            assert_eq!(page["offset"], offset);
            let rows = page["commands"].as_array().unwrap();
            assert_eq!(page["count"], rows.len());
            actual.extend_from_slice(rows);
            let Some(next) = page["next_offset"].as_u64() else {
                break;
            };
            assert_eq!(next, offset + rows.len() as u64);
            offset = next;
        }
        assert_eq!(actual, expected);
    }

    fn names(args: &[&str]) -> Vec<String> {
        let args: Vec<_> = args.iter().map(|arg| (*arg).to_owned()).collect();
        find(&args).unwrap()["matches"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["command"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn command_discovery_lists_with_paging_and_sends_searches_to_find() {
        let end = discover(&["--offset", "18446744073709551615"]);
        assert_eq!(end["count"], 0);
        assert!(end["next_offset"].is_null());
        assert_eq!(discover(&["--workspace", "vector"])["workspace"], "draw");
        let default = discover(&[]);
        assert_eq!(default["count"], DEFAULT_LIMIT);
        assert!(serde_json::to_vec(&default).unwrap().len() < 10 * 1024);
        for args in [&["--query", "crop"][..], &["crop"]] {
            let args: Vec<_> = args.iter().map(|arg| (*arg).to_owned()).collect();
            assert!(run(&args).unwrap_err().contains("liris find"));
        }
    }

    #[test]
    fn every_command_has_one_summary_and_every_summary_a_command() {
        let mut used = BTreeSet::new();
        for workspace in WORKSPACES {
            let name = workspace.name();
            for verb in verbs(workspace) {
                let summary = summaries()
                    .get(name, verb)
                    .unwrap_or_else(|| panic!("Add a line for {name} {verb} to src/summaries.txt"));
                used.insert((if summary.shared { "shared" } else { name }, verb));
                assert!(
                    summary.text.ends_with('.'),
                    "{name} {verb}: {}",
                    summary.text
                );
                assert!(summary.text.len() <= 110, "{name} {verb} is too long");
            }
            for verb in summaries().start(name) {
                assert!(verbs(workspace).contains(verb), "no command {name} {verb}");
            }
            assert!(!summaries().start(name).is_empty());
        }
        for key in summaries().keys() {
            assert!(
                used.contains(&key),
                "summaries.txt has no command for {key:?}"
            );
        }
    }

    /// Tasks in the words of somebody who does not know the names.
    const TASKS: &[(&str, &str)] = &[
        ("render png", "draw render"),
        ("draw a circle", "draw create"),
        ("change the color of a shape", "draw set"),
        ("center the text", "draw align"),
        ("bring layer to front", "draw reorder"),
        ("rotate a layer", "draw transform"),
        ("drop shadow", "draw add-live-effect"),
        ("text along a curve", "draw text-on-path"),
        ("change letter spacing of a title", "draw set-text"),
        ("delete a keyframe", "draw remove-key"),
        ("undo my last change", "draw undo"),
        ("list the layers of the project", "draw inspect"),
        ("resize an artboard", "canvas set-board"),
        ("add a second artboard", "canvas add-board"),
        ("which fonts are available", "canvas scan-fonts"),
        ("crop a photo", "photo crop"),
        ("make the picture brighter", "photo adjust"),
        ("put a logo on the picture", "photo place"),
        ("create a youtube thumbnail", "photo create-thumbnail"),
        ("remove a blemish", "photo repair"),
        ("cut a video clip in two", "video split-layer"),
        ("render the timeline to mp4", "video render"),
        ("add subtitles to a video", "video add-caption"),
        ("slow motion", "video retime-clip"),
        ("freeze frame", "video set-frame-hold"),
        ("place numbered frames", "video place-sequence"),
        ("camera zoom", "video set-camera-key"),
        ("blur a layer", "video set-blur"),
        ("find words in a transcript", "video search-transcript"),
        ("add background music", "audio place"),
        ("fade out music", "audio fade-clip"),
        ("loudness of a song", "audio analyze"),
        ("analyze a mix", "audio analyze"),
        ("design an instrument", "audio set-instrument"),
        ("render an episode", "video render-episode"),
        ("put a track in a room reverb", "audio set-mix-track"),
        ("replace a linked picture", "draw refresh-asset-link"),
        ("put a picture on the page", "photo place"),
        ("crop footage", "video crop-recording"),
        ("vertical video", "video new"),
        ("put footage under graphics", "video place-recording"),
        ("make a glow", "draw add-live-effect"),
        ("remove background", "photo add-mask"),
        ("flip a picture horizontally", "draw transform"),
        ("black and white photo", "photo adjust"),
        ("make a sound louder", "audio set-clip"),
        ("lower the music under the voice", "audio write-mix-range"),
        ("change the tempo", "audio set-tempo"),
        ("import a 3d model", "sculpt import"),
        ("light the 3d scene", "sculpt edit-lighting"),
        ("extrude a face", "sculpt apply-component-edit"),
        ("spreadsheet formula", "docs set-cell"),
        ("export slides to powerpoint", "docs export-slides"),
        ("make a bar chart", "docs add-chart"),
        ("fit text to a box", "draw add-text"),
        ("text size fits width", "draw set-text"),
        ("render a part of the picture", "draw render"),
        ("crop render region", "draw render"),
    ];

    #[test]
    fn search_puts_the_right_command_first_for_plain_words() {
        let wrong: Vec<_> = TASKS
            .iter()
            .filter_map(|(task, expected)| {
                let found = names(&task.split(' ').collect::<Vec<_>>());
                (found.first().map(String::as_str) != Some(*expected))
                    .then(|| format!("{task}: expected {expected}, found {found:?}"))
            })
            .collect();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn search_shows_the_option_that_answers_the_request() {
        for (task, command, option) in [
            ("fit text to a box", "draw add-text", "--fit-width "),
            ("render an area", "draw render", "--area "),
        ] {
            let words: Vec<_> = task.split(' ').map(String::from).collect();
            let found = find(&words).unwrap();
            let row = &found["matches"][0];
            assert_eq!(row["command"], command, "{found}");
            let options = row["options"].as_array().unwrap();
            assert!(
                options
                    .iter()
                    .any(|line| line.as_str().unwrap().starts_with(option)),
                "{row}"
            );
        }
    }

    #[test]
    fn search_stays_small_and_merges_the_same_command_of_several_workspaces() {
        for (task, _) in TASKS {
            let args: Vec<_> = task.split(' ').map(String::from).collect();
            let size = find(&args).unwrap().to_string().len();
            assert!(size < 5_000, "{task}: {size} bytes");
        }
        let result = find(&["undo".to_owned()]).unwrap();
        assert_eq!(result["matches"][0]["command"], "draw undo");
        assert_eq!(result["matches"][0]["also_in"].as_array().unwrap().len(), 6);
        assert_eq!(
            names(&["crop", "--workspace", "photo", "--limit", "1"]),
            ["photo crop"]
        );
        assert!(names(&["zzzz"]).is_empty());
        assert!(find(&["zzzz".to_owned()]).unwrap()["hint"].is_string());
        assert!(find(&[]).is_err());
    }

    #[test]
    fn a_wrong_verb_names_the_right_one() {
        assert!(suggest(Some(Draw), "craete").contains("Did you mean create?"));
        assert!(suggest(Some(Draw), "crop").contains("liris photo crop"));
        assert!(suggest(None, "render").contains("liris draw render or"));
        assert!(suggest(None, "remove-background").contains("liris find remove background"));
    }
}
