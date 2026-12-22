mod abi;
mod display;
mod lifecycle;
mod stream;
mod vst3;

use std::{
    env,
    ffi::{CStr, CString, c_uint},
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{fs::OpenOptionsExt, process::CommandExt},
    },
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use liris::plugin_bounce::{
    AutomationPoint, PLUGIN_AUTOMATION_MAX_BYTES, PLUGIN_BOUNCE_MAX_WAV, PLUGIN_CATALOG_MAX_BYTES,
    PluginAutomation, validate_offline_wav,
};
use sha2::{Digest, Sha256};

use super::{Format, Job};
use crate::{Result, audio::editor_report::Click};

pub(crate) const WORKER_ARGUMENT: &str = "--internal-offline-clap-worker";
pub(crate) const VST3_WORKER_ARGUMENT: &str = "--internal-offline-vst3-worker";
const MAX_PLUGIN: usize = 32 * 1024 * 1024;
const DEADLINE: Duration = Duration::from_secs(12);
const BWRAP: &str = "/usr/bin/bwrap";
const LIBRARIES: &[(&str, &str)] = &[
    ("/lib64/ld-linux-x86-64.so.2", "/lib64/ld-linux-x86-64.so.2"),
    (
        "/usr/lib/x86_64-linux-gnu/libc.so.6",
        "/lib/x86_64-linux-gnu/libc.so.6",
    ),
    (
        "/usr/lib/x86_64-linux-gnu/libm.so.6",
        "/lib/x86_64-linux-gnu/libm.so.6",
    ),
    (
        "/usr/lib/x86_64-linux-gnu/libgcc_s.so.1",
        "/lib/x86_64-linux-gnu/libgcc_s.so.1",
    ),
];

enum Task<'a> {
    Render {
        samples: &'a mut [u8],
        points: &'a [AutomationPoint],
    },
    Parameters,
    Editor {
        click: Option<Click>,
        output: &'a mut Option<abi::EditorCapture>,
    },
    Stream {
        frames: u32,
        points: &'a [AutomationPoint],
    },
}

fn metadata_text(chars: impl Iterator<Item = char>, maximum: usize) -> String {
    chars
        .take_while(|character| *character != '\0')
        .filter(|character| !character.is_control())
        .take(maximum)
        .collect::<String>()
        .trim()
        .to_owned()
}

