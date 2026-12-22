use std::{collections::BTreeMap, path::Path};

use liris::{
    EditBatch, ProjectEdit, ProjectError, ProjectFile, ReportWatermark, WatermarkTypeface,
};
use serde_json::{Value, json};

use crate::{Result, argument, option, write_binary_stdout};

pub(super) const VERBS: &[&str] = &[
    "start-report",
    "read-report",
    "read-aloud-script",
    "import-index-docx",
    "export-index-docx",
    "preview-report-sources",
    "edit-report-sources",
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
];

const INDEX_MUTATIONS: &[&str] = &[
    "set-report-index",
    "remove-report-index",
    "set-report-index-mark",
    "remove-report-index-mark",
];

const NUMBERING: &str = "decimal|lower-roman|upper-roman|lower-letter|upper-letter|none";

pub(super) fn help() -> Value {
    json!({
        "model":"Start a report on an existing Docs project. Native saves preserve editable prose, styles, sections, tables and references. DOCX and ODT exchange supported report structures. Plain text, Markdown, RTF and mail merge exports reject reports to prevent loss.",
        "layout":"Paper and all coordinates are in points. Physical pages and table rows are one-based. Set section starts by stable paragraph ID. The main section needs no anchor. Other sections start on a new page. Numbering continues unless restarted. Headers and footers accept {page}. A footer without the token appends the label. When numbering is none, page references use the section's numeric counter.",
        "styles":"Styles have stable IDs and names. An existing custom style may be applied to any paragraph. Removing an assigned style requires clearing those assignments in the same batch or first in separate edits. The report uses the bundled sans and bold serif fonts with direct inline marks.",
        "tables":"Tables appear after stable paragraph anchors in insertion order at the same anchor. Cells accept UTF-8 text with optional U+2028 soft breaks. Row height is a minimum in points. Rows stay intact across page boundaries. Header rows repeat when requested. A row or group too tall for the page is reported.",
        "references":"References append text to a paragraph in insertion order. Set a stable paragraph or table target. Choose text for target prose or the table caption. Choose page for the live logical label or number for the table ordinal. The target paragraph’s own references stay out of its text label. Prefix and suffix are literal and include any desired spaces. Read-report gives the resolved value and its physical destination. Studio can jump to the destination. References print as text.",
        "notes":"Notes use stable IDs and zero-based Unicode scalar offsets in the paragraph. Footnotes use continuous decimal numbering and endnotes use continuous lower-Roman numbering. Use DOCX for editable note interchange. Moving or removing a note is required before deleting its anchor.",
        "index":"Mark explicit terms on stable paragraphs and enable an alphabetical appendix. The index recalculates from laid-out paragraph starts. Identical normalized terms and duplicate printed page labels are grouped in physical page order. Use the searchable report PDF for output. Default DOCX and ODT refuse live indexes or saved marks. Explicit import-index-docx and export-index-docx support flat XE and a final titled INDEX field.",
        "contents":"A generated table of contents uses built-in heading styles up to the chosen level. Place it at the start or before a stable paragraph ID. It recomputes after every edit. Preview and PDF use final page labels, and PDF entries link to their headings. Use the print PDF to preserve the live table.",
        "sources":"Save named sources with author, title, year, optional short title and HTTPS URL. Citations append to a stable paragraph in citation-ID order. An optional live bibliography lists only cited sources, sorted by case-insensitive author, year, title and source ID. It can go after a paragraph or at the end. PDF and SVG support bibliography links. DOCX and ODT refuse a saved registry.",
        "source_edits":{
            "set-source":{"action":"set-source","id":"guide","source":{"author":"Watershed Lab","title":"Survey Field Guide","year":2026,"short_title":"Guide","url":"https://example.org/guide"}},
            "set-citation":{"action":"set-citation","id":"survey-note","citation":{"paragraph":"survey","source":"guide","locator":"p. 12"}},
            "set-bibliography":{"action":"set-bibliography","bibliography":{"title":"Sources","after":"survey"}},
            "remove-source":{"action":"remove-source","id":"guide"},
            "remove-citation":{"action":"remove-citation","id":"survey-note"},
            "remove-bibliography":{"action":"remove-bibliography"}
        },
        "watermark":"One document-wide text watermark centered behind each page. Edit text, RGB color, opacity, and horizontal or diagonal orientation. Native SVG and PDF use bundled sans outlines. Editable DOCX retains the supported default-header text shape. ODT export refuses marked reports.",
        "scope":"Preview and PDF share one paginator. The report uses left-to-right flow with the bundled fonts. Pagination reports unsupported glyphs. Use docs inspect to read saved settings independently of pagination. The PDF has vector typography and a selectable text layer. Review overlays remain in the native project.",
        "limits":{"pages":256,"styles_sections_tables_references_each":128,"table_cells":8192,"table_utf8_bytes":524288,"table_columns":16,"paper_points":[144,2000]},
        "batch_example":[{"op":"edit_report","edit":{"kind":"set-paper","paper":{"width":360,"height":300,"margin":30}}},{"op":"edit_report","edit":{"kind":"set-section","id":"main","section":{"header":"Winter field notes","footer":"Page {page}"}}}]
    })
}

