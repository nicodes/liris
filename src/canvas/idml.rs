use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

use liris::{IDML_MAX_BYTES, PreparedIdml, ProjectEdit, ProjectFile};
use serde_json::{Value, json};

use super::publication::{Command, Options};
use crate::Result;

pub(crate) const MEDIA: &str = "application/vnd.adobe.indesign-idml-package";
const SOURCE: (&str, &str) = ("source", "idml-file-or-stdin");
const PAGE: (&str, &str, bool, &[&str]) = ("page", "positive-integer", false, &[]);
const RECOVER: (&str, &str, bool, &[&str]) = ("recover", "boolean", false, &["true", "false"]);
const LOSS: (&str, &str, bool, &[&str]) = ("allow-loss", "boolean", false, &["true", "false"]);

pub(super) const COMMANDS: &[Command] = &[
    Command {
        verb: "inspect-indd",
        action: "inspect-native",
        arguments: &[("source", "indd-or-indt-file-or-stdin")],
        flags: &[PAGE],
        example: "book.indd --page 2",
    },
    Command {
        verb: "export-indd-preview",
        action: "export-preview",
        arguments: &[
            ("source", "indd-or-indt-file-or-stdin"),
            ("output", "png-file-or-stdout"),
        ],
        flags: &[PAGE],
        example: "book.indd page.png --page 2",
    },
    Command {
        verb: "export-indd-rendition",
        action: "export-cached-rendition",
        arguments: &[
            ("source", "indd-or-indt-file-or-stdin"),
            ("graphic", "verified-native-graphic-uid"),
            ("output", "jpeg-or-tiff-file-or-stdout"),
        ],
        flags: &[],
        example: "book.indd 1746 cached-graphic.jpg",
    },
    Command {
        verb: "place-indd-preview",
        action: "place-preview",
        arguments: &[
            ("source", "indd-or-indt-file-or-stdin"),
            ("id", "new-layer-id"),
        ],
        flags: &[
            ("x", "number", false, &[]),
            ("y", "number", false, &[]),
            PAGE,
        ],
        example: "book.json source.indd preview --x 24 --y 24 --if-revision 2",
    },
    Command {
        verb: "inspect-indd-stories",
        action: "inspect-native-stories",
        arguments: &[("source", "indd-or-indt-file-or-stdin")],
        flags: &[],
        example: "book.indt",
    },
    Command {
        verb: "import-indd-stories",
        action: "import-native-stories",
        arguments: &[("source", "indd-or-indt-file-or-stdin")],
        flags: &[("allow-loss", "boolean", true, &["true"])],
        example: "recovered.json book.indt --allow-loss true",
    },
    Command {
        verb: "inspect-idml",
        action: "inspect",
        arguments: &[SOURCE],
        flags: &[RECOVER],
        example: "book.idml",
    },
    Command {
        verb: "import-idml",
        action: "import",
        arguments: &[SOURCE],
        flags: &[LOSS, RECOVER],
        example: "book.json book.idml",
    },
    Command {
        verb: "place-idml",
        action: "place",
        arguments: &[SOURCE],
        flags: &[LOSS, RECOVER],
        example: "book.json book.idml --if-revision 2",
    },
    Command {
        verb: "inspect-idml-export",
        action: "preflight",
        arguments: &[],
        flags: &[],
        example: "book.json --if-revision 3",
    },
    Command {
        verb: "export-idml",
        action: "export",
        arguments: &[("output", "idml-file-or-stdout")],
        flags: &[LOSS],
        example: "book.json proof.idml --if-revision 3",
    },
];

pub(crate) fn help() -> Value {
    json!({
        "commands":COMMANDS.iter().map(|command|command.verb).collect::<Vec<_>>(),
        "maximum_bytes":IDML_MAX_BYTES,
        "media_type":MEDIA,
        "scope":"Editable IDML publication pages, facing spreads, simple parent artwork, ordered text threads, named paragraph styles, uniform paragraph formatting, editable story tables, and top-level rectangle and ellipse artwork. INDD and INDT inspection reads bounded document XMP and lists embedded page previews. Recover a selected page as PNG or place it as a flattened raster reference. A separate explicitly approved native story recovery handles verified CS6 and InDesign 3 saves whose saved document metadata identifies one object map. Its preflight lists verified graphic links and source clipping boxes without opening asset locations.",
        "losses":"Inspect source or project first. If the report contains warnings, exchange requires --allow-loss true. Normal exchange refuses unsupported graphics and thread links. Review --recover true to keep bounded editable text and supported page items while reporting losses and linked asset metadata. In native CS6 story recovery, footnote and table cell text can move to the end of a story and lose its links to the original positions. No external URI is opened. Unsafe ZIP paths are always refused.",
        "cached_renditions":"Export a verified page graphic by UID from the native story report. Cached JPEG/TIFF bytes may be reduced proxies and include pixels outside the frame or embedded metadata. The command never fetches the linked original.",
        "revision":"Placing IDML into an existing project is one undoable revision. The project must have no publication. Import creates a new project and output paths never overwrite existing files."
    })
}

