use std::{fs, path::Path};

use liris::{Artboard, Snapshot};
use serde_json::{Value, json};

use crate::Result;

pub(super) const VERBS: &[&str] = &[
    "new",
    "import",
    "inspect",
    "boards",
    "add-board",
    "set-board",
    "remove-board",
    "reorder-board",
    "fit-board",
    "align",
    "distribute",
    "add-text",
    "text-on-path",
    "set-text",
    "outline-text",
    "apply",
    "undo",
    "redo",
    "export",
    "render",
    "describe",
    "help",
];

pub(super) const BATCH_EXAMPLE: &str = r#"[{"op":"add_board","id":"cover","name":"Front cover","x":192,"y":0,"width":320.5,"height":200.25},{"op":"reorder_board","id":"cover","index":0}]"#;

pub(super) fn export(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let (target, board) = match args {
        [target] => (target, None),
        [target, flag, board] if flag == "--board" => (target, Some(board)),
        [target, flag, range] if flag == "--range" && target != "-" => {
            return export_range(snapshot, target, range).map(Some);
        }
        [_, flag, _] if flag == "--range" => {
            return Err("A board range requires a new output directory".into());
        }
        _ => {
            return Err(
                "Expected OUTPUT.svg or - with optional --board ID, or DIRECTORY --range 1-3,5"
                    .into(),
            );
        }
    };
    if target == "-" {
        let svg = match board {
            Some(id) => snapshot.document.svg_for_board(id)?,
            None => snapshot.document.svg()?,
        };
        println!("{svg}");
        return Ok(None);
    }
    let path = Path::new(target);
    let bytes = match board {
        Some(id) => snapshot.write_svg_for_board(path, id),
        None => snapshot.write_svg(path),
    }
    .map_err(|error| error.to_string())?;
    let mut output = json!({"revision":snapshot.revision,"output":target,"bytes":bytes});
    if let Some(board) = board {
        output["board"] = json!(board);
    }
    Ok(Some(output))
}

fn export_range(snapshot: &Snapshot, target: &str, range: &str) -> Result<Value> {
    let boards = snapshot.document.artboards();
    let ordinals = board_ordinals(range, boards.len())?;
    let directory = Path::new(target);
    fs::create_dir(directory)
        .map_err(|error| format!("Cannot create {}: {error}", directory.display()))?;
    let output = write_range(snapshot, directory, &boards, &ordinals)?;
    Ok(json!({"revision":snapshot.revision,"output":target,"boards":output}))
}

fn write_range(
    snapshot: &Snapshot,
    directory: &Path,
    boards: &[Artboard],
    ordinals: &[usize],
) -> Result<Vec<Value>> {
    let mut output = Vec::new();
    for ordinal in ordinals {
        let board = &boards[*ordinal - 1];
        let path = directory.join(format!("{ordinal:02}-{}.svg", board.id));
        // The library publishes each file without replacement. A concurrent
        // addition to the claimed directory cannot be overwritten.
        let bytes = snapshot
            .write_svg_for_board(&path, &board.id)
            .map_err(|error| error.to_string())?;
        output.push(json!({"id":board.id,"output":path,"bytes":bytes}));
    }
    Ok(output)
}

fn board_ordinals(range: &str, count: usize) -> Result<Vec<usize>> {
    let ordinal = |part: &str| {
        if part.bytes().all(|byte| byte.is_ascii_digit())
            && let Ok(number) = part.parse::<usize>()
            && (1..=count).contains(&number)
        {
            return Ok(number);
        }
        Err(format!(
            "Board range ordinal {part:?} must be between 1 and {count}"
        ))
    };
    let mut selected = vec![false; count];
    for part in range.split(',') {
        let (first, last) = match part.split_once('-') {
            Some((first, last)) => (ordinal(first)?, ordinal(last)?),
            None => {
                let only = ordinal(part)?;
                (only, only)
            }
        };
        if first > last {
            return Err(format!("Board range {part:?} must be ascending"));
        }
        for (index, selected) in selected.iter_mut().enumerate().take(last).skip(first - 1) {
            if *selected {
                return Err(format!(
                    "Board ordinal {} appears more than once",
                    index + 1
                ));
            }
            *selected = true;
        }
    }
    Ok(selected
        .into_iter()
        .enumerate()
        .filter_map(|(index, selected)| selected.then_some(index + 1))
        .collect())
}