pub(super) fn describe(verb: &str) -> Option<Value> {
    if verb == "read-aloud-script" {
        return Some(json!({
            "verb":verb,
            "syntax":"PROJECT --if-revision N [--from ID] [--through ID] [--rate RATE] [--include-citations]",
            "arguments":[argument("project","project-file",true)],
            "options":[option("if-revision","nonnegative-integer",true),option("from","paragraph-id",false),
                option("through","paragraph-id",false),option("rate","0.5..=3",false),
                option("include-citations","flag",false)],
            "requires_revision":true,
            "examples":["liris docs read-aloud-script notes.json --if-revision 4 --from introduction --through findings --rate 1.25"],
            "scope":"Read saved body paragraphs as ordered, addressable text, without audio, editing or network access. Generated citations and bibliography are opt-in. Tables, footnotes, generated page features and review drafts stay outside the reading script.",
            "limits":{"characters_per_segment":240,"text_bytes":262144,"segments":2048}
        }));
    }
    if matches!(verb, "import-index-docx" | "export-index-docx") {
        let exporting = verb == "export-index-docx";
        return Some(json!({
            "verb":verb,
            "syntax":if exporting {"PROJECT OUTPUT.docx|- --if-revision N"} else {"NEW_PROJECT SOURCE.docx|-"},
            "arguments":if exporting {
                vec![argument("project","project-file",true),argument("output","new-docx-file-or-stdout",true)]
            } else {
                vec![argument("project","new-project-file",true),argument("source","docx-file-or-stdin",true)]
            },
            "options":if exporting {vec![option("if-revision","nonnegative-integer",true)]} else {vec![]},
            "requires_revision":exporting,
            "examples":[if exporting {"liris docs export-index-docx report.json marked.docx --if-revision 7"}
                else {"liris docs import-index-docx reopened.json marked.docx"}],
            "scope":"Explicit editable DOCX exchange for flat XE index terms on body paragraphs and a final titled INDEX field. Source paragraph positions and index entries reopen as native report data with regenerated IDs. Cached page labels are regenerated after import. Other readers can paginate differently.",
            "limits":"Up to 256 marks. Terms with colon, backslash or double quote are refused. Subentries, switches on XE, page ranges, inline formatting on the index title and nested or nonfinal INDEX fields are unsupported. Keep the native report or PDF for layout fidelity."
        }));
    }
    let file = argument("file", "project-file", true);
    let id = || argument("id", "stable-id", true);
    let out = || argument("output", "new-output-file-or-stdout", true);
    let opts = |list: &[(&str, &str, bool)]| {
        list.iter()
            .map(|&(key, representation, required)| option(key, representation, required))
            .collect::<Vec<_>>()
    };
    let page = ("page", "one-based-physical-page", false);
    let (arguments, mut options, syntax, example) = match verb {
        "start-report" => (
            vec![file],
            opts(&[
                ("width", "points", false),
                ("height", "points", false),
                ("margin", "points", false),
            ]),
            "FILE [--width PT] [--height PT] [--margin PT]",
            "field.json --width 360 --height 300 --margin 30",
        ),
        "preview-report-sources" | "edit-report-sources" => (
            vec![file],
            opts(&[("edits", "json-source-edit-array", true)]),
            "FILE --edits JSON",
            r#"field.json --edits '[{"action":"set-source","id":"guide","source":{"author":"Watershed Lab","title":"Survey Field Guide","year":2026}}]' --if-revision 2"#,
        ),
        "read-report" => (
            vec![file],
            opts(&[page]),
            "FILE [--page N]",
            "field.json --page 2",
        ),
        "render-report-page" => (
            vec![file, out()],
            opts(&[("page", page.1, true)]),
            "FILE OUTPUT.svg|- --page N",
            "field.json proof.svg --page 2",
        ),
        "export-report" => (
            vec![file, out()],
            vec![],
            "FILE OUTPUT.pdf|-",
            "field.json field-report.pdf",
        ),
        "set-report-style" => (
            vec![file, id()],
            opts(&[
                ("name", "text", true),
                ("font", "sans|serif", false),
                ("size", "points", false),
                ("leading", "points", false),
                ("after", "points", false),
                ("color", "#RRGGBB", false),
                ("align", "left|center|right", false),
            ]),
            "FILE ID --name TEXT [--font FONT] [--size PT] [--leading PT] [--after PT] [--color HEX] [--align ALIGN]",
            "field.json field-lead --name 'Field Lead' --font serif --size 24 --leading 29",
        ),
        "apply-report-style" => (
            vec![file, argument("paragraph", "stable-paragraph-id", true)],
            opts(&[("style", "stable-style-id", false)]),
            "FILE PARAGRAPH [--style ID]",
            "field.json opening --style field-lead",
        ),
        "remove-report-style" => (vec![file, id()], vec![], "FILE ID", "field.json field-lead"),
        "set-report-section" => (
            vec![file, id()],
            opts(&[
                ("start", "stable-paragraph-id", false),
                ("header", "text", false),
                ("footer", "text", false),
                ("numbering", NUMBERING, false),
                ("start-number", "positive-integer", false),
                ("hide-automatic-page-number", "true|false", false),
            ]),
            "FILE ID [--start PARAGRAPH] [--header TEXT] [--footer TEXT] [--numbering FORMAT] [--start-number N] [--hide-automatic-page-number BOOL]",
            "field.json appendix --start method --header 'Methods' --footer 'Appendix {page}' --start-number 7",
        ),
        "remove-report-section" => (vec![file, id()], vec![], "FILE ID", "field.json appendix"),
        "set-report-table" => (
            vec![file, id()],
            opts(&[
                ("after", "stable-paragraph-id", true),
                ("rows", "json-array-of-text-arrays", true),
                ("caption", "text", false),
                ("header", "true|false", false),
                ("row-height", "points", false),
            ]),
            "FILE ID --after PARAGRAPH --rows JSON [--caption TEXT] [--header BOOL] [--row-height PT]",
            "field.json samples --after opening --rows '[[\"Site\",\"Depth\"],[\"Moraine\",\"80 cm\"]]' --header true",
        ),
        "remove-report-table" => (vec![file, id()], vec![], "FILE ID", "field.json samples"),
        "set-report-reference" => (
            vec![file, id()],
            opts(&[
                ("paragraph", "stable-paragraph-id", true),
                ("target", "stable-paragraph-or-table-id", true),
                ("table", "true|false", false),
                ("format", "text|page|number", true),
                ("prefix", "text", false),
                ("suffix", "text", false),
            ]),
            "FILE ID --paragraph ID --target ID --format FORMAT [--table BOOL] [--prefix TEXT] [--suffix TEXT]",
            "field.json method-page --paragraph opening --target method --format page --prefix ' See page ' --suffix '.'",
        ),
        "remove-report-reference" => (
            vec![file, id()],
            vec![],
            "FILE ID",
            "field.json method-page",
        ),
        "set-report-note" => (
            vec![file, id()],
            opts(&[
                ("kind", "footnote|endnote", true),
                ("paragraph", "stable-paragraph-id", true),
                ("offset", "zero-based-unicode-scalar-offset", true),
                ("text", "plain-text", true),
            ]),
            "FILE ID --kind KIND --paragraph ID --offset N --text TEXT",
            "field.json method-note --kind footnote --paragraph method --offset 12 --text 'Measured in April.'",
        ),
        "remove-report-note" => (
            vec![file, id()],
            vec![],
            "FILE ID",
            "field.json method-note",
        ),
        "read-report-index" => (vec![file], vec![], "FILE", "field.json"),
        "preview-report-index" => (
            vec![file],
            vec![option("edit", "one-index-edit-json", true)],
            "FILE --edit JSON",
            r#"field.json --edit '{"kind":"set-index-mark","id":"harbor","mark":{"paragraph":"overview","term":"Harbor"}}' --if-revision 2"#,
        ),
        "set-report-index" => (
            vec![file],
            vec![option("title", "single-line-text", false)],
            "FILE [--title TITLE]",
            "field.json --title 'Field index' --if-revision 1",
        ),
        "remove-report-index" => (vec![file], vec![], "FILE", "field.json --if-revision 4"),
        "set-report-index-mark" => (
            vec![file, argument("id", "stable-index-mark-id", true)],
            vec![
                option("paragraph", "stable-paragraph-id", true),
                option("term", "visible-index-term", true),
            ],
            "FILE ID --paragraph PARAGRAPH --term TERM",
            "field.json harbor --paragraph overview --term Harbor --if-revision 2",
        ),
        "remove-report-index-mark" => (
            vec![file, argument("id", "stable-index-mark-id", true)],
            vec![],
            "FILE ID",
            "field.json harbor --if-revision 3",
        ),
        "set-report-contents" => (
            vec![file],
            opts(&[
                ("before", "stable-paragraph-id", false),
                ("title", "text", false),
                ("levels", "integer-1-to-3", false),
                ("page-numbers", "true|false", false),
                ("leader", "dot|hyphen|underscore|none", false),
            ]),
            "FILE [--before PARAGRAPH] [--title TEXT] [--levels N] [--page-numbers BOOL] [--leader LEADER]",
            "field.json --title 'Field contents' --levels 2",
        ),
        "remove-report-contents" => (vec![file], vec![], "FILE", "field.json"),
        "set-report-watermark" => (
            vec![file],
            opts(&[
                ("text", "single-line-text", false),
                ("color", "#RRGGBB", false),
                ("opacity", "number-0-to-1", false),
                ("diagonal", "true|false", false),
                ("width", "points", false),
                ("height", "points", false),
            ]),
            "FILE [--text TEXT] [--color HEX] [--opacity N] [--diagonal BOOL] [--width PT --height PT]",
            "field.json --text 'FIELD COPY' --color '#B2B7C1' --opacity 0.5 --diagonal true",
        ),
        "remove-report-watermark" => (vec![file], vec![], "FILE", "field.json"),
        _ => return None,
    };
    let revision_required = matches!(
        verb,
        "preview-report-sources" | "edit-report-sources" | "preview-report-index"
    ) || INDEX_MUTATIONS.contains(&verb);
    options.push(option(
        "if-revision",
        "nonnegative-integer",
        revision_required,
    ));
    let revision_syntax = if revision_required {
        "--if-revision N"
    } else {
        "[--if-revision N]"
    };
    Some(json!({
        "verb":verb, "syntax":format!("liris docs {verb} {syntax} {revision_syntax}"),
        "requires_revision":revision_required,
        "arguments":arguments, "options":options, "examples":[format!("liris docs {verb} {example}")],
        "report":help()
    }))
}