pub(crate) fn inspect(verb: &str, args: &[String]) -> Result<Option<Value>> {
    if verb == "export-indd-rendition" {
        let [source, graphic, output] = args else {
            return Err(
                "Expected liris canvas export-indd-rendition INPUT|- GRAPHIC_UID OUTPUT|-".into(),
            );
        };
        let raster =
            liris::extract_indesign_cached_raster(&read_source(source)?, graphic_uid(graphic)?)?;
        if output == "-" {
            return crate::write_binary_stdout(&raster.into_bytes());
        }
        raster.write_file(Path::new(output))?;
        return Ok(Some(
            json!({"output":output,"cached_rendition":raster.info()}),
        ));
    }
    if matches!(verb, "inspect-indd" | "export-indd-preview") {
        let positional = if verb == "inspect-indd" { 1 } else { 2 };
        let page = match args.get(positional..) {
            Some([]) => None,
            Some([option, value]) if option == "--page" => Some(preview_page(value)?),
            _ => return Err(format!("Invalid arguments for liris canvas {verb}")),
        };
        let report = liris::inspect_indesign_page(&read_source(&args[0])?, page)?;
        if verb == "inspect-indd" {
            return Ok(Some(json!(report)));
        }
        let output = &args[1];
        let preview = report
            .preview
            .ok_or("InDesign file has no supported embedded thumbnail")?;
        if output == "-" {
            return crate::write_binary_stdout(&preview.png_bytes()?);
        }
        let path = Path::new(output);
        if !path
            .extension()
            .and_then(|value| value.to_str())
            .is_some_and(|value| value.eq_ignore_ascii_case("png"))
        {
            return Err("InDesign preview output requires a new .png file or stdout".into());
        }
        let bytes = preview.write_png(path)?;
        return Ok(Some(
            json!({"output":output,"bytes":bytes,"page":report.preview_page,
            "width":preview.width,"height":preview.height,"editable":false}),
        ));
    }
    if verb == "inspect-indd-stories" {
        let [source] = args else {
            return Err("Expected liris canvas inspect-indd-stories INPUT|-".into());
        };
        let (prepared, provenance) = PreparedIdml::read_native(&read_source(source)?)?;
        prepared.validate()?;
        return Ok(Some(
            json!({"report":prepared.report(),"native_provenance":provenance}),
        ));
    }
    let (source, recover) = match args {
        [source] => (source, false),
        [source, flag, value] if flag == "--recover" => (source, recovery_option(Some(value))?),
        _ => {
            return Err(format!(
                "Expected liris canvas {verb} INPUT|- [--recover BOOL]"
            ));
        }
    };
    let prepared = load(source, recover)?;
    prepared.validate()?;
    Ok(Some(json!(prepared.report())))
}

pub(crate) fn graphic_uid(value: &str) -> Result<u32> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("Expected one positive native graphic UID".into());
    }
    value
        .parse::<u32>()
        .ok()
        .filter(|uid| *uid != 0)
        .ok_or_else(|| "Expected one positive native graphic UID".into())
}

pub(crate) fn preview_page(value: &str) -> Result<u32> {
    value
        .parse::<u32>()
        .ok()
        .filter(|page| *page > 0)
        .ok_or_else(|| "InDesign preview page must be a positive integer".into())
}

fn load(source: &str, recover: bool) -> Result<PreparedIdml> {
    PreparedIdml::read_with_recovery(&read_source(source)?, recover)
}

pub(crate) fn recovery_option(value: Option<&str>) -> Result<bool> {
    match value {
        None | Some("false") => Ok(false),
        Some("true") => Ok(true),
        _ => Err("IDML recovery requires true or false".into()),
    }
}

pub(super) fn read_source(source: &str) -> Result<Vec<u8>> {
    if source == "-" {
        read(io::stdin().lock())
    } else {
        let file = File::open(source).map_err(|error| error.to_string())?;
        if !file
            .metadata()
            .map_err(|error| error.to_string())?
            .is_file()
        {
            return Err("InDesign input must be a regular file or stdin".into());
        }
        read(file)
    }
}

