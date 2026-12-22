use std::{collections::BTreeMap, io, path::Path};

use liris::{
    DELIMITED_IMPORT_MAX_BYTES, DOCX_IMPORT_MAX_BYTES, Delimiter, Document, GRID_MAX_CELLS,
    GRID_MAX_COLUMNS, GRID_MAX_INPUT_BYTES, GRID_MAX_ROWS, GRID_MAX_SHEETS,
    GRID_MAX_TOTAL_INPUT_BYTES, MergeFormat, ProjectEdit, ProjectFile, SlideGifOptions, Snapshot,
    TXT_IMPORT_MAX_BYTES, XLSX_IMPORT_MAX_BYTES,
};
use serde_json::{Value, json};

use crate::{Result, read_source};

pub(crate) mod arrange;
pub(crate) mod chart;
pub(crate) mod compare;
pub(crate) mod deck_timing;
pub(crate) mod distinct;
pub(crate) mod fill;
pub(crate) mod filter;
pub(crate) mod find;
pub(crate) mod format_painter;
pub(crate) mod freeze;
pub(crate) mod merge_recipients;
pub(crate) mod pivot;
pub(crate) mod sort;
pub(crate) mod sparklines;
pub(crate) mod structure;
pub(crate) mod subtotals;
pub(crate) mod table;
pub(crate) mod text_fragment;
pub(crate) mod views;

pub(super) const VERBS: &[&str] = &[
    "read-merge-recipient-fields",
    "preview-merge-recipients",
    "merge-recipients",
    "new",
    "import",
    "import-sheet",
    "import-pdf",
    "preview-pdf-bates",
    "export-pdf-bates",
    "pdf-security-status",
    "import-protected-pdf",
    "export-protected-pdf",
    "sign-pdf",
    "verify-pdf-signatures",
    "read-pdf",
    "read-pdf-bookmarks",
    "add-pdf-bookmark",
    "rename-pdf-bookmark",
    "retarget-pdf-bookmark",
    "move-pdf-bookmark",
    "remove-pdf-bookmark",
    "pdf-ocr-status",
    "recognize-pdf",
    "read-pdf-ocr",
    "correct-pdf-ocr",
    "read-pdf-form",
    "preview-pdf-field",
    "add-pdf-field",
    "preview-pdf-page",
    "set-pdf-field",
    "search-pdf",
    "insert-pdf-blank-page",
    "duplicate-pdf-page",
    "move-pdf-page",
    "rotate-pdf-page",
    "set-pdf-page-crop",
    "reset-pdf-page-crop",
    "remove-pdf-page",
    "set-pdf-page-text",
    "remove-pdf-page-text",
    "set-pdf-annotation",
    "remove-pdf-annotation",
    "save-pdf-location",
    "remove-pdf-location",
    "export-pdf",
    "extract-pdf-pages",
    "set-pdf-redaction",
    "remove-pdf-redaction",
    "review-pdf-redaction",
    "export-redacted-pdf",
    "start-report",
    "read-report",
    "read-aloud-script",
    "import-index-docx",
    "export-index-docx",
    "read-report-structure",
    "pick-text-format",
    "preview-format-painter",
    "paint-text-format",
    "copy-text-fragment",
    "inspect-text-fragment",
    "preview-paste-text-fragment",
    "paste-text-fragment",
    "preview-report-structure",
    "apply-report-structure",
    "preview-report-sources",
    "edit-report-sources",
    "read-workbook-macros",
    "preview-group-subtotals",
    "group-subtotals",
    "preview-distinct-rows",
    "distinct-rows",
    "preview-sort-range",
    "sort-range",
    "preview-fill-down",
    "fill-down",
    "read-range-filter",
    "set-range-filter",
    "clear-range-filter",
    "read-freeze-panes",
    "read-sheet-views",
    "read-sparklines",
    "preview-sparklines",
    "set-sparklines",
    "remove-sparklines",
    "save-sheet-view",
    "replace-sheet-view",
    "rename-sheet-view",
    "delete-sheet-view",
    "preview-sheet-view",
    "restore-sheet-view",
    "set-freeze-panes",
    "clear-freeze-panes",
    "remove-workbook-macros",
    "render-report-page",
    "export-report",
    "set-report-style",
    "apply-report-style",
    "remove-report-style",
    "set-report-section",
    "remove-report-section",
    "set-report-table",
    "remove-report-table",
    "set-report-reference",
    "remove-report-reference",
    "set-report-note",
    "remove-report-note",
    "read-report-index",
    "preview-report-index",
    "set-report-index",
    "remove-report-index",
    "set-report-index-mark",
    "remove-report-index-mark",
    "set-report-contents",
    "remove-report-contents",
    "set-report-watermark",
    "remove-report-watermark",
    "inspect",
    "add-paragraph",
    "set-paragraph",
    "format-text",
    "move-paragraph",
    "remove-paragraph",
    "compare",
    "accept-comparison",
    "find-report",
    "preview-replace-report",
    "replace-report",
    "read-review",
    "propose-paragraph",
    "accept-change",
    "reject-change",
    "add-comment",
    "reply-comment",
    "resolve-comment",
    "reopen-comment",
    "slides",
    "export-slides",
    "render-slide",
    "read-slide-masters",
    "read-slide-media",
    "preview-slide-arrangement",
    "apply-slide-arrangement",
    "read-slide-links",
    "read-slide-comments",
    "edit-slide-comments",
    "set-slide-link",
    "remove-slide-link",
    "add-slide-rectangle",
    "read-slide-playback",
    "preview-slide-timing",
    "edit-slide-timing",
    "set-slide-playback",
    "place-slide-clip",
    "remove-slide-clip",
    "place-slide-picture",
    "replace-slide-picture",
    "set-slide-chart",
    "add-slide-table",
    "read-slide-table",
    "set-slide-table",
    "set-slide-object",
    "move-slide-object",
    "remove-slide-object",
    "set-master-theme",
    "remove-master-theme",
    "set-slide-master",
    "remove-slide-master",
    "set-master-placeholder",
    "remove-master-placeholder",
    "set-master-layout",
    "remove-master-layout",
    "set-layout-placeholder",
    "reset-layout-placeholder",
    "apply-master-layout",
    "set-slide-placeholder",
    "reset-slide-placeholder",
    "set-slide-background",
    "preview-outline",
    "import-outline",
    "add-slide",
    "set-slide",
    "duplicate-slide",
    "move-slide",
    "remove-slide",
    "set-slide-theme",
    "set-slide-footer",
    "add-sheet",
    "rename-sheet",
    "remove-sheet",
    "set-cell",
    "set-range",
    "preview-split-column",
    "split-column",
    "clear-range",
    "format-range",
    "read-range",
    "read-list-validation",
    "read-list-validation-options",
    "read-highlight-rules",
    "add-highlight-rule",
    "clear-highlight-rules",
    "check-list-validation",
    "set-list-validation",
    "clear-list-validation",
    "add-chart",
    "set-chart",
    "remove-chart",
    "read-chart",
    "add-table",
    "set-table",
    "remove-table",
    "read-table",
    "add-pivot",
    "set-pivot",
    "refresh-pivot",
    "remove-pivot",
    "read-pivot",
    "read-pivot-details",
    "show-pivot-details",
    "export-chart",
    "preview-merge",
    "merge",
    "export",
    "apply",
    "undo",
    "redo",
    "describe",
    "help",
];
pub(super) const DOCX_SCOPE: &str = "Ordinary DOCX preserves supported paragraph styles, direct bold, italic, underline and strike, and compatible review content. Reports exchange editable paragraphs, named styles, running text, section page labels, intact table rows and page or text bookmark references in DOCX and ODT. DOCX also preserves supported footnotes, endnotes and editable heading-based tables of contents. See document_exchange for the supported subset.";
pub(super) const ODT_MEDIA_TYPE: &str = "application/vnd.oasis.opendocument.text";
pub(super) const RTF_MEDIA_TYPE: &str = "application/rtf";
pub(super) const DOC_MEDIA_TYPE: &str = "application/msword";

pub(super) fn exchange_help() -> Value {
    json!({
        "docx":"Use existing text and review interchange for ordinary DOCX. Supported reports use standard editable paragraphs, named styles, equal page and body margins, next-page sections, running text, unsplit table rows with one optional repeating header, page or text bookmark references, and one linked table of contents using the first three built-in heading levels.",
        "odt":"Editable static ODT with the same report concepts in office:text, paragraph styles, master pages, table rows and bookmark references. Packages use standard MIME manifests and internal XML only.",
        "rtf":"RTF 1 plain stories with Windows-1252 escape bytes, Unicode, supported paragraph styles and direct marks. RTF import rejects complex layouts, fields and objects. RTF export requires ordinary Docs paragraphs. RTF page geometry and typography outside supported inline marks and paragraph styles normalize to native defaults.",
        "doc":"Import only. Supported Word 97–2003 version-3 compound binary DOC main stories use a bounded piece table. Keeps editable Unicode text, paragraphs, tabs, soft breaks and page breaks. For editable typography and review, use DOCX.",
        "limits":"Report exchange requires equal body margins, uniform table row minimums, and rectangular plain text cells. Column widths normalize to equal shares. External typefaces and named-style weight map to the bundled sans or bold serif family. Import remaps IDs and may place literal reference prefix text in the paragraph.",
        "unsupported":"Report table ordinal references, review overlays, unsupported fields, merged cells, nonstandard tables of contents, complex notes, unsupported layouts, macros, encryption, embedded content and external references have no editable conversion. Keep the native report or export its print PDF.",
        "pdf":"The report PDF is searchable vector print output. Import PDF to organize its pages as PDF pages.",
        "examples":["liris docs import opened.json field.odt","liris docs import archive.json notes.doc","liris docs export field.json field.docx --if-revision 4","liris docs export field.json - --format odt","liris docs export notes.json notes.rtf","liris docs export field.json print.pdf"]
    })
}

pub(super) const INLINE_MARKS: &[&str] = &["bold", "italic", "underline", "strike"];

