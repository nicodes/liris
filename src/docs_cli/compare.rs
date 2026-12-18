use std::path::Path;

use liris::{
    CompareGranularity, DOCS_COMPARE_MAX_INPUT_BYTES, DOCS_COMPARE_MAX_WORK, DocsCompareFormat,
    ProjectFile,
};
use serde_json::{Value, json};

use crate::Result;

pub(crate) const VERBS: &[&str] = &["compare", "accept-comparison"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let accept = verb == "accept-comparison";
    let mut options = vec![
        json!({"name":"--format","type":"enum","values":["txt","docx","native"],"required":false}),
        json!({"name":"--level","type":"enum","values":["word","character"],"required":false}),
        json!({"name":"--if-revision","type":"nonnegative-integer","required":accept}),
    ];
    if accept {
        options.extend([
            json!({"name":"--plan","type":"hex-sha256","required":true}),
            json!({"name":"--changes","type":"comma-separated-change-ids","required":false}),
            json!({"name":"--all","type":"flag","required":false}),
        ]);
    }
    let prefix = format!("liris docs {verb} PROJECT REVISED|- [--format FORMAT] [--level LEVEL]");
    Some(json!({
        "verb":verb,
        "syntax":if accept { format!("{prefix} --plan SHA (--changes IDS | --all) --if-revision N") } else { format!("{prefix} [--if-revision N]") },
        "arguments":[{"name":"file","type":"project-file","required":true},{"name":"revised","type":"txt-docx-native-or-stdin","required":true}],
        "options":options,
        "examples":if accept { vec!["liris docs accept-comparison original.json revised.docx --plan SHA256 --changes 1,3 --if-revision 4"] }
            else { vec!["liris docs compare original.json revised.docx --if-revision 4","liris docs compare original.json - --format txt --level character"] },
        "behavior":"Compare the accepted paragraph story. Changes and offsets identify zero-based paragraph positions and Unicode scalar ranges. Change IDs are one-based. Accept reviewed paragraphs by ID or all in one Undo step.",
        "scope":"Supports TXT, native projects and DOCX within the paragraph import scope, including paragraph styles, inline marks and breaks. Rich report blocks and revised documents with unresolved proposals or comments require a separate review. Extra non-Docs project contents stay in their own workspaces.",
        "input":"For standard input use REVISED=- and --format. For files the default format follows the suffix.",
        "selection":"Accept requires exactly one of --changes and --all. Use the plan digest, revision, and text granularity from the comparison response.",
        "limits":{"maximum_revised_bytes":DOCS_COMPARE_MAX_INPUT_BYTES,"alignment_work":DOCS_COMPARE_MAX_WORK},
        "response":if accept {json!({"revision":"integer","action":"accept-comparison","changed":"boolean"})}
            else {json!({"revision":"integer","plan":"hex-sha256","granularity":"word|character","changes":[{"id":"positive integer","kind":"insert|remove|replace|format","original":"paragraph or null","revised":"paragraph or null","text_changes":"localized old/new scalar spans"}]})}
    }))
}

fn parse_format(format: &str) -> Result<DocsCompareFormat> {
    match format {
        "txt" => Ok(DocsCompareFormat::Txt),
        "docx" => Ok(DocsCompareFormat::Docx),
        "native" | "json" => Ok(DocsCompareFormat::Native),
        _ => Err("Expected --format txt, docx or native".into()),
    }
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Value> {
    let [project, revised, flags @ ..] = args else {
        return Err(format!("Expected liris docs {verb} PROJECT REVISED|-"));
    };
    let accept = verb == "accept-comparison";
    let mut format = None;
    let mut level = CompareGranularity::default();
    let mut expected = None;
    let mut plan = None;
    let mut selected = None;
    let mut all = false;
    let mut seen = std::collections::HashSet::new();
    let mut flags = flags.iter();
    while let Some(flag) = flags.next() {
        if !seen.insert(flag) {
            return Err(format!("Repeated option {flag}"));
        }
        if accept && flag == "--all" {
            all = true;
            continue;
        }
        let value = flags
            .next()
            .ok_or_else(|| format!("Missing value for {flag}"))?;
        match flag.as_str() {
            "--format" => format = Some(parse_format(value)?),
            "--level" => {
                level = match value.as_str() {
                    "word" => CompareGranularity::Word,
                    "character" => CompareGranularity::Character,
                    _ => return Err("Expected --level word or character".into()),
                }
            }
            "--if-revision" => {
                expected = Some(value.parse::<u64>().map_err(|_| "Invalid --if-revision")?)
            }
            "--plan" if accept => plan = Some(value.as_str()),
            "--changes" if accept => {
                selected = Some(
                    value
                        .split(',')
                        .map(str::parse::<usize>)
                        .collect::<std::result::Result<Vec<_>, _>>()
                        .map_err(|_| "Expected comma-separated positive change IDs")?,
                )
            }
            _ => return Err(format!("Unknown option {flag}")),
        }
    }
    let format = match format {
        Some(format) => format,
        None if revised == "-" => return Err("Revised standard input requires --format".into()),
        None => {
            let suffix = Path::new(revised)
                .extension()
                .and_then(|extension| extension.to_str())
                .ok_or("Supply --format for a file without a supported suffix")?;
            parse_format(&suffix.to_ascii_lowercase())?
        }
    };
    let source = crate::read_source(revised, DOCS_COMPARE_MAX_INPUT_BYTES, "comparison")?;
    let revised = format.read(&source)?;
    let project = ProjectFile::new(project);
    if accept {
        if all == selected.is_some() {
            return Err("Choose exactly one of --changes and --all".into());
        }
        let expected = expected.ok_or("accept-comparison requires --if-revision")?;
        let plan = plan
            .filter(|plan| plan.len() == 64 && plan.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .ok_or("accept-comparison requires a comparison --plan SHA")?;
        let saved = project
            .accept_doc_comparison(&revised, level, expected, plan, selected.as_deref())
            .map_err(|error| error.to_string())?;
        Ok(json!({"revision":saved.revision,"action":verb,"changed":saved.revision!=expected}))
    } else {
        project
            .compare_docs(&revised, level, expected)
            .map_err(|error| error.to_string())
    }
}