fn read(input: impl Read) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    input
        .take(IDML_MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > IDML_MAX_BYTES {
        return Err("InDesign input exceeds 16 MiB".into());
    }
    Ok(bytes)
}

pub(super) fn run(
    project: &ProjectFile,
    command: &Command,
    args: &[String],
    mut options: Options<'_>,
    revision: Option<u64>,
) -> Result<Option<Value>> {
    if command.action == "import-native-stories" {
        if revision.is_some()
            || options.remove("--allow-loss") != Some("true")
            || !options.is_empty()
        {
            return Err(
                "Native story recovery creates a new project and requires --allow-loss true".into(),
            );
        }
        project
            .check_new_destination()
            .map_err(|error| error.to_string())?;
        let (prepared, provenance) = PreparedIdml::read_native(&read_source(&args[0])?)?;
        let report = prepared.report();
        let saved = project
            .create(prepared.document(true)?)
            .map_err(|error| error.to_string())?;
        return Ok(Some(
            json!({"revision":saved.revision,"action":command.verb,"report":report,
            "native_provenance":provenance}),
        ));
    }
    if command.action == "place-preview" {
        let revision = revision.ok_or("placing an InDesign preview requires --if-revision")?;
        let mut coordinate = |flag| -> Result<f64> {
            options
                .remove(flag)
                .unwrap_or("0")
                .parse()
                .map_err(|_| format!("invalid {flag} coordinate"))
        };
        let (x, y) = (coordinate("--x")?, coordinate("--y")?);
        let page = options.remove("--page").map(preview_page).transpose()?;
        if let Some(flag) = options.keys().next() {
            return Err(format!("invalid InDesign preview option {flag:?}"));
        }
        let report = liris::inspect_indesign_page(&read_source(&args[0])?, page)?;
        let preview = report
            .preview
            .ok_or("InDesign file has no supported embedded thumbnail")?;
        let png = preview.png_bytes()?;
        let edit =
            ProjectEdit::place_png(&png, &args[1], x, y).map_err(|error| error.to_string())?;
        let saved = project
            .update(Some(revision), edit)
            .map_err(|error| error.to_string())?;
        return Ok(Some(
            json!({"revision":saved.revision,"action":command.verb,
            "editable":false,"page":report.preview_page,"width":preview.width,"height":preview.height,"layer":args[1]}),
        ));
    }
    let recover = if matches!(command.action, "import" | "place") {
        recovery_option(options.remove("--recover"))?
    } else {
        false
    };
    let allow = match options.remove("--allow-loss") {
        None | Some("false") => false,
        Some("true") => true,
        _ => return Err("--allow-loss requires true or false".into()),
    };
    if let Some(flag) = options.keys().next() {
        return Err(format!("invalid IDML option {flag:?}"));
    }
    match command.action {
        "import" | "place" => {
            let source = load(&args[0], recover)?;
            let report = source.report();
            let snapshot = if command.action == "import" {
                if revision.is_some() {
                    return Err("new IDML imports do not accept a revision check".into());
                }
                project.check_new_destination().map_err(|e| e.to_string())?;
                project.create(source.document(allow)?)
            } else {
                project.update(revision, ProjectEdit::PlaceIdml(source, allow))
            }
            .map_err(|e| e.to_string())?;
            Ok(Some(
                json!({"revision":snapshot.revision,"action":command.verb,"report":report}),
            ))
        }
        "preflight" | "export" => {
            let snapshot = project.read().map_err(|e| e.to_string())?;
            if revision.is_some_and(|revision| revision != snapshot.revision) {
                return Err(liris::ProjectError::Conflict {
                    current_revision: snapshot.revision,
                }
                .to_string());
            }
            if command.action == "preflight" {
                return Ok(Some(
                    json!({"revision":snapshot.revision,"report":snapshot.document.idml_export_report()?}),
                ));
            }
            let target = &args[0];
            if target == "-" {
                let (bytes, report) = snapshot.document.export_idml(allow)?;
                if !report.warnings.is_empty() {
                    eprintln!("{}", json!({"warnings":report.warnings}));
                }
                return crate::write_binary_stdout(&bytes);
            }
            let (bytes, report) = snapshot
                .write_idml(Path::new(target), allow)
                .map_err(|e| e.to_string())?;
            Ok(Some(
                json!({"revision":snapshot.revision,"output":target,"bytes":bytes,"report":report}),
            ))
        }
        _ => Err("run inspect-idml with an IDML source file".into()),
    }
}
