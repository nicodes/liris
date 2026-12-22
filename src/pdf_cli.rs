mod bates;

use std::{
    collections::BTreeMap,
    io::{self, ErrorKind, IsTerminal, Read},
    path::Path,
};

use liris::{
    Document, EditBatch, PDF_IMPORT_MAX_BYTES, PDF_INSERT_MAX_POINTS, PDF_INSERT_MIN_POINTS,
    PDF_MAX_ANNOTATIONS, PDF_MAX_BOOKMARK_TITLE_BYTES, PDF_MAX_BOOKMARKS, PDF_MAX_LOCATIONS,
    PDF_MAX_PAGES, PDF_MAX_QUERY_BYTES, PDF_MAX_REDACTIONS, PDF_OCR_DEFAULT_DPI,
    PDF_REDACTION_DEFAULT_DPI, PdfInput, ProjectEdit, ProjectError, ProjectFile, Snapshot,
    pdf_ocr_status,
};
use serde_json::{Value, json};

use crate::{Result, argument, finite_number, option, read_source, write_binary_stdout};

pub(super) const VERBS: &[&str] = &[
    "import-pdf",
    bates::PREVIEW,
    bates::EXPORT,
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
];

const BOOKMARK_EDITS: &[&str] = &[
    "add-pdf-bookmark",
    "rename-pdf-bookmark",
    "retarget-pdf-bookmark",
    "move-pdf-bookmark",
    "remove-pdf-bookmark",
];

fn requires_revision(verb: &str) -> bool {
    BOOKMARK_EDITS.contains(&verb)
        || matches!(
            verb,
            "insert-pdf-blank-page"
                | "preview-pdf-field"
                | "add-pdf-field"
                | "duplicate-pdf-page"
                | "set-pdf-page-crop"
                | "reset-pdf-page-crop"
                | "set-pdf-page-text"
                | "remove-pdf-page-text"
        )
}

pub(super) fn help() -> Value {
    json!({
        "import":"Static PDF 1.0–1.7 with a classic cross-reference table, generation-zero objects, and a valid page tree. Imports from a PDF file or stdin. Existing native projects require explicit replacement of their PDF.",
        "edit":"Stable source page IDs survive moves and quarter-turn rotations. Page positions and search hit numbers start at 1. Removing a page also removes its annotations, saved locations and page bookmarks from the active document. Undo restores them.",
        "page_insertion":{"positions":"Use a one-based destination slot from 1 through page count plus one.",
            "blank":"Insert explicit point dimensions between 1 and 2000 pt independently.",
            "duplicate":"Copy source artwork, current rotation and crop to an independent page. Pages with annotations, placed text, OCR, interactive widgets or pending redactions are refused. Shared artwork cannot be marked for redaction while other copies remain.",
            "batch":{"op":"edit_pdf","edit":{"kind":"insert_blank_page","at":2,"width":115,"height":95}}},
        "page_crop":{"coordinates":"Absolute unrotated PDF points [left,bottom,right,top] inside the MediaBox. The y axis points up.",
            "reset":"Restore the original source crop. Changes are revision-guarded and undoable.",
            "scope":"The crop hides content in previews and local search. Ordinary PDF export retains source artwork and searchable content outside the crop. Changes that clip annotations, placed text, saved search locations or form widgets are refused. Pages with saved recognition or pending redactions cannot change crop.",
            "batch_example":{"op":"edit_pdf","edit":{"kind":"set_page_crop","page":"page-5","bounds":[15,35,190,135]}}},
        "bookmarks":"Read and edit an ordered flat outline of local page destinations. New or retargeted bookmarks fit the whole page. Existing checked /Fit and /XYZ destinations persist through edited PDF export. Unsupported outlines block editable export. Image-only redaction export contains no outline titles or destinations.",
        "form_authoring":"Add editable text and checkbox fields in displayed top-left points. Review geometry at a saved revision before creating the field. Flat unique names and visible non-overlapping widgets are required. The form stores the normal PDF value and static appearances for external readers.",
        "search":"Case-insensitive, whitespace-normalized matches from supported simple font text. Reports missing or simplified content per page. Search locations save a result's source coordinates and stable page ID.",
        "signatures":"Sign a saved PDF copy with a local PKCS#12 identity. Supply its passphrase on standard input. Inspect signature integrity and byte coverage on a local PDF without assessing certificate trust.",
        "security":"Discover local qpdf, open supported encrypted PDFs with a known password supplied on standard input, and export a new password-required AES-256 copy. Native projects contain the authorized editable source.",
        "ocr":"Discover a trusted local Tesseract engine and installed language models. Recognize one scanned page, inspect confidence and word geometry, and correct or remove entries. Edits are undoable. Editable PDF export includes the searchable text layer.",
        "forms":"Edit values of static AcroForm text fields and checkboxes. Text values use WinAnsi characters, respect field length and multiline settings, and share their value across widgets. Export writes standard editable form fields and explicit appearances. Read-only fields remain read-only.",
        "positions":"Rectangles are X0,Y0,X1,Y1 in points from the unrotated crop's top-left, increasing right and down. Reads report both source bounds and quarter-turned display bounds.",
        "preview":"preview-pdf-page shows the rotated source artwork in SVG. It can expose original text. Annotations, form controls and pending redactions are separate overlays. Use export-redacted-pdf to remove content. Local SVG preview supports simple vector paint, common uncompressed or Flate image streams, JPEG images, and simple-font text. Complex graphics, unsupported encodings, and scanned pages have limited or unavailable preview/search.",
        "bates":"Preview and export an ordered set of pinned saved PDF projects. One ZIP retains separate numbered PDFs with searchable stamps and an allocation manifest.",
        "redaction":"Saved rectangles are pending regions. A separate flattened copy replaces their pixels, discards all searchable text on every page, and includes fresh image data only. Review checks complete rendering, rotation, limits and unsupported source content before export.",
        "export":"Use export-redacted-pdf when you have marked regions. export-pdf --allow-unredacted true deliberately retains original content under every pending region. Writes a standalone PDF. Preserves retained page content and resource streams byte-for-byte. Emits editable Text notes and Highlight annotations. Verified imported authors, highlight quads and same-page Text replies are retained.",
        "placed_text":"Set or remove visible regular Courier text by stable ID. The baseline is measured from the top-left of the unrotated crop (x right, y down). Use one printable WinAnsi line of at most 160 characters and 4 to 96 points. New labels are editable in the project and ordinary PDF export writes selectable text.",
        "annotations":"read-pdf exposes imported author, quad_points, display_quads and reply_to when present. For preserved annotations, retain kind, page and bounds when using set-pdf-annotation to revise text. Remove replies before removing their parent.",
        "extraction":"Extracts a nonempty ordered selection of stable page IDs. Preserves supported page streams, editable annotations, OCR and local bookmarks for selected pages. Pending redactions, forms and unsupported resource graphs block extraction. The saved project is read-only.",
        "unsupported":["encryption","active actions","external streams","XFA, scripts, nested fields and unsupported field types","incremental and hybrid xrefs","object streams","PDF 2.0"],
        "limits":{"input_bytes":PDF_IMPORT_MAX_BYTES,"pages":PDF_MAX_PAGES,"annotations":PDF_MAX_ANNOTATIONS,
            "bookmarks":PDF_MAX_BOOKMARKS,"bookmark_title_bytes":PDF_MAX_BOOKMARK_TITLE_BYTES,"locations":PDF_MAX_LOCATIONS,"query_bytes":PDF_MAX_QUERY_BYTES,"redaction_regions":PDF_MAX_REDACTIONS},
        "batch_example":[{"op":"edit_pdf","edit":{"kind":"rotate_page","page":"page-5","degrees":90}}]
    })
}