pub(super) fn inline_format_help() -> Value {
    json!({
        "offsets":"Zero-based Unicode scalar offsets. Start is inclusive and end is exclusive.",
        "marks":INLINE_MARKS,
        "values":"true turns a mark on, false turns it off, and an absent mark inherits the paragraph style.",
        "runs":"Runs are nonempty and non-overlapping in ascending order. Adjacent runs with equal marks merge.",
        "runs_example":[{"start":0,"end":5,"bold":true,"underline":false}],
        "maximum_runs_per_paragraph":2048,
        "maximum_runs_per_document":16384,
        "export":"DOCX preserves direct marks. TXT and paragraph-style Markdown omit them."
    })
}

pub(super) const STYLES: &[&str] = &["normal", "heading-1", "heading-2", "heading-3", "quote"];
pub(super) const BATCH_EXAMPLE: &str = r#"[{"op":"add_paragraph","id":"title","text":"Morning light","style":"heading-1"},{"op":"add_paragraph","id":"opening","text":"The ridge glows.","after":"title"}]"#;

pub(super) fn spreadsheet_help() -> Value {
    json!({
        "grid":"A1:IV65536",
        "maximum_columns":GRID_MAX_COLUMNS,
        "maximum_rows":GRID_MAX_ROWS,
        "maximum_sheets":GRID_MAX_SHEETS,
        "maximum_populated_or_spill_cells":GRID_MAX_CELLS,
        "maximum_cells_per_range":GRID_MAX_CELLS,
        "maximum_cell_input_utf8_bytes":GRID_MAX_INPUT_BYTES,
        "maximum_total_input_utf8_bytes":GRID_MAX_TOTAL_INPUT_BYTES,
        "input":"Use strings for text, numbers, booleans or formulas beginning with =. Prefix an apostrophe to force literal text, including a leading = or another apostrophe. An empty string clears a cell. Accepted range values are strings, numbers, booleans and null.",
        "functions":["SUM","AVERAGE","MIN","MAX","COUNT","COUNTIF","COUNTIFS","SUMIF","SUMIFS","SUMPRODUCT","SUBTOTAL","ISBLANK","XLOOKUP","INDEX","MATCH","IF","IFERROR","SEQUENCE"],
        "weighted_totals":{
            "signature":"SUMPRODUCT(array1, [array2], ...)",
            "example":"=SUMPRODUCT(C2:C5,D2:D5)",
            "inputs":"1–255 same-shaped ranges, scalar 1×1 values, and supported SEQUENCE or spill results. Operators inside an argument work elementwise with singleton-axis broadcasting. Inline array constants are unsupported.",
            "types":"Multi-cell array text, blanks and Booleans contribute zero. A 1×1 text factor returns #VALUE!. Use explicit arithmetic to coerce a Boolean mask. Cell errors propagate.",
            "limits":"At most 16,384 cells per array, under the shared calculation budget. Argument shape mismatches return #VALUE!. Incompatible operator axes return #N/A."
        },
        "criteria_functions":{
            "signatures":["COUNTIF(range, criterion)","COUNTIFS(range1, criterion1, ...)","SUMIF(range, criterion, [sum_range])","SUMIFS(sum_range, range1, criterion1, ...)"],
            "ranges":"Use rectangular cell, range or spill references, including named sheet qualifiers. Every paired range must have identical row and column counts. Criteria may be scalar expressions such as ">"&B2.",
            "comparison":"Numeric equality includes matching numeric text. Ordered numeric comparisons read numeric cells. Text matches ignore case and use * and ? for wildcards with ~ as the escape. Sum ignores text and booleans and returns errors from selected sum cells."
        },
        "references":"Use A1 or absolute $ references on the current sheet. Refer to another sheet by its name, for example Source!A1 or 'Mira''s Café'!$B$2. Quote names with spaces or dashes and double apostrophes within quoted names. Plain names with underscores can remain unquoted. Sheet qualification also works for ranges and A1# spill references.",
        "formatting":sheet_format_help(),
        "highlights":"Add numeric conditional colors with add-highlight-rule. Inspect priority with read-highlight-rules and effective colors with read-range. Clear intersecting rules with clear-highlight-rules.",
        "list_validation":"Use set-list-validation with literal choices or a worksheet source range. Read saved rules and violations with read-list-validation, resolve choices with read-list-validation-options, and test prospective input with check-list-validation. Clear rules with clear-list-validation. Stop is the default. Use Warn to retain invalid input for review.",
        "lookup":{
            "signatures":["XLOOKUP(value, lookup_range, return_range, [if_missing], [0], [search_direction])","INDEX(range, row, [column])","MATCH(value, lookup_range, 0)"],
            "scope":"Scalar exact lookups in one row or column. XLOOKUP search direction 1 takes the first match, -1 the last. MATCH supports wildcard patterns. INDEX selects one cell with 1-based coordinates. Missing lookups yield #N/A unless XLOOKUP supplies a scalar fallback."
        },
        "computed_values":"Inspect docs.sheets to find sheets and their sparse cell maps. Use read-range for rectangular rows with null for blank cells. The range limit counts every cell in the rectangle, including blanks. Computed errors have null value and an error code. Spill children have spill_from and omit input."
    })
}

pub(super) const SHEET_FORMAT_FLAGS: &[(&str, &str)] = &[
    ("bold", "true|false"),
    ("italic", "true|false"),
    ("underline", "true|false"),
    ("strike", "true|false"),
    ("color", "#RRGGBB|auto"),
    ("fill", "#RRGGBB|auto"),
    ("align", "auto|left|center|right"),
    ("number-format", "general|number|percent|currency"),
    (
        "format-code",
        "fixed-number or Excel 1900 date/time format code",
    ),
    ("decimals", "integer-0-through-9"),
    ("clear", "true"),
];

pub(super) fn sheet_format_help() -> Value {
    json!({
        "operation":"format_range",
        "behavior":"Patches the specified style fields on each cell in the range, including blank cells. Use clear:true alone to restore defaults. Style edits leave inputs and calculated values intact.",
        "state":"Inspect docs.sheets[].styles or read-range.styles for sparse nondefault styles keyed by address. Formatted numeric cells also expose display text alongside value.",
        "decimals":"0 through 9, default 2. Specifying decimals on a general cell applies number formatting.",
        "format_code":{
            "examples":["00000","000.00","#,##0.0##","yyyy-mm-dd","m/d/yy","yyyy-mm-dd hh:mm:ss","hh:mm","h:mm AM/PM"],
            "scope":"Use format-code alone to set custom numeric display. Single-section fixed numeric masks support leading zeroes, optional trailing decimal digits and grouping. Supported calendar formats use the Excel 1900 epoch, including serial 60. The underlying value stays numeric. The 1904 workbook epoch is refused.",
            "unsupported":"Unknown imported codes and built-in IDs are preserved on XLSX exchange. Display shows the raw value and reports display_warning. A date/time serial outside the supported range displays ######## and a diagnostic."
        },
        "xlsx_limits":{"maximum_distinct_nondefault_cell_styles":4095,"maximum_distinct_custom_fills":4094},
        "interchange":"Formatting is stored in the native project and preserved on XLSX export. CSV and TSV omit it.",
        "example":{"op":"format_range","sheet":"budget","range":"B2:B4","bold":true,"number_format":"currency","decimals":0}
    })
}

fn format_range(sheet: &str, range: &str, flags: &[String]) -> Result<Value> {
    if flags.is_empty() || !flags.len().is_multiple_of(2) {
        return Err("format-range requires at least one style flag and value".into());
    }
    let mut data = json!({"sheet":sheet,"range":range});
    for pair in flags.chunks_exact(2) {
        let flag = pair[0].as_str();
        let value = pair[1].as_str();
        let key = flag.strip_prefix("--").unwrap_or(flag).replace('-', "_");
        if data.get(&key).is_some() {
            return Err(format!("Duplicate {flag}"));
        }
        let parsed = match flag {
            "--bold" | "--italic" | "--underline" | "--strike" => match value {
                "true" => json!(true),
                "false" => json!(false),
                _ => return Err(format!("{flag} requires true or false")),
            },
            "--clear" if value == "true" && flags.len() == 2 => json!(true),
            "--clear" => {
                return Err("--clear requires true and cannot be combined with style flags".into());
            }
            "--color" | "--fill"
                if value == "auto"
                    || (value.len() == 7
                        && value.starts_with('#')
                        && value.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)) =>
            {
                json!(value)
            }
            "--align" if matches!(value, "auto" | "left" | "center" | "right") => json!(value),
            "--number-format" if matches!(value, "general" | "number" | "percent" | "currency") => {
                json!(value)
            }
            "--format-code" => json!(value),
            "--decimals" => {
                let decimals = value
                    .parse::<u8>()
                    .ok()
                    .filter(|n| *n <= 9)
                    .ok_or("--decimals requires an integer from 0 through 9")?;
                json!(decimals)
            }
            _ => return Err(format!("Invalid style flag or value for {flag}")),
        };
        data[key] = parsed;
    }
    Ok(data)
}

