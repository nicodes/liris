use std::{
    fs::File,
    io::{self, Read},
};

use liris::{EditBatch, ProjectEdit, ProjectFile};
use serde_json::{Value, json};

use crate::Result;

use super::publication::{Command, Options};

const STORY: (&str, &str) = ("id", "story-id");
const STYLE: (&str, &str) = ("id", "story-style-id");
const FRAME: (&str, &str) = ("id", "story-frame-id");
const LABEL: (&str, &str, bool, &[&str]) = ("name", "text", false, &[]);
const NAME: (&str, &str, bool, &[&str]) = ("name", "text", true, &[]);
const FONT: (&str, &str, bool, &[&str]) = ("font", "embedded-font-id-or-bundled", false, &[]);
const SIZE: (&str, &str, bool, &[&str]) = ("size", "pixels", false, &[]);
const LEADING: (&str, &str, bool, &[&str]) = ("leading", "line-height-multiplier", false, &[]);
const FIXED_LEADING: (&str, &str, bool, &[&str]) = ("fixed-leading", "pixels", false, &[]);
const ALIGN: (&str, &str, bool, &[&str]) = ("align", "enum", false, &["left", "center", "right"]);
const FILL: (&str, &str, bool, &[&str]) = ("fill", "hex-color", false, &[]);
const STYLE_FLAG: (&str, &str, bool, &[&str]) = ("style", "story-style-id", false, &[]);
const TEXT: (&str, &str, bool, &[&str]) = ("text", "unicode-text", false, &[]);
const TEXT_FILE: (&str, &str, bool, &[&str]) = ("text-file", "utf8-file-or-stdin", false, &[]);
const PAGE: (&str, &str, bool, &[&str]) = ("page", "publication-page-id", false, &[]);
const RECT: (&str, &str, bool, &[&str]) = ("rect-mm", "x,y,width,height[,padding]", false, &[]);
const FIRST_BASELINE: (&str, &str, bool, &[&str]) = (
    "first-baseline",
    "enum",
    false,
    &[
        "legacy",
        "ascent",
        "cap-height",
        "x-height",
        "em-box",
        "fixed",
        "leading",
    ],
);
const LINE_SPACING: (&str, &str, bool, &[&str]) =
    ("line-spacing", "enum", false, &["legacy", "leading"]);
const COLUMNS: (&str, &str, bool, &[&str]) = ("columns", "whole-number-1-to-40", false, &[]);
const COLUMN_GUTTER: (&str, &str, bool, &[&str]) = ("column-gutter-mm", "millimeters", false, &[]);
const BASELINE_MINIMUM: (&str, &str, bool, &[&str]) =
    ("baseline-minimum-mm", "millimeters", false, &[]);