pub(super) fn process(
    format: Format,
    path: &Path,
    expected_digest: &str,
    effect: &str,
    job: Job<'_>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<u8>> {
    if cancelled() {
        return Err("Offline plug-in render cancelled".into());
    }
    let label = format.name();
    let editor = matches!(&job, Job::Editor(_));
    let click = match &job {
        Job::Editor(click) => *click,
        _ => None,
    };
    if editor && format != Format::Clap {
        return Err("Native editor review requires CLAP".into());
    }
    let (input, timing, bypass, automation, streaming, monitor) = match job {
        Job::Bounce {
            audio: (input, rate, frames),
            bypass,
            automation,
        } => (input, Some((rate, frames)), bypass, automation, false, None),
        Job::Parameters | Job::Editor(_) => (&[][..], None, false, None, false, None),
        Job::Stream {
            rate,
            frames,
            automation,
            monitor,
        } => (
            &[][..],
            Some((rate, frames)),
            false,
            automation,
            true,
            monitor,
        ),
    };
    let (module_path, argument, installed_path) = match format {
        Format::Clap => (path.to_owned(), WORKER_ARGUMENT, c"/plugin.clap"),
        Format::Vst3 => (
            crate::audio::vst3::offline_module(path, effect)?,
            VST3_WORKER_ARGUMENT,
            c"/plugin.so",
        ),
    };
    let description = match format {
        Format::Clap => "Offline CLAP requires a local regular .clap file",
        Format::Vst3 => "Offline VST3 requires a regular module file",
    };
    let bytes = bounded_read(open_regular(&module_path, description)?, MAX_PLUGIN)?;
    if format!("{:x}", Sha256::digest(&bytes)) != expected_digest {
        return Err(format!("{label} plug-in fails its SHA-256 integrity check"));
    }
    if matches!(format, Format::Vst3)
        && !(bytes.starts_with(b"\x7fELF\x02\x01\x01") && bytes.get(16..20) == Some(&[3, 0, 62, 0]))
    {
        return Err("Offline VST3 requires a Linux x86-64 shared object".into());
    }
    if bypass {
        return Ok(input.to_vec());
    }
    // The worker relies on a non-root real UID for its process limit.
    if unsafe { libc::getuid() == 0 || libc::geteuid() == 0 } {
        return Err(format!("Offline {label} requires a non-root Linux account"));
    }

    let plugin = frozen_memfd(c"liris-clap", &bytes)?;
    drop(bytes);
    let source = frozen_memfd(c"liris-clap-input", input)?;
    let automation_bytes = automation
        .map(serde_json::to_vec)
        .transpose()
        .map_err(|error| error.to_string())?;
    let automation = frozen_memfd(
        c"liris-plugin-automation",
        automation_bytes.as_deref().unwrap_or_default(),
    )?;
    let executable = File::open("/proc/self/exe").map_err(|error| {
        format!("Offline CLAP cannot identify the currently running Liris executable: {error}")
    })?;
    let stdout = memfd(c"liris-clap-output")?;
    let stderr = memfd(c"liris-clap-errors")?;

    let mounts = [
        ("--ro-bind-fd", executable.as_raw_fd(), "/worker"),
        (
            "--ro-bind-data",
            plugin.as_raw_fd(),
            installed_path.to_str().expect("fixed ASCII mount"),
        ),
        ("--ro-bind-data", source.as_raw_fd(), "/input.wav"),
        ("--ro-bind-data", automation.as_raw_fd(), "/automation.json"),
    ];
    let mut command = Command::new(BWRAP);
    command.env_clear().args([
        "--unshare-all",
        "--unshare-user",
        "--unshare-net",
        "--disable-userns",
        "--assert-userns-disabled",
        "--as-pid-1",
        "--die-with-parent",
        "--new-session",
        "--clearenv",
        "--cap-drop",
        "ALL",
    ]);
    let startup = lifecycle::Startup::new(&mut command)
        .map_err(|error| format!("Cannot configure isolated {label} worker startup: {error}"))?;
    for (kind, fd, path) in mounts {
        command.args([kind, &fd.to_string(), path]);
    }
    for &(host, target) in LIBRARIES {
        command.args(["--ro-bind", host, target]);
    }
    let private_display = editor
        .then(|| display::Display::start(cancelled))
        .transpose()?;
    let outcome = (|| {
        if let Some(display) = &private_display {
            display.configure_worker(&mut command);
        }
        command
            .args([
                "--remount-ro",
                "/",
                "--chdir",
                "/",
                "--",
                "/worker",
                argument,
                effect,
            ])
            .stderr(stderr.try_clone().map_err(|e| e.to_string())?);
        if streaming {
            command.stdout(Stdio::piped());
        } else {
            command.stdout(stdout.try_clone().map_err(|e| e.to_string())?);
        }
        if let Some((sample_rate, frames)) = timing {
            command.args([sample_rate.to_string(), frames.to_string()]);
            if streaming {
                command.arg("stream-v1");
            }
        } else {
            command.arg(if editor { "editor-v1" } else { "parameters" });
            if let Some(click) = click {
                command.args([
                    format!("{},{}", click.x, click.y),
                    click.parameter.to_string(),
                ]);
            }
        }
        // Pass only standard I/O, the read-only mounts, and the
        // launch-only Bubblewrap startup report descriptor.
        let handshake = startup.inherited();
        unsafe {
            command.pre_exec(move || {
                close_inherited(libc::CLOSE_RANGE_CLOEXEC)?;
                for fd in mounts.map(|(_, fd, _)| fd).into_iter().chain([handshake]) {
                    if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }

        if cancelled() {
            return Err("Offline plug-in render cancelled".into());
        }
        let started = Instant::now();
        let expires = started + if streaming { stream::IDLE } else { DEADLINE };
        let child = command.spawn().map_err(|error| {
            format!("Offline {label} could not start isolated Bubblewrap: {error}")
        })?;
        let result = if streaming {
            let (rate, frames) = timing.expect("stream timing");
            startup.run(child, expires, label, cancelled, |child, input| {
                stream::exchange(child, input, rate, frames, started, label, monitor)
            })
        } else {
            startup.wait(child, expires, label, cancelled)
        };
        match result {
            lifecycle::Completion::Exited(status) if status.success() => {}
            lifecycle::Completion::Exited(status) => {
                let mut stderr = stderr;
                rewind(&mut stderr)?;
                let mut detail = Vec::new();
                stderr
                    .take(1536)
                    .read_to_end(&mut detail)
                    .map_err(|e| e.to_string())?;
                let detail = String::from_utf8_lossy(&detail)
                    .chars()
                    .filter(|ch| !ch.is_control())
                    .collect::<String>();
                return Err(format!(
                    "Isolated {label} worker failed ({status}). {}",
                    detail.trim()
                ));
            }
            lifecycle::Completion::Failed(error) => {
                if !streaming {
                    return Err(error);
                }
                let mut stderr = stderr;
                rewind(&mut stderr)?;
                let mut detail = Vec::new();
                stderr
                    .take(1536)
                    .read_to_end(&mut detail)
                    .map_err(|e| e.to_string())?;
                let clean: String = String::from_utf8_lossy(&detail)
                    .chars()
                    .filter(|ch| !ch.is_control())
                    .collect();
                return Err(format!("{error}. {}", clean.trim()));
            }
        }
        if streaming {
            let (rate, frames) = timing.expect("stream timing");
            stream::complete(rate, frames, started)?;
            return Ok(Vec::new());
        }
        let mut stdout = stdout;
        rewind(&mut stdout)?;
        if let Some((sample_rate, frames)) = timing {
            let output = bounded_read(stdout, PLUGIN_BOUNCE_MAX_WAV)?;
            validate_offline_wav(&output, sample_rate, frames)?;
            Ok(output)
        } else {
            bounded_read(
                stdout,
                if editor {
                    super::editor::max_reply(click.is_some())
                } else {
                    PLUGIN_CATALOG_MAX_BYTES
                },
            )
        }
    })();
    let cleanup = private_display.map(display::Display::close).transpose();
    match (outcome, cleanup) {
        (Ok(reply), Ok(_)) => Ok(reply),
        (Err(error), Err(cleanup)) => Err(format!("{error}; {cleanup}")),
        (Err(error), _) | (_, Err(error)) => Err(error),
    }
}

pub(super) fn read_stream_automation(path: &Path) -> Result<Vec<u8>> {
    let file = open_regular(path, "Stream automation must be a regular file")?;
    bounded_read(file, PLUGIN_AUTOMATION_MAX_BYTES)
}

fn open_regular(path: &Path, description: &str) -> Result<File> {
    // Verify the inode before opening it, including for device paths and races.
    let identity = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
        .open(path)
        .map_err(|error| format!("{description}: {error}"))?;
    if !identity
        .metadata()
        .map_err(|error| error.to_string())?
        .is_file()
    {
        return Err(description.into());
    }
    File::open(format!("/proc/self/fd/{}", identity.as_raw_fd()))
        .map_err(|error| format!("{description}: {error}"))
}

fn rewind(file: &mut File) -> Result<()> {
    file.seek(SeekFrom::Start(0))
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn bounded_read(file: File, max_bytes: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(max_bytes as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > max_bytes {
        return Err("Offline CLAP file exceeds its size limit".into());
    }
    Ok(bytes)
}

fn memfd(name: &CStr) -> Result<File> {
    // memfd_create returns a new owned descriptor.
    let fd =
        unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING) };
    if fd < 0 {
        return Err(format!(
            "Cannot allocate isolated CLAP file: {}",
            io::Error::last_os_error()
        ));
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn frozen_memfd(name: &CStr, bytes: &[u8]) -> Result<File> {
    let mut file = memfd(name)?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    rewind(&mut file)?;
    let seals = libc::F_SEAL_WRITE | libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_SEAL;
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, seals) } < 0 {
        return Err(format!(
            "Cannot seal the offline CLAP input: {}",
            io::Error::last_os_error()
        ));
    }
    Ok(file)
}

fn close_inherited(flags: c_uint) -> io::Result<()> {
    if unsafe { libc::syscall(libc::SYS_close_range, 3_u32, c_uint::MAX, flags) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(crate) fn worker(args: &[String]) -> Result<()> {
    let [argument, effect, mode @ ..] = args else {
        return Err("Invalid offline plug-in worker arguments".into());
    };
    let module_path = match argument.as_str() {
        WORKER_ARGUMENT => c"/plugin.clap",
        VST3_WORKER_ARGUMENT => c"/plugin.so",
        _ => return Err("Invalid offline plug-in worker format".into()),
    };
    let editor =
        argument == WORKER_ARGUMENT && mode.first().is_some_and(|mode| mode == "editor-v1");
    ensure_worker_environment(module_path, editor)?;
    lifecycle::await_admission()?;
    if editor {
        let click = match mode {
            [_] => None,
            [_, coordinates, parameter] => {
                Some(super::editor::parse_click(coordinates, parameter)?)
            }
            _ => return Err("Invalid isolated CLAP editor arguments".into()),
        };
        let mut view = None;
        run_native(
            argument,
            effect,
            0,
            Task::Editor {
                click,
                output: &mut view,
            },
        )?;
        return view
            .ok_or("CLAP editor returned no view")?
            .write(io::stdout().lock());
    }
    if let [mode] = mode
        && mode == "parameters"
    {
        let parameters = if argument == WORKER_ARGUMENT {
            let effect = CString::new(effect.as_bytes()).map_err(|_| "Invalid CLAP ID")?;
            abi::process(&effect, 0, Task::Parameters)?
        } else {
            vst3::render(effect, 0, Task::Parameters)?
        };
        return serde_json::to_writer(io::stdout().lock(), &parameters)
            .map_err(|error| error.to_string());
    }
    let (rate, frames, streaming) = match mode {
        [rate, frames] => (rate, frames, false),
        [rate, frames, mode] if mode == "stream-v1" => (rate, frames, true),
        _ => return Err("Invalid offline plug-in worker operation".into()),
    };
    let rate = rate.parse().map_err(|_| "Invalid plug-in sample rate")?;
    let frames = frames.parse().map_err(|_| "Invalid plug-in frame count")?;
    let automation = bounded_read(
        File::open("/automation.json").map_err(|error| error.to_string())?,
        PLUGIN_AUTOMATION_MAX_BYTES,
    )?;
    let automation = if automation.is_empty() {
        None
    } else {
        let automation = PluginAutomation::parse(&automation)?;
        automation.validate(frames)?;
        let format = if argument == WORKER_ARGUMENT {
            Format::Clap
        } else {
            Format::Vst3
        };
        if automation.format != format || automation.effect != *effect {
            return Err("Invalid worker automation plug-in identity".into());
        }
        Some(automation)
    };
    let points = automation
        .as_ref()
        .map_or(&[][..], |document| document.points.as_slice());
    if streaming {
        super::stream::validate_timing(rate, frames)?;
        run_native(argument, effect, rate, Task::Stream { frames, points })?;
        return Ok(());
    }
    let mut input = bounded_read(
        File::open("/input.wav").map_err(|error| error.to_string())?,
        PLUGIN_BOUNCE_MAX_WAV,
    )?;
    let offset = validate_offline_wav(&input, rate, frames)?;
    run_native(
        argument,
        effect,
        rate,
        Task::Render {
            samples: &mut input[offset..],
            points,
        },
    )?;
    validate_offline_wav(&input, rate, frames)?;
    io::stdout()
        .lock()
        .write_all(&input)
        .map_err(|e| e.to_string())
}

fn run_native(
    argument: &str,
    effect: &str,
    rate: u32,
    task: Task<'_>,
) -> Result<Vec<liris::plugin_bounce::PluginParameter>> {
    if argument == WORKER_ARGUMENT {
        let effect = CString::new(effect.as_bytes()).map_err(|_| "Invalid CLAP ID")?;
        abi::process(&effect, rate, task)
    } else {
        vst3::render(effect, rate, task)
    }
}

fn ensure_worker_environment(module: &CStr, editor: bool) -> Result<()> {
    const ENTRY_ERROR: &str = "The internal plug-in worker requires its isolated Linux process";
    if std::process::id() != 1
        || env::args_os().next().as_deref() != Some("/worker".as_ref())
        || env::vars_os().any(|(key, value)| {
            !(key == "PWD" && value == "/"
                || editor
                    && (key == "XAUTHORITY" && value == "/session.xauth"
                        || key == "DISPLAY" && value == ":91"))
        })
        || editor
            && (env::var_os("XAUTHORITY").as_deref() != Some("/session.xauth".as_ref())
                || env::var_os("DISPLAY").as_deref() != Some(":91".as_ref()))
        || env::current_dir().ok().as_deref() != Some(Path::new("/"))
        || unsafe { libc::prctl(libc::PR_GET_NO_NEW_PRIVS, 0_u64, 0_u64, 0_u64, 0_u64) } != 1
    {
        return Err(ENTRY_ERROR.into());
    }
    for path in [c"/", c"/worker", module, c"/input.wav", c"/automation.json"] {
        let mut fs = std::mem::MaybeUninit::<libc::statvfs>::uninit();
        // Each path must be in the worker's read-only mount namespace.
        if unsafe { libc::statvfs(path.as_ptr(), fs.as_mut_ptr()) } != 0
            || unsafe { fs.assume_init() }.f_flag & libc::ST_RDONLY == 0
        {
            return Err(ENTRY_ERROR.into());
        }
    }
    if editor {
        use std::os::unix::fs::FileTypeExt;
        if !std::fs::symlink_metadata("/tmp/.X11-unix/X91")
            .is_ok_and(|meta| meta.file_type().is_socket())
            || !std::fs::symlink_metadata("/session.xauth").is_ok_and(|meta| meta.is_file())
        {
            return Err(ENTRY_ERROR.into());
        }
    }
    // Bubblewrap sets PWD to its own working directory even with --clearenv.
    // This worker has only its startup thread, and it has loaded no plug-in.
    unsafe { env::remove_var("PWD") };
    close_inherited(0).map_err(|error| format!("Cannot close CLAP worker descriptors: {error}"))?;
    for (resource, maximum) in [
        (libc::RLIMIT_CORE, 0),
        (libc::RLIMIT_NPROC, 0),
        (libc::RLIMIT_NOFILE, 32),
        (libc::RLIMIT_CPU, 8),
        (libc::RLIMIT_AS, 512 * 1024 * 1024),
        (libc::RLIMIT_FSIZE, PLUGIN_BOUNCE_MAX_WAV as libc::rlim_t),
    ] {
        let limit = libc::rlimit {
            rlim_cur: maximum,
            rlim_max: maximum,
        };
        if unsafe { libc::setrlimit(resource, &limit) } != 0 {
            return Err(format!(
                "Cannot limit CLAP worker resources: {}",
                io::Error::last_os_error()
            ));
        }
    }
    Ok(())
}
