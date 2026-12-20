use liris::ProjectFile;
use liris::report_find::{self, Replacement, Search};
use serde_json::{Value, json};

use crate::Result;

pub(crate) const VERBS: &[&str] = &["find-report", "preview-replace-report", "replace-report"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let replace = verb != "find-report";
    let apply = verb == "replace-report";
    let mut arguments = vec![
        json!({"name":"file","type":"project-file","required":true}),
        json!({"name":"query","type":"literal-text","required":true}),
    ];
    let mut options = vec![
        json!({"name":"--case-sensitive","type":"flag","required":false}),
        json!({"name":"--whole-word","type":"flag","required":false}),
        json!({"name":"--occurrence","type":"positive-integer","required":false}),
        json!({"name":"--if-revision","type":"nonnegative-integer","required":replace}),
    ];
    let mut syntax = format!("liris docs {verb} PROJECT QUERY");
    if replace {
        arguments.push(json!({"name":"replacement","type":"literal-text","required":true}));
        syntax.push_str(" REPLACEMENT");
    }
    syntax.push_str(" [--case-sensitive] [--whole-word] [--occurrence N]");
    if apply {
        syntax.push_str(" --plan SHA256");
        options.push(json!({"name":"--plan","type":"hex-sha256","required":true}));
    }
    syntax.push_str(if replace {
        " --if-revision N"
    } else {
        " [--if-revision N]"
    });
    Some(json!({
        "verb":verb,"syntax":syntax,"arguments":arguments,"options":options,
        "examples":match verb {
            "find-report" => vec!["liris docs find-report report.json water --whole-word", "liris docs find-report report.json water --whole-word --occurrence 2 --if-revision 4"],
            "preview-replace-report" => vec!["liris docs preview-replace-report report.json water lagoon --whole-word --occurrence 1 --if-revision 4", "liris docs preview-replace-report report.json draft '' --whole-word --if-revision 4"],
            "replace-report" => vec!["liris docs replace-report report.json water lagoon --whole-word --plan \"$plan\" --if-revision 4", "plan=$(liris docs preview-replace-report report.json water lagoon --whole-word --if-revision 4 | jq -er .plan) && liris docs replace-report report.json water lagoon --whole-word --plan \"$plan\" --if-revision 4"],
            _ => return None,
        },
        "behavior":"Search report body paragraphs in order, across inline styles within each paragraph. Matches are literal and canonical-equivalent (NFC). Default case-insensitive search uses Unicode lowercase with sharp S and final sigma folding. Whole-word uses Unicode word boundaries.",
        "selection":"Occurrences are one-based. Find defaults to the first occurrence and gives wrapping previous and next ordinals plus a page containing the selection. Replacement defaults to all matches. Choose an occurrence to replace just one. Empty replacement deletes matched text.",
        "safety":"Preview and apply use the same revision, query, options and occurrence. Apply requires the plan from preview, refuses proposals and affected note or comment anchors, preserves paragraph styles and takes one Undo step. New text inherits explicit marks of the first matched scalar. Other text retains its marks.",
        "scope":"The accepted body story only. Tables, note text, headers, footers, decks, workbooks and cross-paragraph matches are outside this command. Regular expressions, wildcards and special control codes are unavailable.",
        "limits":{"query_bytes":report_find::MAX_QUERY_BYTES,"context_page":report_find::MAX_RESULT_PAGE,"maximum_replacements":report_find::MAX_REPLACE_MATCHES},
        "response":if apply {json!({"revision":"integer","action":"replace-report"})}
         else if replace {json!({"revision":"integer","plan":"SHA256","total":"integer","replaced":"integer","replacement":"literal text","matches":"affected context examples"})}
         else {json!({"revision":"integer","total":"integer","selected":"occurrence or null","previous":"occurrence or null","next":"occurrence or null","matches":"ordered contexts with exact matched text and zero-based Unicode scalar start/end offsets"})}
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Value> {
    let [file, query, options @ ..] = args else {
        return Err(format!("Expected liris docs {verb} PROJECT QUERY"));
    };
    let replacing = verb != "find-report";
    let (replacement, options) = if replacing {
        let [replacement, options @ ..] = options else {
            return Err("Expected literal replacement text (use '' to delete a match)".into());
        };
        (replacement.as_str(), options)
    } else {
        ("", options)
    };
    let mut search = Search {
        query: query.clone(),
        case_sensitive: false,
        whole_word: false,
    };
    let mut occurrence = None;
    let mut revision = None;
    let mut plan = None;
    let mut seen = std::collections::HashSet::new();
    let mut options = options.iter();
    while let Some(flag) = options.next() {
        if !seen.insert(flag) {
            return Err(format!("Repeated option {flag}"));
        }
        let mut value = || {
            options
                .next()
                .ok_or_else(|| format!("Missing value for {flag}"))
        };
        match flag.as_str() {
            "--case-sensitive" => search.case_sensitive = true,
            "--whole-word" => search.whole_word = true,
            "--occurrence" => {
                occurrence = Some(
                    value()?
                        .parse::<usize>()
                        .map_err(|_| "Invalid --occurrence")?,
                )
            }
            "--if-revision" => {
                revision = Some(
                    value()?
                        .parse::<u64>()
                        .map_err(|_| "Invalid --if-revision")?,
                )
            }
            "--plan" if verb == "replace-report" => plan = Some(value()?.clone()),
            _ => return Err(format!("Unknown {verb} option {flag}")),
        }
    }
    let project = ProjectFile::new(std::path::Path::new(file));
    if !replacing {
        return serde_json::to_value(
            project
                .find_report(revision, &search, occurrence.unwrap_or(1))
                .map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string());
    }
    let expected = revision.ok_or("--if-revision is required")?;
    let request = Replacement {
        search,
        replacement: replacement.into(),
        occurrence,
    };
    if verb == "preview-replace-report" {
        let preview = project
            .preview_report_replace(expected, &request)
            .map_err(|error| error.to_string())?;
        serde_json::to_value(preview).map_err(|error| error.to_string())
    } else {
        let saved = project
            .replace_report(expected, request, plan.ok_or("--plan is required")?)
            .map_err(|error| error.to_string())?;
        Ok(json!({"revision":saved.revision,"action":verb}))
    }
}
