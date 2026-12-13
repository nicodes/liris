use crate::Result;

pub(super) const VERBS: &[&str] = &[
    "new",
    "import",
    "create",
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
    "set-timeline",
    "set-key",
    "remove-key",
    "sample",
    "apply",
    "undo",
    "redo",
    "export",
    "render",
    "describe",
    "help",
];

pub(super) const MAX_FPS: u32 = 240;
pub(super) const MAX_FRAMES: u32 = 1_000_000;
pub(super) const BATCH_EXAMPLE: &str = r#"[{"op":"set_timeline","fps":12,"frames":24},{"op":"set_key","id":"badge","frame":3,"x":8,"y":12,"opacity":1},{"op":"set_key","id":"badge","frame":15,"x":104,"y":60,"opacity":0.25}]"#;

pub(super) fn frame_number(value: &str) -> Result<u32> {
    value
        .parse::<u32>()
        .ok()
        .filter(|_| value.bytes().all(|byte| byte.is_ascii_digit()))
        .ok_or_else(|| "Expected a zero-based integer frame".into())
}
