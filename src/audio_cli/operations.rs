use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{BEAT_SAMPLE_MAX_BYTES, WAV_IMPORT_MAX_BYTES};
use serde_json::{Value, json};

use crate::{Result, Workspace};

/// Whether a name is a batch operation and not a command of this workspace.
/// A command has hyphens, but some names have one word in both.
pub(crate) fn is_only(workspace: Workspace, name: &str) -> bool {
    !workspace.verbs().contains(&name) && liris::is_operation(name)
}

pub(crate) fn describe(workspace: &str, name: &str) -> Result<Value> {
    let mut description = liris::describe_operation(name)?;
    // A person or an agent gives the path of a file, and the program reads it.
    if description["fields"]["audio_data"].is_string() {
        for part in ["fields", "example"] {
            if let Some(part) = description[part].as_object_mut() {
                part.remove("audio_data");
            }
        }
        description["fields"]["path"] = json!("path of a WAV, AIFF or FLAC file");
        description["example"]["path"] = json!("sound.wav");
        if let Some(required) = description["required"].as_array_mut() {
            for name in required {
                if name == "audio_data" {
                    *name = json!("path");
                }
            }
        }
    }
    if description["fields"]["font_data"].is_string() {
        description["fields"]["font_file"] =
            json!("path of a TrueType or OpenType font file, in place of font_data");
    }
    description["usage"] = json!(format!(
        "liris {workspace} apply PROJECT '[{}]'",
        description["example"]
    ));
    description["note"] = json!(
        "The fields come from the parser. It checks ranges when the batch runs, and the error names the range. A batch applies all its operations or none."
    );
    Ok(description)
}

/// Reads the files that sound operations name with `path`.
pub(crate) fn load_files(changes: &mut [Value]) -> Result<()> {
    let count = changes.len();
    for (index, change) in changes.iter_mut().enumerate() {
        let label = liris::change_label(index, count, change);
        let fail = |error: String| {
            let mut errors = liris::BatchErrors::default();
            errors.add(&label, &error);
            errors.into_result().unwrap_err()
        };
        let maximum = match change["op"].as_str() {
            Some("place_clip") => WAV_IMPORT_MAX_BYTES,
            Some("set_beat_sample") => BEAT_SAMPLE_MAX_BYTES,
            _ => continue,
        };
        let Some(fields) = change.as_object_mut() else {
            continue;
        };
        let Some(path) = fields.remove("path") else {
            continue;
        };
        let path = path
            .as_str()
            .filter(|path| *path != "-")
            .ok_or_else(|| fail("path needs the name of a file".into()))?;
        let bytes = super::read_input(path, maximum, false).map_err(fail)?;
        fields.insert("audio_data".into(), json!(STANDARD.encode(bytes)));
    }
    Ok(())
}