pub(super) fn describe(verb: &str) -> Option<Value> {
    if matches!(verb, bates::PREVIEW | bates::EXPORT) {
        return bates::describe(verb);
    }
    if verb == "verify-pdf-signatures" {
        return Some(
            json!({"verb":verb,"syntax":"liris docs verify-pdf-signatures SOURCE.pdf|-",
            "arguments":[argument("source","local-pdf-or-stdin",true)],"options":[],
            "examples":["liris docs verify-pdf-signatures signed.pdf"],"pdf":help()}),
        );
    }
    if verb == "pdf-security-status" {
        return Some(
            json!({"verb":verb,"syntax":"liris docs pdf-security-status",
            "arguments":[],"options":[],"examples":["liris docs pdf-security-status"],"pdf":help()}),
        );
    }
    if verb == "pdf-ocr-status" {
        return Some(json!({"verb":verb,"syntax":"liris docs pdf-ocr-status",
            "arguments":[],"options":[],"examples":["liris docs pdf-ocr-status"],"pdf":help()}));
    }
    let file = argument("file", "project-file", true);
    let page = || argument("page", "stable-pdf-page-id", true);
    let id = || argument("id", "pdf-item-id", true);
    let page_option = || option("page", "stable-pdf-page-id", false);
    let (arguments, mut options, syntax, example) = match verb {
        "sign-pdf" => (
            vec![file, argument("output", "new-pdf-file-or-stdout", true)],
            vec![option("identity", "local-pkcs12-file", true)],
            "FILE OUTPUT.pdf|- --identity IDENTITY.p12",
            "field.json signed.pdf --identity editor.p12",
        ),
        "import-protected-pdf" => (
            vec![file, argument("source", "local-encrypted-pdf", true)],
            vec![option("replace", "true|false", false)],
            "FILE SOURCE.pdf [--replace BOOL]",
            "field.json encrypted.pdf",
        ),
        "export-protected-pdf" => (
            vec![
                file,
                argument("output", "new-encrypted-pdf-file-or-stdout", true),
            ],
            vec![],
            "FILE OUTPUT.pdf|-",
            "field.json protected.pdf",
        ),
        "import-pdf" => (
            vec![file, argument("source", "pdf-file-or-stdin", true)],
            vec![option("replace", "true|false", false)],
            "FILE SOURCE.pdf|- [--replace BOOL]",
            "field.json notes.pdf",
        ),
        "recognize-pdf" => (
            vec![file, page()],
            vec![
                option("language", "installed-language-code", true),
                option("dpi", "integer-72-through-240", false),
            ],
            "FILE PAGE --language CODE [--dpi N]",
            "field.json page-5 --language eng --dpi 144",
        ),
        "read-pdf-ocr" => (vec![file, page()], vec![], "FILE PAGE", "field.json page-5"),
        "correct-pdf-ocr" => (
            vec![file, page()],
            vec![
                option("word", "stable-one-based-word-id", true),
                option("text", "plain-text-or-empty-to-remove", true),
            ],
            "FILE PAGE --word N --text TEXT",
            "field.json page-5 --word 3 --text 'verified'",
        ),
        "read-pdf" => (
            vec![file],
            vec![page_option()],
            "FILE [--page ID]",
            "field.json --page page-5",
        ),
        "read-pdf-bookmarks" => (vec![file], vec![], "FILE", "field.json"),
        "add-pdf-bookmark" => (
            vec![file, id()],
            vec![
                option("title", "plain-text", true),
                option("page", "stable-pdf-page-id", true),
            ],
            "FILE ID --title TEXT --page PAGE",
            "field.json field-notes --title 'Field notes' --page page-5 --if-revision 2",
        ),
        "rename-pdf-bookmark" => (
            vec![file, id()],
            vec![option("title", "plain-text", true)],
            "FILE ID --title TEXT",
            "field.json field-notes --title 'Early notes' --if-revision 3",
        ),
        "retarget-pdf-bookmark" => (
            vec![file, id()],
            vec![option("page", "stable-pdf-page-id", true)],
            "FILE ID --page PAGE",
            "field.json field-notes --page page-3 --if-revision 4",
        ),
        "move-pdf-bookmark" => (
            vec![file, id()],
            vec![option("to", "one-based-bookmark-position", true)],
            "FILE ID --to N",
            "field.json field-notes --to 1 --if-revision 5",
        ),
        "remove-pdf-bookmark" => (
            vec![file, id()],
            vec![],
            "FILE ID",
            "field.json field-notes --if-revision 6",
        ),
        "preview-pdf-page" => (
            vec![file, argument("output", "new-svg-file-or-stdout", true)],
            vec![option("page", "stable-pdf-page-id", true)],
            "FILE OUTPUT.svg|- --page ID",
            "field.json source.svg --page page-5",
        ),
        "read-pdf-form" => (
            vec![file],
            vec![page_option()],
            "FILE [--page ID]",
            "form.json --page page-3",
        ),
        "preview-pdf-field" | "add-pdf-field" => (
            vec![file, argument("field", "new-stable-pdf-field-id", true)],
            vec![
                option("page", "stable-pdf-page-id", true),
                option("name", "flat-unique-field-name", true),
                option("type", "text|checkbox", true),
                option("bounds", "four displayed top-left point coordinates", true),
                option("multiline", "true|false", false),
                option("text", "win-ansi-text", false),
                option("checked", "true|false", false),
            ],
            "FILE ID --page PAGE --name NAME --type text|checkbox --bounds X0,Y0,X1,Y1 [--multiline BOOL] [--text TEXT | --checked BOOL]",
            "form.json visitor --page page-3 --name Visitor --type text --bounds 24,60,144,81 --if-revision 2",
        ),
        "set-pdf-field" => (
            vec![file, argument("field", "stable-pdf-field-id", true)],
            vec![
                option("text", "win-ansi-text", false),
                option("checked", "true|false", false),
            ],
            "FILE FIELD (--text TEXT | --checked BOOL)",
            "form.json field-7 --text 'New winter team'",
        ),
        "search-pdf" => (
            vec![file, argument("query", "plain-text", true)],
            vec![page_option()],
            "FILE QUERY [--page ID]",
            "field.json 'Repeat marker'",
        ),
        "insert-pdf-blank-page" => (
            vec![file],
            vec![
                option("at", "one-based-insertion-position", true),
                json!({"name":"--width","type":"number","unit":"pt","required":true,"minimum":PDF_INSERT_MIN_POINTS,"maximum":PDF_INSERT_MAX_POINTS}),
                json!({"name":"--height","type":"number","unit":"pt","required":true,"minimum":PDF_INSERT_MIN_POINTS,"maximum":PDF_INSERT_MAX_POINTS}),
            ],
            "FILE --at N --width POINTS --height POINTS",
            "field.json --at 2 --width 115 --height 95 --if-revision 0",
        ),
        "duplicate-pdf-page" => (
            vec![file, page()],
            vec![option("at", "one-based-insertion-position", true)],
            "FILE PAGE --at N",
            "field.json page-5 --at 4 --if-revision 1",
        ),
        "move-pdf-page" => (
            vec![file, page()],
            vec![option("to", "one-based-page-position", true)],
            "FILE ID --to N",
            "field.json page-9 --to 1",
        ),
        "rotate-pdf-page" => (
            vec![file, page()],
            vec![option("degrees", "signed-multiple-of-90", true)],
            "FILE ID --degrees N",
            "field.json page-5 --degrees 90",
        ),
        "set-pdf-page-crop" => (
            vec![file, page()],
            vec![option(
                "box",
                "left,bottom,right,top-absolute-unrotated-pdf-points",
                true,
            )],
            "FILE PAGE --box LEFT,BOTTOM,RIGHT,TOP",
            "field.json page-5 --box 15,35,190,135 --if-revision 3",
        ),
        "reset-pdf-page-crop" => (
            vec![file, page()],
            vec![],
            "FILE PAGE",
            "field.json page-5 --if-revision 4",
        ),
        "remove-pdf-page" => (vec![file, page()], vec![], "FILE ID", "field.json page-7"),
        "set-pdf-page-text" => (
            vec![file, id()],
            vec![
                option("page", "stable-pdf-page-id", true),
                option("at", "x,y-unrotated-baseline-points", true),
                option("size", "decimal-points-4-through-96", true),
                option("text", "one-printable-WinAnsi-line", true),
            ],
            "FILE ID --page PAGE --at X,Y --size POINTS --text TEXT",
            "field.json title --page page-4 --at 28,92 --size 12 --text 'Survey checked' --if-revision 0",
        ),
        "remove-pdf-page-text" => (
            vec![file, id()],
            vec![],
            "FILE ID",
            "field.json title --if-revision 1",
        ),
        "set-pdf-annotation" => (
            vec![file, id()],
            vec![
                option("page", "stable-pdf-page-id", true),
                option("kind", "note|highlight", true),
                option("bounds", "x0,y0,x1,y1-points", true),
                option("text", "plain-text", false),
            ],
            "FILE ID --page ID --kind note|highlight --bounds X0,Y0,X1,Y1 [--text TEXT]",
            "field.json margin-note --page page-5 --kind note --bounds 54,110,70,126 --text 'Check measurement'",
        ),
        "remove-pdf-annotation" => (
            vec![file, id()],
            vec![],
            "FILE ID",
            "field.json margin-note",
        ),
        "save-pdf-location" => (
            vec![file, id()],
            vec![
                option("query", "plain-text", true),
                option("hit", "one-based-search-hit", true),
                page_option(),
            ],
            "FILE ID --query TEXT --hit N [--page ID]",
            "field.json repeat-note --query 'Repeat marker' --hit 1",
        ),
        "remove-pdf-location" => (
            vec![file, id()],
            vec![],
            "FILE ID",
            "field.json repeat-note",
        ),
        "set-pdf-redaction" => (
            vec![file, id()],
            vec![
                option("page", "stable-pdf-page-id", true),
                option("bounds", "x0,y0,x1,y1-points", true),
            ],
            "FILE ID --page ID --bounds X0,Y0,X1,Y1",
            "field.json sample-region --page page-5 --bounds 50,152,155,180",
        ),
        "remove-pdf-redaction" => (
            vec![file, id()],
            vec![],
            "FILE ID",
            "field.json sample-region",
        ),
        "review-pdf-redaction" => (
            vec![file],
            vec![option("dpi", "integer-72-through-240", false)],
            "FILE [--dpi N]",
            "field.json --dpi 144",
        ),
        "export-redacted-pdf" => (
            vec![file, argument("output", "new-pdf-file-or-stdout", true)],
            vec![option("dpi", "integer-72-through-240", false)],
            "FILE OUTPUT.pdf|- [--dpi N]",
            "field.json flattened-redacted.pdf --dpi 144",
        ),
        "extract-pdf-pages" => (
            vec![file, argument("output", "new-pdf-file-or-stdout", true)],
            vec![option(
                "pages",
                "comma-separated-ordered-pdf-page-ids",
                true,
            )],
            "FILE OUTPUT.pdf|- --pages PAGE-ID[,PAGE-ID...]",
            "field.json selected.pdf --pages page-8,page-4 --if-revision 0",
        ),
        "export-pdf" => (
            vec![file, argument("output", "new-pdf-file-or-stdout", true)],
            vec![option("allow-unredacted", "true|false", false)],
            "FILE OUTPUT.pdf|- [--allow-unredacted BOOL]",
            "field.json reviewed.pdf",
        ),
        _ => return None,
    };
    let required_revision = requires_revision(verb) || verb == "extract-pdf-pages";
    options.push(option(
        "if-revision",
        "nonnegative-integer",
        required_revision,
    ));
    let revision_syntax = if required_revision {
        "--if-revision N"
    } else {
        "[--if-revision N]"
    };
    Some(
        json!({"verb":verb,"syntax":format!("liris docs {verb} {syntax} {revision_syntax}"),
        "arguments":arguments,"options":options,"examples":[format!("liris docs {verb} {example}")],"pdf":help()}),
    )
}