pub(super) const COMMANDS: &[Command] = &[
    Command {
        verb: "read-stories",
        action: "inspect",
        arguments: &[],
        flags: &[],
        example: "document.json",
    },
    Command {
        verb: "add-story",
        action: "add_story",
        arguments: &[STORY],
        flags: &[NAME, STYLE_FLAG, TEXT, TEXT_FILE],
        example: "document.json article --name 'Feature story' --text-file draft.txt",
    },
    Command {
        verb: "set-story",
        action: "set_story",
        arguments: &[STORY],
        flags: &[LABEL, STYLE_FLAG, TEXT, TEXT_FILE],
        example: "document.json article --style body --text 'First paragraph'",
    },
    Command {
        verb: "remove-story",
        action: "remove_story",
        arguments: &[STORY],
        flags: &[],
        example: "document.json article",
    },
    Command {
        verb: "set-story-paragraph-style",
        action: "set_paragraph_style",
        arguments: &[STORY, ("paragraph", "one-based-paragraph")],
        flags: &[STYLE_FLAG],
        example: "document.json article 2 --style feature --if-revision 4",
    },
    Command {
        verb: "set-story-run",
        action: "set_story_run",
        arguments: &[
            STORY,
            ("start", "zero-based-unicode-scalar"),
            ("end", "exclusive-unicode-scalar"),
        ],
        flags: &[
            SIZE,
            FILL,
            FIXED_LEADING,
            ("auto-leading", "boolean", false, &["true", "false"]),
            ("clear-size", "boolean", false, &["true", "false"]),
            ("clear-fill", "boolean", false, &["true", "false"]),
            ("clear-leading", "boolean", false, &["true", "false"]),
        ],
        example: "document.json article 8 14 --size 21 --fixed-leading 26 --if-revision 4",
    },
    Command {
        verb: "add-story-style",
        action: "add_style",
        arguments: &[STYLE],
        flags: &[NAME, FONT, SIZE, LEADING, FIXED_LEADING, ALIGN, FILL],
        example: "document.json feature --name 'Feature body' --font bundled --size 14 --leading 1.35",
    },
    Command {
        verb: "set-story-style",
        action: "set_style",
        arguments: &[STYLE],
        flags: &[LABEL, FONT, SIZE, LEADING, FIXED_LEADING, ALIGN, FILL],
        example: "document.json feature --align center",
    },
    Command {
        verb: "remove-story-style",
        action: "remove_style",
        arguments: &[STYLE],
        flags: &[],
        example: "document.json feature",
    },
    Command {
        verb: "add-story-frame",
        action: "add_frame",
        arguments: &[FRAME],
        flags: &[
            NAME,
            ("page", PAGE.1, true, &[]),
            ("rect-mm", RECT.1, true, &[]),
            ("story", "story-id", false, &[]),
            FIRST_BASELINE,
            BASELINE_MINIMUM,
            LINE_SPACING,
            COLUMNS,
            COLUMN_GUTTER,
        ],
        example: "document.json first --name 'Opening column' --page page-1 --rect-mm 15,20,80,110,2 --story article",
    },
    Command {
        verb: "set-story-frame",
        action: "set_frame",
        arguments: &[FRAME],
        flags: &[
            LABEL,
            PAGE,
            RECT,
            FIRST_BASELINE,
            BASELINE_MINIMUM,
            LINE_SPACING,
            COLUMNS,
            COLUMN_GUTTER,
        ],
        example: "document.json first --rect-mm 15,20,80,120,2",
    },
    Command {
        verb: "remove-story-frame",
        action: "remove_frame",
        arguments: &[FRAME],
        flags: &[],
        example: "document.json first",
    },
    Command {
        verb: "attach-story-frame",
        action: "attach_frame",
        arguments: &[("story", "story-id"), FRAME],
        flags: &[],
        example: "document.json article continuation",
    },
    Command {
        verb: "link-story-frame",
        action: "link_frame",
        arguments: &[
            ("from", "linked-story-frame-id"),
            ("to", "unlinked-frame-id"),
        ],
        flags: &[],
        example: "document.json first continuation",
    },
    Command {
        verb: "unlink-story-frame",
        action: "unlink_frame",
        arguments: &[FRAME],
        flags: &[],
        example: "document.json continuation",
    },
    Command {
        verb: "move-story-frame",
        action: "move_frame",
        arguments: &[FRAME, ("position", "one-based-thread-position")],
        flags: &[],
        example: "document.json continuation 1",
    },
];