pub(super) fn sheet_change(verb: &str, args: &[String]) -> Result<Value> {
    match (verb, args) {
        ("add-sheet" | "remove-sheet", [id]) => Ok(json!({"id":id})),
        ("add-sheet" | "rename-sheet", [id, flag, name]) if flag == "--name" => {
            Ok(json!({"id":id,"name":name}))
        }
        ("set-cell", [sheet, cell, flag, input]) if flag == "--input" => {
            Ok(json!({"sheet":sheet,"cell":cell,"input":input}))
        }
        ("set-range", [sheet, start, flag, values]) if flag == "--values" => {
            let stdin;
            let source = if values == "-" {
                stdin = crate::data(io::stdin().lock())?;
                stdin.as_slice()
            } else {
                values.as_bytes()
            };
            let values: Value = serde_json::from_slice(source)
                .map_err(|error| format!("Invalid --values JSON: {error}"))?;
            if !values.is_array() {
                return Err("--values requires a rectangular JSON array of rows".into());
            }
            Ok(json!({"sheet":sheet,"start":start,"values":values}))
        }
        ("format-range", [sheet, range, flags @ ..]) => format_range(sheet, range, flags),
        ("add-highlight-rule", [sheet, range, flags @ ..]) => highlight_change(sheet, range, flags),
        ("clear-range" | "clear-list-validation" | "clear-highlight-rules", [sheet, range]) => {
            Ok(json!({"sheet":sheet,"range":range}))
        }
        ("set-list-validation", [sheet, range, flags @ ..]) => {
            let mut args = flags.chunks_exact(2);
            if !args.remainder().is_empty() {
                return Err("Provide a value for each list validation option".into());
            }
            let mut data = json!({"sheet":sheet,"range":range});
            let mut seen = std::collections::HashSet::new();
            for pair in &mut args {
                let (key, value) = (pair[0].as_str(), pair[1].as_str());
                if !seen.insert(key) {
                    return Err(format!("Duplicate option {key}"));
                }
                let (name, parsed) = match key {
                    "--values" => (
                        "values",
                        serde_json::from_str::<Vec<String>>(value)
                            .map(|values| json!(values))
                            .map_err(|error| format!("Invalid list validation choices: {error}"))?,
                    ),
                    "--source" => {
                        let (source, range) =
                            value.split_once('!').unwrap_or((sheet.as_str(), value));
                        if source.is_empty() || range.is_empty() {
                            return Err("Expected --source [SHEET!]RANGE".into());
                        }
                        ("source", json!({"sheet":source,"range":range}))
                    }
                    "--policy" if matches!(value, "stop" | "warn") => ("policy", json!(value)),
                    "--allow-blank" => (
                        "allow_blank",
                        json!(
                            value
                                .parse::<bool>()
                                .map_err(|_| "--allow-blank requires true or false")?
                        ),
                    ),
                    _ => return Err(format!("Invalid option or value for {key}")),
                };
                data[name] = parsed;
            }
            if data.get("values").is_some() == data.get("source").is_some() {
                return Err("Provide either --values JSON or --source [SHEET!]RANGE".into());
            }
            Ok(data)
        }
        _ => Err(format!("Invalid arguments. Run liris docs {verb} --help")),
    }
}

fn highlight_change(sheet: &str, range: &str, flags: &[String]) -> Result<Value> {
    if !flags.len().is_multiple_of(2) {
        return Err("Provide a value for each highlight rule option".into());
    }
    let mut rule = json!({"range":range,"colors":{}});
    let mut replace_priority = None;
    for pair in flags.chunks_exact(2) {
        let flag = pair[0].as_str();
        let text = pair[1].as_str();
        let key = flag.strip_prefix("--").unwrap_or(flag).replace('-', "_");
        let (target, value) = match flag {
            "--comparison" | "--formula" => (&mut rule, json!(text)),
            "--replace-priority" if replace_priority.is_none() => {
                replace_priority = Some(
                    text.parse::<usize>()
                        .map_err(|_| "--replace-priority requires a positive integer")?,
                );
                continue;
            }
            "--threshold" | "--upper" => (&mut rule, json!(crate::finite_number(text, flag)?)),
            "--stop-if-true" => (
                &mut rule,
                json!(
                    text.parse::<bool>()
                        .map_err(|_| "--stop-if-true requires true or false")?
                ),
            ),
            "--fill" | "--color" => (&mut rule["colors"], json!(text)),
            _ => return Err(format!("Unknown highlight option {flag}")),
        };
        if target.get(&key).is_some() {
            return Err(format!("Duplicate highlight option {flag}"));
        }
        target[key] = value;
    }
    if rule.get("formula").is_none()
        && (rule.get("comparison").is_none() || rule.get("threshold").is_none())
    {
        return Err(
            "Provide --formula or --comparison and --threshold for the highlight rule".into(),
        );
    }
    let mut edit = json!({"sheet":sheet,"rule":rule});
    if let Some(priority) = replace_priority {
        edit["replace_priority"] = json!(priority);
    }
    Ok(edit)
}

pub(super) fn read_highlight_rules(snapshot: &Snapshot, args: &[String]) -> Result<Value> {
    let mut result = match args {
        [sheet] => snapshot.document.sheet_highlight_rules(sheet, None)?,
        [sheet, range] => snapshot
            .document
            .sheet_highlight_rules(sheet, Some(range))?,
        _ => return Err("Expected liris docs read-highlight-rules PROJECT SHEET [RANGE]".into()),
    };
    result["revision"] = json!(snapshot.revision);
    Ok(result)
}

fn split_options(args: &[String]) -> Result<(&str, &str, char, Option<String>)> {
    let [sheet, range, flags @ ..] = args else {
        return Err("Provide SHEET RANGE --separator CHAR [--destination CELL]".into());
    };
    let mut separator = None;
    let mut destination = None;
    let mut pairs = flags.chunks_exact(2);
    if !pairs.remainder().is_empty() {
        return Err("Provide a value for each column-split option".into());
    }
    for pair in &mut pairs {
        match pair[0].as_str() {
            "--separator" if separator.is_none() => {
                separator = Some(
                    pair[1]
                        .parse::<char>()
                        .map_err(|_| "Use exactly one Unicode character for --separator")?,
                )
            }
            "--destination" if destination.is_none() => destination = Some(pair[1].clone()),
            _ => return Err("Unknown or repeated column-split option".into()),
        }
    }
    Ok((
        sheet,
        range,
        separator.ok_or("Specify --separator CHAR")?,
        destination,
    ))
}

pub(super) fn split_change(args: &[String]) -> Result<Value> {
    let (sheet, range, separator, destination) = split_options(args)?;
    Ok(json!({"sheet":sheet,"range":range,"separator":separator,"destination":destination}))
}

pub(super) fn preview_split(snapshot: &Snapshot, args: &[String]) -> Result<Value> {
    let (sheet, range, separator, destination) = split_options(args)?;
    let mut preview =
        snapshot
            .document
            .preview_column_split(sheet, range, separator, destination)?;
    preview["revision"] = json!(snapshot.revision);
    Ok(preview)
}

pub(super) fn read_range(snapshot: &Snapshot, args: &[String]) -> Result<Value> {
    let [sheet, range] = args else {
        return Err("Expected liris docs read-range PROJECT SHEET RANGE".into());
    };
    let mut result = snapshot.document.sheet_range(sheet, range)?;
    result["revision"] = json!(snapshot.revision);
    Ok(result)
}

pub(super) fn read_list_validation(
    snapshot: &Snapshot,
    op: &str,
    args: &[String],
) -> Result<Value> {
    let doc = &snapshot.document;
    let mut result = match (op, args) {
        ("read-list-validation", [sheet]) => doc.sheet_list_validation(sheet, None)?,
        ("read-list-validation", [sheet, range]) => {
            doc.sheet_list_validation(sheet, Some(range))?
        }
        ("read-list-validation-options", [sheet, cell]) => {
            doc.list_validation_choices(sheet, cell)?
        }
        ("check-list-validation", [sheet, cell, flag, input]) if flag == "--input" => {
            doc.check_list_validation(sheet, cell, input)?
        }
        _ => return Err(format!("Invalid arguments. Run liris docs {op} --help")),
    };
    result["revision"] = json!(snapshot.revision);
    Ok(result)
}

pub(super) const MERGE_FORMATS: &[&str] = &["docx", "txt", "md"];
pub(super) const MERGE_SCOPE: &str = "Merge saved Docs paragraphs with the calculated values of a sheet. The first nonblank row supplies field names for {{Name}} tokens. Record numbers start at 1 and skip blank rows. Range endpoints are inclusive. Preview and export leave the project unchanged.";

pub(super) fn record_number(value: &str) -> Result<usize> {
    value
        .parse::<usize>()
        .ok()
        .filter(|record| *record > 0 && value.bytes().all(|byte| byte.is_ascii_digit()))
        .ok_or_else(|| "Expected a positive, one-based merge record number".into())
}

fn merge_options<'a>(flags: &'a [String], allowed: &[&str]) -> Result<BTreeMap<&'a str, &'a str>> {
    if !flags.len().is_multiple_of(2) {
        return Err("Expected a value for each merge option".into());
    }
    let mut options = BTreeMap::new();
    for pair in flags.chunks_exact(2) {
        let flag = pair[0].as_str();
        let key = flag
            .strip_prefix("--")
            .filter(|key| allowed.contains(key))
            .ok_or_else(|| format!("Unknown merge option {flag}"))?;
        if options.insert(key, pair[1].as_str()).is_some() {
            return Err(format!("Repeated {flag}"));
        }
    }
    if options.get("sheet").is_none_or(|sheet| sheet.is_empty()) {
        return Err("Provide --sheet ID".into());
    }
    Ok(options)
}

pub(super) fn preview_merge(snapshot: &Snapshot, args: &[String]) -> Result<Value> {
    let options = merge_options(args, &["sheet", "record"])?;
    let sheet = options["sheet"];
    let record = options
        .get("record")
        .copied()
        .map(record_number)
        .transpose()?
        .unwrap_or(1);
    let mut preview = snapshot.document.preview_merge(sheet, record)?;
    preview["revision"] = json!(snapshot.revision);
    Ok(preview)
}

pub(super) fn merge(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let [target, flags @ ..] = args else {
        return Err("Expected liris docs merge PROJECT OUTPUT|- --sheet ID".into());
    };
    let options = merge_options(flags, &["sheet", "from", "to", "format"])?;
    let explicit = options.get("format").copied();
    let suffix = extension(target);
    let format_name = explicit
        .or(suffix)
        .ok_or("Specify --format docx, txt, or md")?;
    if explicit.is_some() && suffix.is_some_and(|suffix| suffix != format_name) {
        return Err(format!(
            "--format {format_name} conflicts with the output extension"
        ));
    }
    let format = MergeFormat::parse(format_name)?;
    let sheet = options["sheet"];
    let from = options
        .get("from")
        .copied()
        .map(record_number)
        .transpose()?;
    let to = options.get("to").copied().map(record_number).transpose()?;
    if target == "-" {
        let bytes = snapshot.document.export_merge(sheet, from, to, format)?;
        return crate::write_binary_stdout(&bytes);
    }
    let bytes = snapshot
        .write_merge(Path::new(target), sheet, from, to, format)
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":snapshot.revision,"output":target,"format":format_name,"sheet":sheet,"bytes":bytes}),
    ))
}

