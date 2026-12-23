//! Short commands for characters: add motion, show a moment, and hang things on bones.
use std::{
    fs::File,
    io::{self, Read},
};

use liris::{ClipPlacement, Document, EditBatch, ProjectEdit, ProjectFile, Snapshot};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["add-clips", "pose", "attach"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let revision = || option("if-revision", "nonnegative-integer", false);
    let object = || option("object", "sculpt-object-id", false);
    let (syntax, arguments, options, behavior, examples) = match verb {
        "add-clips" => (
            "SOURCE.glb|- [--object ID] [--if-revision N]",
            vec![argument("source", "glb-file-or-stdin", true)],
            vec![object(), revision()],
            "Gives a character the animation clips of a GLB file. The file can hold only clips, with no mesh. Tracks and bones match by name. A clip with a name that the character already has replaces that clip. The answer lists the clips, and the names that have no bone. import and place keep the clips of their own file without this command.",
            json!(["liris sculpt add-clips hero.json sword-moves.glb"]),
        ),
        "pose" => (
            "[--object ID] [--clip NAME --at SECONDS|PERCENT% | --rest] [--if-revision N]",
            vec![],
            vec![
                object(),
                option("clip", "clip-name", false),
                option("at", "seconds-or-percent-of-the-clip", false),
                option("rest", "flag", false),
                revision(),
            ],
            "Shows one moment of a clip on a character. Without --clip and --rest it changes nothing and lists the clips with their lengths. --at takes seconds, or a part of the clip such as 40%, and starts at 0 without it. --clip alone can be left out to move inside the clip that is shown. --rest goes back to the rest pose. Renders and exports use the pose. Bone poses from edit-rig are added to it.",
            json!([
                "liris sculpt pose hero.json",
                "liris sculpt pose hero.json --clip Slash --at 40%"
            ]),
        ),
        "attach" => (
            "OBJECT|MODEL --bone NAME [--to ID] [--keep-world] [--if-revision N]",
            vec![argument("child", "sculpt-object-id-or-model-name", true)],
            vec![
                option("bone", "bone-name-or-id", true),
                option("to", "sculpt-object-id", false),
                option("keep-world", "flag", false),
                revision(),
            ],
            "Hangs an object on a bone, such as a sword on a hand. The object follows every pose. A model with several parts, such as blade and handle, has the name of its file: use that name to hang all parts together. In read-scene this name is the collection. The origin goes to the bone and the transform counts from there. Change it with edit-scene transform. --keep-world leaves the objects where they are now. Use edit-scene reparent with a null parent to take an object off. read-rig lists the bones.",
            json!([
                "liris sculpt place hero.json sword.glb",
                "liris sculpt attach hero.json sword --bone hand.R"
            ]),
        ),
        _ => return None,
    };
    let arguments = [vec![argument("project", "project-file", true)], arguments].concat();
    Some(json!({
        "verb":verb,"syntax":format!("liris sculpt {verb} PROJECT {syntax}"),
        "arguments":arguments,"options":options,"behavior":behavior,"examples":examples,
        "object_default":"Leave the object out if only one object in the scene has a skeleton. Objects that hang from another object, such as a lamp in a hand, do not count.",
    }))
}

struct Flags<'a> {
    values: Vec<(&'a str, Option<&'a str>)>,
}

impl<'a> Flags<'a> {
    fn read(verb: &str, args: &'a [String], valued: &[&str], plain: &[&str]) -> Result<Self> {
        let mut values: Vec<(&str, Option<&str>)> = Vec::new();
        let mut args = args.iter().map(String::as_str);
        while let Some(name) = args.next() {
            let help = || format!("Run liris sculpt describe {verb}.");
            let value = if plain.contains(&name) {
                None
            } else if valued.contains(&name) {
                let value = args
                    .next()
                    .ok_or_else(|| format!("{name} needs a value. {}", help()))?;
                Some(value)
            } else {
                return Err(format!("{verb} does not know {name:?}. {}", help()));
            };
            if values.iter().any(|(saved, _)| *saved == name) {
                return Err(format!("Use {name} one time. {}", help()));
            }
            values.push((name, value));
        }
        Ok(Self { values })
    }

