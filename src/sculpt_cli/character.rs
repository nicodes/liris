//! Short commands for characters and their films: add motion, show a moment, hang things
//! on bones, and share a camera with another project.
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

use liris::{ClipPlacement, Document, EditBatch, ProjectEdit, ProjectFile, Snapshot};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "add-clips",
    "pose",
    "attach",
    "play",
    "render-frames",
    "copy-camera",
];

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
        "play" => (
            "CLIP|--stop [--object ID] [--frame N] [--from SECONDS|PERCENT%] [--speed N] [--repeat] [--blend SECONDS] [--if-revision N]",
            vec![argument("clip", "clip-name", false)],
            vec![
                option("stop", "flag", false),
                object(),
                option("frame", "zero-based-timeline-frame", false),
                option("from", "seconds-or-percent-of-the-clip", false),
                option("speed", "number-from-0.01-to-100", false),
                option("repeat", "flag", false),
                option("blend", "seconds-from-0-to-60", false),
                revision(),
            ],
            "Plays a clip on the timeline from a frame, 0 without --frame. The clip goes on until the next clip of that character starts. At its end it keeps the last moment, or starts again with --repeat. --speed 0.5 is slow motion. --blend 0.2 moves the character over from the clip before in 0.2 seconds, while both clips run. Without it, the character jumps if the clips do not meet in the same pose. A project without a timeline gets one of 30 frames per second that is as long as the clip. Each later clip makes that timeline longer, until set-timeline gives it another length. The answer has clip_ends_at_frame and timeline_frames. --stop removes all clips of the character from the timeline. Before the first clip, the character shows the first moment of that clip.",
            json!([
                "liris sculpt play hero.json Slash",
                "liris sculpt play hero.json Idle --frame 24 --repeat --blend 0.2"
            ]),
        ),
        "copy-camera" => (
            "SOURCE.json NAME [--as NEW_NAME] [--if-revision N]",
            vec![
                argument("source", "project-file", true),
                argument("name", "exact-camera-name", true),
            ],
            vec![option("as", "camera-name", false), revision()],
            "Gives a project the same view as another project, for example a hero with a transparent background and the set behind it. The camera comes over in units of the scene, as --from, --look-at and --fov of set-camera, and it shows the same place also if the two scenes have different sizes. Its keys come with it. Keys in radii become one key for each frame. If the project has no timeline and the camera has keys, it gets the timeline of the source. A camera with the same name is replaced, so run the command again after a change. Only a perspective camera can be copied.",
            json!([
                "liris sculpt copy-camera hero.json set.json Close",
                "liris sculpt render hero.json hero.png --camera Close --view ink"
            ]),
        ),
        "render-frames" => (
            "MOVIE.mov|DIRECTORY [--first N] [--last N] [RENDER OPTION VALUE]...",
            vec![argument("output", "new-mov-file-or-directory", true)],
            vec![
                option("first", "zero-based-timeline-frame", false),
                option("last", "zero-based-timeline-frame", false),
            ],
            "Renders each frame of the timeline. A name that ends in .mov gives one ProRes 4444 movie with alpha, of any length. It needs FFmpeg. Any other name gives a new directory with one PNG for each frame. It takes every option of render, except --frame and --lighting. The background is transparent, so the pictures can go over other pictures. The answer has the command that puts them into a Video project: place-recording for a movie, place-sequence for a directory. A sequence is stored inside the project and is only for short clips. Use path-sequence for path-traced pictures.",
            json!([
                "liris sculpt render-frames hero.json slash.mov --view ink --width 1080 --height 1080",
                "liris video place-recording film.json hero slash.mov --start 0"
            ]),
        ),
        _ => return None,
    };
    let arguments = [vec![argument("project", "project-file", true)], arguments].concat();
    // attach calls it --to, and the others --object.
    let takes_object = syntax.contains("[--object ID]") || syntax.contains("[--to ID]");
    let mut description = json!({
        "verb":verb,"syntax":format!("liris sculpt {verb} PROJECT {syntax}"),
        "arguments":arguments,"options":options,"behavior":behavior,"examples":examples,
    });
    if takes_object {
        description["object_default"] = json!(
            "Leave the object out if only one object in the scene has a skeleton. Objects that hang from another object, such as a lamp in a hand, do not count."
        );
    }
    Some(description)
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
    let wrong = || format!("A moment takes seconds or a percentage such as 40%, not {text:?}");
    let number = |text: &str| text.trim().parse::<f64>().map_err(|_| wrong());
    let seconds = match text.strip_suffix('%') {
        Some(part) => number(part)? / 100.0 * length,
        None => number(text)?,
    };
    if !(0.0..=length).contains(&seconds) {
        return Err(format!(
            "The clip runs from 0 to {length} seconds, and {text} is outside it"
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

fn frame(flags: &Flags<'_>, name: &str) -> Result<Option<u32>> {
    flags
        .get(name)
        .map(|value| {
            value
                .parse()
                .map_err(|_| format!("{name} takes a frame number from 0, not {value:?}"))
        })
        .transpose()
}

/// The frame at which a clip that plays `seconds` of itself ends.
fn clip_end(start: u32, seconds: f64, speed: f64, rate: f64) -> u32 {
    start.saturating_add((seconds / speed.max(0.01) * rate).ceil() as u32)
}

/// The length that `play` gives a timeline for the clips that it has.
fn clips_frames(document: &Document, rate: f64) -> Result<u32> {
    let mut frames = 0;
    let tracks = document
        .sculpt_animation()
        .map(|animation| &animation.clips);
    for (object, keys) in tracks.into_iter().flatten() {
        let (clips, _) = document.sculpt_clips(object)?;
        for key in keys {
            let length = clips.iter().find(|clip| clip.name == key.clip);
            let seconds = length.map_or(0.0, |clip| clip.seconds) - key.from;
            let end = clip_end(key.frame, seconds, key.speed, rate);
            frames = frames.max(end.saturating_add(1).max(2));
        }
    }
    Ok(frames)
}

fn play(
    file: &ProjectFile,
    snapshot: &Snapshot,
    clip: Option<&str>,
    flags: &Flags<'_>,
) -> Result<Value> {
    let document = &snapshot.document;
    let object = document.sculpt_rigged_object(flags.get("--object"))?;
    let Some(clip) = clip else {
        let saved = save(
            file,
            snapshot.revision,
            json!({"op":"sculpt_animation","edit":{"operations":[
                {"action":"clear_clip_track","object":object}]}}),
        )?;
        return Ok(json!({"action":"play","object":object,"clips":[],"revision":saved.revision}));
    };
    let start = frame(flags, "--frame")?.unwrap_or(0);
    let speed = match flags.get("--speed") {
        Some(text) => crate::finite_number(text, "--speed")?,
        None => 1.0,
    };
    let blend = match flags.get("--blend") {
        Some(text) => crate::finite_number(text, "--blend")?,
        None => 0.0,
    };
    let length = document
        .sculpt_clips(&object)?
        .0
        .iter()
        .find(|saved| saved.name == clip)
        .map(|saved| saved.seconds);
    // The edit itself refuses an unknown clip and lists the known ones.
    let known = length.unwrap_or(0.0);
    let from = match (flags.get("--from"), length) {
        (Some(text), Some(length)) => moment(text, length)?,
        _ => 0.0,
    };
    let mut operations = Vec::new();
    let rate = document.timeline_fps().unwrap_or(30.0);
    let end = clip_end(start, known - from, speed, rate);
    let needed = end.saturating_add(1).max(2);
    // The timeline grows with the clips, until somebody chooses another length.
    let current = document.timeline_frames();
    let follows = match current {
        Some(frames) => frames == clips_frames(document, rate)?,
        None => true,
    };
    if follows && current.is_none_or(|frames| frames < needed) {
        operations.push(json!({"op":"set_timeline","fps":rate,"frames":needed}));
    } else if let Some(frames) = current.filter(|frames| start >= *frames)
        && length.is_some()
    {
        return Err(format!(
            "--frame {start} is after the last frame of the timeline, {}. To make it longer, use liris sculpt set-timeline {} {}",
            frames - 1,
            file.path().display(),
            document.timeline_options(needed).unwrap_or_default()
        ));
    }
    operations.push(json!({"op":"sculpt_animation","edit":{"operations":[{
        "action":"set_clip_key","object":object,"key":{"frame":start,"clip":clip,
        "from":from,"speed":speed,"repeat":flags.has("--repeat"),"blend":blend}}]}}));
    let batch = EditBatch::try_from(operations).map_err(|error| error.to_string())?;
    let saved = file
        .update(Some(snapshot.revision), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    let clips = saved
        .document
        .sculpt_animation()
        .and_then(|animation| animation.clips.get(&object));
    Ok(json!({
        "action":"play","object":object,"clips":clips,
        "clip_ends_at_frame":end,
        "timeline_frames":saved.document.timeline_frames(),"clock":saved.document.timeline_clock(),"revision":saved.revision,
    }))
}

fn copy_camera(
    file: &ProjectFile,
    snapshot: &Snapshot,
    source: &str,
    camera: &str,
    name: &str,
) -> Result<Value> {
    let source = ProjectFile::new(source)
        .read()
        .map_err(|error| format!("{source}: {error}"))?
        .document;
    let copy = source.copy_sculpt_camera(camera, name)?;
    let mut operations = Vec::new();
    if copy["edit"]["keys"]
        .as_array()
        .is_some_and(|keys| !keys.is_empty())
    {
        let [from, to] = [&source, &snapshot.document].map(Document::timeline_clock);
        match to {
            None => operations.push(json!({"op":"set_timeline",
                "fps":from.map(|clock| f64::from(clock.numerator) / f64::from(clock.denominator)),
                "frames":source.timeline_frames()})),
            Some(_) if to == from => {}
            Some(_) => {
                return Err("The camera has keys, and the two timelines have different frame rates. Give both projects the same one with set-timeline.".into());
            }
        }
    }
    operations.push(copy);
    let batch = EditBatch::try_from(operations).map_err(|error| error.to_string())?;
    let saved = file
        .update(Some(snapshot.revision), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    let cameras = saved.document.sculpt_cameras();
    let camera = cameras["cameras"]
        .as_array()
        .and_then(|cameras| cameras.iter().find(|saved| saved["name"] == name));
    Ok(json!({"action":"copy-camera","camera":camera,"revision":saved.revision}))
}

fn render_frames(path: &str, args: &[String]) -> Result<Value> {
    let [output, rest @ ..] = args else {
        return Err("Name a new .mov file or a new directory for the frames".into());
    };
    if !rest.len().is_multiple_of(2) {
        return Err("Each option of render-frames needs a value".into());
    }
    let (own, render): (Vec<_>, Vec<_>) = rest
        .chunks_exact(2)
        .partition(|pair| matches!(pair[0].as_str(), "--first" | "--last"));
    let own = own.concat();
    let flags = Flags::read("render-frames", &own, &["--first", "--last"], &[])?;
    let pairs = || {
        render
            .iter()
            .map(|pair| (pair[0].trim_start_matches("--"), pair[1].as_str()))
    };
    if let Some((name, _)) = pairs().find(|(name, _)| matches!(*name, "frame" | "lighting")) {
        return Err(format!(
            "render-frames does not take --{name}. Use --first and --last for the frames, and path-sequence for named lighting."
        ));
    }
    let mut options = super::render_options(pairs())?;
    if !pairs().any(|(name, _)| name == "background") {
        options.background = "transparent".into();
    }
    let snapshot = ProjectFile::new(path)
        .read()
        .map_err(|error| error.to_string())?;
    let clock = snapshot
        .document
        .timeline_clock()
        .ok_or("The project has no timeline. Play a clip, or use set-timeline first.")?;
    let count = snapshot.document.timeline_frames().unwrap_or(1);
    let first = frame(&flags, "--first")?.unwrap_or(0);
    let last = frame(&flags, "--last")?.unwrap_or(count - 1);
    if first > last || last >= count {
        return Err(format!(
            "The timeline has the frames 0 to {}. Choose --first and --last from them.",
            count - 1
        ));
    }
    let target = Path::new(output);
    let movie = target
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("mov"));
    let (bytes, place) = if movie {
        let bytes = snapshot.write_sculpt_movie(target, first, last, &options);
        (bytes, "place-recording")
    } else {
        let bytes = snapshot.write_sculpt_frames(target, first, last, &options);
        (bytes, "place-sequence")
    };
    let bytes = bytes.map_err(|error| error.to_string())?;
    Ok(json!({
        "output":output,"first":first,"last":last,"frames":last - first + 1,
        "width":options.width,"height":options.height,"view":options.view,"bytes":bytes,
        "fps":[clock.numerator,clock.denominator],"revision":snapshot.revision,
        "next":format!("liris video {place} FILM.json LAYER {output} --start 0"),
    }))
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
    if verb == "render-frames" {
        return render_frames(path, rest).map(Some);
    }
    let (subject, rest) = match (verb, rest) {
        ("pose", _) => ("", rest),
        ("play", [flag, ..]) if flag.starts_with("--") => ("", rest),
        (_, [subject, rest @ ..]) if !subject.starts_with("--") => (subject.as_str(), rest),
        _ => return Err(usage()),
    };
    let (camera, rest) = match (verb, rest) {
        ("copy-camera", [camera, rest @ ..]) if !camera.starts_with("--") => {
            (camera.as_str(), rest)
        }
        ("copy-camera", _) => return Err(usage()),
        _ => ("", rest),
    };
    let flags = match verb {
        "copy-camera" => Flags::read(verb, rest, &["--as", "--if-revision"], &[])?,
        "add-clips" => Flags::read(verb, rest, &["--object", "--if-revision"], &[])?,
        "pose" => Flags::read(
            verb,
            rest,
            &["--object", "--clip", "--at", "--if-revision"],
            &["--rest"],
        )?,
        "play" => Flags::read(
            verb,
            rest,
            &[
                "--object",
                "--frame",
                "--from",
                "--speed",
                "--blend",
                "--if-revision",
            ],
            &["--stop", "--repeat"],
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
    if verb == "play" {
        let clip = (!subject.is_empty()).then_some(subject);
        if clip.is_some() == flags.has("--stop") {
            return Err(usage());
        }
        return play(&file, &snapshot, clip, &flags).map(Some);
    }
    if verb == "copy-camera" {
        let name = flags.get("--as").unwrap_or(camera);
        return copy_camera(&file, &snapshot, subject, camera, name).map(Some);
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