pub(super) fn new(args: &[String]) -> Result<Document> {
    if !args.is_empty() {
        return Err("Expected liris docs new PROJECT".into());
    }
    Document::new_docs()
}

pub(super) const IMPORT_FORMATS: &[&str] = &[
    "txt", "docx", "odt", "rtf", "doc", "csv", "tsv", "xlsx", "xlsm", "ods", "pptx", "potx", "ppsx",
];
pub(super) const EXPORT_FORMATS: &[&str] = &[
    "txt", "md", "docx", "odt", "rtf", "pdf", "csv", "tsv", "xlsx", "xlsm",
];
pub(super) const XLSX_SCOPE: &str = "XLSX exchanges a workbook of named sheets, cell values, and supported formulas, including same-workbook references and dynamic arrays. Export writes all sheets and their calculated caches. Export rejects unsupported formulas. Export preserves direct bold, italic, single underline, strikethrough, RGB text and fill colors, horizontal alignment, and number, percent, dollar currency and supported custom numeric/calendar formatting. Unknown numeric format codes and built-in IDs are preserved and shown with a warning. The 1904 date system is unsupported. Supported live column, bar, line and area charts exchange as editable definitions. Chart styling and position are omitted. Supported same-sheet sparklines exchange with native x14 definitions and gap handling. Their Accent 1 color uses the receiving application’s default theme on export. Unsupported sparkline features are refused. Pivot reports export as saved cells. Supported named tables retain ranges, styles, banding and emphasis. Import with --without-charts or --without-tables to skip either feature. Both options may be combined. Literal and absolute range list validation with a dropdown and Stop or Warning behavior round-trips. Workbook names used by list rules resolve to their source ranges. Standard frozen panes round-trip per sheet. Unsupported pane views are omitted with a sheet diagnostic. Numeric comparisons and supported same-sheet conditional expressions exchange as one rectangular range per rule. Other conditional formats are refused. Import refuses unsupported validation rules. Macros and external workbook resources are outside XLSX interchange.";
pub(super) const IMPORT_SHEET_SCOPE: &str = "Adds a new sheet to an existing project as one undoable edit. The name defaults to its ID. Use a .csv or .tsv extension or specify --format, required for stdin. --as-text preserves fields such as 0012, 5.00, TRUE and leading apostrophes as literal text.";
pub(super) const FIRST_SHEET_NAME: &str = "Sheet 1";
pub(super) const DELIMITED_SCOPE: &str = "CSV and TSV import creates one editable sheet named Sheet 1 (sheet-1) and treats fields beginning with = or an apostrophe as literal text. CSV auto-detects comma, semicolon or tab and accepts a first-line sep= directive. CSV export retains the sheet’s separator. TSV always uses tab. Export writes only calculated values and errors as CRLF-terminated UTF-8 from A1 through the last used row and column. The rectangle is limited to 16,384 cells, including blanks. Export defaults to the first sheet. Use --sheet ID to select another sheet.";

fn delimiter(format: &str) -> Option<Delimiter> {
    match format {
        "csv" => Some(Delimiter::Csv),
        "tsv" => Some(Delimiter::Tsv),
        _ => None,
    }
}

fn extension(path: &str) -> Option<&'static str> {
    let ext = Path::new(path).extension()?;
    EXPORT_FORMATS
        .iter()
        .copied()
        .chain(["pptx", "potx", "ppsx", "doc", "ods"])
        .find(|format| ext.eq_ignore_ascii_case(format))
}

fn check_structured_extension(path: &str, format: &str) -> Result<()> {
    if let Some(extension) = extension(path)
        && extension != format
        && (matches!(
            extension,
            "csv"
                | "tsv"
                | "xlsx"
                | "xlsm"
                | "ods"
                | "pptx"
                | "potx"
                | "ppsx"
                | "odt"
                | "rtf"
                | "doc"
                | "pdf"
        ) || matches!(
            format,
            "csv"
                | "tsv"
                | "xlsx"
                | "xlsm"
                | "ods"
                | "pptx"
                | "potx"
                | "ppsx"
                | "odt"
                | "rtf"
                | "doc"
                | "pdf"
        ))
    {
        return Err(format!(
            "--format {format} conflicts with the .{extension} extension"
        ));
    }
    Ok(())
}

pub(super) fn import(project: &ProjectFile, args: &[String]) -> Result<Document> {
    const SYNTAX: &str = "Expected liris docs import PROJECT SOURCE|- [--format txt|docx|odt|rtf|doc|csv|tsv|xlsx|xlsm|ods|pptx|potx|ppsx] [--without-charts] [--without-tables] [--preserve-vba]";
    let [source, rest @ ..] = args else {
        return Err(SYNTAX.into());
    };
    let mut rest = rest;
    let mut chosen_format = None;
    let mut without_charts = false;
    let mut without_tables = false;
    let mut preserve_vba = false;
    while !rest.is_empty() {
        match rest {
            [flag, format, tail @ ..]
                if flag == "--format"
                    && chosen_format.is_none()
                    && IMPORT_FORMATS.contains(&format.as_str()) =>
            {
                chosen_format = Some(format.as_str());
                rest = tail;
            }
            [flag, tail @ ..] if flag == "--without-charts" && !without_charts => {
                without_charts = true;
                rest = tail;
            }
            [flag, tail @ ..] if flag == "--preserve-vba" && !preserve_vba => {
                preserve_vba = true;
                rest = tail;
            }
            [flag, tail @ ..] if flag == "--without-tables" && !without_tables => {
                without_tables = true;
                rest = tail;
            }
            _ => return Err(SYNTAX.into()),
        }
    }
    let format = chosen_format.unwrap_or_else(|| {
        extension(source)
            .filter(|format| IMPORT_FORMATS.contains(format))
            .unwrap_or("txt")
    });
    if extension(source) == Some("pdf") {
        return Err("Use liris docs import-pdf for PDF page projects".into());
    }
    if (without_charts || without_tables) && !matches!(format, "xlsx" | "xlsm") {
        return Err(
            "--without-charts and --without-tables apply only to XLSX or XLSM import".into(),
        );
    }
    if preserve_vba && format != "xlsm" {
        return Err("--preserve-vba applies only to XLSM".into());
    }
    check_structured_extension(source, format)?;
    project
        .check_new_destination()
        .map_err(|error| error.to_string())?;
    let limit = match format {
        "docx" | "odt" | "rtf" | "doc" => DOCX_IMPORT_MAX_BYTES,
        "xlsx" | "xlsm" | "ods" => XLSX_IMPORT_MAX_BYTES,
        "pptx" | "potx" | "ppsx" => liris::PPTX_IMPORT_MAX_BYTES,
        "txt" => TXT_IMPORT_MAX_BYTES,
        _ => DELIMITED_IMPORT_MAX_BYTES,
    };
    let bytes = read_source(source, limit, format)?;
    if let Some(delimiter) = delimiter(format) {
        Document::from_delimited(&bytes, delimiter, FIRST_SHEET_NAME)
    } else {
        match format {
            "docx" => Document::from_docx(&bytes),
            "odt" => Document::from_odt(&bytes),
            "rtf" => Document::from_rtf(&bytes),
            "doc" => Document::from_legacy_doc(&bytes),
            "xlsx" => Document::from_xlsx_with_options(&bytes, without_charts, without_tables),
            "xlsm" => Document::from_xlsm(&bytes, without_charts, without_tables, preserve_vba),
            "ods" => Document::from_ods(&bytes),
            "pptx" | "potx" | "ppsx" => Document::from_pptx(&bytes),
            _ => Document::from_txt(&bytes),
        }
    }
}

pub(super) fn import_sheet(project: &ProjectFile, args: &[String]) -> Result<Value> {
    let [id, source, flags @ ..] = args else {
        return Err("Expected liris docs import-sheet PROJECT ID FILE|-".into());
    };
    let mut format = None;
    let mut name = None;
    let mut revision = None;
    let mut as_text = false;
    let mut flags = flags.iter();
    while let Some(flag) = flags.next() {
        let mut value = || {
            flags
                .next()
                .map(String::as_str)
                .ok_or_else(|| format!("Missing value for {flag}"))
        };
        match flag.as_str() {
            "--format" if format.is_none() => format = Some(value()?),
            "--name" if name.is_none() => name = Some(value()?),
            "--if-revision" if revision.is_none() => {
                let input = value()?;
                revision = input
                    .parse::<u64>()
                    .ok()
                    .filter(|_| input.bytes().all(|byte| byte.is_ascii_digit()));
                if revision.is_none() {
                    return Err("Invalid revision".into());
                }
            }
            "--as-text" if !as_text => as_text = true,
            _ => return Err(format!("Unknown or repeated import-sheet option {flag}")),
        }
    }
    let format = format
        .or_else(|| extension(source))
        .ok_or("Specify --format csv or tsv for this input")?;
    let delimiter = delimiter(format).ok_or("Sheet import supports --format csv or tsv")?;
    check_structured_extension(source, format)?;
    let bytes = read_source(source, DELIMITED_IMPORT_MAX_BYTES, format)?;
    let edit = ProjectEdit::import_sheet(&bytes, delimiter, id, name, as_text)
        .map_err(|error| error.to_string())?;
    let snapshot = project
        .update(revision, edit)
        .map_err(|error| error.to_string())?;
    Ok(json!({"revision":snapshot.revision,"action":"import-sheet","sheet":id}))
}