    fn has(&self, name: &str) -> bool {
        self.values.iter().any(|(saved, _)| *saved == name)
    }

    fn get(&self, name: &str) -> Option<&'a str> {
        self.values
            .iter()
            .find(|(saved, _)| *saved == name)
            .and_then(|(_, value)| *value)
    }
}

/// Seconds, or a part of the clip such as `40%`.
fn moment(text: &str, length: f64) -> Result<f64> {
    let wrong = || format!("--at takes seconds or a percentage such as 40%, not {text:?}");
    let number = |text: &str| text.trim().parse::<f64>().map_err(|_| wrong());
    let seconds = match text.strip_suffix('%') {
        Some(part) => number(part)? / 100.0 * length,
        None => number(text)?,
    };
    if !(0.0..=length).contains(&seconds) {
        return Err(format!(
            "The clip runs from 0 to {length} seconds, and --at {text} is outside it"
        ));
    }
    Ok(seconds)
}

fn read_model(source: &str) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let limit = liris::GLB_MAX_BYTES as u64 + 1;
    let read = if source == "-" {
        io::stdin().lock().take(limit).read_to_end(&mut bytes)
    } else {
        File::open(source).and_then(|file| file.take(limit).read_to_end(&mut bytes))
    };
    read.map_err(|error| format!("{source}: {error}"))?;
    Ok(bytes)
}

fn save(
    file: &ProjectFile,
    revision: u64,
    operation: Value,
) -> std::result::Result<Snapshot, String> {
    let batch = EditBatch::try_from(vec![operation]).map_err(|error| error.to_string())?;
    file.update(Some(revision), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())
}