type Flags<'a> = BTreeMap<&'a str, &'a str>;

pub(super) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    if verb == "read-aloud-script" {
        return reading_script(args).map(Some);
    }
    if verb == "import-index-docx" {
        let [file, source] = args else {
            return Err("Expected docs import-index-docx NEW_PROJECT SOURCE.docx|-".into());
        };
        let bytes = crate::read_source(source, liris::DOCX_IMPORT_MAX_BYTES, "index DOCX")?;
        let doc = liris::Document::from_indexed_docx(&bytes)?;
        let saved = ProjectFile::new(file)
            .create(doc)
            .map_err(|error| error.to_string())?;
        return Ok(Some(
            json!({"revision":saved.revision,"format":"index-docx","project":file}),
        ));
    }
    if verb == "export-index-docx" {
        let [file, output, flag, revision] = args else {
            return Err(
                "Expected docs export-index-docx PROJECT OUTPUT.docx|- --if-revision N".into(),
            );
        };
        if flag != "--if-revision" {
            return Err("Index DOCX export requires --if-revision".into());
        }
        let revision = revision.parse::<u64>().map_err(|_| "Invalid revision")?;
        let snapshot = ProjectFile::new(file)
            .read()
            .map_err(|error| error.to_string())?;
        if revision != snapshot.revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        if output == "-" {
            return write_binary_stdout(&snapshot.document.export_indexed_docx()?);
        }
        let output = Path::new(output);
        if !output
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("docx"))
        {
            return Err("Index DOCX output requires a new .docx file or stdout".into());
        }
        let count = snapshot
            .write_indexed_docx(output)
            .map_err(|error| error.to_string())?;
        return Ok(Some(
            json!({"revision":revision,"format":"index-docx","output":output,"bytes":count}),
        ));
    }

    let positional = if matches!(
        verb,
        "start-report"
            | "read-report"
            | "preview-report-sources"
            | "edit-report-sources"
            | "read-report-index"
            | "preview-report-index"
            | "set-report-index"
            | "remove-report-index"
            | "set-report-contents"
            | "remove-report-contents"
            | "set-report-watermark"
            | "remove-report-watermark"
    ) {
        1
    } else {
        2
    };
    if args.len() < positional || !(args.len() - positional).is_multiple_of(2) {
        return Err(format!(
            "Incomplete report command. Run liris docs describe {verb}"
        ));
    }
    let mut flags = Flags::new();
    for pair in args[positional..].chunks_exact(2) {
        if flags.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("Repeated report option {}", pair[0]));
        }
    }
    let expected = parse::<u64>(&mut flags, "--if-revision")?;
    if expected.is_none() && (verb == "preview-report-index" || INDEX_MUTATIONS.contains(&verb)) {
        return Err("--if-revision is required for report index review and edits".into());
    }
    if matches!(verb, "preview-report-sources" | "edit-report-sources") && expected.is_none() {
        return Err("--if-revision is required for report source edits".into());
    }
    let project = ProjectFile::new(&args[0]);
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if expected.is_some_and(|revision| revision != snapshot.revision) {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    match verb {
        "preview-report-sources" | "edit-report-sources" => {
            let edits = flags.remove("--edits").ok_or("--edits is required")?;
            check(&flags)?;
            if edits.len() > 128 * 1024 {
                return Err("report source edits must fit in 128 KiB".into());
            }
            let edits = serde_json::from_str::<Value>(edits)
                .map_err(|error| format!("Invalid report source edits: {error}"))?;
            let change = json!({"op":"edit_report","edit":{"kind":"edit-sources","edits":edits}});
            if verb == "preview-report-sources" {
                let mut value = snapshot.document.preview_edit(change)?;
                value["revision"] = json!(snapshot.revision);
                return Ok(Some(value));
            }
            let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
            let saved = project
                .update(Some(snapshot.revision), ProjectEdit::Batch(batch))
                .map_err(|error| error.to_string())?;
            Ok(Some(json!({"action":verb,"revision":saved.revision})))
        }
        "read-report-index" => {
            check(&flags)?;
            let report = snapshot.document.read_report(None)?;
            Ok(Some(
                json!({"revision":snapshot.revision,"index":report.index,
                "settings":report.report.index,"marks":report.report.index_marks}),
            ))
        }
        "preview-report-index" => {
            let text = required(&mut flags, "--edit")?;
            check(&flags)?;
            if text.len() > 4096 {
                return Err("report index preview requires one edit up to 4096 bytes".into());
            }
            let edit: Value = serde_json::from_str(text)
                .map_err(|error| format!("Invalid report index edit: {error}"))?;
            if !matches!(
                edit["kind"].as_str(),
                Some("set-index" | "remove-index" | "set-index-mark" | "remove-index-mark")
            ) {
                return Err("review requires one supported report index edit".into());
            }
            let mut preview = snapshot
                .document
                .preview_edit(json!({"op":"edit_report","edit":edit}))?;
            preview["revision"] = json!(snapshot.revision);
            Ok(Some(preview))
        }
        "read-report" => {
            let page = parse(&mut flags, "--page")?;
            check(&flags)?;
            let mut value = serde_json::to_value(snapshot.document.read_report(page)?)
                .map_err(|error| error.to_string())?;
            value["revision"] = json!(snapshot.revision);
            Ok(Some(value))
        }
        "render-report-page" | "export-report" => {
            let svg = verb == "render-report-page";
            let page = if svg {
                Some(parse(&mut flags, "--page")?.ok_or("--page is required")?)
            } else {
                None
            };
            check(&flags)?;
            let path = &args[1];
            if path == "-" {
                return match page {
                    Some(page) => {
                        write_binary_stdout(snapshot.document.render_report_page(page)?.as_bytes())
                    }
                    None => write_binary_stdout(&snapshot.document.export_report_pdf()?),
                };
            }
            let extension = if svg { "svg" } else { "pdf" };
            let target = Path::new(path);
            if !target
                .extension()
                .is_some_and(|value| value.eq_ignore_ascii_case(extension))
            {
                return Err(format!("report output requires .{extension} or -"));
            }
            let count = match page {
                Some(page) => snapshot.write_report_page(target, page),
                None => snapshot.write_report_pdf(target),
            }
            .map_err(|error| error.to_string())?;
            Ok(Some(
                json!({"revision":snapshot.revision,"format":extension,"output":path,"bytes":count}),
            ))
        }
        _ => {
            let edit = if verb == "set-report-watermark" {
                edit_watermark(snapshot.document.report_watermark(), &mut flags)?
            } else {
                edit(verb, args.get(1).map_or("", String::as_str), &mut flags)?
            };
            check(&flags)?;
            let batch = EditBatch::try_from(vec![json!({"op":"edit_report","edit":edit})])
                .map_err(|error| error.to_string())?;
            let saved = project
                .update(Some(snapshot.revision), ProjectEdit::Batch(batch))
                .map_err(|error| error.to_string())?;
            Ok(Some(json!({"action":verb,"revision":saved.revision})))
        }
    }
}