pub(super) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    if matches!(verb, bates::PREVIEW | bates::EXPORT) {
        return bates::run(verb, args);
    }
    if verb == "verify-pdf-signatures" {
        let [source] = args else {
            return Err("Provide exactly one signed PDF".into());
        };
        let bytes = read_source(source, liris::PDF_SIGNATURE_INPUT_MAX_BYTES, "PDF")?;
        return Ok(Some(liris::verify_pdf_signatures(&bytes, || false)?));
    }
    if verb == "pdf-security-status" {
        if !args.is_empty() {
            return Err("pdf-security-status does not take arguments".into());
        }
        return Ok(Some(liris::pdf_security_status()));
    }
    if verb == "pdf-ocr-status" {
        if !args.is_empty() {
            return Err("pdf-ocr-status does not take arguments".into());
        }
        return Ok(Some(pdf_ocr_status()));
    }
    let count = if matches!(
        verb,
        "read-pdf"
            | "read-pdf-form"
            | "read-pdf-bookmarks"
            | "review-pdf-redaction"
            | "insert-pdf-blank-page"
    ) {
        1
    } else {
        2
    };
    if args.len() < count || !(args.len() - count).is_multiple_of(2) {
        return Err(format!(
            "Missing PDF arguments or options. Run liris docs describe {verb}"
        ));
    }
    let mut flags = BTreeMap::new();
    for pair in args[count..].chunks_exact(2) {
        if flags.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("Repeated PDF option {}", pair[0]));
        }
    }
    let revision = flags
        .remove("--if-revision")
        .map(str::parse::<u64>)
        .transpose()
        .map_err(|_| "Invalid revision")?;
    if requires_revision(verb) && revision.is_none() {
        return Err(format!("{verb} requires --if-revision"));
    }
    if verb == "extract-pdf-pages" && revision.is_none() {
        return Err("PDF page extraction requires --if-revision".into());
    }
    let project = ProjectFile::new(&args[0]);
    if matches!(verb, "import-pdf" | "import-protected-pdf") {
        let replace = flags
            .remove("--replace")
            .map(str::parse::<bool>)
            .transpose()
            .map_err(|_| "--replace expects true or false")?
            .unwrap_or(false);
        check(&flags)?;
        if verb == "import-protected-pdf" && args[1] == "-" {
            return Err("Choose a local PDF file. Standard input supplies its password.".into());
        }
        let current = project.read();
        if verb == "import-protected-pdf" {
            match &current {
                Ok(snapshot) => guard(snapshot, revision)?,
                Err(ProjectError::Storage { source, .. })
                    if source.kind() == ErrorKind::NotFound && revision.is_none() => {}
                Err(error) => return Err(error.to_string()),
            }
        }
        let bytes = read_source(&args[1], PDF_IMPORT_MAX_BYTES, "PDF")?;
        let input = if verb == "import-protected-pdf" {
            PdfInput::read_protected(bytes, &stdin_password()?, || false)?
        } else {
            PdfInput::read(bytes)?
        };
        let snapshot = match current {
            Ok(current) => {
                guard(&current, revision)?;
                project
                    .update(
                        Some(current.revision),
                        ProjectEdit::ImportPdf(input, replace),
                    )
                    .map_err(|error| error.to_string())?
            }
            Err(ProjectError::Storage { source, .. })
                if source.kind() == ErrorKind::NotFound && revision.is_none() =>
            {
                project
                    .create(Document::from_pdf(input)?)
                    .map_err(|error| error.to_string())?
            }
            Err(error) => return Err(error.to_string()),
        };
        return Ok(Some(json!({"action":verb,"revision":snapshot.revision})));
    }
    let snapshot = project.read().map_err(|error| error.to_string())?;
    guard(&snapshot, revision)?;
    let mut report = match verb {
        "read-pdf-bookmarks" => {
            check(&flags)?;
            snapshot.document.read_pdf_bookmarks()?
        }

        "read-pdf" | "read-pdf-form" | "search-pdf" => {
            let page = flags.remove("--page");
            check(&flags)?;
            match verb {
                "read-pdf" => snapshot.document.read_pdf(page)?,
                "read-pdf-form" => snapshot.document.read_pdf_form(page)?,
                _ => snapshot.document.search_pdf(&args[1], page)?,
            }
        }
        "preview-pdf-field" => {
            let edit = edit(verb, &args[1], flags)?;
            snapshot
                .document
                .preview_edit(json!({"op":"edit_pdf","edit":edit}))?
        }
        "recognize-pdf" => {
            let language = required(&mut flags, "--language")?;
            let dpi = flags
                .remove("--dpi")
                .map(str::parse::<u32>)
                .transpose()
                .map_err(|_| "PDF OCR DPI must be an integer")?
                .unwrap_or(PDF_OCR_DEFAULT_DPI);
            check(&flags)?;
            let prepared = snapshot
                .document
                .recognize_pdf(&args[1], language, dpi, || false)?;
            let saved = project
                .update(
                    Some(snapshot.revision),
                    ProjectEdit::InstallPdfOcr(Box::new(prepared)),
                )
                .map_err(|error| error.to_string())?;
            let mut report = saved.document.read_pdf_ocr(&args[1])?;
            report["revision"] = json!(saved.revision);
            return Ok(Some(report));
        }
        "read-pdf-ocr" => {
            check(&flags)?;
            snapshot.document.read_pdf_ocr(&args[1])?
        }
        "preview-pdf-page" => {
            let page = required(&mut flags, "--page")?;
            check(&flags)?;
            let output = &args[1];
            if output == "-" {
                return write_binary_stdout(snapshot.document.preview_pdf(page)?.as_bytes());
            }
            let path = Path::new(output);
            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
            {
                return Err("PDF source preview requires a .svg filename or -".into());
            }
            let bytes = snapshot
                .write_pdf_preview(path, page)
                .map_err(|error| error.to_string())?;
            json!({"output":output,"page":page,"format":"svg","source_only":true,"bytes":bytes})
        }
        "review-pdf-redaction" => {
            let dpi = dpi(&mut flags)?;
            check(&flags)?;
            snapshot.document.review_pdf_redaction(dpi)?
        }
        "sign-pdf" => {
            let identity = required(&mut flags, "--identity")?;
            check(&flags)?;
            if identity == "-" {
                return Err(
                    "Choose a local PKCS#12 file. Standard input supplies its passphrase.".into(),
                );
            }
            let identity =
                read_source(identity, liris::PDF_IDENTITY_MAX_BYTES, "PKCS#12 identity")?;
            let password = stdin_password()?;
            let output = &args[1];
            if output == "-" {
                return write_binary_stdout(&snapshot.document.export_signed_pdf(
                    &identity,
                    &password,
                    || false,
                )?);
            }
            let path = Path::new(output);
            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
            {
                return Err("Signed PDF export requires a .pdf filename or -".into());
            }
            let bytes = snapshot
                .write_signed_pdf(path, &identity, &password)
                .map_err(|error| error.to_string())?;
            json!({"output":output,"bytes":bytes,"format":"signed_pdf","certificate_trust":"not_assessed"})
        }
        "export-protected-pdf" => {
            check(&flags)?;
            let password = stdin_password()?;
            let output = &args[1];
            if output == "-" {
                return write_binary_stdout(
                    &snapshot
                        .document
                        .export_protected_pdf(&password, || false)?,
                );
            }
            let path = Path::new(output);
            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
            {
                return Err("Protected PDF export requires a .pdf filename or -".into());
            }
            let bytes = snapshot
                .write_protected_pdf(path, &password)
                .map_err(|error| error.to_string())?;
            json!({"output":output,"bytes":bytes,"format":"password_protected_pdf","encryption":"AES-256"})
        }
        "extract-pdf-pages" => {
            let ids = flags
                .remove("--pages")
                .ok_or("Choose ordered stable PDF page IDs with --pages")?;
            let ids: Vec<_> = ids.split(',').map(str::to_owned).collect();
            check(&flags)?;
            let destination = &args[1];
            if destination == "-" {
                return write_binary_stdout(&snapshot.document.extract_pdf_pages(&ids)?);
            }
            let path = Path::new(destination);
            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
            {
                return Err("PDF extraction requires a new .pdf filename or -".into());
            }
            let bytes = snapshot
                .write_extracted_pdf_pages(path, &ids)
                .map_err(|error| error.to_string())?;
            json!({"output":destination,"bytes":bytes,"pages":ids,"format":"pdf"})
        }
        "export-pdf" | "export-redacted-pdf" => {
            let redacted = verb == "export-redacted-pdf";
            let allow_unredacted = !redacted
                && flags
                    .remove("--allow-unredacted")
                    .map(str::parse::<bool>)
                    .transpose()
                    .map_err(|_| "--allow-unredacted expects true or false")?
                    .unwrap_or(false);
            let dpi = if redacted {
                dpi(&mut flags)?
            } else {
                PDF_REDACTION_DEFAULT_DPI
            };
            check(&flags)?;
            let output = &args[1];
            if output == "-" {
                let data = if redacted {
                    snapshot.document.export_redacted_pdf(dpi)?
                } else {
                    snapshot.document.export_editable_pdf(allow_unredacted)?
                };
                return write_binary_stdout(&data);
            }
            let path = Path::new(output);
            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
            {
                return Err("PDF export requires a .pdf filename or -".into());
            }
            let bytes = if redacted {
                snapshot.write_redacted_pdf(path, dpi)
            } else {
                snapshot.write_editable_pdf(path, allow_unredacted)
            }
            .map_err(|error| error.to_string())?;
            json!({"output":output,"bytes":bytes,"format":if redacted {"image_only_pdf"}else{"pdf"}})
        }
        _ => {
            let subject = if count == 1 { "" } else { &args[1] };
            let edit = edit(verb, subject, flags)?;
            let inserted = edit["at"].as_u64().map(|at| at as usize);
            let field = if verb == "add-pdf-field" {
                Some(
                    snapshot
                        .document
                        .preview_edit(json!({"op":"edit_pdf","edit":edit}))?,
                )
            } else {
                None
            };
            let batch = EditBatch::try_from(vec![json!({"op":"edit_pdf","edit":edit})])
                .map_err(|error| error.to_string())?;
            let saved = project
                .update(Some(snapshot.revision), ProjectEdit::Batch(batch))
                .map_err(|error| error.to_string())?;
            let mut receipt = json!({"action":verb,"revision":saved.revision});
            if let Some(field) = field {
                receipt["field"] = field;
            }
            if let Some(position) = inserted {
                receipt["page"] = json!(saved.document.pdf_page_id_at(position));
                receipt["position"] = json!(position);
            }
            return Ok(Some(receipt));
        }
    };
    report["revision"] = json!(snapshot.revision);
    Ok(Some(report))
}

