use liris::{
    EditBatch, MULTICAM_MAX_ANGLES, MULTICAM_MAX_CUTS, MULTICAM_MAX_PIXELS, ProjectEdit,
    ProjectError, ProjectFile,
};
use serde_json::{Value, json};

use crate::{Result, argument, finite_number, option};

pub(crate) const VERBS: &[&str] = &[
    "read-multicam",
    "create-multicam",
    "switch-angle",
    "remove-multicam-cut",
    "set-multicam-angle",
    "set-multicam-grade",
    "set-multicam-audio",
    "set-multicam-range",
    "remove-multicam",
    "preview-flatten-multicam",
    "flatten-multicam",
];

type Field = (&'static str, &'static str, bool);
const RANGE: &[Field] = &[("start", "frame", true), ("end", "frame", true)];

struct Command {
    action: &'static str,
    positional: &'static [(&'static str, &'static str)],
    flags: &'static [Field],
    example: &'static str,
    detail: &'static str,
}

fn command(verb: &str) -> Command {
    let (action, positional, flags, example, detail) = match verb {
        "read-multicam" => (
            "read",
            &[][..],
            &[][..],
            "",
            "Read the saved program range, camera offsets, cut frames, grades and nominated recorder.",
        ),
        "create-multicam" => (
            "create",
            &[("id", "layer-id")][..],
            &[
                ("start", "frame", true),
                ("end", "frame", true),
                ("angle", "layer-id[:signed-frame-offset] (repeatable)", true),
                ("audio", "clip-id", false),
                ("name", "string", false),
            ][..],
            "program --start 4 --end 50 --angle west:3 --angle east:6 --audio recorder",
            "Create the program and temporarily hide its original picture sources. The first angle covers the initial cut. Add switches in the same apply batch when cameras need different ranges.",
        ),
        "switch-angle" => (
            "switch",
            &[("frame", "frame"), ("angle", "layer-id")][..],
            &[][..],
            "15 east",
            "Insert or replace a cut at an exact timeline frame, keeping the nominated recorder unchanged.",
        ),
        "remove-multicam-cut" => (
            "remove_cut",
            &[("frame", "frame")][..],
            &[][..],
            "15",
            "Remove a cut and extend the preceding angle through the resulting interval.",
        ),
        "set-multicam-angle" => (
            "set_angle",
            &[("angle", "layer-id")][..],
            &[
                ("layer", "layer-id", false),
                ("offset", "signed-frame-offset", false),
                ("name", "string", false),
            ][..],
            "east --offset 6 --name 'East bank'",
            "Rename an angle, replace its source layer, or change its source frame at program start. An angle may start outside its media when unselected.",
        ),
        "set-multicam-grade" => (
            "set_grade",
            &[][..],
            &[
                ("angle", "layer-id", false),
                ("frame", "frame", false),
                ("exposure", "stops -4..4", false),
                ("contrast", "-100..100", false),
                ("saturation", "0..200", false),
            ][..],
            "--frame 15 --exposure 0.5 --contrast -12 --saturation 55",
            "Replace an angle grade or a cut grade. Choose one angle ID or a cut's exact starting frame. Omitted values are neutral.",
        ),
        "set-multicam-audio" => (
            "set_audio",
            &[("audio", "clip-id|none")][..],
            &[][..],
            "recorder",
            "Nominate one already-placed unlinked clip that covers the whole program. The ordinary mixer plays it once. Use none to clear the nomination.",
        ),
        "set-multicam-range" => (
            "set_range",
            &[][..],
            RANGE,
            "--start 7 --end 48",
            "Trim or extend the program. Retained cuts keep their synchronization and visible source frames.",
        ),
        "preview-flatten-multicam" => (
            "preview_flatten",
            &[][..],
            &[][..],
            "--if-revision 8",
            "Review native cuts, exact source frames, recorder sound and the bounded number of graded source frames and handles.",
        ),
        "flatten-multicam" => (
            "flatten",
            &[][..],
            &[][..],
            "--if-revision 8",
            "Replace the multicam output with ordinary timed clips as one guarded Undo. Keep original angles hidden and retain recorder sound, source handles and output stacking. Grades become baked PNG footage.",
        ),
        "remove-multicam" => (
            "remove",
            &[][..],
            &[][..],
            "",
            "Remove the program and restore its source layers' original visibility. Audio stays in the mixer.",
        ),
        _ => unreachable!("multicam verb"),
    };
    Command {
        action,
        positional,
        flags,
        example,
        detail,
    }
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let command = command(verb);
    let mut syntax = format!("liris video {verb} PROJECT");
    let mut arguments = vec![argument("project", "project-file", true)];
    for &(position, kind) in command.positional {
        syntax.push(' ');
        syntax.push_str(&position.to_ascii_uppercase());
        arguments.push(argument(position, kind, true));
    }
    let mut flags = vec![option(
        "if-revision",
        "nonnegative-integer",
        command.action == "flatten",
    )];
    for &(name, kind, required) in command.flags {
        let text = format!("--{name} {}", name.to_ascii_uppercase());
        syntax.push(' ');
        syntax.push_str(&if required { text } else { format!("[{text}]") });
        if name == "angle" && command.action == "create" {
            syntax.push_str("...");
            flags.push(json!({
                "name":"--angle","type":"layer-id[:signed-frame-offset]","required":true,
                "repeatable":true,"minimum_count":2,"maximum_count":MULTICAM_MAX_ANGLES,
            }));
        } else {
            flags.push(option(name, kind, required));
        }
    }
    syntax.push_str(if command.action == "flatten" {
        " --if-revision N"
    } else {
        " [--if-revision N]"
    });
    Some(json!({
        "verb":verb,"syntax":syntax,"arguments":arguments,"options":flags,
        "examples":[format!("liris video {verb} edit.json {}",command.example).trim_end()],
        "scope":command.detail,
        "limits":{"programs":1,"angles":MULTICAM_MAX_ANGLES,"cuts":MULTICAM_MAX_CUTS,"pixels_per_frame":MULTICAM_MAX_PIXELS},
        "time":"Timeline frames are zero-based with an exclusive end. Each angle offset gives a source-frame index at the program start.",
        "grade":"8-bit SDR, sRGB input, linear-light exposure and contrast around 18% gray, Rec.709 luma saturation. Apply angle grade before cut grade. Exposure 0, contrast 0 and saturation 100 are neutral.",
        "exchange":"Rendered frames and movie delivery include angle choices and grades. Editable OTIO, FCPXML and vector Lottie refuse a multicam program.",
        "batch":{"op":"edit_multicam","edit":{"kind":"switch","frame":15,"angle":"east"}},
    }))
}