fn edit_watermark(saved: Option<&ReportWatermark>, flags: &mut Flags<'_>) -> Result<Value> {
    let mut watermark = saved.cloned().unwrap_or_else(|| ReportWatermark {
        text: String::new(),
        color: "#B2B7C1".into(),
        opacity: 0.5,
        diagonal: true,
        typeface: WatermarkTypeface::Sans,
        box_points: None,
    });
    if let Some(text) = flags.remove("--text") {
        watermark.text = text.into();
    } else if saved.is_none() {
        return Err("--text is required for a new report watermark".into());
    }
    if let Some(color) = flags.remove("--color") {
        watermark.color = color.into();
    }
    if let Some(opacity) = parse(flags, "--opacity")? {
        watermark.opacity = opacity;
    }
    if let Some(diagonal) = parse(flags, "--diagonal")?
        && watermark.diagonal != diagonal
    {
        watermark.diagonal = diagonal;
        watermark.box_points = None;
    }
    match (parse(flags, "--width")?, parse(flags, "--height")?) {
        (Some(width), Some(height)) => watermark.box_points = Some([width, height]),
        (None, None) => (),
        _ => return Err("watermark width and height must be supplied together".into()),
    }
    Ok(json!({"kind":"set-watermark","watermark":watermark}))
}

