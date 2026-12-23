//! Describes the operations of an edit batch by asking their parser.
//!
//! The parser names the fields that it expects when a value is wrong. So this
//! description has no second list that can differ from the parser.

use std::sync::OnceLock;

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{Change, audio::SequenceEdit};

/// A name that no operation, field or value has.
const WRONG: &str = "?";
const MAX_DEPTH: usize = 8;
const MAX_FIELDS: usize = 64;

/// The operations for sounds, next to those of the sequencer.
const AUDIO: &[&str] = &[
    "place_clip",
    "set_clip",
    "move_clip",
    "trim_clip",
    "split_clip",
    "fade_clip",
    "remove_clip",
    "edit_clip_gain",
    "render_clip_gain",
    "repeat_audio_clip",
    "heal_audio_clip",
    "consolidate_clips",
    "punch_audio_range",
    "apply_waveform_sync",
    "print_audio_track",
    "split_audio_track_mono",
    "set_beat_sample",
    "add_track",
    "set_track",
    "remove_track",
    "move_to_track",
    "save_audio_tracks",
    "set_mix_track",
    "apply_mix_strip",
    "add_mix_bus",
    "remove_mix_bus",
    "write_mix_range",
    "thin_mix_automation",
    "transfer_mix_automation",
    "set_timeline",
    "edit_timeline_marker",
];

/// Names of the sequencer operations.
pub(crate) fn sequence_operations() -> &'static [String] {
    static NAMES: OnceLock<Vec<String>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let error = SequenceEdit::deserialize(json!({"op":WRONG})).err();
        expected(&error.map(|error| error.to_string()).unwrap_or_default())
    })
}

/// Names of the operations that change sounds, patterns and the mix.
pub fn audio_operations() -> Vec<&'static str> {
    sequence_operations()
        .iter()
        .map(String::as_str)
        .chain(AUDIO.iter().copied())
        .collect()
}

fn operations() -> &'static [String] {
    static NAMES: OnceLock<Vec<String>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let error = Change::deserialize(json!({"op":WRONG})).err();
        let mut names = expected(&error.map(|error| error.to_string()).unwrap_or_default());
        names.extend_from_slice(sequence_operations());
        names
    })
}

/// Fields, types and a valid example of one operation of an edit batch.
pub fn describe_operation(name: &str) -> Result<Value, String> {
    if !operations().iter().any(|known| known == name) {
        return Err(unknown_operation(name));
    }
    let mut schema = object(
        &|mut fields: Value| {
            fields["op"] = json!(name);
            fields
        },
        None,
        &[],
        0,
    );
    let mut example = schema["example"].take();
    example["op"] = json!(name);
    schema["example"] = example;
    schema["op"] = json!(name);
    Ok(schema)
}

/// Reads an operation of a batch without using it.
pub fn check_operation(value: &Value) -> Result<(), String> {
    Change::parse_all(value).try_for_each(|change| match change {
        Ok(_) => Ok(()),
        Err(error) => Err(error.to_string()),
    })
}

/// Whether a batch knows this operation.
pub fn is_operation(name: &str) -> bool {
    operations().iter().any(|known| known == name)
}

pub(crate) fn unknown_operation(name: &str) -> String {
    let mut names: Vec<_> = operations()
        .iter()
        .map(|known| (difference(name, known), known.as_str()))
        .collect();
    names.sort_unstable();
    let closest: Vec<_> = names.iter().take(3).map(|(_, name)| *name).collect();
    format!(
        "unknown operation {name:?}. The closest are {}. Describe one with liris WORKSPACE describe OPERATION",
        closest.join(", ")
    )
}

