use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use super::publication::{Command, Options};
use crate::Result;

type Flag = (&'static str, &'static str, bool, &'static [&'static str]);
const ID: (&str, &str) = ("table", "publication-table-id");
const STORY: (&str, &str) = ("story", "publication-story-id");
const ROW: (&str, &str) = ("row", "one-based-row");
const COL: (&str, &str) = ("column", "one-based-column");
const CELL: (&str, &str) = ("cell", "a1-cell-address");
const NAME: Flag = ("name", "text", false, &[]);
const ANCHOR: Flag = (
    "anchor",
    "unicode-scalar-offset-at-paragraph-boundary",
    false,
    &[],
);
const HEADERS: Flag = ("header-rows", "nonnegative-integer", false, &[]);
const WIDTH: Flag = ("width-mm", "millimeters", true, &[]);
const HEIGHT: Flag = ("height-mm", "millimeters", true, &[]);
const BOOL: &[&str] = &["true", "false"];

pub(super) const COMMANDS: &[Command] = &[
    Command {
        verb: "read-story-tables",
        action: "read",
        arguments: &[],
        flags: &[],
        example: "book.json --if-revision 7",
    },
    Command {
        verb: "add-story-table",
        action: "add",
        arguments: &[STORY, ID],
        flags: &[
            NAME,
            ANCHOR,
            HEADERS,
            WIDTH,
            ("rows", "positive-integer", false, &[]),
            ("columns", "positive-integer", false, &[]),
        ],
        example: "book.json article distances --name 'Coast distances' --rows 5 --columns 3 --width-mm 82 --header-rows 1 --anchor 22 --if-revision 7",
    },
    Command {
        verb: "set-story-table",
        action: "change",
        arguments: &[ID],
        flags: &[
            NAME,
            ANCHOR,
            HEADERS,
            ("repeat-header", "boolean", false, BOOL),
            ("header-fill", "hex-or-none", false, &[]),
            ("header-text", "hex-color", false, &[]),
            ("body-fill", "hex-or-none", false, &[]),
            ("alternate-fill", "hex-or-none", false, &[]),
            ("border", "hex-or-none", false, &[]),
            ("border-mm", "millimeters", false, &[]),
            ("padding-mm", "millimeters", false, &[]),
        ],
        example: "book.json distances --header-fill '#29445a' --header-text '#ffffff' --repeat-header true --if-revision 8",
    },
    Command {
        verb: "set-table-cell",
        action: "set_cells",
        arguments: &[ID, CELL],
        flags: &[
            ("text", "unicode-text", false, &[]),
            ("fill", "hex-none-or-inherit", false, &[]),
            ("text-color", "hex-or-inherit", false, &[]),
            (
                "align",
                "enum",
                false,
                &["left", "center", "right", "inherit"],
            ),
        ],
        example: "book.json distances A2 --text 'North quay' --if-revision 9",
    },
    Command {
        verb: "set-table-row",
        action: "set_row",
        arguments: &[ID, ROW],
        flags: &[HEIGHT, ("exact", "boolean", false, BOOL)],
        example: "book.json distances 2 --height-mm 8 --exact false --if-revision 10",
    },
    Command {
        verb: "set-table-column",
        action: "set_column",
        arguments: &[ID, COL],
        flags: &[WIDTH],
        example: "book.json distances 2 --width-mm 24 --if-revision 11",
    },
    Command {
        verb: "insert-table-row",
        action: "insert_row",
        arguments: &[ID, ("position", "one-based-row-position")],
        flags: &[],
        example: "book.json distances 3 --if-revision 12",
    },
    Command {
        verb: "remove-table-row",
        action: "remove_row",
        arguments: &[ID, ROW],
        flags: &[],
        example: "book.json distances 3 --if-revision 13",
    },
    Command {
        verb: "insert-table-column",
        action: "insert_column",
        arguments: &[ID, ("position", "one-based-column-position")],
        flags: &[WIDTH],
        example: "book.json distances 3 --width-mm 28 --if-revision 12",
    },
    Command {
        verb: "remove-table-column",
        action: "remove_column",
        arguments: &[ID, COL],
        flags: &[],
        example: "book.json distances 3 --if-revision 13",
    },
    Command {
        verb: "merge-table-cells",
        action: "merge",
        arguments: &[ID, ("range", "a1-cell-range")],
        flags: &[],
        example: "book.json distances B3:C4 --if-revision 14",
    },
    Command {
        verb: "split-table-cell",
        action: "split",
        arguments: &[ID, CELL],
        flags: &[],
        example: "book.json distances B3 --if-revision 15",
    },
    Command {
        verb: "remove-story-table",
        action: "remove",
        arguments: &[ID],
        flags: &[],
        example: "book.json distances --if-revision 16",
    },
];