fn edit(verb: &str, id: &str, flags: &mut Flags<'_>) -> Result<Value> {
    let value = match verb {
        "start-report" => {
            let mut paper = liris::ReportPaper::default();
            paper.width = parse(flags, "--width")?.unwrap_or(paper.width);
            paper.height = parse(flags, "--height")?.unwrap_or(paper.height);
            paper.margin = parse(flags, "--margin")?.unwrap_or(paper.margin);
            json!({"kind":"set-paper","paper":paper})
        }
        "set-report-style" => {
            let size = parse::<f32>(flags, "--size")?.unwrap_or(11.0);
            let leading = parse::<f32>(flags, "--leading")?.unwrap_or((size * 1.35).max(15.0));
            json!({"kind":"set-style","id":id,"style":{
                "name":required(flags,"--name")?, "size":size, "leading":leading,
                "after":parse::<f32>(flags,"--after")?.unwrap_or(7.0),
                "font":flags.remove("--font").unwrap_or("sans"),"color":flags.remove("--color").unwrap_or("#20262c"),
                "align":flags.remove("--align").unwrap_or("left")
            }})
        }
        "apply-report-style" => {
            json!({"kind":"apply-style","paragraph":id,"style":flags.remove("--style")})
        }
        "remove-report-style" => json!({"kind":"remove-style","id":id}),
        "set-report-section" => json!({"kind":"set-section","id":id,"section":{
            "start":flags.remove("--start"),"header":flags.remove("--header").unwrap_or(""),"footer":flags.remove("--footer").unwrap_or(""),
            "numbering":flags.remove("--numbering").unwrap_or("decimal"),"start_number":parse::<usize>(flags,"--start-number")?,
            "hide_automatic_page_number":parse::<bool>(flags,"--hide-automatic-page-number")?.unwrap_or(false)
        }}),
        "remove-report-section" => json!({"kind":"remove-section","id":id}),
        "set-report-table" => {
            let rows = required(flags, "--rows")?;
            if rows.len() > 2 * 1024 * 1024 {
                return Err("--rows exceeds the table input size limit".into());
            }
            let rows = serde_json::from_str::<Vec<Vec<String>>>(rows)
                .map_err(|error| format!("Invalid --rows: {error}"))?;
            json!({"kind":"set-table","id":id,"table":{
                "after":required(flags,"--after")?,"rows":rows,"caption":flags.remove("--caption").unwrap_or(""),
                "header":parse::<bool>(flags,"--header")?.unwrap_or(false),"row_height":parse::<f32>(flags,"--row-height")?.unwrap_or(22.0)
            }})
        }
        "remove-report-table" => json!({"kind":"remove-table","id":id}),
        "set-report-reference" => json!({"kind":"set-reference","id":id,"reference":{
            "paragraph":required(flags,"--paragraph")?,"target":required(flags,"--target")?,
            "table":parse::<bool>(flags,"--table")?.unwrap_or(false),"format":required(flags,"--format")?,
            "prefix":flags.remove("--prefix").unwrap_or(""),"suffix":flags.remove("--suffix").unwrap_or("")
        }}),
        "remove-report-reference" => json!({"kind":"remove-reference","id":id}),
        "set-report-note" => json!({"kind":"set-note","id":id,"note":{
            "kind":required(flags,"--kind")?,"paragraph":required(flags,"--paragraph")?,
            "offset":required(flags,"--offset")?.parse::<usize>().map_err(|_| "Invalid --offset")?,
            "text":required(flags,"--text")?
        }}),
        "remove-report-note" => json!({"kind":"remove-note","id":id}),
        "set-report-index" => {
            json!({"kind":"set-index","index":{"title":flags.remove("--title").unwrap_or("Index")}})
        }
        "remove-report-index" => json!({"kind":"remove-index"}),
        "set-report-index-mark" => json!({"kind":"set-index-mark","id":id,"mark":{
            "paragraph":required(flags,"--paragraph")?,"term":required(flags,"--term")?
        }}),
        "remove-report-index-mark" => json!({"kind":"remove-index-mark","id":id}),
        "set-report-contents" => json!({"kind":"set-contents","contents":{
            "before":flags.remove("--before"),"title":flags.remove("--title").unwrap_or("Contents"),
            "levels":parse::<u8>(flags,"--levels")?.unwrap_or(3),
            "page_numbers":parse::<bool>(flags,"--page-numbers")?.unwrap_or(true),
            "leader":flags.remove("--leader").unwrap_or("dot")
        }}),
        "remove-report-contents" => json!({"kind":"remove-contents"}),
        "remove-report-watermark" => json!({"kind":"remove-watermark"}),
        _ => return Err(format!("Unknown report verb {verb}")),
    };
    Ok(value)
}