pub(crate) fn run(verb: &str, project: &ProjectFile, args: &[String]) -> Result<Option<Value>> {
    let command = command(verb);
    let count = command.positional.len();
    if args.len() < count || !(args.len() - count).is_multiple_of(2) {
        return Err(format!(
            "Invalid arguments. Run liris video describe {verb}"
        ));
    }
    let mut payload = json!({"kind":command.action});
    if command.action == "set_grade" {
        payload["grade"] = json!({});
    }
    let mut angles = Vec::new();
    let mut revision = None;
    for (&(name, kind), value) in command.positional.iter().zip(args) {
        payload[name] = field(name, kind, value)?;
    }
    for pair in args[count..].chunks_exact(2) {
        let flag = pair[0]
            .strip_prefix("--")
            .ok_or("Expected named multicam option")?;
        let value = &pair[1];
        if flag == "if-revision" {
            let new_revision = value.parse::<u64>().map_err(|_| "Invalid revision")?;
            if revision.replace(new_revision).is_some() {
                return Err("Repeated --if-revision".into());
            }
            continue;
        }
        let &(_, kind, _) = command
            .flags
            .iter()
            .find(|&&(name, _, _)| flag == name)
            .ok_or_else(|| format!("Unknown {verb} option --{flag}"))?;
        if command.action == "create" && flag == "angle" {
            let (layer, offset) = value.split_once(':').unwrap_or((value, "0"));
            angles.push(json!({"layer":layer,"offset":offset.parse::<i32>().map_err(|_|"Invalid angle offset")?}));
            continue;
        }
        let target = if matches!(flag, "exposure" | "contrast" | "saturation") {
            &mut payload["grade"]
        } else {
            &mut payload
        };
        if target.get(flag).is_some() {
            return Err(format!("Repeated --{flag}"));
        }
        target[flag] = field(flag, kind, value)?;
    }
    if command.action == "create" {
        payload["angles"] = json!(angles);
    }
    for &(name, _, required) in command.flags {
        if required && name != "angle" && payload.get(name).is_none() {
            return Err(format!("Missing --{name}"));
        }
    }
    if command.action == "flatten" {
        let revision = revision.ok_or("Flatten multicam requires --if-revision")?;
        let saved = project
            .update(Some(revision), ProjectEdit::FlattenMulticam)
            .map_err(|error| error.to_string())?;
        return Ok(Some(
            json!({"action":verb,"revision":saved.revision,"multicam":null}),
        ));
    }
    let saved = if matches!(command.action, "read" | "preview_flatten") {
        let snapshot = project.read().map_err(|error| error.to_string())?;
        if revision.is_some_and(|expected| expected != snapshot.revision) {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        if command.action == "preview_flatten" {
            let report = snapshot.document.preview_multicam_flatten()?;
            return Ok(Some(
                json!({"action":verb,"revision":snapshot.revision,"plan":report}),
            ));
        }
        snapshot
    } else {
        let batch = EditBatch::try_from(vec![json!({"op":"edit_multicam","edit":payload})])
            .map_err(|error| error.to_string())?;
        project
            .update(revision, ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
    };
    Ok(Some(
        json!({"action":verb,"revision":saved.revision,"multicam":saved.document.inspect_multicam()}),
    ))
}

fn field(name: &str, kind: &str, value: &str) -> Result<Value> {
    Ok(match kind {
        "frame" => json!(
            value
                .parse::<u32>()
                .map_err(|_| format!("{name} requires a nonnegative frame number"))?
        ),
        "signed-frame-offset" => json!(value.parse::<i32>().map_err(|_| "Invalid camera offset")?),
        _ if matches!(name, "exposure" | "contrast" | "saturation") => {
            json!(finite_number(value, name)?)
        }
        "clip-id|none" if value == "none" => Value::Null,
        _ => json!(value),
    })
}
