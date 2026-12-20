//! The supported Studio shortcut registry and host-local override validation.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub type ShortcutOverrides = BTreeMap<String, String>;

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ShortcutChange {
    Set { id: String, key: String },
    Reset { id: String },
    ResetAll,
}

#[derive(Serialize)]
struct Entry {
    id: &'static str,
    label: &'static str,
    workspaces: &'static [&'static str],
    target: &'static str,
    default_key: &'static str,
}

macro_rules! draw {
    ($id:literal, $label:literal, $key:literal) => {
        Entry {
            id: concat!("draw.", $id),
            label: $label,
            workspaces: &["draw"],
            target: concat!("tool:", $id),
            default_key: $key,
        }
    };
}
macro_rules! seek {
    ($id:literal, $label:literal, $key:literal) => {
        Entry {
            id: concat!("video.", $id),
            label: $label,
            workspaces: &["video"],
            target: concat!("seek:", $id),
            default_key: $key,
        }
    };
}

const ENTRIES: &[Entry] = &[
    draw!("select", "Select tool", "v"),
    draw!("direct", "Direct selection tool", "a"),
    draw!("pen", "Pen tool", "p"),
    draw!("rectangle", "Rectangle tool", "r"),
    draw!("ellipse", "Ellipse tool", "e"),
    Entry {
        id: "timeline.onion-skin",
        label: "Toggle onion skin",
        workspaces: &["draw", "video"],
        target: "onion",
        default_key: "Alt+Shift+o",
    },
    seek!("back", "Previous frame", "ArrowLeft"),
    seek!("forward", "Next frame", "ArrowRight"),
    seek!("back-5", "Back five frames", "Shift+ArrowLeft"),
    seek!("forward-5", "Forward five frames", "Shift+ArrowRight"),
    seek!("previous-edit", "Previous edit", "ArrowUp"),
    seek!("next-edit", "Next edit", "ArrowDown"),
    seek!(
        "previous-edit-all",
        "Previous edit across tracks",
        "Shift+ArrowUp"
    ),
    seek!(
        "next-edit-all",
        "Next edit across tracks",
        "Shift+ArrowDown"
    ),
    seek!("start", "Timeline start", "Home"),
    seek!("end", "Timeline end", "End"),
    seek!("clip-start", "Selected clip start", "Shift+Home"),
    seek!("clip-end", "Selected clip end", "Shift+End"),
];

fn entry(id: &str) -> Result<&'static Entry, String> {
    ENTRIES
        .iter()
        .find(|entry| entry.id == id)
        .ok_or_else(|| format!("Unknown Studio shortcut {id:?}"))
}

fn key(entry: &Entry, raw: &str) -> Result<String, String> {
    if raw == entry.default_key {
        return Ok(raw.into());
    }
    let (modifier, name) = raw
        .strip_prefix("Shift+")
        .map_or(("", raw), |name| ("Shift+", name));
    if name.len() == 1 && name.as_bytes()[0].is_ascii_alphabetic() {
        let lower = name.to_ascii_lowercase();
        // These keys have fixed controls in the editor or other tools in Video.
        let reserved = if entry.workspaces.contains(&"video") {
            "hbgtzvaper"
        } else {
            "hbgtz"
        };
        if reserved.contains(&lower) {
            return Err(format!(
                "The key {raw:?} is reserved by another Studio control"
            ));
        }
        return Ok(format!("{modifier}{lower}"));
    }
    if entry.target.starts_with("seek:")
        && matches!(
            name,
            "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown" | "Home" | "End"
        )
    {
        return Ok(format!("{modifier}{name}"));
    }
    Err("Use a letter or Shift+letter. Video seeks also accept arrows, Home, and End with optional Shift. Browser modifier combinations are unavailable.".into())
}

pub(super) fn validate(overrides: &ShortcutOverrides) -> Result<(), String> {
    for (id, saved) in overrides {
        if key(entry(id)?, saved)? != *saved {
            return Err(format!("Shortcut {id:?} must use a canonical key"));
        }
    }
    for (i, left) in ENTRIES.iter().enumerate() {
        let effective = overrides
            .get(left.id)
            .map_or(left.default_key, String::as_str);
        for right in &ENTRIES[i + 1..] {
            if left
                .workspaces
                .iter()
                .any(|scope| right.workspaces.contains(scope))
                && effective
                    == overrides
                        .get(right.id)
                        .map_or(right.default_key, String::as_str)
            {
                return Err(format!(
                    "{effective} conflicts with {} and {} in the same workspace",
                    left.label, right.label
                ));
            }
        }
    }
    Ok(())
}

impl ShortcutChange {
    pub(super) fn apply(self, overrides: &mut ShortcutOverrides) -> Result<(), String> {
        match self {
            Self::Set { id, key: raw } => {
                let entry = entry(&id)?;
                let canonical = key(entry, &raw)?;
                if canonical == entry.default_key {
                    overrides.remove(&id);
                } else {
                    overrides.insert(id, canonical);
                }
            }
            Self::Reset { id } => {
                entry(&id)?;
                overrides.remove(&id);
            }
            Self::ResetAll => overrides.clear(),
        }
        validate(overrides)
    }
}

pub fn bindings(overrides: &ShortcutOverrides) -> Vec<Value> {
    ENTRIES
        .iter()
        .map(|entry| {
            let mut row = serde_json::to_value(entry).expect("serializable shortcut registry");
            row["key"] = json!(
                overrides
                    .get(entry.id)
                    .map_or(entry.default_key, String::as_str)
            );
            row
        })
        .collect()
}

pub fn report(revision: u64, overrides: &ShortcutOverrides) -> Value {
    json!({"scope":"shortcuts","revision":revision,"bindings":bindings(overrides)})
}
