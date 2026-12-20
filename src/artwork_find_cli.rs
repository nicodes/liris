use liris::ProjectFile;
use liris::artwork_find::{self, Replacement, Search};
use serde_json::{Value, json};

use crate::Result;

pub(crate) const VERBS: &[&str] = &[
    "find-artwork-text",
    "preview-artwork-replace",
    "replace-artwork-text",
];

pub(crate) fn describe(workspace: &str, verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let replace = verb != "find-artwork-text";
    let apply = verb == "replace-artwork-text";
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
    let cli = format!("liris {workspace}");
    let mut syntax = format!("{cli} {verb} PROJECT QUERY");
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
    let preview = format!(
        "{cli} preview-artwork-replace artwork.json orchard grove --whole-word --if-revision 4"
    );
    let example = match verb {
        "find-artwork-text" => format!("{cli} {verb} artwork.json orchard --whole-word"),
        "preview-artwork-replace" => preview,
        "replace-artwork-text" => format!(
            "{cli} {verb} artwork.json orchard grove --whole-word --plan \"$reviewed_plan\" --if-revision 4"
        ),
        _ => return None,
    };
    Some(json!({
        "verb":verb,"syntax":syntax,"arguments":arguments,"options":options,"examples":[example],
        "behavior":"Search saved editable artwork text, topmost layer first, in reading order within each layer. Literal NFC-equivalent search is case-insensitive by default (Unicode lowercase, sharp S and final sigma folding). Whole-word uses Unicode word boundaries. Matches may include LF within one layer.",
        "selection":"Find returns a context page, exact matched text and zero-based UTF-8 byte spans; use one-based occurrence to navigate. Omit occurrence on preview/apply to replace all matches. Empty replacement removes matched text. Review shows every changing layer and its complete before and after text.",
        "scope":"Editable type in Draw and Canvas artwork. Reports skipped hidden, locked and unsupported type (linked components, guides, type on a path and clipping masks), plus a count of non-text layers. Does not search layer names, outlines, image text, stories or symbol definitions.",
        "safety":"Review preview-artwork-replace and use its plan value as $reviewed_plan. Apply requires the same project, saved revision and options as preview. Native relayout preserves the text layer style and validates the full edit before saving. No-op and invalid changes create no history. Successful replacement takes one Undo step.",
        "limits":{"context_page":artwork_find::PAGE_SIZE,"maximum_replacements":artwork_find::MAX_REVIEW_MATCHES,"replacement_bytes":artwork_find::MAX_REPLACEMENT_BYTES},
        "response": if apply {json!({"revision":"integer","action":verb})}
          else if replace {json!({"revision":"integer","plan":"SHA256","total":"integer","replaced":"integer","layers":"exact before, after and matches","skipped":"counts and layer examples"})}
          else {json!({"revision":"integer","total":"integer","selected":"occurrence or null","previous":"occurrence or null","next":"occurrence or null","matches":"exact text, UTF-8 byte offsets and context","skipped":"counts and layer examples"})}
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Value> {
    let [file, query, options @ ..] = args else {
        return Err(format!("Expected {verb} PROJECT QUERY"));
    };
    let replacing = verb != "find-artwork-text";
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
            "--plan" if verb == "replace-artwork-text" => plan = Some(value()?.clone()),
            _ => return Err(format!("Unknown {verb} option {flag}")),
        }
    }
    let project = ProjectFile::new(std::path::Path::new(file));
    if !replacing {
        return serde_json::to_value(
            project
                .find_artwork_text(revision, &search, occurrence.unwrap_or(1))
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
    if verb == "preview-artwork-replace" {
        let preview = project
            .preview_artwork_replace(expected, &request)
            .map_err(|error| error.to_string())?;
        serde_json::to_value(preview).map_err(|error| error.to_string())
    } else {
        let saved = project
            .replace_artwork_text(expected, request, plan.ok_or("--plan is required")?)
            .map_err(|error| error.to_string())?;
        Ok(json!({"revision":saved.revision,"action":verb}))
    }
}
