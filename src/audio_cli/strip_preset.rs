use std::{fs::File, io::Read};

use liris::{Document, EditBatch, ProjectEdit, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

const MAX_PRESET_BYTES: u64 = 8192;
pub(crate) const VERBS: &[&str] = &[
    "export-mix-strip",
    "inspect-mix-strip",
    "preview-mix-strip",
    "apply-mix-strip",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let mut arguments = Vec::new();
    let mut options = Vec::new();
    let mut example = format!("liris audio {verb}");
    let mut syntax = example.clone();
    if !VERBS.contains(&verb) {
        return None;
    }
    if verb != "inspect-mix-strip" {
        arguments.push(argument("project", "project-file", true));
        arguments.push(argument("track", "mixer-channel-id", true));
        options.push(option("if-revision", "nonnegative-integer", true));
        example.push_str(" session.json audio:audio-1");
        syntax.push_str(" PROJECT TRACK");
    }
    if verb != "export-mix-strip" {
        arguments.push(argument("preset", "local-json-file", true));
        example.push_str(" strip.json");
        syntax.push_str(" PRESET.json");
    }
    if verb != "inspect-mix-strip" {
        example.push_str(" --if-revision 2");
        syntax.push_str(" --if-revision N");
    }
    if verb == "export-mix-strip" {
        example.push_str(" > strip.json");
    }
    Some(json!({
        "verb":verb,
        "syntax":syntax,
        "arguments":arguments,
        "options":options,
        "examples":[example],
        "preset":"Portable version 1 JSON with static gain, pan, low-pass, echo and ordered built-in inserts. Export writes JSON to standard output.",
        "scope":"Apply keeps channel identity, clips, output, sends, mute, solo, automation and destination sidechain. A source with sidechain cannot be exported.",
        "limit_bytes":MAX_PRESET_BYTES,
    }))
}

fn read_preset(path: &str) -> Result<Value> {
    if !std::fs::metadata(path)
        .map_err(|err| err.to_string())?
        .is_file()
    {
        return Err("Provide a local regular mixer strip JSON file".into());
    }
    let file = File::open(path).map_err(|err| err.to_string())?;
    let mut bytes = Vec::new();
    file.take(MAX_PRESET_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| err.to_string())?;
    if bytes.len() as u64 > MAX_PRESET_BYTES {
        return Err(format!(
            "mixer strip preset exceeds {MAX_PRESET_BYTES} bytes"
        ));
    }
    let preset = serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
    Document::inspect_mix_strip(preset)
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    if verb == "inspect-mix-strip" {
        let [preset] = args else {
            return Err("Provide one mixer strip JSON file".into());
        };
        return read_preset(preset).map(Some);
    }
    let (project, track, flags, preset) = match (verb, args) {
        ("export-mix-strip", [project, track, flags @ ..]) => (project, track, flags, None),
        (_, [project, track, preset, flags @ ..]) => (project, track, flags, Some(preset)),
        _ => return Err("Provide project, track, and preset where applicable".into()),
    };
    let [flag, revision] = flags else {
        return Err("Specify --if-revision N".into());
    };
    if flag != "--if-revision" {
        return Err("Specify --if-revision N".into());
    }
    let revision: u64 = revision.parse().map_err(|_| "Invalid revision")?;
    let file = ProjectFile::new(project);
    let snapshot = file.read().map_err(|err| err.to_string())?;
    if snapshot.revision != revision {
        return Err(liris::ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let Some(preset_path) = preset else {
        return snapshot.document.export_mix_strip(track).map(Some);
    };
    let preset = read_preset(preset_path)?;
    let change = json!({"op":"apply_mix_strip","track":track,"preset":preset});
    let mut preview = snapshot.document.preview_edit(change.clone())?;
    let revision = if verb == "apply-mix-strip" && preview["changes"] != json!([]) {
        let batch = EditBatch::try_from(vec![change]).map_err(|err| err.to_string())?;
        file.update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|err| err.to_string())?
            .revision
    } else {
        revision
    };
    preview["revision"] = json!(revision);
    Ok(Some(preview))
}