/// What a character shows now, with all its clips.
fn state(document: &Document, object: &str) -> Result<Value> {
    let (clips, shown) = document.sculpt_clips(object)?;
    let clips: Vec<_> = clips
        .iter()
        .map(|clip| json!({"name":clip.name,"seconds":clip.seconds}))
        .collect();
    Ok(json!({"object":object,"shown":shown,"clips":clips}))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let usage = || {
        let syntax = describe(verb).map(|help| help["syntax"].clone());
        format!(
            "Expected {}",
            syntax.unwrap_or_default().as_str().unwrap_or_default()
        )
    };
    let [path, rest @ ..] = args else {
        return Err(usage());
    };
    let (subject, rest) = match (verb, rest) {
        ("pose", _) => ("", rest),
        (_, [subject, rest @ ..]) if !subject.starts_with("--") => (subject.as_str(), rest),
        _ => return Err(usage()),
    };
    let flags = match verb {
        "add-clips" => Flags::read(verb, rest, &["--object", "--if-revision"], &[])?,
        "pose" => Flags::read(
            verb,
            rest,
            &["--object", "--clip", "--at", "--if-revision"],
            &["--rest"],
        )?,
        _ => Flags::read(
            verb,
            rest,
            &["--bone", "--to", "--if-revision"],
            &["--keep-world"],
        )?,
    };
    let file = ProjectFile::new(path);
    let mut snapshot = file.read().map_err(|error| error.to_string())?;
    let revision = snapshot.revision;
    if let Some(expected) = flags.get("--if-revision") {
        let expected: u64 = expected
            .parse()
            .map_err(|_| "--if-revision takes a whole number".to_string())?;
        if expected != revision {
            return Err(liris::ProjectError::Conflict {
                current_revision: revision,
            }
            .to_string());
        }
    }
    let document = &mut snapshot.document;
    match verb {
        "add-clips" => {
            let clips = ClipPlacement::new(&read_model(subject)?)?;
            let added = document.add_sculpt_clips(flags.get("--object"), &clips)?;
            let edit = ProjectEdit::AddClips(added.object.clone(), Box::new(clips));
            let saved = file
                .update(Some(revision), edit)
                .map_err(|error| error.to_string())?;
            let mut result = json!(added);
            result["action"] = json!(verb);
            result["revision"] = json!(saved.revision);
            Ok(Some(result))
        }
        "pose" => {
            let object = document.sculpt_rigged_object(flags.get("--object"))?;
            let [clip, at] = [flags.get("--clip"), flags.get("--at")];
            let operations = if flags.has("--rest") {
                if clip.is_some() || at.is_some() {
                    return Err("Use --rest without --clip and --at".into());
                }
                json!([{"action":"clear_clip"},{"action":"clear_pose"}])
            } else if clip.is_none() && at.is_none() {
                let mut result = state(document, &object)?;
                result["revision"] = json!(revision);
                return Ok(Some(result));
            } else {
                let (clips, shown) = document.sculpt_clips(&object)?;
                let name = clip
                    .or(shown.map(|shown| shown.clip.as_str()))
                    .ok_or("Name a clip with --clip, because no clip is shown now")?;
                let length = clips
                    .iter()
                    .find(|clip| clip.name == name)
                    .map(|clip| clip.seconds);
                // The edit itself refuses an unknown clip and lists the known ones.
                let seconds = match (at, length) {
                    (Some(at), Some(length)) => moment(at, length)?,
                    _ => 0.0,
                };
                json!([{"action":"set_clip","clip":name,"seconds":seconds}])
            };
            let asset = document.sculpt_base_asset(&object)?;
            let saved = save(
                &file,
                revision,
                json!({"op":"sculpt_rig","edit":{
                    "object":object,"expected_asset":asset,"operations":operations}}),
            )?;
            let (_, shown) = saved.document.sculpt_clips(&object)?;
            Ok(Some(json!({
                "action":verb,"object":object,"shown":shown,"revision":saved.revision,
            })))
        }
        _ => {
            let bone = flags
                .get("--bone")
                .ok_or("Name the bone with --bone. read-rig lists the bones.")?;
            let parts = document.sculpt_model_parts(subject)?;
            let parent = document.sculpt_rigged_object_beside(flags.get("--to"), &parts)?;
            let operations: Vec<_> = parts
                .iter()
                .map(|id| {
                    json!({"action":"reparent","id":id,"parent":parent,"bone":bone,
                        "keep_world":flags.has("--keep-world")})
                })
                .collect();
            let saved = save(
                &file,
                revision,
                json!({"op":"sculpt_scene","edit":{"operations":operations}}),
            )?;
            let scene = saved.document.inspect_sculpt_scene()?;
            let attached = || {
                scene
                    .objects
                    .iter()
                    .filter(|item| parts.contains(&item.id.into()))
            };
            let objects: Vec<_> = attached()
                .map(|object| json!({"id":object.id,"local":object.local}))
                .collect();
            let first = attached().next();
            let mut result = json!({
                "action":verb,"objects":objects,"parent":parent,
                "bone":first.and_then(|object| object.bone),"revision":saved.revision,
            });
            // One part of a model alone is rarely meant, so say what stays behind.
            if let Some(model) = first.and_then(|object| object.collection)
                && model != subject
            {
                let left: Vec<_> = saved
                    .document
                    .sculpt_model_parts(model)?
                    .into_iter()
                    .filter(|id| {
                        let place = |id: &str| {
                            let object = scene.objects.iter().find(|object| object.id == id);
                            object.map(|object| (object.parent, object.bone))
                        };
                        place(id) != place(subject)
                    })
                    .collect();
                if !left.is_empty() {
                    result["not_attached"] = json!(left);
                    result["hint"] = json!(format!(
                        "{subject:?} is a part of the model {model:?}. Use the name of the model to attach all its parts."
                    ));
                }
            }
            Ok(Some(result))
        }
    }
}