/// The number of changed letters. A shared word brings two names together.
fn difference(wanted: &str, known: &str) -> usize {
    let wanted = wanted.replace('-', "_");
    let mut row: Vec<_> = (0..=known.len()).collect();
    for (line, a) in wanted.bytes().enumerate() {
        let mut corner = row[0];
        row[0] = line + 1;
        for (column, b) in known.bytes().enumerate() {
            let replaced = corner + usize::from(a != b);
            corner = row[column + 1];
            row[column + 1] = replaced.min(corner + 1).min(row[column] + 1);
        }
    }
    let shared = wanted
        .split('_')
        .filter(|word| known.split('_').any(|other| other == *word))
        .count();
    (10 + row[known.len()]).saturating_sub(3 * shared)
}

/// The names in the last part of an error, such as "expected `a` or `b`".
fn expected(error: &str) -> Vec<String> {
    error
        .split_once("expected ")
        .map_or("", |(_, names)| names)
        .split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

type Build<'a> = &'a dyn Fn(Value) -> Value;

fn refusal(build: Build, value: Value) -> Option<String> {
    Change::parse(&build(value))
        .err()
        .map(|error| error.to_string())
}

fn has_wrong(error: &str, kind: &str) -> bool {
    error.starts_with(&format!("unknown {kind} `{WRONG}`"))
}

/// Description and example of the value that `build` puts in its place.
///
/// `outer` has the fields of the objects around it. The parser can name one of
/// them as missing when this value is complete.
fn shape(build: Build, name: &str, outer: &[String], depth: usize) -> (Value, Value) {
    if depth > MAX_DEPTH {
        return (json!("object"), json!({}));
    }
    let Some(error) = refusal(build, json!({WRONG:0})) else {
        return (json!("any"), json!({}));
    };
    if has_wrong(&error, "field") {
        return split(object(build, None, outer, depth));
    }
    if has_wrong(&error, "variant") {
        let values = expected(&error);
        let first = values.first().cloned().unwrap_or_default();
        return (json!(values.join("|")), json!(first));
    }
    if let Some(tag) = missing(&error).filter(|tag| !outer.iter().any(|field| field == tag)) {
        let kinds = refusal(build, json!({tag:WRONG}))
            .filter(|error| has_wrong(error, "variant"))
            .map(|error| expected(&error))
            .unwrap_or_default();
        if kinds.is_empty() {
            return split(object(build, None, outer, depth));
        }
        let mut choices = Map::new();
        let mut example = Value::Null;
        for kind in kinds {
            let (choice, sample) = split(object(build, Some((tag, &kind)), outer, depth));
            if example.is_null() {
                example = sample;
            }
            choices.insert(kind, choice);
        }
        return (json!({"choose_by":tag,"choices":choices}), example);
    }
    let Some((_, wanted)) = error
        .strip_prefix("invalid type: map, ")
        .and_then(|error| error.split_once("expected "))
    else {
        // A value of several types only says that no type fits.
        let choices: Vec<_> = [("number", json!(1)), ("string", json!(name))]
            .into_iter()
            .filter(|(_, value)| {
                refusal(build, value.clone()).is_none_or(|error| missing(&error).is_some())
            })
            .collect();
        let names: Vec<_> = choices.iter().map(|(name, _)| *name).collect();
        let sample = choices.first().map(|(_, value)| value.clone());
        return if names.is_empty() {
            (json!(error), Value::Null)
        } else {
            (json!(names.join("|")), sample.unwrap_or_default())
        };
    };
    match wanted {
        "a boolean" => (json!("true|false"), json!(true)),
        "f64" | "f32" => (json!("number"), json!(1)),
        "a string" | "a borrowed string" => (
            json!("string"),
            json!(match name {
                "voice" => "keys",
                "color" | "fill" | "stroke" => "#ffcc00",
                _ => name,
            }),
        ),
        _ if wanted.starts_with('u') || wanted.starts_with('i') => (json!("integer"), json!(1)),
        _ if wanted.contains("sequence")
            || wanted.contains("array")
            || wanted.contains("tuple") =>
        {
            let (item, sample) = shape(&|value| build(json!([value])), name, outer, depth + 1);
            // A list with a fixed length gives its length when it is wrong.
            let length = wanted
                .rsplit(' ')
                .next()
                .and_then(|length| length.parse::<usize>().ok())
                .filter(|length| *length <= 16);
            match length {
                Some(length) => (
                    json!({"list_of":item,"length":length}),
                    json!(vec![sample; length]),
                ),
                None => (json!({"list_of":item}), json!([sample])),
            }
        }
        _ => (json!(wanted), Value::Null),
    }
}

fn split(mut object: Value) -> (Value, Value) {
    let example = object["example"].take();
    if let Some(fields) = object.as_object_mut() {
        fields.remove("example");
    }
    (object, example)
}

fn missing(error: &str) -> Option<&str> {
    error.strip_prefix("missing field `")?.split('`').next()
}

/// `fixed` is the field that chooses between kinds of one object.
fn object(build: Build, fixed: Option<(&str, &str)>, outer: &[String], depth: usize) -> Value {
    let base = fixed.map_or_else(|| json!({}), |(tag, kind)| json!({tag:kind}));
    let with = |name: &str, value: Value| {
        let mut fields = base.clone();
        fields[name] = value;
        build(fields)
    };
    let known = refusal(&|value| with(WRONG, value), json!(0))
        .filter(|error| has_wrong(error, "field"))
        .map(|error| expected(&error))
        .unwrap_or_default();
    let names = [outer, &known].concat();
    let mut fields = Map::new();
    let mut samples = Map::new();
    let mut add = |name: &str| {
        let (field, sample) = shape(&|value| with(name, value), name, &names, depth + 1);
        fields.insert(name.into(), field);
        samples.insert(name.into(), sample);
    };
    for name in known.iter().take(MAX_FIELDS) {
        if fixed.is_none_or(|(tag, _)| tag != name) {
            add(name);
        }
    }
    let mut example = base.clone();
    let mut required = Vec::new();
    while let Some(error) = refusal(build, example.clone())
        && let Some(name) = missing(&error)
        && example.get(name).is_none()
        && (known.iter().any(|field| field == name) || !outer.iter().any(|field| field == name))
        && required.len() < MAX_FIELDS
    {
        if !samples.contains_key(name) {
            let (field, sample) = shape(&|value| with(name, value), name, &names, depth + 1);
            fields.insert(name.into(), field);
            samples.insert(name.into(), sample);
        }
        example[name] = samples[name].clone();
        required.push(name.to_owned());
    }
    json!({"required":required,"fields":fields,"example":example})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_audio_operation_has_an_example_that_the_parser_accepts() {
        for name in audio_operations() {
            let description = describe_operation(name).unwrap();
            assert_eq!(description["op"], name);
            if let Err(error) = Change::parse(&description["example"]) {
                panic!("{name}: {error}\n{description:#}");
            }
        }
    }

    #[test]
    fn a_description_shows_nested_fields_lists_and_choices() {
        let synth = describe_operation("set_beat_synth").unwrap();
        assert_eq!(synth["required"], json!(["voice", "synth"]));
        assert_eq!(synth["fields"]["synth"]["fields"]["gain"], "number");
        let waveform = synth["fields"]["synth"]["fields"]["waveform"].as_str();
        assert!(waveform.unwrap().contains("|triangle"), "{synth:#}");
        let note = describe_operation("add_note").unwrap();
        assert_eq!(note["fields"]["start"], "integer");
        assert_eq!(note["fields"]["cents"], "number");
        let mix = describe_operation("set_mix_track").unwrap().to_string();
        assert!(
            mix.contains("compressor") && mix.contains("pre_delay_ms"),
            "{mix}"
        );
    }

    #[test]
    fn a_wrong_name_gives_three_close_names() {
        for (wrong, right) in [
            ("add_mixer_bus", "add_mix_bus"),
            ("set-beat-synth", "set_beat_synth"),
            ("note_add", "add_note"),
        ] {
            let error = Change::parse(&json!({"op":wrong}))
                .err()
                .unwrap()
                .to_string();
            assert!(error.contains(right) && error.len() < 200, "{error}");
        }
    }
}