pub(crate) fn help() -> Value {
    json!({
        "commands":COMMANDS.iter().map(|command|command.verb).collect::<Vec<_>>(),
        "anchor":"Zero-based Unicode scalar offset at manuscript start, end, or immediately after a line feed. Omit when adding to anchor at the end. Manuscript edits preserve unambiguous anchors and reject removal of an internal table boundary.",
        "geometry":"Dimensions are in millimeters. Single-row cells expand minimum rows. Exact rows report any unplaced cell text. Body rows are 1-based along with the header rows. A1 addresses the first cell.",
        "pagination":"Rows and spans stay together. Headers repeat by default. The proof requires explicit consent if a row group or cell content is overset. All original manuscript and cell text remain editable.",
        "merge":"Merges are rectangular and cannot cross the header/body boundary. Covered cells retain their contents for a later split. Split a merge before inserting inside or removing one of its rows or columns.",
        "idml":"IDML refuses publication tables to protect their editable grid and cell content.",
        "batch":{"op":"story","edit":{"action":"table","edit":{"action":"set_cells","id":"distances","cells":[{"row":1,"column":1,"text":"Station"}]}}},
    })
}

pub(super) fn run(
    file: &ProjectFile,
    command: &Command,
    args: &[String],
    mut flags: Options<'_>,
    revision: Option<u64>,
) -> Result<Option<Value>> {
    for &(name, _, required, _) in command.flags {
        if required && !flags.contains_key(format!("--{name}").as_str()) {
            return Err(format!("missing --{name}"));
        }
    }
    if let Some(flag) = flags.keys().find(|key| {
        !command
            .flags
            .iter()
            .any(|(name, _, _, _)| key.strip_prefix("--") == Some(*name))
    }) {
        return Err(format!("unexpected table option {flag:?}"));
    }
    if command.action == "read" {
        let snapshot = file.read().map_err(|error| error.to_string())?;
        if revision.is_some_and(|revision| revision != snapshot.revision) {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        let state = snapshot.document.publication_stories()?;
        return Ok(Some(
            json!({"revision":snapshot.revision,"tables":state["tables"],"overset":state["overset"]}),
        ));
    }
    let edit = edit(command.action, args, &mut flags)?;
    let batch = EditBatch::try_from(vec![
        json!({"op":"story","edit":{"action":"table","edit":edit}}),
    ])
    .map_err(|error| error.to_string())?;
    let saved = file
        .update(revision, ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"action":command.verb,"revision":saved.revision}),
    ))
}

