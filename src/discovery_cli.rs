use std::{collections::BTreeSet, sync::OnceLock};

use serde::Serialize;
use serde_json::{Value, json};

use crate::{Result, Workspace, command_verbs, describe, option};

const SCHEMA_VERSION: u8 = 1;
const DEFAULT_LIMIT: usize = 20;
const MAX_LIMIT: usize = 100;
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

fn studio_destination(workspace: Workspace, verb: &str) -> Option<StudioDestination> {
    let (control, label) = match (workspace, verb) {
        (Workspace::Audio, "browse-samples") => ("audio-samples", "Sample browser"),
        (Workspace::Canvas | Workspace::Draw, "list-layout-guides" | "edit-layout-guides") => {
            ("layout-guides", "Layout guides")
        }
        (Workspace::Draw, "read-perspective" | "preview-perspective" | "edit-perspective") => {
            ("draw-perspective", "Perspective grid")
        }
        (Workspace::Docs, "read-table" | "set-table") => ("sheet-tables", "Sheet tables"),
        (Workspace::Photo, "photos") => ("photo-library", "Photo library"),
        (Workspace::Sculpt, "preview-sketch-corner") => ("sketch-corner", "Treat corner"),
        (Workspace::Video, "preview-audio-keys") => ("video-audio-keys", "Audio to keyframes"),
        _ => return None,
    };
    Some(StudioDestination { control, label })
}

fn help() -> Value {
    json!({
        "schema_version": SCHEMA_VERSION,
        "usage": "liris commands [--workspace NAME] [--query TEXT] [--limit N] [--offset N] [--details]",
        "workspaces": WORKSPACES.map(Workspace::name),
        "workspace_aliases": {"vector":"draw"},
        "options": [
            option("workspace", "workspace-name", false),
            option("query", "search-text", false),
            option("limit", "positive-integer", false),
            option("offset", "nonnegative-integer", false),
            option("details", "switch", false),
        ],
        "default_limit": DEFAULT_LIMIT,
        "max_limit": MAX_LIMIT,
        "max_query_bytes": MAX_QUERY_BYTES,
        "query_matching": "All terms must occur as substrings across the workspace and verb names. Terms ignore ASCII case and split on whitespace, hyphens, underscores and dots.",
        "pagination": "Sorts by canonical workspace then verb. total counts all matches, and count counts this page. next_offset is null on the last page. An offset past the end returns an empty page.",
        "result": "Each row includes the canonical workspace, verb, syntax and a complete usage example.",
        "details": "Includes each current result's full workspace describe metadata.",
        "examples": [
            ["liris","commands","--workspace","docs","--query","slide media"],
            ["liris","commands","--limit","10","--offset","10"],
            ["liris","commands","--workspace","canvas","--query","export","--limit","3","--details"],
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

fn terms(query: &str) -> impl Iterator<Item = &str> {
    query
        .split(|c: char| c.is_whitespace() || matches!(c, '-' | '_' | '.'))
        .filter(|term| !term.is_empty())
}

fn parse_number(flag: &str, value: &str) -> Result<u64> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!("{flag} requires a nonnegative integer"));
    }
    value
        .parse()
        .map_err(|_| format!("{flag} exceeds the supported integer range"))
}

fn parse_workspace(value: &str) -> Result<Workspace> {
    let name = if value == "vector" { "draw" } else { value };
    WORKSPACES
        .into_iter()
        .find(|workspace| workspace.name() == name)
        .ok_or_else(|| format!("Unknown workspace {value:?}. Run liris commands --help"))
}

fn validate_query(value: &str) -> Result<()> {
    if value.len() > MAX_QUERY_BYTES
        || value.chars().any(|c| c.is_control() && !c.is_whitespace())
        || terms(value).next().is_none()
    {
        return Err(format!(
            "--query requires search text up to {MAX_QUERY_BYTES} bytes"
        ));
    }
    Ok(())
}

fn parse_options(args: &[String]) -> Result<Options<'_>> {
    let mut options = Options::default();
    let mut seen = BTreeSet::new();
    let mut args = args.iter().map(String::as_str);
    while let Some(flag) = args.next() {
        if !matches!(
            flag,
            "--workspace" | "--query" | "--limit" | "--offset" | "--details"
        ) {
            return Err(format!(
                "Unknown commands option {flag:?}. Run liris commands --help"
            ));
        }
        if !seen.insert(flag) {
            return Err(format!("Duplicate commands option {flag}"));
        }
        if flag == "--details" {
            options.details = true;
            continue;
        }
        let value = args
            .next()
            .filter(|value| !value.starts_with("--"))
            .ok_or_else(|| format!("{flag} requires a value"))?;
        match flag {
            "--workspace" => options.workspace = Some(parse_workspace(value)?),
            "--query" => {
                validate_query(value)?;
                options.query = Some(value);
            }
            "--limit" => {
                let limit = parse_number(flag, value)?;
                if !(1..=MAX_LIMIT as u64).contains(&limit) {
                    return Err(format!("--limit requires an integer from 1 to {MAX_LIMIT}"));
                }
                options.limit = limit as usize;
            }
            "--offset" => options.offset = parse_number(flag, value)?,
            _ => unreachable!("recognized option requiring a value"),
        }
    }
    Ok(options)
}

