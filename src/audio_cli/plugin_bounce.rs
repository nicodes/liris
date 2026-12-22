use std::{collections::BTreeMap, fs::OpenOptions, io::Read, path::Path};

use liris::{
    ProjectEdit, ProjectError, ProjectFile,
    plugin_bounce::{
        PLUGIN_AUTOMATION_MAX_BYTES, PLUGIN_BOUNCE_MAX_PACKAGE, PLUGIN_BOUNCE_MAX_WAV,
        PluginAutomation, PluginAutomationTransfer, PreparedPluginBounce, ReviewedPluginBounce,
        write_plugin_bounce_package,
    },
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "plugin-bounce-tracks",
    "export-plugin-bounce",
    "read-plugin-automation",
    "edit-plugin-automation",
    "preview-plugin-automation-transfer",
    "transfer-plugin-automation",
    "inspect-plugin-bounce",
    "audition-plugin-bounce",
    "render-plugin-audition",
    "import-plugin-bounce",
    "process-plugin-bounce",
    "discover-plugin-parameters",
    "review-clap-editor",
    "interact-clap-editor",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    use super::offline_clap::editor::{self, INTERACT, REVIEW};
    if matches!(verb, REVIEW | INTERACT) {
        return Some(editor::describe(verb == INTERACT));
    }
    if matches!(verb, "process-plugin-bounce" | "discover-plugin-parameters") {
        return Some(super::offline_clap::describe(
            verb == "discover-plugin-parameters",
        ));
    }
    if matches!(
        verb,
        "preview-plugin-automation-transfer" | "transfer-plugin-automation"
    ) {
        let write = verb == "transfer-plugin-automation";
        let output = if write { " OUTPUT.zip|-" } else { "" };
        let review = if write { " --review DIGEST" } else { "" };
        let mut arguments = vec![
            argument("project", "project-file", true),
            argument("request", "bounce-request-zip", true),
        ];
        let mut options = vec![
            option("approved-plugin", "local-approved-effect-json", true),
            option("if-revision", "nonnegative-integer", true),
        ];
        if write {
            arguments.push(argument("output", "new-request-zip-or-stdout", true));
            options.push(option("review", "preview-review-digest", true));
        }
        arguments.push(argument("edit", "plugin-automation-transfer-json", true));
        let edit = json!({"action":"copy","parameter":7,"from":12,"to":40,"at":100});
        return Some(json!({
            "verb":verb,"syntax":format!("liris audio {verb} PROJECT REQUEST.zip{output} EDIT_JSON --approved-plugin FILE.json --if-revision N{review}"),
            "examples":[format!("liris audio {verb} session.json request.zip{} '{edit}' --approved-plugin approved.json --if-revision 2{}",
                if write {" adjusted.zip"} else {""},if write {" --review \"$review\""} else {""})],
            "arguments":arguments,"options":options,"edit":edit,
            "behavior":"Moves or copies one pinned native parameter over disjoint half-open ranges in one request. Offset zero is the start of the request WAV. Preview lists displaced events and restoration points. Replace existing destination events only with replace:true.",
            "limits":"Requires known saved values at or before each start. Move additionally needs a known value strictly before its source start. Apply writes a new ZIP with unchanged dry WAV and project. It never reads or executes the plug-in binary. A later render still requires its separate existing execution approval. Event restoration does not guarantee a processor's internal DSP state."
        }));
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
            "PROJECT OUTPUT.zip|- --track ID --from START --to END --if-revision N [--automation FILE.json]",
            "session.json request.zip --track audio-1 --from 0 --to 24000 --if-revision 2",
            vec![argument("output", "new-request-zip-or-stdout", true)],
            vec![
                option("track", "audio-track-id", true),
                option("from", "inclusive-sample-frame", true),
                option("to", "exclusive-sample-frame", true),
                option("automation", "versioned-plugin-automation-json", false),
            ],
        ),
        "read-plugin-automation" => (
            "PROJECT REQUEST.zip --if-revision N",
            "session.json request.zip --if-revision 2",
            vec![argument("request", "external-bounce-request-zip", true)],
            vec![],
        ),
        "edit-plugin-automation" => (
            "PROJECT REQUEST.zip OUTPUT.zip|- --if-revision N (--automation FILE.json | --clear true)",
            "session.json request.zip revised.zip --if-revision 2 --automation gain.json",
            vec![
                argument("request", "external-bounce-request-zip", true),
                argument("output", "new-request-zip-or-stdout", true),
            ],
            vec![
                option("automation", "versioned-plugin-automation-json", false),
                json!({"name":"--clear","type":"boolean","required":false,"values":[true]}),
            ],
        ),
        "render-plugin-audition" => (
            "PROJECT REQUEST.zip --approved-plugin FILE.json --execute true --if-revision N [--from OFFSET] [--to OFFSET] [--output json|dry|processed]",
            "session.json request.zip --approved-plugin approved-effect.json --execute true --if-revision 2 --from 1024 --to 4096",
            vec![argument("request", "external-bounce-request-zip", true)],
            vec![
                option("approved-plugin", "local-approved-effect-json", true),
                json!({"name":"--execute","type":"boolean","required":true,"values":[true]}),
                option("from", "inclusive-sample-offset-in-request", false),
                option("to", "exclusive-sample-offset-in-request", false),
                json!({"name":"--output","type":"string","required":false,"values":["json","dry","processed"]}),
            ],
        ),
        "audition-plugin-bounce" => (
            "PROJECT REQUEST.zip TAKE.wav --if-revision N [--from OFFSET] [--to OFFSET] [--output json|dry|processed]",
            "session.json request.zip wet.wav --if-revision 2 --from 1024 --to 4096",
            take(),
            vec![
                option("from", "inclusive-sample-offset-in-request", false),
                option("to", "exclusive-sample-offset-in-request", false),
                json!({"name":"--output","type":"string","required":false,"values":["json","dry","processed"]}),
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
    let mut report = json!({
        "verb":verb,"syntax":format!("liris audio {verb} {syntax}"),
        "examples":[format!("liris audio {verb} {example}")],
        "arguments":arguments,"options":options,
        "external_host":"Open input.wav in a trusted external plug-in host you operate offline. Return stereo WAV at the same sample rate and with exactly the original frame count. Liris verifies and embeds a muted alternate take.",
        "range":"Sample frames, start inclusive and end exclusive. The selected isolated track passes through its saved mixer routing. Maximum one million frames.",
        "automation":{
            "version":1,"formats":["clap","vst3"],"max_points":512,
            "example":{"version":1,"format":"clap","effect":"org.example.gain","plugin_sha256":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","points":[{"sample":0,"parameter":1,"value":0.5}]},
            "points":"Native numeric parameter IDs, sorted by sample then parameter. Samples are relative to the bounce start. CLAP uses plain values; VST3 uses normalized values and uppercase class IDs."
        },
        "limits":{"frames":1_000_000,"request_zip_bytes":PLUGIN_BOUNCE_MAX_PACKAGE,"take_wav_bytes":PLUGIN_BOUNCE_MAX_WAV},
    });
    if verb == "audition-plugin-bounce" {
        report["external_host"] = json!(
            "Supply a completed canonical stereo 32-bit float WAV with the same 44.1 or 48 kHz rate and frame count as input.wav."
        );
        report["audition"] = json!({
            "window":"Offsets start at zero in the verified request; end is exclusive. Defaults to up to four seconds from --from, which defaults to zero.",
            "output":"JSON reports sample rate, channels and timing. dry and processed write a canonical stereo float32 WAV to stdout. The command reads the completed return WAV without launching a plug-in.",
        });
    }
    if verb == "render-plugin-audition" {
        report["external_host"] = json!(
            "Executes one explicitly approved effect in the existing isolated offline worker, then returns a window from the completed render."
        );
        report["platform"] =
            json!("x86-64 GNU/Linux with the supported Bubblewrap and glibc runtime paths");
        report["approval"] = json!({
            "version":1,"label":"Local gain","format":"clap","path":"/absolute/path/gain.clap",
            "effect":"org.example.gain","sha256":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        });
        report["window"] = json!(
            "Request-relative sample offsets; end is exclusive. Defaults to up to four seconds from --from. Use --output dry or processed for stereo float WAV on stdout. JSON reports rate, channels and offsets."
        );
    }
    Some(report)
}

pub(crate) fn run(args: &[String]) -> Result<Option<Value>> {
    use super::offline_clap::editor::{self, INTERACT, REVIEW};
    if let [verb, flags @ ..] = args {
        match verb.as_str() {
            "discover-plugin-parameters" => return super::offline_clap::discover(flags).map(Some),
            REVIEW | INTERACT => return editor::run(flags, verb == INTERACT).map(Some),
            _ => {}
        }
    }
    let [verb, path, args @ ..] = args else {
        return Err("External plug-in bounce requires a project filename".into());
    };
    let file_count = match verb.as_str() {
        "plugin-bounce-tracks" => 0,
        "export-plugin-bounce" | "read-plugin-automation" | "render-plugin-audition" => 1,
        "transfer-plugin-automation" => 3,
        _ => 2,
    };
    if args.len() < file_count {
        return Err("External plug-in bounce needs its input or output files".into());
    }
    let (files, args) = args.split_at(file_count);
    let mut flags = flags(args)?;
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
            let automation = read_automation(flags.remove("--automation"))?;
            no_leftover(flags)?;
            let bytes = snapshot
                .document
                .export_plugin_bounce_with_automation(revision, track, start, end, automation)?;
            write_package(&files[0], revision, &bytes)
        }
        "read-plugin-automation" | "edit-plugin-automation" => {
            let reviewed = ReviewedPluginBounce::read(
                &read(&files[0], PLUGIN_BOUNCE_MAX_PACKAGE)?,
                &snapshot.document,
                revision,
            )?;
            if verb == "read-plugin-automation" {
                no_leftover(flags)?;
                return Ok(Some(json!({
                    "revision":revision,"frames":reviewed.audio().2,"automation":reviewed.automation(),
                })));
            }
            let automation = match (flags.remove("--automation"), flags.remove("--clear")) {
                (Some(path), None) => read_automation(Some(path))?,
                (None, Some("true")) => None,
                _ => return Err("Choose --automation FILE.json or --clear true".into()),
            };
            no_leftover(flags)?;
            let bytes = reviewed.with_automation(automation)?;
            write_package(&files[1], revision, &bytes)
        }
        "preview-plugin-automation-transfer" | "transfer-plugin-automation" => {
            let apply = verb == "transfer-plugin-automation";
            let review = apply
                .then(|| required(&mut flags, "--review"))
                .transpose()?;
            let approved = super::offline_clap::approved::ApprovedEffect::read(required(
                &mut flags,
                "--approved-plugin",
            )?)?;
            no_leftover(flags)?;
            let input = files.last().expect("validated transfer arguments");
            if input.len() > 1024 {
                return Err("Plug-in transfer edit exceeds 1024 bytes".into());
            }
            let edit: PluginAutomationTransfer = serde_json::from_str(input)
                .map_err(|error| format!("Invalid plug-in transfer edit: {error}"))?;
            let reviewed = ReviewedPluginBounce::read(
                &read(&files[0], PLUGIN_BOUNCE_MAX_PACKAGE)?,
                &snapshot.document,
                revision,
            )?;
            approved.verify_automation(&reviewed)?;
            let plan = reviewed.preview_automation_transfer(&edit)?;
            let updated = review
                .map(|token| reviewed.transfer_automation(&edit, token))
                .transpose()?;
            let current = project.read().map_err(|error| error.to_string())?;
            if current.revision != revision {
                return Err(ProjectError::Conflict {
                    current_revision: current.revision,
                }
                .to_string());
            }
            if let Some(bytes) = updated {
                return write_package(&files[1], revision, &bytes);
            }
            Ok(Some(plan))
        }
        "process-plugin-bounce" => {
            super::offline_clap::run(project, snapshot, files, flags).map(Some)
        }
        "render-plugin-audition" => {
            if flags.remove("--execute") != Some("true") {
                return Err("Offline plug-in audition requires explicit --execute true".into());
            }
            let approval = required(&mut flags, "--approved-plugin")?;
            let (from, to, output) = audition_options(&mut flags)?;
            no_leftover(flags)?;
            let approved = super::offline_clap::approved::ApprovedEffect::read(approval)?;
            let packet = read(&files[0], PLUGIN_BOUNCE_MAX_PACKAGE)?;
            let audition = approved.audition(&project, &packet, revision, from, to, &|| false)?;
            audition_output(audition, revision, output)
        }
        "audition-plugin-bounce" => {
            let (from, to, output) = audition_options(&mut flags)?;
            no_leftover(flags)?;
            let reviewed = ReviewedPluginBounce::read(
                &read(&files[0], PLUGIN_BOUNCE_MAX_PACKAGE)?,
                &snapshot.document,
                revision,
            )?;
            let take = read(&files[1], PLUGIN_BOUNCE_MAX_WAV)?;
            let audition = reviewed.audition(&take, from, to)?;
            let latest = project.read().map_err(|error| error.to_string())?;
            if latest.revision != revision {
                return Err(ProjectError::Conflict {
                    current_revision: latest.revision,
                }
                .to_string());
            }
            audition_output(audition, revision, output)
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

fn audition_options<'a>(
    flags: &mut BTreeMap<&str, &'a str>,
) -> Result<(u32, Option<u32>, &'a str)> {
    let from = optional_frame(flags, "--from")?.unwrap_or(0);
    let to = optional_frame(flags, "--to")?;
    let output = flags.remove("--output").unwrap_or("json");
    if !matches!(output, "json" | "dry" | "processed") {
        return Err("Choose --output json, dry or processed".into());
    }
    Ok((from, to, output))
}

fn audition_output(
    audition: liris::plugin_bounce::PluginBounceAudition,
    revision: u64,
    format: &str,
) -> Result<Option<Value>> {
    match format {
        "dry" => crate::write_binary_stdout(&audition.dry),
        "processed" => crate::write_binary_stdout(&audition.processed),
        _ => Ok(Some(audition.report(revision))),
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
fn optional_frame(flags: &mut BTreeMap<&str, &str>, key: &str) -> Result<Option<u32>> {
    flags
        .remove(key)
        .map(|value| {
            value
                .parse()
                .map_err(|_| format!("Invalid sample frame for {key}"))
        })
        .transpose()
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

fn read_automation(path: Option<&str>) -> Result<Option<PluginAutomation>> {
    path.map(|path| PluginAutomation::parse(&read(path, PLUGIN_AUTOMATION_MAX_BYTES)?))
        .transpose()
}

fn write_package(output: &str, revision: u64, bytes: &[u8]) -> Result<Option<Value>> {
    if output == "-" {
        return crate::write_binary_stdout(bytes);
    }
    let path = Path::new(output);
    if !path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
    {
        return Err("External bounce output requires a new .zip file or stdout".into());
    }
    write_plugin_bounce_package(path, bytes)?;
    Ok(Some(
        json!({"revision":revision,"output":output,"bytes":bytes.len()}),
    ))
}

pub(super) fn flags(args: &[String]) -> Result<BTreeMap<&str, &str>> {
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
    Ok(flags)
}