pub(crate) fn help() -> Value {
    json!({
        "commands":COMMANDS.iter().map(|command|command.verb).collect::<Vec<_>>(),
        "workflow":"Add a manuscript, place a story frame on a publication page, then link empty continuation frames. Frame geometry is in millimeters; sizes are in CSS pixels. Empty frames may remain unlinked. Moving or removing a frame, unlinking it, and changing page order retain the original manuscript.",
        "wrapping":"Text flows at whitespace and hard line breaks using the chosen embedded font. Oversized unbroken words and unsupported glyphs stay in the manuscript. Inspection reports exact unplaced text and visible ranges in Unicode scalar offsets.",
        "proof":"Proof export refuses any overset stories unless --allow-overset true was explicitly provided.",
        "paragraph_styles":"Assign a named style to a one-based paragraph. Omit --style to use the manuscript's default style.",
        "character_formatting":"Set fill and size independently on half-open Unicode scalar ranges. Use --clear-size true or --clear-fill true to inherit the paragraph value. Text replacements inherit formatting from the adjacent saved character.",
        "first_baseline":"Set the first line's baseline relative to the frame's top inset. An optional minimum uses millimeters. Fixed uses that distance directly. Legacy restores the Canvas default.",
        "line_spacing":"Leading advances each baseline by the incoming line's effective leading. Legacy advances by Canvas line boxes. Set --fixed-leading in CSS pixels or use --leading for a type-size multiplier.",
        "character_leading":"Use --fixed-leading in CSS pixels or --auto-leading true for the paragraph's automatic multiplier. Use --clear-leading true to inherit the paragraph's current leading mode.",
        "batch":{"op":"story","edit":{"action":"link_frame","from":"first","to":"continuation"}},
    })
}