fn edit(action: &str, args: &[String], flags: &mut Options<'_>) -> Result<Value> {
    let mut output = json!({"action":action,"id":args[0]});
    match action {
        "add" => {
            output["id"] = json!(args[1]);
            output["story"] = json!(args[0]);
            output["name"] = json!(flags.remove("--name").unwrap_or(&args[1]));
            output["rows"] = json!(integer(flags, "rows")?.unwrap_or(4));
            output["columns"] = json!(integer(flags, "columns")?.unwrap_or(3));
            output["width_mm"] = json!(decimal(flags, "width-mm")?);
            copy_integer(&mut output, flags, "anchor", "anchor")?;
            copy_integer(&mut output, flags, "header-rows", "header_rows")?;
        }
        "change" => {
            if let Some(name) = flags.remove("--name") {
                output["name"] = json!(name);
            }
            copy_integer(&mut output, flags, "anchor", "anchor")?;
            copy_integer(&mut output, flags, "header-rows", "header_rows")?;
            if let Some(value) = boolean(flags, "repeat-header")? {
                output["repeat_header"] = json!(value);
            }
            let mut style = json!({});
            for (flag, key) in [
                ("--header-fill", "header_fill"),
                ("--header-text", "header_text"),
                ("--body-fill", "body_fill"),
                ("--alternate-fill", "alternate_fill"),
                ("--border", "border"),
            ] {
                if let Some(paint) = flags.remove(flag) {
                    style[key] = json!(paint);
                }
            }
            for (flag, key) in [("border-mm", "border_mm"), ("padding-mm", "padding_mm")] {
                if let Some(value) = decimal(flags, flag)? {
                    style[key] = json!(value);
                }
            }
            output["style"] = style;
        }
        "set_cells" => {
            let [row, column] = address(&args[1])?;
            let mut cell = json!({"row":row,"column":column});
            for (flag, key) in [
                ("--text", "text"),
                ("--fill", "fill"),
                ("--text-color", "text_color"),
            ] {
                if let Some(value) = flags.remove(flag) {
                    cell[key] = json!(value);
                }
            }
            if let Some(align) = flags.remove("--align") {
                if align == "inherit" {
                    cell["inherit_align"] = json!(true);
                } else {
                    cell["align"] = json!(align);
                }
            }
            output["cells"] = json!([cell]);
        }
        "set_row" | "remove_row" => {
            output["row"] = json!(ordinal(&args[1])?);
            if action == "set_row" {
                output["height_mm"] = json!(decimal(flags, "height-mm")?);
                if let Some(value) = boolean(flags, "exact")? {
                    output["exact"] = json!(value);
                }
            }
        }
        "set_column" | "remove_column" => {
            output["column"] = json!(ordinal(&args[1])?);
            if action == "set_column" {
                output["width_mm"] = json!(decimal(flags, "width-mm")?);
            }
        }
        "insert_row" | "insert_column" => {
            output["at"] = json!(ordinal(&args[1])?);
            if action == "insert_column" {
                output["width_mm"] = json!(decimal(flags, "width-mm")?);
            }
        }
        "merge" => {
            let (from, to) = args[1]
                .split_once(':')
                .ok_or("use an A1 range such as A2:B3")?;
            output["from"] = json!(address(from)?);
            output["to"] = json!(address(to)?);
        }
        "split" => {
            let [row, column] = address(&args[1])?;
            output["row"] = json!(row);
            output["column"] = json!(column);
        }
        "remove" => {}
        _ => return Err("unknown publication table action".into()),
    }
    Ok(output)
}

fn integer(flags: &mut Options<'_>, flag: &str) -> Result<Option<usize>> {
    flags
        .remove(format!("--{flag}").as_str())
        .map(|value| {
            value
                .parse()
                .map_err(|_| format!("invalid integer for --{flag}"))
        })
        .transpose()
}

fn copy_integer(target: &mut Value, flags: &mut Options<'_>, flag: &str, key: &str) -> Result<()> {
    if let Some(value) = integer(flags, flag)? {
        target[key] = json!(value);
    }
    Ok(())
}

fn decimal(flags: &mut Options<'_>, flag: &str) -> Result<Option<f64>> {
    flags
        .remove(format!("--{flag}").as_str())
        .map(|value| {
            value
                .parse::<f64>()
                .ok()
                .filter(|number| number.is_finite())
                .ok_or_else(|| format!("invalid measurement for --{flag}"))
        })
        .transpose()
}

fn boolean(flags: &mut Options<'_>, flag: &str) -> Result<Option<bool>> {
    flags
        .remove(format!("--{flag}").as_str())
        .map(|value| {
            value
                .parse::<bool>()
                .map_err(|_| format!("--{flag} requires true or false"))
        })
        .transpose()
}

fn ordinal(value: &str) -> Result<usize> {
    value
        .parse::<usize>()
        .ok()
        .filter(|number| *number > 0)
        .ok_or("expected a positive table position".into())
}

fn address(value: &str) -> Result<[usize; 2]> {
    let raw = value.as_bytes();
    let Some((&letter, row)) = raw
        .split_first()
        .filter(|(letter, _)| letter.is_ascii_alphabetic())
    else {
        return Err("expected an A1 table cell address".into());
    };
    let column = usize::from(letter.to_ascii_uppercase() - b'A') + 1;
    let row = std::str::from_utf8(row).map_err(|_| "expected an A1 table cell address")?;
    Ok([ordinal(row)?, column])
}