pub(crate) fn run(args: &[String]) -> Result<Value> {
    if matches!(args, [flag] if matches!(flag.as_str(), "help" | "--help" | "-h")) {
        return Ok(help());
    }
    page(parse_options(args)?, false)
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

type Catalog = Vec<(Workspace, &'static str)>;
fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        WORKSPACES
            .into_iter()
            .flat_map(|workspace| {
                let verbs: BTreeSet<_> = command_verbs(workspace).collect();
                verbs.into_iter().map(move |verb| (workspace, verb))
            })
            .collect()
    })
}

fn page(options: Options<'_>, studio: bool) -> Result<Value> {
    let words: Vec<_> = terms(options.query.unwrap_or(""))
        .map(str::to_ascii_lowercase)
        .collect();
    let mut matching: Vec<_> = catalog()
        .iter()
        .copied()
        .filter(|(workspace, _)| {
            options
                .workspace
                .is_none_or(|requested| requested == *workspace)
        })
        .filter_map(|(workspace, verb)| {
            let destination = studio
                .then(|| studio_destination(workspace, verb))
                .flatten();
            let label = destination.map_or(String::new(), |item| item.label.to_ascii_lowercase());
            if !words.iter().all(|word| {
                workspace.name().contains(word.as_str())
                    || verb.contains(word.as_str())
                    || label.contains(word.as_str())
            }) {
                return None;
            }
            let exact = terms(verb).eq(words.iter().map(String::as_str))
                || terms(&label).eq(words.iter().map(String::as_str));
            let starts = words
                .iter()
                .filter(|word| {
                    terms(verb)
                        .chain(terms(&label))
                        .any(|part| part.starts_with(word.as_str()))
                })
                .count();
            Some((workspace, verb, destination, exact, starts))
        })
        .collect();
    if studio {
        matching.sort_by_key(|(workspace, verb, destination, exact, starts)| {
            (
                !exact,
                std::cmp::Reverse(*starts),
                destination.is_none(),
                workspace.name(),
                *verb,
            )
        });
    }
    let total = matching.len();
    let start = usize::try_from(options.offset)
        .unwrap_or(usize::MAX)
        .min(total);
    let end = (start + options.limit).min(total);
    let commands = matching[start..end]
        .iter()
        .enumerate()
        .map(|(index, &(workspace, verb, destination, _, _))| {
            let description = describe(workspace, verb)?;
            let syntax = description["syntax"]
                .as_str()
                .ok_or_else(|| format!("No syntax for {} {verb}", workspace.name()))?
                .to_owned();
            let example = description["examples"][0]
                .as_str()
                .ok_or_else(|| format!("No example for {} {verb}", workspace.name()))?
                .to_owned();
            Ok(Command {
                workspace: workspace.name(),
                verb,
                syntax,
                example,
                description: options.details.then_some(description),
                rank: studio.then_some(start + index + 1),
                studio: destination,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({
        "schema_version": SCHEMA_VERSION,
        "workspaces": WORKSPACES.map(Workspace::name),
        "workspace": options.workspace.map(Workspace::name),
        "query": options.query,
        "limit": options.limit,
        "offset": options.offset,
        "total": total,
        "count": commands.len(),
        "next_offset": (end < total).then_some(end),
        "commands": commands,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command_help;

    fn discover(args: &[&str]) -> Value {
        run(&args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn command_discovery_pages_include_every_canonical_command_with_exact_help() {
        let mut expected = Vec::new();
        let mut details = 0;
        for workspace in WORKSPACES {
            let description = command_help(workspace);
            assert!(!description.is_empty());
            for (verb, syntax) in description {
                let example = describe(workspace, &verb).unwrap()["examples"][0].clone();
                expected.push(json!({"workspace":workspace.name(),"verb":verb,"syntax":syntax,"example":example}));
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

    #[test]
    fn command_discovery_query_normalizes_terms_and_handles_end_of_results() {
        let expected = discover(&["--query", "video captions"]);
        let mixed = discover(&["--query", "VIDEO.Captions"]);
        assert_eq!(mixed["commands"], expected["commands"]);
        assert!(expected["total"].as_u64().unwrap() > 0);
        for row in expected["commands"].as_array().unwrap() {
            assert_eq!(row["workspace"], "video");
            assert!(row["verb"].as_str().unwrap().contains("captions"));
        }
        let workspace = discover(&["--workspace", "vector", "--query", "history"]);
        assert_eq!(workspace["workspace"], "draw");
        assert_eq!(
            workspace["commands"],
            discover(&["--workspace", "draw", "--query", "history"])["commands"]
        );
        assert_eq!(discover(&["--query", "nothing-will-match"])["total"], 0);
        let end = discover(&["--offset", "18446744073709551615"]);
        assert_eq!(end["count"], 0);
        assert!(end["next_offset"].is_null());
        let default = discover(&[]);
        assert_eq!(default["count"], DEFAULT_LIMIT);
        assert!(serde_json::to_vec(&default).unwrap().len() < 8 * 1024);
    }
}
