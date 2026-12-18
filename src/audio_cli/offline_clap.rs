use std::{collections::BTreeMap, path::Path};

use liris::{
    ProjectFile, Snapshot,
    plugin_bounce::{PLUGIN_BOUNCE_MAX_PACKAGE, ReviewedPluginBounce},
};
use serde_json::{Value, json};

use super::plugin_bounce::{no_leftover, read, required};
use crate::{Result, argument, option};

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
pub(super) mod linux;

#[derive(Clone, Copy)]
pub(super) enum Format {
    Clap,
    Vst3,
}

impl Format {
    fn name(self) -> &'static str {
        match self {
            Self::Clap => "CLAP",
            Self::Vst3 => "VST3",
        }
    }
}

pub(super) fn describe() -> Value {
    let arguments = [
        argument("project", "project-file", true),
        argument("request", "external-bounce-request-zip", true),
        argument("output", "new-wav-file", true),
    ];
    let options = [
        option("clap", "local-regular-clap-file", false),
        json!({"name":"--sha256","type":"sha256-hex","required":true,"pattern":"^[0-9a-f]{64}$"}),
        json!({"name":"--effect","type":"clap-effect-id","required":false,"min_length":1,"max_length":128}),
        json!({"name":"--execute","type":"boolean","required":true,"values":[true]}),
        option("if-revision", "nonnegative-integer", true),
        json!({"name":"--bypass","type":"boolean","required":false,"default":false}),
        option("vst3", "local-vst3-bundle", false),
        json!({"name":"--class-id","type":"vst3-class-id","required":false,"pattern":"^[0-9a-fA-F]{32}$"}),
    ];
    json!({
        "verb":"process-plugin-bounce",
        "syntax":"liris audio process-plugin-bounce PROJECT REQUEST.zip OUTPUT.wav (--clap FILE --effect ID | --vst3 BUNDLE --class-id CID) --sha256 HEX --execute true --if-revision N [--bypass BOOL]",
        "examples":["liris audio process-plugin-bounce session.json request.zip wet.wav --clap ./gain.clap --sha256 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef --effect org.example.gain --execute true --if-revision 2"],
        "arguments":arguments,"options":options,
        "required_option_groups":[["--clap","--effect"],["--vst3","--class-id"]],
        "mutually_exclusive":["--clap","--vst3"],
        "platform":"x86-64 GNU/Linux with the supported Bubblewrap and glibc runtime paths",
        "scope":"One trusted local stereo CLAP or VST3 effect at default settings, with fixed-length 44.1 or 48 kHz output. VST3 requires a standard Linux x86-64 bundle, a declared effect class, and a self-contained native module using the available worker libraries. No resources, latency compensation, post-roll, editor, control automation or plug-in scanning. Choose --bypass true for the exact input WAV.",
        "limits":{"plugin_bytes":32 * 1024 * 1024,"frames":1_000_000,"worker_seconds":12},
        "plugin_identity":"Supply the exact SHA-256 of the selected CLAP file or VST3 module and its explicit effect or class ID. Inspect a VST3 bundle with inspect-vst3.",
        "review":"Use inspect-plugin-bounce and import-plugin-bounce or return the WAV to Studio. Processing leaves the saved project intact."
    })
}

pub(super) fn run(
    project: ProjectFile,
    snapshot: Snapshot,
    files: &[String],
    mut flags: BTreeMap<&str, &str>,
) -> Result<Value> {
    let [request, output] = files else {
        return Err("Offline plug-in processing requires a request ZIP and an output WAV".into());
    };
    if required(&mut flags, "--execute")? != "true" {
        return Err("Offline plug-in processing requires explicit --execute true".into());
    }
    let (format, path, effect) = match (flags.remove("--clap"), flags.remove("--vst3")) {
        (Some(path), None) => {
            let effect = required(&mut flags, "--effect")?;
            if Path::new(path).extension().is_none_or(|ext| ext != "clap") {
                return Err("Offline CLAP requires a local regular .clap file".into());
            }
            if effect.is_empty()
                || effect.len() > 128
                || effect.bytes().any(|b| !b.is_ascii_graphic())
            {
                return Err(
                    "--effect requires an explicit CLAP ID of at most 128 printable ASCII bytes"
                        .into(),
                );
            }
            (Format::Clap, Path::new(path), effect.to_owned())
        }
        (None, Some(path)) => {
            let class = required(&mut flags, "--class-id")?;
            if class.len() != 32 || !class.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err(
                    "--class-id requires 32 hexadecimal digits from the VST3 class declaration"
                        .into(),
                );
            }
            (Format::Vst3, Path::new(path), class.to_ascii_uppercase())
        }
        _ => return Err("Choose exactly one --clap file or --vst3 bundle".into()),
    };
    let digest = required(&mut flags, "--sha256")?;
    let bypass = match flags.remove("--bypass").unwrap_or("false") {
        "true" => true,
        "false" => false,
        _ => return Err("--bypass expects true or false".into()),
    };
    no_leftover(flags)?;
    if digest.len() != 64
        || !digest
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err("--sha256 requires a 64-digit lowercase hexadecimal digest".into());
    }
    let output_path = Path::new(output);
    if output_path.extension().is_none_or(|ext| ext != "wav") {
        return Err("Offline plug-in output requires a new .wav file".into());
    }
    match output_path.symlink_metadata() {
        Ok(_) => return Err("Offline plug-in output already exists".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.to_string()),
    }

    let packet = read(request, PLUGIN_BOUNCE_MAX_PACKAGE)?;
    let reviewed = ReviewedPluginBounce::read(&packet, &snapshot.document, snapshot.revision)?;
    let (input, sample_rate, frames) = reviewed.audio();
    let wet = process(
        format,
        path,
        digest,
        &effect,
        (input, sample_rate, frames),
        bypass,
    )?;
    let current = project.read().map_err(|error| error.to_string())?;
    reviewed.write_return(&current.document, current.revision, output_path, &wet)?;

    Ok(
        json!({"revision":current.revision,"output":output,"bytes":wet.len(),"effect":effect,"format":format.name(),
              "plugin_sha256":digest,"bypassed":bypass,"frames":frames,"sample_rate":sample_rate}),
    )
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
use linux::process;

#[cfg(not(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu")))]
fn process(
    format: Format,
    _: &Path,
    _: &str,
    _: &str,
    _: (&[u8], u32, u32),
    _: bool,
) -> Result<Vec<u8>> {
    Err(format!(
        "Offline {} processing is available only on supported x86-64 GNU/Linux hosts",
        format.name()
    ))
}