pub(super) fn paragraph_fields(id: &str, flags: &[String], adding: bool) -> Result<Value> {
    if !flags.len().is_multiple_of(2) {
        return Err("Expected a value for each paragraph option".into());
    }
    let mut fields = json!({"id":id});
    for pair in flags.chunks_exact(2) {
        let key = match pair[0].as_str() {
            "--text" => "text",
            "--style" => "style",
            "--runs" => "runs",
            "--after" if adding => "after",
            flag => return Err(format!("Unknown paragraph option {flag}")),
        };
        if fields.get(key).is_some() {
            return Err(format!("Repeated paragraph option {}", pair[0]));
        }
        fields[key] = if key == "runs" {
            let runs: Value = serde_json::from_str(&pair[1])
                .map_err(|error| format!("Invalid --runs JSON: {error}"))?;
            if !runs.is_array() {
                return Err("--runs requires a JSON array".into());
            }
            runs
        } else {
            json!(pair[1])
        };
    }
    if adding && fields.get("text").is_none() {
        return Err("Adding a paragraph requires --text".into());
    }
    Ok(fields)
}

pub(super) fn format_fields(id: &str, flags: &[String]) -> Result<Value> {
    if !flags.len().is_multiple_of(2) {
        return Err("Expected a value for each format-text option".into());
    }
    let mut fields = json!({"id":id});
    for pair in flags.chunks_exact(2) {
        let key = pair[0].strip_prefix("--").unwrap_or_default();
        if fields.get(key).is_some() {
            return Err(format!("Repeated format-text option {}", pair[0]));
        }
        fields[key] = match key {
            "start" | "end" => json!(decimal_offset(&pair[1]).ok_or_else(|| format!(
                "Expected a zero-based Unicode scalar offset for {}",
                pair[0]
            ))?),
            "clear" | "bold" | "italic" | "underline" | "strike" => json!(
                pair[1]
                    .parse::<bool>()
                    .map_err(|_| format!("Expected true or false for {}", pair[0]))?
            ),
            _ => return Err(format!("Unknown format-text option {}", pair[0])),
        };
    }
    let start = fields["start"]
        .as_u64()
        .ok_or("format-text requires --start N")?;
    let end = fields["end"]
        .as_u64()
        .ok_or("format-text requires --end N")?;
    if start >= end {
        return Err("format-text requires start < end".into());
    }
    let has_marks = INLINE_MARKS.iter().any(|mark| fields.get(mark).is_some());
    match fields["clear"].as_bool() {
        Some(true) if !has_marks => {}
        Some(_) => return Err("--clear requires true and excludes all mark options".into()),
        None if !has_marks => {
            return Err("format-text requires a mark option or --clear true".into());
        }
        None => {}
    }
    Ok(fields)
}

fn decimal_offset(value: &str) -> Option<u32> {
    value
        .parse::<u32>()
        .ok()
        .filter(|_| value.bytes().all(|byte| byte.is_ascii_digit()))
}

pub(super) fn paragraph_index(value: &str) -> Result<u32> {
    decimal_offset(value).ok_or_else(|| "Expected a zero-based paragraph index".into())
}

pub(super) fn export(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let syntax = "Expected liris docs export PROJECT OUTPUT|- [--format txt|md|docx|odt|rtf|pdf|csv|tsv|xlsx|xlsm] [--sheet ID] [--preserve-vba]";
    let [target, flags @ ..] = args else {
        return Err(syntax.into());
    };
    let mut format = None;
    let mut sheet = None;
    let mut preserve_vba = false;
    let mut flags = flags;
    while !flags.is_empty() {
        match flags {
            [flag, value, tail @ ..]
                if flag == "--format"
                    && format.is_none()
                    && EXPORT_FORMATS.contains(&value.as_str()) =>
            {
                format = Some(value.as_str());
                flags = tail;
            }
            [flag, value, tail @ ..] if flag == "--sheet" && sheet.is_none() => {
                sheet = Some(value.as_str());
                flags = tail;
            }
            [flag, tail @ ..] if flag == "--preserve-vba" && !preserve_vba => {
                preserve_vba = true;
                flags = tail;
            }
            _ => return Err(syntax.into()),
        }
    }
    if extension(target) == Some("ods") {
        return Err("ODS supports data import. Use XLSX, XLSM, CSV or TSV for output.".into());
    }
    if extension(target) == Some("doc") {
        return Err("Binary DOC is import-only. Choose DOCX, ODT or RTF export.".into());
    }
    if matches!(extension(target), Some("pptx" | "potx" | "ppsx")) {
        return Err("Use liris docs export-slides for PPTX output".into());
    }
    let format = format.or_else(|| extension(target)).ok_or(syntax)?;
    check_structured_extension(target, format)?;
    let delimited = delimiter(format);
    if preserve_vba && format != "xlsm" {
        return Err("--preserve-vba applies only to XLSM".into());
    }
    if !EXPORT_FORMATS.contains(&format) {
        return Err(syntax.into());
    }
    if sheet.is_some() && delimited.is_none() {
        return Err("--sheet applies only to CSV and TSV output".into());
    }

    if target == "-" {
        let bytes = if let Some(delimiter) = delimited {
            snapshot.document.export_delimited(delimiter, sheet)?
        } else {
            match format {
                "docx" => snapshot.document.export_docx()?,
                "odt" => snapshot.document.export_odt()?,
                "rtf" => snapshot.document.export_rtf()?,
                "pdf" => snapshot.document.export_report_pdf()?,
                "xlsx" => snapshot.document.export_xlsx()?,
                "xlsm" => snapshot.document.export_xlsm(preserve_vba)?,
                "md" => snapshot.document.export_md()?.into_bytes(),
                _ => snapshot.document.export_txt()?.into_bytes(),
            }
        };
        return crate::write_binary_stdout(&bytes);
    }

    let path = Path::new(target);
    let bytes = if let Some(delimiter) = delimited {
        snapshot.write_delimited(path, delimiter, sheet)
    } else {
        match format {
            "docx" => snapshot.write_docx(path),
            "odt" => snapshot.write_odt(path),
            "rtf" => snapshot.write_rtf(path),
            "pdf" => snapshot.write_report_pdf(path),
            "xlsx" => snapshot.write_xlsx(path),
            "xlsm" => snapshot.write_xlsm(path, preserve_vba),
            "md" => snapshot.write_md(path),
            _ => snapshot.write_txt(path),
        }
    }
    .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":snapshot.revision,"output":target,"format":format,"bytes":bytes}),
    ))
}

pub(super) const SLIDE_LAYOUTS: &[&str] = &[
    "title",
    "content",
    "section",
    "two-column",
    "title-only",
    "blank",
];
pub(super) const SLIDE_THEMES: &[&str] = &["paper", "midnight", "citrus"];

pub(super) fn slide_help() -> Value {
    json!({
        "state":"docs.deck",
        "layouts":SLIDE_LAYOUTS, "themes":SLIDE_THEMES,
        "defaults":{"layout":"content","theme":"paper"},
        "limits":{"slides":liris::MAX_SLIDES,"title_utf8_bytes":liris::MAX_SLIDE_TITLE_BYTES,"body_utf8_bytes":liris::MAX_SLIDE_FIELD_BYTES,"secondary_utf8_bytes":liris::MAX_SLIDE_FIELD_BYTES,"notes_utf8_bytes":liris::MAX_SLIDE_FIELD_BYTES,"total_text_utf8_bytes":liris::MAX_DECK_TEXT_BYTES},
        "order":"Add appends unless --after is given. Duplicate inserts after its source. Move takes a zero-based final index.",
        "visible":"--visible excludes hidden slides and speaker notes.",
        "review":"Local slide comments are revisioned separately from slide artwork. Presentation views and rendered PDF, images and GIF omit review content. Editable PowerPoint export refuses any selected slide with review threads.",
        "example":{"op":"add_slide","id":"opening","layout":"title","title":"Morning light"}
    })
}

pub(super) fn slide_change(verb: &str, args: &[String]) -> Result<Value> {
    match (verb, args) {
        ("duplicate-slide", [id, new_id]) => Ok(json!({"id":id,"new_id":new_id})),
        ("move-slide", [id, index]) => Ok(
            json!({"id":id,"index":decimal_offset(index).ok_or("Expected a zero-based slide index")?}),
        ),
        ("remove-slide", [id]) => Ok(json!({"id":id})),
        ("set-slide-footer", [text, numbers, skip_title]) => Ok(json!({"footer":{
            "text":text,
            "numbers":numbers.parse::<bool>().map_err(|_| "NUMBERS requires true or false")?,
            "skip_title":skip_title.parse::<bool>().map_err(|_| "SKIP_TITLE requires true or false")?,
        }})),
        ("set-slide-theme", [theme]) if SLIDE_THEMES.contains(&theme.as_str()) => {
            Ok(json!({"theme":theme}))
        }
        ("add-slide" | "set-slide", [id, flags @ ..]) => {
            if !flags.len().is_multiple_of(2) || (verb == "set-slide" && flags.is_empty()) {
                return Err("Provide a value for each slide option".into());
            }
            let mut change = json!({"id":id});
            for pair in flags.chunks_exact(2) {
                let flag = pair[0].as_str();
                let raw = pair[1].as_str();
                let value = match flag {
                    "--layout" if SLIDE_LAYOUTS.contains(&raw) => json!(raw),
                    "--layout" => {
                        return Err(format!(
                            "Slide layout must be one of {}",
                            SLIDE_LAYOUTS.join(", ")
                        ));
                    }
                    "--title" | "--body" | "--secondary" | "--notes" => json!(raw),
                    "--after" if verb == "add-slide" => json!(raw),
                    "--hidden" => json!(
                        raw.parse::<bool>()
                            .map_err(|_| "--hidden requires true or false")?
                    ),
                    _ => return Err(format!("Unknown slide option {flag}")),
                };
                let key = &flag[2..];
                if change.get(key).is_some() {
                    return Err(format!("Duplicate slide option {flag}"));
                }
                change[key] = value;
            }
            Ok(change)
        }
        _ => Err(format!("Invalid arguments. Run liris docs {verb} --help")),
    }
}

