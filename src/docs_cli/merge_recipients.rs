use std::{
    io::{self, Read},
    path::Path,
};

use liris::{MergeFormat, MergeRecipientQuery, ProjectError, ProjectFile};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

const FIELDS: &str = "read-merge-recipient-fields";
const PREVIEW: &str = "preview-merge-recipients";
const FINALIZE: &str = "merge-recipients";
pub(crate) const VERBS: &[&str] = &[FIELDS, PREVIEW, FINALIZE];
pub(crate) const MAX_BODY: usize = 32 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Fields {
    pub sheet: String,
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let query = r#"{"sheet":"recipients","rules":[{"field":"Region","op":"equal","value":"North"}],"sort":[{"field":"Qty","descending":true}]}"#;
    let mut args = vec![argument("file", "project-file", true)];
    let mut options = vec![
        option("spec", "recipient-query-json-or-stdin", true),
        option("if-revision", "nonnegative-integer", true),
    ];
    if verb == FINALIZE {
        args.push(argument(
            "output",
            "new-docx-txt-or-md-file-or-stdout",
            true,
        ));
        options.extend([
            option("review", "preview-review-token", true),
            option("format", "docx|txt|md", false),
            option("from", "one-based-reviewed-record", false),
            option("to", "one-based-reviewed-record", false),
        ]);
    }
    if verb == PREVIEW {
        options.push(option("record", "one-based-reviewed-record", false));
    }
    let syntax = match verb {
        FIELDS => "PROJECT --spec JSON|- --if-revision N",
        PREVIEW => "PROJECT --spec JSON|- --if-revision N [--record N]",
        _ => {
            "PROJECT OUTPUT|- --spec JSON|- --if-revision N --review TOKEN [--format docx|txt|md] [--from N] [--to N]"
        }
    };
    let example = match verb {
        FIELDS => format!(
            "liris docs {verb} letters.json --spec '{{\"sheet\":\"recipients\"}}' --if-revision 2"
        ),
        PREVIEW => format!("liris docs {verb} letters.json --spec '{query}' --if-revision 2"),
        _ => format!(
            "review=$(liris docs {PREVIEW} letters.json --spec '{query}' --if-revision 2 | python3 -c 'import json,sys;print(json.load(sys.stdin)[\"review\"])')\nliris docs {verb} letters.json sent.docx --spec '{query}' --if-revision 2 --review \"$review\""
        ),
    };
    Some(json!({
        "verb":verb,"syntax":format!("liris docs {verb} {syntax}"),"arguments":args,"options":options,
        "examples":[example],
        "recipient_review":{
            "rules":["equal","notEqual","less","greater","lessOrEqual","greaterOrEqual","blank","notBlank","contains","notContains"],
            "joins":"Optional join with the previous rule is and by default. And binds tighter than or. The first rule has no join.",
            "values":"Trimmed, case-insensitive Unicode text. Both finite numeric strings compare numerically. Ordered rules exclude blanks and mixed numeric/text comparisons. Use blank and notBlank without a value.",
            "sort":"Up to three stable keys. Ascending puts numbers before text and blanks last. Descending reverses each key. Ties retain source order.",
            "limits":{"rows":8192,"rules":12,"sort_keys":3,"value_utf8_bytes":1024},
            "behavior":"Review exact one-based source rows, sample and token. Final range ordinals refer to the reviewed order. Existing saved worksheets and templates stay unchanged."
        }
    }))
}

pub(crate) fn run(verb: &str, input: &[String]) -> Result<Option<Value>> {
    let invalid = || format!("Run liris docs describe {verb} for the accepted options");
    let [path, tail @ ..] = input else {
        return Err(invalid());
    };
    let (output, flags) = if verb == FINALIZE {
        let [output, flags @ ..] = tail else {
            return Err(invalid());
        };
        (Some(output.as_str()), flags)
    } else {
        (None, tail)
    };
    let allowed = match verb {
        FIELDS => &["spec", "if-revision"][..],
        PREVIEW => &["spec", "if-revision", "record"],
        _ => &["spec", "if-revision", "review", "format", "from", "to"],
    };
    let mut options = std::collections::BTreeMap::new();
    if !flags.len().is_multiple_of(2) {
        return Err(invalid());
    }
    for pair in flags.chunks_exact(2) {
        let name = pair[0]
            .strip_prefix("--")
            .filter(|name| allowed.contains(name))
            .ok_or_else(invalid)?;
        if options.insert(name, pair[1].as_str()).is_some() {
            return Err(format!("Repeated option --{name}"));
        }
    }
    let revision: u64 = options
        .get("if-revision")
        .ok_or("Require --if-revision")?
        .parse()
        .map_err(|_| "Invalid revision")?;
    let spec = options.get("spec").ok_or("Require --spec")?;
    let mut stdin = Vec::new();
    let spec = if *spec == "-" {
        io::stdin()
            .lock()
            .take(MAX_BODY as u64 + 1)
            .read_to_end(&mut stdin)
            .map_err(|error| error.to_string())?;
        stdin.as_slice()
    } else {
        spec.as_bytes()
    };
    if spec.len() > MAX_BODY {
        return Err("Recipient query exceeds 32 KiB".into());
    }
    let project = ProjectFile::new(path);
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if revision != snapshot.revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    if verb == FIELDS {
        let fields: Fields = serde_json::from_slice(spec).map_err(|error| error.to_string())?;
        let mut report = snapshot.document.merge_recipient_fields(&fields.sheet)?;
        report["revision"] = json!(revision);
        return Ok(Some(report));
    }
    let query: MergeRecipientQuery =
        serde_json::from_slice(spec).map_err(|error| error.to_string())?;
    let record = |name| {
        options
            .get(name)
            .copied()
            .map(super::record_number)
            .transpose()
    };
    let Some(output) = output else {
        return snapshot
            .document
            .preview_merge_recipients(&query, revision, record("record")?)
            .map(Some);
    };
    let explicit = options.get("format").copied();
    let suffix = super::extension(output);
    if output != "-" && suffix.is_none_or(|suffix| !matches!(suffix, "docx" | "txt" | "md")) {
        return Err("Use a new .docx, .txt or .md destination or -".into());
    }
    if explicit.is_some() && suffix.is_some() && explicit != suffix {
        return Err("--format conflicts with the destination extension".into());
    }
    let format = MergeFormat::parse(explicit.or(suffix).ok_or("Supply --format for stdout")?)?;
    let review = options
        .get("review")
        .ok_or("Require --review from recipient preview")?;
    let bytes = snapshot.document.export_merge_recipients(
        &query,
        revision,
        review,
        record("from")?,
        record("to")?,
        format,
    )?;
    if output == "-" {
        return crate::write_binary_stdout(&bytes);
    }
    project
        .write_selected_merge(revision, Path::new(output), &bytes)
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"sheet":query.sheet,"revision":revision,"review":review,
        "bytes":bytes.len(),"format":format.as_str(),"output":output}),
    ))
}