fn required<'a>(flags: &mut Flags<'a>, flag: &str) -> Result<&'a str> {
    flags
        .remove(flag)
        .ok_or_else(|| format!("{flag} is required"))
}

fn parse<T: std::str::FromStr>(flags: &mut Flags<'_>, flag: &str) -> Result<Option<T>> {
    flags
        .remove(flag)
        .map(str::parse)
        .transpose()
        .map_err(|_| format!("Invalid {flag}"))
}

fn check(flags: &Flags<'_>) -> Result<()> {
    match flags.keys().next() {
        Some(flag) => Err(format!("Unknown report option {flag}")),
        None => Ok(()),
    }
}

fn reading_script(args: &[String]) -> Result<Value> {
    let Some((path, rest)) = args.split_first() else {
        return Err("Reading script requires a project and --if-revision".into());
    };
    let mut options = BTreeMap::new();
    let mut include = false;
    let mut iter = rest.iter();
    while let Some(name) = iter.next() {
        match name.as_str() {
            "--include-citations" if !include => include = true,
            "--if-revision" | "--from" | "--through" | "--rate"
                if !options.contains_key(name.as_str()) =>
            {
                let value = iter
                    .next()
                    .filter(|input| !input.starts_with("--"))
                    .ok_or_else(|| format!("Missing value for {name}"))?;
                options.insert(name.as_str(), value.as_str());
            }
            _ => return Err("Unexpected or repeated reading script option".into()),
        }
    }
    let revision: u64 = options
        .remove("--if-revision")
        .ok_or("Reading script requires --if-revision")?
        .parse()
        .map_err(|_| "Invalid revision")?;
    let rate = options
        .remove("--rate")
        .unwrap_or("1")
        .parse()
        .map_err(|_| "Invalid reading speed")?;
    let snapshot = ProjectFile::new(path)
        .read()
        .map_err(|error| error.to_string())?;
    if revision != snapshot.revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let script = snapshot.document.reading_script(
        options.remove("--from"),
        options.remove("--through"),
        rate,
        include,
    )?;
    Ok(json!({"revision":revision,"script":script}))
}
