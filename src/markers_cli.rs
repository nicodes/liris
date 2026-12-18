use std::{collections::BTreeMap, path::Path};

use liris::{EditBatch, MAX_TIMELINE_MARKERS, ProjectEdit, ProjectFile};
use serde_json::{Map, Value, json};

use crate::{Result, argument, option, write_binary_stdout};

pub(crate) const VERBS: &[&str] = &[
    "list-markers",
    "add-marker",
    "set-marker",
    "delete-marker",
    "next-marker",
    "previous-marker",
    "export-markers",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let (tail, example, behavior) = match verb {
        "list-markers" => (
            "",
            "",
            "Lists saved sequence markers in order by start frame and ID.",
        ),
        "add-marker" => (
            " ID --kind KIND --start FRAME --name NAME",
            " intro --kind chapter --start 12 --name Intro",
            "Creates a point, chapter, or half-open range marker. A range requires --end.",
        ),
        "set-marker" => (
            " ID [--kind KIND] [--start FRAME] [--name NAME]",
            " intro --name 'Opening chapter'",
            "Edits one saved marker by stable ID. Use --color none to clear its color.",
        ),
        "delete-marker" => (
            " ID",
            " intro",
            "Deletes one saved marker as an undoable edit.",
        ),
        "next-marker" => (
            " --frame FRAME",
            " --frame 12",
            "Finds the next marker start strictly after the current frame.",
        ),
        "previous-marker" => (
            " --frame FRAME",
            " --frame 20",
            "Finds the previous marker start strictly before the current frame.",
        ),
        "export-markers" => (
            " OUTPUT.csv|-",
            " markers.csv",
            "Writes saved marker metadata as CSV, with a separate exclusive end column and formula-safe text.",
        ),
        _ => return None,
    };
    let mut args = vec![argument("file", "project-file", true)];
    let required = !matches!(verb, "list-markers" | "next-marker" | "previous-marker");
    let mut options = vec![option("if-revision", "nonnegative-integer", required)];
    let mut extra_syntax = "";
    if matches!(verb, "add-marker" | "set-marker" | "delete-marker") {
        args.push(argument("id", "marker-id", true));
    }
    if matches!(verb, "add-marker" | "set-marker") {
        let add = verb == "add-marker";
        options.extend([
            option("kind", "point|chapter|range", add),
            option("start", "zero-based-frame", add),
            option("name", "marker-name", add),
            option("end", "exclusive-end-frame", false),
            option("comment", "marker-comment", false),
            option("color", "hex-rgb-or-none", false),
        ]);
        extra_syntax = " [--end EXCLUSIVE] [--comment TEXT] [--color COLOR]";
    }
    if matches!(verb, "next-marker" | "previous-marker") {
        options.push(option("frame", "zero-based-frame", true));
    }
    if verb == "export-markers" {
        args.push(argument("output", "csv-file-or-stdout", true));
    }
    let guard = if required {
        " --if-revision N"
    } else {
        " [--if-revision N]"
    };
    let guard_example = if required { " --if-revision 4" } else { "" };
    Some(json!({
        "verb":verb,
        "syntax":format!("liris video {verb} PROJECT{tail}{extra_syntax}{guard}"),
        "arguments":args,"options":options,"behavior":behavior,"limit":MAX_TIMELINE_MARKERS,
        "coordinates":"Zero-based absolute frames. Range endpoints are exclusive. Clip edits leave markers in place.",
        "examples":[format!("liris video {verb} project.json{example}{guard_example}")],
    }))
}

fn number<T: std::str::FromStr>(flag: &str, text: &str) -> Result<T> {
    if text.is_empty() || !text.bytes().all(|value| value.is_ascii_digit()) {
        return Err(format!("{flag} requires a nonnegative integer"));
    }
    text.parse()
        .map_err(|_| format!("{flag} is outside the supported range"))
}

pub(crate) fn run(project: &ProjectFile, verb: &str, args: &[String]) -> Result<Option<Value>> {
    let position = matches!(
        verb,
        "add-marker" | "set-marker" | "delete-marker" | "export-markers"
    );
    let (pos, flags) = if position {
        let [value, rest @ ..] = args else {
            return Err("Provide a marker ID or output path".into());
        };
        (value.as_str(), rest)
    } else {
        ("", args)
    };
    let mut pairs = flags.chunks_exact(2);
    let mut options = BTreeMap::new();
    for pair in &mut pairs {
        if options.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("Duplicate flag {}", pair[0]));
        }
    }
    if !pairs.remainder().is_empty() {
        return Err("Marker flags require a value".into());
    }
    let expected = options
        .remove("--if-revision")
        .map(|value| number::<u64>("--if-revision", value))
        .transpose()?;
    if matches!(verb, "list-markers" | "next-marker" | "previous-marker") {
        let frame = if verb == "list-markers" {
            None
        } else {
            Some(number::<u32>(
                "--frame",
                options
                    .remove("--frame")
                    .ok_or("Marker navigation requires --frame")?,
            )?)
        };
        if !options.is_empty() {
            return Err("Unknown marker read options".into());
        }
        let snapshot = project.read().map_err(|error| error.to_string())?;
        if expected.is_some_and(|expected| expected != snapshot.revision) {
            return Err(liris::ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        let value = match frame {
            Some(frame) => {
                json!({"revision":snapshot.revision,"marker":snapshot.document.marker_near(frame,verb=="next-marker")?})
            }
            None => json!({"revision":snapshot.revision,"markers":snapshot.document.markers()?}),
        };
        return Ok(Some(value));
    }

    let expected = expected.ok_or("Marker writes and exports require --if-revision")?;
    if verb == "export-markers" {
        if !options.is_empty() {
            return Err("Unknown marker export options".into());
        }
        if pos == "-" {
            let bytes = project
                .marker_csv_at(expected)
                .map_err(|error| error.to_string())?;
            return write_binary_stdout(&bytes);
        }
        let bytes = project
            .write_marker_csv(Path::new(pos), expected)
            .map_err(|error| error.to_string())?;
        return Ok(Some(json!({"revision":expected,"bytes":bytes})));
    }

    let mut fields = Map::new();
    if verb != "delete-marker" {
        for name in ["kind", "start", "end", "name", "comment", "color"] {
            if let Some(value) = options.remove(format!("--{name}").as_str()) {
                let value = match name {
                    "start" | "end" => json!(number::<u32>(name, value)?),
                    "color" if verb == "add-marker" && value == "none" => Value::Null,
                    _ => json!(value),
                };
                fields.insert(name.into(), value);
            }
        }
    }
    if !options.is_empty() {
        return Err("Unknown marker edit options".into());
    }
    let edit = match verb {
        "add-marker" => {
            if !["kind", "start", "name"]
                .iter()
                .all(|name| fields.contains_key(*name))
            {
                return Err("Adding a marker requires --kind, --start and --name".into());
            }
            fields.insert("id".into(), json!(pos));
            json!({"action":"add","marker":fields})
        }
        "set-marker" => json!({"action":"update","id":pos,"patch":fields}),
        _ => json!({"action":"delete","id":pos}),
    };
    let batch = EditBatch::try_from(vec![json!({"op":"edit_timeline_marker","edit":edit})])
        .map_err(|error| error.to_string())?;
    let saved = project
        .update(Some(expected), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":saved.revision,"action":verb,"id":pos}),
    ))
}