pub(super) fn slides(snapshot: &Snapshot, args: &[String]) -> Result<Value> {
    let visible = match args {
        [] => false,
        [flag] if flag == "--visible" => true,
        _ => return Err("Expected liris docs slides PROJECT [--visible]".into()),
    };
    let mut view = snapshot.document.slides(visible);
    view["revision"] = json!(snapshot.revision);
    Ok(view)
}

pub(super) const PPTX_MEDIA_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.presentation";

pub(super) fn slide_import_help() -> Value {
    json!({
        "route":"POST /import-pptx",
        "additional_routes":["POST /import-potx","POST /import-ppsx"],
        "media_type":PPTX_MEDIA_TYPE,
        "maximum_input_bytes":liris::PPTX_IMPORT_MAX_BYTES,
        "scope":"Opens a fresh Docs deck with editable horizontal text placeholders, supported master and layout geometry, theme colors, speaker notes and hidden flags. Supported rectangular PNG/JPEG pictures, column, bar, line or area charts, and basic rectangular tables remain editable. Tables support Accent 1, Grid or No Style, header and row bands, cell alignment, RGB fill and uniform cell text formatting. Uniform slide footer text and native slide-number fields are editable, including title-layout exclusion. Footer placement and styling normalize to the Liris layout. Per-slide exceptions, custom starting numbers, active inherited footer settings, slide headers and dates are refused. Typeface, rich text and chart formatting are simplified. Unsupported objects on used layouts, external resources, animations and other media are refused.",
        "stdin":"Use docs import PROJECT - --format pptx, potx, or ppsx for stdin."
    })
}

pub(super) const POTX_MEDIA_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.template";
pub(super) const PPSX_MEDIA_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.slideshow";

pub(super) fn power_point_format(
    extension: &str,
) -> Option<(liris::PowerPointFormat, &'static str)> {
    match extension {
        "pptx" => Some((liris::PowerPointFormat::Presentation, PPTX_MEDIA_TYPE)),
        "potx" => Some((liris::PowerPointFormat::Template, POTX_MEDIA_TYPE)),
        "ppsx" => Some((liris::PowerPointFormat::Show, PPSX_MEDIA_TYPE)),
        _ => None,
    }
}

pub(super) fn slide_export_help() -> Value {
    json!({
        "route":"GET [PROJECT_PREFIX]/slides.pptx?revision=N&visible=true|false[&slides=RANGE]",
        "additional_routes":["GET [PROJECT_PREFIX]/slides.potx","GET [PROJECT_PREFIX]/slides.ppsx"],
        "media_type":PPTX_MEDIA_TYPE,
        "maximum_output_bytes":liris::PPTX_MAX_BYTES,
        "scope":"Exports editable text, native slide footer text and slide numbers, supported objects, basic tables and slide links. Native fields number the exported slide sequence. Use --slides for one-based slide numbers or ranges and --visible to omit hidden slides and speaker notes. Jumps to excluded destinations are omitted and counted.",
        "output":"Use .pptx, .potx, .ppsx, .gif, .pdf or .zip to infer format. Stdout defaults to PPTX. File export refuses existing destinations.",
        "file_response":["revision","output","bytes","format","visible"],
        "omitted_slide_links":"Reported when a retained slide links to a destination excluded from the exported PowerPoint deck.",
        "gif":slide_gif_help(),
        "pdf":slide_pdf_help(),
        "images_zip":slide_images_help()
    })
}

pub(super) fn slide_images_help() -> Value {
    json!({
        "route":"POST [PROJECT_PREFIX]/export-slides-images",
        "request":{"revision":3,"format":"png","transparent":false,"scale":1,"include_hidden":false,"slides":"1-3,5"},
        "media_type":"application/zip",
        "maximum_output_bytes":liris::SLIDE_IMAGES_MAX_BYTES,
        "maximum_pixels":liris::SLIDE_IMAGES_MAX_PIXELS,
        "scope":"Exports slide artwork without notes as a flat ZIP of PNG or JPEG images. Defaults to visible slides, PNG and scale 1. Transparent backgrounds are available for PNG only.",
        "selection":"Use one-based inclusive ranges across the saved deck. Repeated slide indices keep their first occurrence. Names use the original slide numbers, for example slide-01.png.",
        "file_response":["revision","output","bytes","format","image_format","transparent","scale","include_hidden","slides"]
    })
}

pub(crate) fn slide_images_format(raw: &str, transparent: bool) -> Result<liris::SlideImageFormat> {
    match (raw, transparent) {
        ("png", false) => Ok(liris::SlideImageFormat::Png),
        ("png", true) => Ok(liris::SlideImageFormat::TransparentPng),
        ("jpeg", false) => Ok(liris::SlideImageFormat::Jpeg),
        ("jpeg", true) => Err("Transparent slide images require PNG".into()),
        _ => Err("Slide image format must be png or jpeg".into()),
    }
}

pub(super) fn slide_gif_help() -> Value {
    json!({
        "route":"GET [PROJECT_PREFIX]/slides.gif?revision=N[&width=N][&seconds_per_slide=S][&sample_fps=FPS][&once=true][&slides=1-3,5][&include_hidden=true]",
        "media_type":"image/gif",
        "defaults":{"width":960,"seconds_per_slide":5,"once":false,"include_hidden":false},
        "width":{"minimum":liris::SLIDE_GIF_MIN_WIDTH,"maximum":liris::SLIDE_GIF_MAX_WIDTH,"presets":{"small":640,"medium":960,"large":1280,"extra-large":1920}},
        "seconds_per_slide":{"minimum":liris::SLIDE_GIF_MIN_SECONDS,"maximum":liris::SLIDE_GIF_MAX_SECONDS,"rounding":"nearest centisecond"},
        "scope":"Exports animated slide artwork without notes. Hidden slides are omitted unless requested. The GIF loops indefinitely unless --once is used. Set --sample-fps 1–20 to sample transitions and effects, using 250 ms between click groups. Media remains silent.",
        "selection":"Ranges are one-based and inclusive across the whole saved deck. Repeated slide indices keep their first occurrence.",
        "file_response":["revision","output","bytes","format","width","height","frames","delay_centiseconds","seconds_per_slide","once","include_hidden"]
    })
}

pub(crate) fn slide_sample_fps(raw: &str) -> Result<u8> {
    raw.parse::<u8>()
        .ok()
        .filter(|fps| (1..=20).contains(fps))
        .ok_or_else(|| "sample-fps requires an integer from 1 to 20".into())
}

pub(crate) fn slide_gif_width(raw: &str) -> Result<u32> {
    let value = match raw {
        "small" => Some(640),
        "medium" => Some(960),
        "large" => Some(1280),
        "extra-large" => Some(1920),
        _ if raw.bytes().all(|byte| byte.is_ascii_digit()) => raw.parse::<u32>().ok(),
        _ => None,
    };
    value
        .filter(|value| (liris::SLIDE_GIF_MIN_WIDTH..=liris::SLIDE_GIF_MAX_WIDTH).contains(value))
        .ok_or_else(|| "Slide GIF width must be 16 through 3840 pixels or a named size".into())
}

pub(crate) fn slide_gif_seconds(raw: &str) -> Result<f64> {
    raw.parse::<f64>()
        .ok()
        .filter(|value| {
            (liris::SLIDE_GIF_MIN_SECONDS..=liris::SLIDE_GIF_MAX_SECONDS).contains(value)
        })
        .ok_or_else(|| "Seconds per slide must be from 0.1 through 600".into())
}

pub(super) fn slide_pdf_help() -> Value {
    json!({
        "route":"GET [PROJECT_PREFIX]/slides.pdf?revision=N[&layout=slides|handouts|notes][&slides=1-3,5][&include_hidden=true][&text_layer=false][&paper=letter|legal|a4|a3][&orientation=portrait|landscape][&per_page=1|2|3|4|6|9][&frame=false]",
        "media_type":"application/pdf",
        "maximum_output_bytes":liris::PDF_MAX_BYTES,
        "scope":"Slides mode uses one 960 by 540 point page per slide. Handouts use a page grid. Only notes mode includes speaker notes. Searchable text is included by default.",
        "selection":"One-based inclusive ranges across the whole deck. Keep first occurrence of repeats. Hidden slides are omitted unless requested.",
        "defaults":{"layout":"slides","text_layer":true,"include_hidden":false,"paper":"letter","orientation":"portrait","per_page":6,"frame":true},
        "constraints":"Paper, orientation and frame options require notes or handouts. Per-page requires handouts.",
        "file_response":["revision","output","bytes","format","layout","slides","pages","width","height"]
    })
}

pub(crate) fn slide_pdf_option(
    options: &mut liris::SlidePdfOptions<'_>,
    key: &str,
    raw: &str,
) -> Result<()> {
    use liris::{SlidePaper, SlidePdfLayout};
    match (key, raw) {
        ("layout", "slides") => options.layout = SlidePdfLayout::Slides,
        ("layout", "handouts") => options.layout = SlidePdfLayout::Handouts,
        ("layout", "notes") => options.layout = SlidePdfLayout::Notes,
        ("paper", "letter") => options.paper = SlidePaper::Letter,
        ("paper", "legal") => options.paper = SlidePaper::Legal,
        ("paper", "a4") => options.paper = SlidePaper::A4,
        ("paper", "a3") => options.paper = SlidePaper::A3,
        ("orientation", "portrait") => options.landscape = false,
        ("orientation", "landscape") => options.landscape = true,
        ("per_page", "1" | "2" | "3" | "4" | "6" | "9") => {
            options.per_page = raw.parse().map_err(|_| "Invalid PDF per_page")?
        }
        ("text_layer", _) => {
            options.text_layer = raw
                .parse()
                .map_err(|_| "text_layer requires true or false")?
        }
        ("frame", _) => options.frame = raw.parse().map_err(|_| "frame requires true or false")?,
        _ => return Err(format!("Invalid slide PDF option or value for {key}")),
    }
    Ok(())
}

