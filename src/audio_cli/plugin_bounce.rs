use std::{collections::BTreeMap, fs::OpenOptions, io::Read, path::Path};

use liris::{
    ProjectEdit, ProjectError, ProjectFile,
    plugin_bounce::{PLUGIN_BOUNCE_MAX_PACKAGE, PLUGIN_BOUNCE_MAX_WAV, PreparedPluginBounce},
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "plugin-bounce-tracks",
    "export-plugin-bounce",
    "inspect-plugin-bounce",
    "import-plugin-bounce",
    "process-plugin-bounce",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if verb == "process-plugin-bounce" {
        return Some(super::offline_clap::describe());
    }
    let take = || {
        vec![
            argument("request", "external-bounce-request-zip", true),
            argument("take", "stereo-wav-file", true),
        ]
    };
    let take_options = || {
        vec![
            option("id", "new-audio-clip-id", true),
            option("plugin", "path-free-plugin-label", true),
        ]
    };
    let (syntax, example, files, mut options) = match verb {
        "plugin-bounce-tracks" => (
            "PROJECT --if-revision N",
            "session.json --if-revision 2",
            vec![],
            vec![],
        ),
        "export-plugin-bounce" => (
            "PROJECT OUTPUT.zip|- --track ID --from START --to END --if-revision N",
            "session.json request.zip --track audio-1 --from 0 --to 24000 --if-revision 2",
            vec![argument("output", "new-request-zip-or-stdout", true)],
            vec![
                option("track", "audio-track-id", true),
                option("from", "inclusive-sample-frame", true),
                option("to", "exclusive-sample-frame", true),
            ],
        ),
        "inspect-plugin-bounce" => (
            "PROJECT REQUEST.zip TAKE.wav --id ID --plugin NAME --if-revision N",
            "session.json request.zip wet.wav --id processed --plugin 'Local gain' --if-revision 2",
            take(),
            take_options(),
        ),
        "import-plugin-bounce" => (
            "PROJECT REQUEST.zip TAKE.wav --id ID --plugin NAME --approve true --if-revision N",
            "session.json request.zip wet.wav --id processed --plugin 'Local gain' --approve true --if-revision 2",
            take(),
            [
                take_options(),
                vec![json!({"name":"--approve","type":"boolean","required":true,"values":[true]})],
            ]
            .concat(),
        ),
        _ => return None,
    };
    options.push(option("if-revision", "nonnegative-integer", true));
    let arguments = [vec![argument("project", "project-file", true)], files].concat();
    Some(json!({
        "verb":verb,"syntax":format!("liris audio {verb} {syntax}"),
        "examples":[format!("liris audio {verb} {example}")],
        "arguments":arguments,"options":options,
        "external_host":"Open input.wav in a trusted external plug-in host you operate offline. Return stereo WAV at the same sample rate and with exactly the original frame count. Liris verifies and embeds a muted alternate take.",
        "range":"Sample frames, start inclusive and end exclusive. The selected isolated track passes through its saved mixer routing. Maximum one million frames.",
        "limits":{"frames":1_000_000,"request_zip_bytes":PLUGIN_BOUNCE_MAX_PACKAGE,"take_wav_bytes":PLUGIN_BOUNCE_MAX_WAV},
    }))
}

pub(crate) fn run(args: &[String]) -> Result<Option<Value>> {
    let [verb, path, args @ ..] = args else {
        return Err("External plug-in bounce requires a project filename".into());
    };
    let file_count = match verb.as_str() {
        "plugin-bounce-tracks" => 0,
        "export-plugin-bounce" => 1,
        _ => 2,
    };
    if args.len() < file_count {
        return Err("External plug-in bounce needs its input or output files".into());
    }
    let (files, args) = args.split_at(file_count);
    let mut pairs = args.chunks_exact(2);
    let mut flags = BTreeMap::new();
    for pair in &mut pairs {
        if flags.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("Duplicate external bounce flag {:?}", pair[0]));
        }
    }
    if !pairs.remainder().is_empty() {
        return Err("External bounce flags require values".into());
    }
    let revision = required(&mut flags, "--if-revision")?
        .parse::<u64>()
        .map_err(|_| "Invalid external bounce revision")?;
    let project = ProjectFile::new(path);
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    match verb.as_str() {
        "plugin-bounce-tracks" => {
            no_leftover(flags)?;
            let mut report = snapshot.document.plugin_bounce_tracks()?;
            report["revision"] = json!(revision);
            Ok(Some(report))
        }
        "export-plugin-bounce" => {
            let track = required(&mut flags, "--track")?;
            let start = frame(&mut flags, "--from")?;
            let end = frame(&mut flags, "--to")?;
            no_leftover(flags)?;
            if files[0] == "-" {
                return crate::write_binary_stdout(
                    &snapshot
                        .document
                        .export_plugin_bounce(revision, track, start, end)?,
                );
            }
            let path = Path::new(&files[0]);
            if !path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
            {
                return Err("External bounce output requires a new .zip file or stdout".into());
            }
            let bytes = snapshot
                .write_plugin_bounce(path, track, start, end)
                .map_err(|error| error.to_string())?;
            Ok(Some(
                json!({"revision":revision,"output":files[0],"bytes":bytes}),
            ))
        }
        "process-plugin-bounce" => {
            super::offline_clap::run(project, snapshot, files, flags).map(Some)
        }
        "inspect-plugin-bounce" | "import-plugin-bounce" => {
            let import = verb == "import-plugin-bounce";
            let approved = import && flags.remove("--approve") == Some("true");
            if import && !approved {
                return Err(
                    "Import requires --approve true for this trusted external return".into(),
                );
            }
            let id = required(&mut flags, "--id")?;
            let plug_in = required(&mut flags, "--plugin")?;
            no_leftover(flags)?;
            let packet = read(&files[0], PLUGIN_BOUNCE_MAX_PACKAGE)?;
            let wet = read(&files[1], PLUGIN_BOUNCE_MAX_WAV)?;
            let take = PreparedPluginBounce::read(&packet, &wet, id, plug_in, revision)?;
            let report = take.inspect(&snapshot.document, revision)?;
            if !import {
                return Ok(Some(report));
            }
            let saved = project
                .update(
                    Some(revision),
                    ProjectEdit::ImportPluginBounce(Box::new(take), approved),
                )
                .map_err(|error| error.to_string())?;
            Ok(Some(json!({"revision":saved.revision,"imported":report})))
        }
        _ => Err("Unknown external plug-in bounce verb".into()),
    }
}

pub(super) fn required<'a>(flags: &mut BTreeMap<&str, &'a str>, key: &str) -> Result<&'a str> {
    flags
        .remove(key)
        .ok_or_else(|| format!("External bounce requires {key}"))
}
fn frame(flags: &mut BTreeMap<&str, &str>, key: &str) -> Result<u32> {
    required(flags, key)?
        .parse()
        .map_err(|_| format!("Invalid sample frame for {key}"))
}
pub(super) fn no_leftover(flags: BTreeMap<&str, &str>) -> Result<()> {
    if let Some(flag) = flags.keys().next() {
        return Err(format!("Unknown external bounce option {flag:?}"));
    }
    Ok(())
}
pub(super) fn read(path: &str, maximum: usize) -> Result<Vec<u8>> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("External bounce inputs must be regular files".into());
    }
    let mut bytes = Vec::new();
    file.take(maximum as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > maximum {
        return Err("External bounce input exceeds its size limit".into());
    }
    Ok(bytes)
}
