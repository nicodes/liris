use std::{
    fs::File,
    io::{self, Read},
};

use liris::{Document, PNG_IMPORT_MAX_BYTES, ProjectEdit, ProjectFile};

use crate::{Result, props};

pub(super) const VERBS: &[&str] = &[
    "new",
    "import",
    "place",
    "inspect",
    "bounds",
    "select",
    "selection",
    "move",
    "set",
    "transform",
    "duplicate",
    "delete",
    "reorder",
    "apply",
    "undo",
    "redo",
    "render",
    "export",
    "describe",
    "help",
];

pub(super) const DEFAULT_ID: &str = "image-1";
pub(super) const BATCH_EXAMPLE: &str =
    r#"[{"op":"move","id":"image-1","x":4,"y":6},{"op":"set","id":"image-1","opacity":0.8}]"#;

pub(super) fn import(project: &ProjectFile, args: &[String]) -> Result<Document> {
    let (source, id) = match args {
        [source] => (source, DEFAULT_ID),
        [source, flag, id] if flag == "--id" => (source, id.as_str()),
        _ => return Err("Expected liris photo import PROJECT IMAGE.png|- [--id ID]".into()),
    };
    project
        .check_new_destination()
        .map_err(|error| error.to_string())?;
    let data = read_png(source)?;
    Document::from_png(&data, id)
}

pub(super) fn place(args: &[String]) -> Result<ProjectEdit> {
    let [id, source, flags @ ..] = args else {
        return Err("Expected liris photo place PROJECT ID IMAGE.png|- --x X --y Y".into());
    };
    let fields = props(flags)?;
    if flags.len() != 4 {
        return Err("Provide --x and --y for PNG placement".into());
    }
    let x = fields["x"].as_f64().ok_or("Expected a number for --x")?;
    let y = fields["y"].as_f64().ok_or("Expected a number for --y")?;
    let data = read_png(source)?;
    ProjectEdit::place_png(&data, id, x, y).map_err(|error| error.to_string())
}

fn read_png(source: &str) -> Result<Vec<u8>> {
    fn read(source: impl Read) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        source
            .take((PNG_IMPORT_MAX_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        if bytes.len() > PNG_IMPORT_MAX_BYTES {
            return Err(format!(
                "PNG input exceeds {} MiB",
                PNG_IMPORT_MAX_BYTES / (1024 * 1024)
            ));
        }
        Ok(bytes)
    }

    if source == "-" {
        read(io::stdin().lock())
    } else {
        let file = File::open(source).map_err(|error| format!("Cannot open {source}: {error}"))?;
        read(file)
    }
}