fn stdin_password() -> Result<liris::PdfPassword> {
    let stdin = io::stdin();
    if stdin.is_terminal() {
        return Err("Pipe one PDF password line to standard input".into());
    }
    let mut bytes = zeroize::Zeroizing::new(Vec::new());
    stdin
        .take((liris::PDF_PASSWORD_MAX_BYTES + 3) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "Could not read the PDF password from standard input")?;
    liris::PdfPassword::read_line(std::mem::take(&mut *bytes))
}

fn guard(snapshot: &Snapshot, revision: Option<u64>) -> Result<()> {
    if revision.is_some_and(|rev| rev != snapshot.revision) {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    Ok(())
}

fn edit(verb: &str, id: &str, mut flags: BTreeMap<&str, &str>) -> Result<Value> {
    let result = match verb {
        "add-pdf-bookmark" => json!({"kind":"bookmark","edit":{"action":"add","id":id,
            "title":required(&mut flags,"--title")?,"page":required(&mut flags,"--page")?}}),
        "rename-pdf-bookmark" => json!({"kind":"bookmark","edit":{"action":"rename","id":id,
            "title":required(&mut flags,"--title")?}}),
        "retarget-pdf-bookmark" => json!({"kind":"bookmark","edit":{"action":"retarget","id":id,
            "page":required(&mut flags,"--page")?}}),
        "move-pdf-bookmark" => json!({"kind":"bookmark","edit":{"action":"move","id":id,
            "to":required(&mut flags,"--to")?.parse::<usize>().map_err(|_|"--to requires a bookmark position")?}}),
        "remove-pdf-bookmark" => json!({"kind":"bookmark","edit":{"action":"remove","id":id}}),

        "correct-pdf-ocr" => {
            let word = required(&mut flags, "--word")?
                .parse::<usize>()
                .map_err(|_| "PDF OCR word ID must be an integer")?;
            let text = required(&mut flags, "--text")?;
            json!({"kind":"correct_ocr","page":id,"word":word,"text":text})
        }
        "set-pdf-redaction" => {
            let page = required(&mut flags, "--page")?;
            let bounds = bounds(&mut flags)?;
            json!({"kind":"set_redaction","id":id,"page":page,"bounds":bounds})
        }
        "remove-pdf-redaction" => json!({"kind":"remove_redaction","id":id}),
        "preview-pdf-field" | "add-pdf-field" => {
            let page = required(&mut flags, "--page")?;
            let name = required(&mut flags, "--name")?;
            let field_type = required(&mut flags, "--type")?;
            let bounds = bounds(&mut flags)?;
            let multiline = flags
                .remove("--multiline")
                .map(str::parse::<bool>)
                .transpose()
                .map_err(|_| "--multiline expects true or false")?
                .unwrap_or(false);
            let mut field = json!({"id":id,"page":page,"name":name,"field_type":field_type,"bounds":bounds,"multiline":multiline});
            match (flags.remove("--text"), flags.remove("--checked")) {
                (Some(text), None) => field["value"] = json!(text),
                (None, Some(checked)) => {
                    field["value"] = json!(
                        checked
                            .parse::<bool>()
                            .map_err(|_| "--checked expects true or false")?
                    )
                }
                (None, None) => {}
                _ => return Err("Choose at most one initial value with --text or --checked".into()),
            }
            json!({"kind":"add_field","field":field})
        }
        "set-pdf-field" => {
            let value = match (flags.remove("--text"), flags.remove("--checked")) {
                (Some(text), None) => json!(text),
                (None, Some(checked)) => json!(
                    checked
                        .parse::<bool>()
                        .map_err(|_| "--checked expects true or false")?
                ),
                _ => return Err("set-pdf-field requires exactly one of --text or --checked".into()),
            };
            json!({"kind":"set_field","id":id,"value":value})
        }
        "insert-pdf-blank-page" => {
            let at = required(&mut flags, "--at")?
                .parse::<usize>()
                .map_err(|_| "--at requires an insertion position")?;
            let width = finite_number(required(&mut flags, "--width")?, "--width")?;
            let height = finite_number(required(&mut flags, "--height")?, "--height")?;
            json!({"kind":"insert_blank_page","at":at,"width":width,"height":height})
        }
        "duplicate-pdf-page" => {
            let at = required(&mut flags, "--at")?
                .parse::<usize>()
                .map_err(|_| "--at requires an insertion position")?;
            json!({"kind":"duplicate_page","page":id,"at":at})
        }
        "move-pdf-page" => {
            json!({"kind":"move_page","page":id,"to":required(&mut flags,"--to")?.parse::<usize>().map_err(|_|"--to requires a page position")?})
        }
        "rotate-pdf-page" => {
            json!({"kind":"rotate_page","page":id,"degrees":required(&mut flags,"--degrees")?.parse::<i32>().map_err(|_|"--degrees requires signed integer degrees")?})
        }
        "set-pdf-page-crop" => {
            let bounds = box_coordinates(&mut flags, "--box")?;
            json!({"kind":"set_page_crop","page":id,"bounds":bounds})
        }
        "reset-pdf-page-crop" => json!({"kind":"reset_page_crop","page":id}),
        "remove-pdf-page" => json!({"kind":"remove_page","page":id}),
        "set-pdf-page-text" => {
            let at = required(&mut flags, "--at")?
                .split(',')
                .map(|coord| finite_number(coord.trim(), "--at"))
                .collect::<Result<Vec<_>>>()?;
            if at.len() != 2 {
                return Err("--at requires an x,y baseline in points".into());
            }
            let size = finite_number(required(&mut flags, "--size")?, "--size")?;
            json!({"kind":"set_page_text","id":id,"page":required(&mut flags,"--page")?,
                "at":at,"size":size,"text":required(&mut flags,"--text")?})
        }
        "remove-pdf-page-text" => json!({"kind":"remove_page_text","id":id}),
        "set-pdf-annotation" => {
            let page = required(&mut flags, "--page")?;
            let kind = required(&mut flags, "--kind")?;
            let bounds = bounds(&mut flags)?;
            json!({"kind":"set_annotation","id":id,"page":page,"annotation":kind,"bounds":bounds,
                "text":flags.remove("--text").unwrap_or_default()})
        }
        "remove-pdf-annotation" => json!({"kind":"remove_annotation","id":id}),
        "save-pdf-location" => {
            json!({"kind":"save_location","id":id,"query":required(&mut flags,"--query")?,
            "hit":required(&mut flags,"--hit")?.parse::<usize>().map_err(|_|"--hit requires a search hit number")?,
            "page":flags.remove("--page")})
        }
        "remove-pdf-location" => json!({"kind":"remove_location","id":id}),
        _ => return Err("unknown PDF edit".into()),
    };
    check(&flags)?;
    Ok(result)
}

fn dpi(flags: &mut BTreeMap<&str, &str>) -> Result<u32> {
    flags
        .remove("--dpi")
        .map(str::parse::<u32>)
        .transpose()
        .map(|dpi| dpi.unwrap_or(PDF_REDACTION_DEFAULT_DPI))
        .map_err(|_| "--dpi requires an integer".into())
}

fn bounds(flags: &mut BTreeMap<&str, &str>) -> Result<Vec<f64>> {
    box_coordinates(flags, "--bounds")
}

fn box_coordinates(flags: &mut BTreeMap<&str, &str>, option: &str) -> Result<Vec<f64>> {
    let bounds = required(flags, option)?
        .split(',')
        .map(|value| finite_number(value, option))
        .collect::<Result<Vec<_>>>()?;
    if bounds.len() != 4 {
        return Err(format!("{option} requires four coordinates in points"));
    }
    Ok(bounds)
}

fn required<'a>(flags: &mut BTreeMap<&str, &'a str>, name: &str) -> Result<&'a str> {
    flags
        .remove(name)
        .ok_or_else(|| format!("Missing required {name}"))
}

fn check(flags: &BTreeMap<&str, &str>) -> Result<()> {
    if let Some((name, _)) = flags.first_key_value() {
        return Err(format!("Unknown PDF option {name}"));
    }
    Ok(())
}

#[test]
fn all_pdf_commands_are_registered_in_docs() {
    for command in VERBS {
        assert!(
            crate::docs_cli::VERBS.contains(command),
            "missing Docs command {command}"
        );
    }
}