pub(crate) fn check_slide_pdf_options(
    layout: &liris::SlidePdfLayout,
    paper_options: bool,
    per_page: bool,
) -> Result<()> {
    if paper_options && matches!(layout, liris::SlidePdfLayout::Slides) {
        return Err("Paper, orientation and frame options require handouts or notes".into());
    }
    if per_page && !matches!(layout, liris::SlidePdfLayout::Handouts) {
        return Err("Per-page requires handouts".into());
    }
    Ok(())
}

pub(super) fn export_slides(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let [target, flags @ ..] = args else {
        return Err("Expected PPTX, POTX, PPSX, GIF, PDF, ZIP or - for stdout".into());
    };
    let mut flags = flags.iter();
    let mut visible = false;
    let mut gif = SlideGifOptions::default();
    let mut pdf = liris::SlidePdfOptions::default();
    let mut images = liris::SlideImagesOptions::default();
    let mut image_format = "png";
    let mut transparent = false;
    let mut explicit = None;
    let mut seen = std::collections::HashSet::new();
    while let Some(flag) = flags.next() {
        if !seen.insert(flag.as_str()) {
            return Err(format!("Duplicate slide export option {flag}"));
        }
        let mut argument = || {
            flags
                .next()
                .map(String::as_str)
                .ok_or_else(|| format!("Missing value for {flag}"))
        };
        match flag.as_str() {
            "--format" => {
                explicit = Some(match argument()? {
                    "pptx" => "pptx",
                    "potx" => "potx",
                    "ppsx" => "ppsx",
                    "gif" => "gif",
                    "pdf" => "pdf",
                    "zip" => "zip",
                    _ => return Err("--format requires pptx, potx, ppsx, gif, pdf or zip".into()),
                })
            }
            "--image-format" => image_format = argument()?,
            "--transparent" => transparent = true,
            "--scale" => images.scale = slide_scale(argument()?)?,
            "--visible" => visible = true,
            "--width" => gif.width = slide_gif_width(argument()?)?,
            "--seconds-per-slide" => gif.seconds_per_slide = slide_gif_seconds(argument()?)?,
            "--sample-fps" => gif.sample_fps = Some(slide_sample_fps(argument()?)?),
            "--once" => gif.once = true,
            "--slides" => {
                gif.slides = Some(argument()?);
                pdf.slides = gif.slides;
                images.slides = gif.slides;
            }
            "--include-hidden" => {
                gif.include_hidden = true;
                pdf.include_hidden = true;
                images.include_hidden = true;
            }
            "--layout" | "--paper" | "--orientation" => {
                slide_pdf_option(&mut pdf, &flag[2..], argument()?)?
            }
            "--per-page" => slide_pdf_option(&mut pdf, "per_page", argument()?)?,
            "--no-frame" => pdf.frame = false,
            "--no-text-layer" => pdf.text_layer = false,
            _ => return Err(format!("Unknown slide export option {flag}")),
        }
    }
    let path = Path::new(target);
    let format = if target == "-" {
        explicit.unwrap_or("pptx")
    } else {
        let inferred = match path.extension() {
            Some(ext) if ext.eq_ignore_ascii_case("pptx") => "pptx",
            Some(ext) if ext.eq_ignore_ascii_case("potx") => "potx",
            Some(ext) if ext.eq_ignore_ascii_case("ppsx") => "ppsx",
            Some(ext) if ext.eq_ignore_ascii_case("gif") => "gif",
            Some(ext) if ext.eq_ignore_ascii_case("pdf") => "pdf",
            Some(ext) if ext.eq_ignore_ascii_case("zip") => "zip",
            _ => return Err("Expected .pptx, .potx, .ppsx, .gif, .pdf or .zip output".into()),
        };
        if explicit.is_some_and(|format| format != inferred) {
            return Err("--format conflicts with the output extension".into());
        }
        inferred
    };
    let gif_options = ["--width", "--seconds-per-slide", "--sample-fps", "--once"]
        .iter()
        .any(|flag| seen.contains(flag));
    let paper_options = ["--paper", "--orientation", "--no-frame"]
        .iter()
        .any(|flag| seen.contains(flag));
    let pdf_options = paper_options
        || ["--layout", "--per-page", "--no-text-layer"]
            .iter()
            .any(|flag| seen.contains(flag));
    if gif_options && format != "gif" {
        return Err("Width, seconds per slide and once require GIF".into());
    }
    if pdf_options && format != "pdf" {
        return Err("Layout, paper and text-layer options require PDF".into());
    }
    if format != "zip"
        && ["--image-format", "--transparent", "--scale"]
            .iter()
            .any(|flag| seen.contains(flag))
    {
        return Err("Image format, transparency and scale require ZIP".into());
    }
    if let Some((kind, _)) = power_point_format(format) {
        if seen.contains("--include-hidden") {
            return Err("Editable PowerPoint includes hidden slides by default. Use --visible to exclude them.".into());
        }
        if target == "-" {
            let (bytes, omitted) = snapshot
                .document
                .export_powerpoint_selection(visible, kind, gif.slides)?;
            if omitted > 0 {
                crate::diagnostic(
                    json!({"warning":"Some slide jumps pointed outside the exported selection and were omitted","omitted_slide_links":omitted}),
                );
            }
            return crate::write_binary_stdout(&bytes);
        }
        let (bytes, omitted) = snapshot
            .write_powerpoint_selection(path, visible, kind, gif.slides)
            .map_err(|error| error.to_string())?;
        let mut result = json!({"revision":snapshot.revision,"output":target,"bytes":bytes,"format":format,"visible":visible});
        if omitted > 0 {
            result["omitted_slide_links"] = json!(omitted);
        }
        return Ok(Some(result));
    }

    if visible {
        return Err("--visible is only available for editable PowerPoint formats".into());
    }
    if format == "zip" {
        images.format = slide_images_format(image_format, transparent)?;
        if target == "-" {
            return crate::write_binary_stdout(&snapshot.document.export_slides_images(images)?);
        }
        let bytes = snapshot
            .write_slides_images(path, images)
            .map_err(|error| error.to_string())?;
        return Ok(Some(json!({
            "revision":snapshot.revision,"output":target,"bytes":bytes,"format":"zip",
            "image_format":image_format,"transparent":transparent,"scale":images.scale,
            "include_hidden":images.include_hidden,"slides":images.slides
        })));
    }
    if format == "pdf" {
        check_slide_pdf_options(&pdf.layout, paper_options, seen.contains("--per-page"))?;
        if target == "-" {
            return crate::write_binary_stdout(&snapshot.document.export_slides_pdf(pdf)?);
        }
        let info = snapshot.document.slide_pdf_info(pdf)?;
        let layout = match pdf.layout {
            liris::SlidePdfLayout::Slides => "slides",
            liris::SlidePdfLayout::Handouts => "handouts",
            liris::SlidePdfLayout::Notes => "notes",
        };
        let bytes = snapshot
            .write_slides_pdf(path, pdf)
            .map_err(|error| error.to_string())?;
        return Ok(Some(
            json!({"revision":snapshot.revision,"output":target,"bytes":bytes,"format":format,
            "layout":layout,"slides":info.slides,"pages":info.pages,"width":info.width,"height":info.height}),
        ));
    }
    if target == "-" {
        return crate::write_binary_stdout(&snapshot.document.export_slides_gif(gif)?);
    }
    let info = snapshot.document.slide_gif_info(gif)?;
    let bytes = snapshot
        .write_slides_gif(path, gif)
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":snapshot.revision,"output":target,"bytes":bytes,"format":format,
        "width":info.width,"height":info.height,"frames":info.frames,"delay_centiseconds":info.delay_centiseconds,
        "seconds_per_slide":gif.seconds_per_slide,"once":gif.once,"include_hidden":gif.include_hidden}),
    ))
}

pub(super) const OUTLINE_FORMATS: &[&str] = &["auto", "markdown", "text"];

pub(super) fn outline_help() -> Value {
    json!({
        "formats":OUTLINE_FORMATS,
        "default_format":"auto",
        "maximum_input_bytes":liris::OUTLINE_MAX_BYTES,
        "scope":"Imports editable content slides in one undoable edit. Markdown uses ATX headings and flattens lists. Plain text uses unindented titles with body lines indented by two spaces or a tab.",
        "order":"Append by default or insert after a specified slide. IDs use the first available slide-1, slide-2, and so on.",
        "preview":"POST [PROJECT_PREFIX]/preview-outline",
        "request":{"revision":0,"text":"# Intro\n- A first point","format":"auto"},
        "response":["revision","slides","format","added"],
        "apply":{"op":"import_outline","text":"# Intro\n- A first point","format":"auto"}
    })
}

struct OutlineInput<'a> {
    text: String,
    format: &'a str,
    after: Option<&'a str>,
}

fn outline_input(args: &[String]) -> Result<OutlineInput<'_>> {
    let [source, flags @ ..] = args else {
        return Err("Expected outline INPUT or - for stdin".into());
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Provide a value for each slide outline option".into());
    }
    let mut format = None;
    let mut after = None;
    for pair in flags.chunks_exact(2) {
        let raw = pair[1].as_str();
        match pair[0].as_str() {
            "--format" if format.is_none() && OUTLINE_FORMATS.contains(&raw) => format = Some(raw),
            "--after" if after.is_none() => after = Some(raw),
            flag => return Err(format!("Invalid or repeated outline option {flag}")),
        }
    }
    let bytes = read_source(source, liris::OUTLINE_MAX_BYTES, "slide outline")?;
    let text = String::from_utf8(bytes).map_err(|_| "Slide outline input must be UTF-8")?;
    Ok(OutlineInput {
        text,
        format: format.unwrap_or("auto"),
        after,
    })
}

pub(super) fn import_outline(args: &[String]) -> Result<Value> {
    let input = outline_input(args)?;
    let mut change = json!({"text":input.text,"format":input.format});
    if let Some(after) = input.after {
        change["after"] = json!(after);
    }
    Ok(change)
}