pub(super) fn run(
    project: &ProjectFile,
    command: &Command,
    args: &[String],
    mut options: Options<'_>,
    expected: Option<u64>,
) -> Result<Option<Value>> {
    if command.action == "inspect" {
        require_empty(&options)?;
        let snapshot = project.read().map_err(|error| error.to_string())?;
        if expected.is_some_and(|revision| revision != snapshot.revision) {
            return Err(liris::ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        let mut output = snapshot.document.publication_stories()?;
        output["revision"] = json!(snapshot.revision);
        return Ok(Some(output));
    }
    let action = command.action;
    let mut edit = json!({"action":action});
    if action == "attach_frame" {
        edit["story"] = json!(args[0]);
        edit["id"] = json!(args[1]);
    } else if action == "link_frame" {
        edit["from"] = json!(args[0]);
        edit["to"] = json!(args[1]);
    } else {
        edit["id"] = json!(args[0]);
        if action == "move_frame" {
            edit["at"] = json!(
                args[1]
                    .parse::<usize>()
                    .map_err(|_| "invalid frame position")?
            );
        }
        if action == "set_paragraph_style" {
            edit["paragraph"] = json!(
                args[1]
                    .parse::<usize>()
                    .map_err(|_| "invalid paragraph position")?
            );
        }
        if action == "set_story_run" {
            for (key, value) in ["start", "end"].into_iter().zip(&args[1..]) {
                edit[key] = json!(
                    value
                        .parse::<usize>()
                        .map_err(|_| format!("invalid character range {key}"))?
                );
            }
            for key in ["clear-size", "clear-fill", "clear-leading"] {
                if let Some(value) = options.remove(format!("--{key}").as_str()) {
                    let value = value
                        .parse::<bool>()
                        .map_err(|_| format!("--{key} requires true or false"))?;
                    edit[key.replace('-', "_")] = json!(value);
                }
            }
            if let Some(value) = options.remove("--auto-leading")
                && value
                    .parse::<bool>()
                    .map_err(|_| "--auto-leading requires true or false")?
            {
                if options.contains_key("--fixed-leading") {
                    return Err("choose --auto-leading or --fixed-leading".into());
                }
                edit["leading"] = json!("auto");
            }
        }
    }
    for name in ["name", "style", "page", "story", "align", "fill"] {
        if let Some(value) = options.remove(format!("--{name}").as_str()) {
            edit[name] = json!(value);
        }
    }
    for name in ["size", "leading"] {
        if let Some(value) = options.remove(format!("--{name}").as_str()) {
            edit[name] = json!(number(value)?);
        }
    }
    if let Some(leading) = options.remove("--fixed-leading") {
        if action == "set_story_run" {
            edit["leading"] = json!({"fixed":number(leading)?});
        } else {
            edit["fixed_leading"] = json!(number(leading)?);
        }
    }
    if let Some(spacing) = options.remove("--line-spacing") {
        edit["line_spacing"] = json!(spacing);
    }
    if let Some(count) = options.remove("--columns") {
        edit["column_count"] = json!(
            count
                .parse::<usize>()
                .map_err(|_| "--columns requires a positive whole number")?
        );
    }
    if let Some(gutter) = options.remove("--column-gutter-mm") {
        edit["column_gutter_mm"] = json!(number(gutter)?);
    }
    if let Some(font) = options.remove("--font") {
        if font == "bundled" {
            if action == "set_style" {
                edit["use_bundled_font"] = json!(true);
            }
        } else {
            edit["font"] = json!(font);
        }
    }
    if let Some(raw) = options.remove("--rect-mm") {
        edit["rect"] = rect(raw)?;
    }
    let minimum = options
        .remove("--baseline-minimum-mm")
        .map(number)
        .transpose()?;
    match options.remove("--first-baseline") {
        Some("legacy") if minimum.is_none() => {
            if action == "set_frame" {
                edit["clear_first_baseline"] = json!(true);
            }
        }
        Some("legacy") | None if minimum.is_some() => {
            return Err("--baseline-minimum-mm requires an explicit first baseline mode".into());
        }
        Some(mode) => {
            edit["first_baseline"] = json!({"mode":mode,"minimum_mm":minimum.unwrap_or(0.0)});
        }
        None => {}
    }
    match (options.remove("--text"), options.remove("--text-file")) {
        (Some(_), Some(_)) => return Err("choose --text or --text-file".into()),
        (Some(text), None) => edit["text"] = json!(text),
        (None, Some(path)) => edit["text"] = json!(read_text(path)?),
        (None, None) => {}
    }
    require_empty(&options)?;
    let batch = EditBatch::try_from(vec![json!({"op":"story","edit":edit})])
        .map_err(|error| error.to_string())?;
    let saved = project
        .update(expected, ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":saved.revision,"action":command.verb}),
    ))
}

pub(crate) fn warn_overset(document: &liris::Document, board: &str) -> Result<()> {
    if let Some(overflow) = document.publication_overflow(board)? {
        crate::diagnostic(
            json!({"warning":"page output omits overset content","overset_stories":overflow.stories,
                "overset_characters":overflow.characters,"overset_table_rows":overflow.table_rows,
                "overset_table_cells":overflow.table_cells}),
        );
    }
    Ok(())
}

fn require_empty(options: &Options<'_>) -> Result<()> {
    if let Some(flag) = options.keys().next() {
        return Err(format!("unexpected story option {flag:?}"));
    }
    Ok(())
}

pub(super) fn rect(raw: &str) -> Result<Value> {
    let values = raw.split(',').map(number).collect::<Result<Vec<_>>>()?;
    let [x, y, width, height, padding @ ..] = values.as_slice() else {
        return Err("--rect-mm requires x,y,width,height[,padding]".into());
    };
    if padding.len() > 1 {
        return Err("--rect-mm accepts at most one padding value".into());
    }
    Ok(
        json!({"x_mm":x,"y_mm":y,"width_mm":width,"height_mm":height,"padding_mm":padding.first().copied().unwrap_or(0.0)}),
    )
}

fn number(raw: &str) -> Result<f64> {
    raw.parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("invalid story number {raw:?}"))
}

fn read_text(path: &str) -> Result<String> {
    const LIMIT: u64 = 4 * 8192;
    let reader: Box<dyn Read> = if path == "-" {
        Box::new(io::stdin().lock())
    } else {
        let file = File::open(path).map_err(|error| error.to_string())?;
        if !file
            .metadata()
            .map_err(|error| error.to_string())?
            .is_file()
        {
            return Err("story input must be a regular file or stdin".into());
        }
        Box::new(file)
    };
    let mut data = Vec::new();
    reader
        .take(LIMIT + 1)
        .read_to_end(&mut data)
        .map_err(|error| error.to_string())?;
    if data.len() as u64 > LIMIT {
        return Err("story input exceeds 32 KiB".into());
    }
    String::from_utf8(data)
        .map(|text| text.replace("\r\n", "\n"))
        .map_err(|_| "story input must be UTF-8".into())
}
