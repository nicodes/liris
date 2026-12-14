use serde_json::{Value, json};

use crate::{Result, finite_number};

pub(super) fn option_start(args: &[String]) -> usize {
    args.iter()
        .position(|arg| arg.starts_with("--"))
        .unwrap_or(args.len())
}

pub(super) fn axis_options(distribute: bool) -> (Vec<&'static str>, Vec<&'static str>) {
    let mut horizontal = vec!["left", "center", "right"];
    let mut vertical = vec!["top", "center", "bottom"];
    if distribute {
        horizontal.push("gap");
        vertical.push("gap");
    }
    (horizontal, vertical)
}

pub(super) fn parse(verb: &str, args: &[String]) -> Result<Value> {
    let (ids, flags) = args.split_at(option_start(args));
    let distribute = verb == "distribute";
    if !flags.len().is_multiple_of(2) {
        return Err("Expected a value for each arrangement option".into());
    }
    let (horizontal, vertical) = axis_options(distribute);
    let mut change = json!({"ids":ids});
    for pair in flags.chunks_exact(2) {
        let flag = pair[0].as_str();
        let value = pair[1].as_str();
        let field = match flag {
            "--horizontal" if horizontal.contains(&value) => "horizontal",
            "--vertical" if vertical.contains(&value) => "vertical",
            "--horizontal" => {
                return Err(format!("Expected --horizontal {}", horizontal.join("|")));
            }
            "--vertical" => return Err(format!("Expected --vertical {}", vertical.join("|"))),
            "--board" => "board",
            "--key" => "key",
            "--spacing" if distribute => "spacing",
            _ => return Err(format!("Unknown option {flag:?} for {verb}")),
        };
        if !change[field].is_null() {
            return Err(format!("Duplicate option {flag}"));
        }
        change[field] = if field == "spacing" {
            json!(finite_number(value, flag)?)
        } else {
            json!(value)
        };
    }
    if change["horizontal"].is_null() && change["vertical"].is_null() {
        return Err("Specify --horizontal, --vertical, or both".into());
    }
    let board = !change["board"].is_null();
    let key = !change["key"].is_null();
    let spacing = !change["spacing"].is_null();
    if board && key {
        return Err("Choose either --board or --key".into());
    }
    if distribute && key != spacing {
        return Err(
            "Distributing with --key requires --spacing, and --spacing requires --key".into(),
        );
    }
    let minimum = match (distribute, board, key) {
        (false, true, _) => 1,
        (true, false, false) => 3,
        _ => 2,
    };
    if ids.len() < minimum {
        return Err(format!(
            "{verb} requires at least {minimum} item ID(s) for this target"
        ));
    }
    Ok(change)
}