pub(crate) fn preview_outline(
    snapshot: &Snapshot,
    text: &str,
    format: &str,
    after: Option<&str>,
) -> Result<Value> {
    let mut preview = snapshot.document.preview_outline(text, format, after)?;
    preview["revision"] = json!(snapshot.revision);
    Ok(preview)
}

pub(super) fn outline_preview_args(snapshot: &Snapshot, args: &[String]) -> Result<Value> {
    let input = outline_input(args)?;
    preview_outline(snapshot, &input.text, input.format, input.after)
}

pub(super) fn slide_render_help() -> Value {
    json!({
        "routes":["GET [PROJECT_PREFIX]/slide.png?revision=N&id=ID[&scale=N][&transparent=true|false]","GET [PROJECT_PREFIX]/slide.jpg?revision=N&id=ID[&scale=N]"],
        "formats":["png","jpeg"],"base_dimensions":[960,540],"maximum_scale":liris::SLIDE_IMAGE_MAX_SCALE,"default_scale":1,"jpeg_quality":liris::JPEG_DEFAULT_QUALITY,
        "scope":"Renders one slide by ID, including hidden slides when named explicitly. Uses text in the active layout and omits speaker notes.",
        "output":"Infer PNG or JPEG from .png, .jpg or .jpeg, or use --format for stdout. Stdout defaults to PNG. Use --transparent for PNG with no slide background. File output refuses existing destinations.",
        "file_response":["revision","id","output","bytes","format","scale","transparent"]
    })
}

pub(crate) fn slide_scale(raw: &str) -> Result<u32> {
    match raw {
        "1" => Ok(1),
        "2" => Ok(2),
        "3" => Ok(3),
        "4" => Ok(4),
        _ => Err("Slide scale must be 1, 2, 3 or 4".into()),
    }
}

pub(super) fn render_slide(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    use liris::SlideImageFormat::{Jpeg, Png, TransparentPng};

    let [id, target, flags @ ..] = args else {
        return Err("Expected slide ID and OUTPUT.png, OUTPUT.jpg or -".into());
    };
    let mut format = None;
    let mut scale = None;
    let mut transparent = false;
    let mut flags = flags.iter();
    while let Some(flag) = flags.next() {
        match flag.as_str() {
            "--format" if format.is_none() => {
                format = Some(match flags.next().map(String::as_str) {
                    Some("png") => Png,
                    Some("jpeg") => Jpeg,
                    _ => return Err("--format requires png or jpeg".into()),
                })
            }
            "--scale" if scale.is_none() => {
                scale = Some(slide_scale(flags.next().ok_or("Missing --scale value")?)?)
            }
            "--transparent" if !transparent => transparent = true,
            flag => return Err(format!("Unknown or repeated slide render option {flag}")),
        }
    }
    let scale = scale.unwrap_or(1);
    let path = Path::new(target);
    let chosen = if target == "-" {
        format.unwrap_or(Png)
    } else {
        let inferred = match path.extension() {
            Some(ext) if ext.eq_ignore_ascii_case("png") => Png,
            Some(ext) if ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("jpeg") => {
                Jpeg
            }
            _ => return Err("Expected a .png, .jpg or .jpeg output path".into()),
        };
        if let Some(explicit) = format
            && !matches!((explicit, &inferred), (Png, Png) | (Jpeg, Jpeg))
        {
            return Err("--format conflicts with the output extension".into());
        }
        inferred
    };
    let (format, name) = match (chosen, transparent) {
        (Jpeg, true) => return Err("--transparent is only available for PNG".into()),
        (Jpeg, false) => (Jpeg, "jpeg"),
        (_, true) => (TransparentPng, "png"),
        (_, false) => (Png, "png"),
    };
    if target == "-" {
        return crate::write_binary_stdout(&snapshot.document.render_slide(id, scale, format)?);
    }
    let bytes = snapshot
        .write_slide(path, id, scale, format)
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":snapshot.revision,"id":id,"output":target,"bytes":bytes,"scale":scale,"format":name,"transparent":transparent}),
    ))
}

pub(crate) fn range_object_change(
    verb: &str,
    args: &[String],
    settings: &[(&str, &str)],
) -> Result<Value> {
    let [sheet, id, flags @ ..] = args else {
        return Err(format!("Expected liris docs {verb} PROJECT SHEET ID"));
    };
    let mut change = json!({"sheet":sheet,"id":id});
    if verb.starts_with("remove-") || verb == "refresh-pivot" {
        return if flags.is_empty() {
            Ok(change)
        } else {
            Err(format!("Unexpected options for {verb}"))
        };
    }
    if flags.is_empty() || !flags.len().is_multiple_of(2) {
        return Err(format!("{verb} requires options with values"));
    }
    for pair in flags.chunks_exact(2) {
        let flag = pair[0].strip_prefix("--").unwrap_or_default();
        let (_, kind) = settings
            .iter()
            .find(|(name, _)| *name == flag)
            .ok_or_else(|| format!("Unknown option {:?}", pair[0]))?;
        let key = flag.replace('-', "_");
        if change.get(&key).is_some() {
            return Err(format!("Repeated option --{flag}"));
        }
        change[key] = if *kind == "boolean" {
            match pair[1].as_str() {
                "true" => json!(true),
                "false" => json!(false),
                _ => return Err(format!("Expected true or false for --{flag}")),
            }
        } else {
            json!(pair[1])
        };
    }
    if verb.starts_with("add-") && change.get("range").is_none() && change.get("table").is_none() {
        let source = if verb == "add-pivot" {
            "--range or --table"
        } else {
            "--range"
        };
        return Err(format!("{verb} requires {source}"));
    }
    Ok(change)
}

pub(super) fn review_help() -> Value {
    json!({
        "read": "liris docs read-review PROJECT [--if-revision N]",
        "mutations": ["propose-paragraph","accept-change","reject-change","add-comment","reply-comment","resolve-comment","reopen-comment"],
        "route": "POST [PROJECT_PREFIX]/apply",
        "scope": "One pending text, paragraph style or direct formatting proposal per paragraph. Accepted text stays available for reading and mail merge. Resolve a proposal before changing or deleting its paragraph. Undo and redo include all review edits.",
        "docx": "Supported insertions, deletions and property changes by a single author per paragraph are imported as a single proposal. DOCX preserves anchored plain-text comments, replies and resolution. Detached comments stay in the native project. External proposal and comment IDs are mapped to native IDs.",
        "anchors": "Start and end are zero-based Unicode scalar offsets into saved text. Equal offsets represent a point. Text edits move untouched anchors or leave overlapping threads detached with their original quote.",
        "examples": [
            {"op":"propose_paragraph","id":"revision-1","paragraph":"p-1","author":"Mira","text":"Revised sentence."},
            {"op":"decide_review","id":"revision-1","decision":"accept"},
            {"op":"add_comment","id":"comment-1","paragraph":"p-1","author":"Mira","start":0,"end":7,"text":"Check the name."},
            {"op":"reply_comment","id":"reply-1","comment":"comment-1","author":"Lee","text":"Checked."},
            {"op":"resolve_comment","id":"comment-1","resolved":true}
        ]
    })
}

pub(super) const REVIEW_EDITS: &[&str] = &[
    "propose-paragraph",
    "accept-change",
    "reject-change",
    "add-comment",
    "reply-comment",
    "resolve-comment",
    "reopen-comment",
];

pub(super) fn review_change(verb: &str, args: &[String]) -> Result<Value> {
    if matches!(verb, "accept-change" | "reject-change") {
        let [target] = args else {
            return Err(format!("Expected liris docs {verb} PROJECT ID|--all"));
        };
        let decision = if verb == "accept-change" {
            "accept"
        } else {
            "reject"
        };
        return Ok(if target == "--all" {
            json!({"op":"decide_review","decision":decision,"all":true})
        } else {
            json!({"op":"decide_review","decision":decision,"id":target})
        });
    }
    if matches!(verb, "resolve-comment" | "reopen-comment") {
        let [id] = args else {
            return Err(format!("Expected liris docs {verb} PROJECT COMMENT"));
        };
        return Ok(json!({"op":"resolve_comment","id":id,"resolved":verb == "resolve-comment"}));
    }
    let [id, target, flags @ ..] = args else {
        return Err(format!(
            "Expected liris docs {verb} PROJECT ID TARGET --author NAME"
        ));
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Expected a value for each review option".into());
    }
    let mut result = json!({"op":verb.replace('-', "_"),"id":id});
    let target_key = if verb == "reply-comment" {
        "comment"
    } else {
        "paragraph"
    };
    result[target_key] = json!(target);
    for pair in flags.chunks_exact(2) {
        let key = pair[0].strip_prefix("--").unwrap_or_default();
        if result.get(key).is_some() {
            return Err(format!("Repeated review option {}", pair[0]));
        }
        result[key] = match key {
            "author" | "text" => json!(pair[1]),
            "style" if verb == "propose-paragraph" => json!(pair[1]),
            "runs" if verb == "propose-paragraph" => {
                let value: Value =
                    serde_json::from_str(&pair[1]).map_err(|error| error.to_string())?;
                if !value.is_array() {
                    return Err("--runs requires a JSON array".into());
                }
                value
            }
            "start" | "end" if verb == "add-comment" => {
                json!(
                    decimal_offset(&pair[1])
                        .ok_or("Review offsets must be nonnegative integers")?
                )
            }
            _ => return Err(format!("Unknown review option {}", pair[0])),
        };
    }
    for key in ["author"].into_iter().chain(
        match verb {
            "add-comment" => &["start", "end", "text"][..],
            "reply-comment" => &["text"][..],
            _ => &[][..],
        }
        .iter()
        .copied(),
    ) {
        if result.get(key).is_none() {
            return Err(format!("Expected --{key}"));
        }
    }
    if verb == "propose-paragraph"
        && ["text", "style", "runs"]
            .iter()
            .all(|key| result.get(*key).is_none())
    {
        return Err("Proposing a paragraph requires --text, --style or --runs".into());
    }
    Ok(result)
}
