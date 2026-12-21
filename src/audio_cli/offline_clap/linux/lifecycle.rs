//! Bubblewrap reports the host PID of its sandbox's PID 1 before exec.
//! The trusted worker waits on stdin for admission before loading a plug-in. Reaping
//! the launcher alone does not imply the worker has exited after SIGKILL.

use std::{
    fs::{self, File},
    io::{self, Read, Write},
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde::Deserialize;

const CHECK_INTERVAL: Duration = Duration::from_millis(5);
const CLEANUP_GRACE: Duration = Duration::from_millis(500);
const MAX_INFO: usize = 4096;
const ADMITTED: u8 = 1;
const WORKER_DEADLINE: &str = "12-second deadline";

pub(super) struct Startup {
    info: File,
    info_writer: OwnedFd,
    gate: File,
}

#[derive(Deserialize)]
struct Info {
    #[serde(rename = "child-pid")]
    child_pid: libc::pid_t,
}

pub(super) enum Completion {
    Exited(ExitStatus),
    Failed(String),
}

impl Startup {
    pub(super) fn new(command: &mut Command) -> io::Result<Self> {
        let (info, info_writer) = pipe(libc::O_NONBLOCK)?;
        let (gate_reader, gate) = pipe(0)?;
        command
            .args(["--info-fd", &info_writer.as_raw_fd().to_string()])
            .stdin(Stdio::from(gate_reader));
        Ok(Self {
            info: File::from(info),
            info_writer,
            gate: File::from(gate),
        })
    }

    pub(super) fn inherited(&self) -> RawFd {
        self.info_writer.as_raw_fd()
    }

    pub(super) fn service(
        self,
        mut launcher: Child,
        deadline: Instant,
        label: &str,
        deadline_name: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Service, String> {
        let Self {
            mut info,
            info_writer,
            gate,
        } = self;
        drop((info_writer, gate));
        let worker = read_startup(
            &mut info,
            &mut launcher,
            deadline,
            label,
            deadline_name,
            cancelled,
        )
        .and_then(|pid| pid.ok_or_else(|| format!("Isolated {label} exited before starting")))
        .and_then(|pid| Worker::open(pid, launcher.id(), label));
        match worker {
            Ok(worker) => Ok(Service {
                owned: Some((launcher, worker)),
            }),
            Err(error) => {
                // The trusted display may start before its PID was verified.
                // With no verified PID, signal only the launcher we own.
                let cleanup = terminate(&mut launcher, None, true);
                Err(format!(
                    "{error}; {label} child exit was not independently verified{cleanup}"
                ))
            }
        }
    }

    pub(super) fn wait(
        self,
        launcher: Child,
        deadline: Instant,
        label: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Completion {
        self.run(launcher, deadline, label, cancelled, |_, _| Ok(deadline))
    }

    pub(super) fn run(
        self,
        mut launcher: Child,
        deadline: Instant,
        label: &str,
        cancelled: &dyn Fn() -> bool,
        exchange: impl FnOnce(&mut Child, File) -> Result<Instant, String>,
    ) -> Completion {
        let Self {
            mut info,
            info_writer,
            gate,
        } = self;
        drop(info_writer);
        let mut gate = Some(gate);
        let mut admitted = false;
        let mut worker = None;
        let outcome = (|| {
            let Some(pid) = read_startup(
                &mut info,
                &mut launcher,
                deadline,
                label,
                WORKER_DEADLINE,
                cancelled,
            )?
            else {
                // A launcher that exits without a startup record never released
                // the worker. Preserve its diagnostic through the normal path.
                return launcher
                    .try_wait()
                    .map_err(|error| wait_error(label, error))?
                    .ok_or_else(|| format!("Isolated {label} startup record is missing"));
            };
            let handle = worker.insert(Worker::open(pid, launcher.id(), label)?);
            // A restricted kernel may allow opening and polling a pidfd
            // but disallow signals. Keep the handle through fallback cleanup.
            handle.signal(0).map_err(|error| {
                format!("Cannot secure isolated {label} worker: Linux pidfd_send_signal is required ({error})")
            })?;
            check_active(deadline, label, WORKER_DEADLINE, cancelled)?;
            let mut channel = gate.take().expect("admission channel");
            channel
                .write_all(&[ADMITTED])
                .map_err(|error| format!("Cannot release isolated {label} worker: {error}"))?;
            admitted = true;
            let deadline = exchange(&mut launcher, channel)?;
            loop {
                check_active(deadline, label, WORKER_DEADLINE, cancelled)?;
                match launcher
                    .try_wait()
                    .map_err(|error| wait_error(label, error))?
                {
                    Some(status) => {
                        if handle.exited()? {
                            return Ok(status);
                        }
                        return Err(format!(
                            "Isolated {label} launcher exited before its worker"
                        ));
                    }
                    None => pause(deadline, label, cancelled)?,
                }
            }
        })();
        match outcome {
            Ok(status) => Completion::Exited(status),
            Err(error) => {
                // Closing stdin before admission makes the trusted worker
                // exit without loading the plug-in, even without a pidfd.
                drop(gate);
                let diagnostics = terminate(&mut launcher, worker.as_ref(), admitted);
                let admission = if worker.is_none() {
                    "; plug-in execution was blocked before startup completed"
                } else {
                    ""
                };
                Completion::Failed(format!("{error}{admission}{diagnostics}"))
            }
        }
    }
}

/// A trusted sibling service whose namespace PID 1 is verified before use.
pub(super) struct Service {
    owned: Option<(Child, Worker)>,
}

impl Service {
    pub(super) fn exited(&self) -> Result<bool, String> {
        self.owned.as_ref().expect("active service").1.exited()
    }

    pub(super) fn shutdown(&mut self) -> Result<(), String> {
        if let Some((mut launcher, worker)) = self.owned.take() {
            let diagnostics = terminate(&mut launcher, Some(&worker), true);
            if !diagnostics.is_empty() {
                return Err(format!(
                    "Could not clean up the isolated editor display{diagnostics}"
                ));
            }
        }
        Ok(())
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

fn pipe(flags: libc::c_int) -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [-1; 2];
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | flags) } < 0 {
        return Err(io::Error::last_os_error());
    }
    // pipe2 returned two new, independently owned descriptors.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

fn read_startup(
    info: &mut File,
    launcher: &mut Child,
    deadline: Instant,
    label: &str,
    deadline_name: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<libc::pid_t>, String> {
    let mut buffer = [0; MAX_INFO];
    let mut size = 0;
    loop {
        check_active(deadline, label, deadline_name, cancelled)?;
        match info.read(&mut buffer[size..]) {
            Ok(0) => {
                if size != 0 {
                    return Err(format!("Isolated {label} startup record is incomplete"));
                }
                if launcher
                    .try_wait()
                    .map_err(|e| wait_error(label, e))?
                    .is_some()
                {
                    return Ok(None);
                }
                pause_named(deadline, label, deadline_name, cancelled)?;
            }
            Ok(count) => {
                size += count;
                match serde_json::from_slice::<Info>(&buffer[..size]) {
                    Ok(record) => return Ok(Some(record.child_pid)),
                    Err(error) if error.is_eof() && size < MAX_INFO => {}
                    Err(_) => return Err(format!("Invalid isolated {label} startup record")),
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                pause_named(deadline, label, deadline_name, cancelled)?
            }
            Err(error) => return Err(format!("Cannot read isolated {label} startup: {error}")),
        }
    }
}

fn check_active(
    deadline: Instant,
    label: &str,
    deadline_name: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), String> {
    if cancelled() {
        Err(format!("Isolated {label} worker cancelled"))
    } else if Instant::now() >= deadline {
        Err(format!("Isolated {label} reached its {deadline_name}"))
    } else {
        Ok(())
    }
}

fn pause_named(
    deadline: Instant,
    label: &str,
    deadline_name: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), String> {
    check_active(deadline, label, deadline_name, cancelled)?;
    thread::sleep(
        deadline
            .saturating_duration_since(Instant::now())
            .min(CHECK_INTERVAL),
    );
    Ok(())
}

fn pause(deadline: Instant, label: &str, cancelled: &dyn Fn() -> bool) -> Result<(), String> {
    pause_named(deadline, label, WORKER_DEADLINE, cancelled)
}

fn wait_error(label: &str, error: io::Error) -> String {
    format!("Cannot wait for isolated {label} worker: {error}")
}

struct Worker(OwnedFd);

impl Worker {
    fn open(pid: libc::pid_t, launcher: u32, label: &str) -> Result<Self, String> {
        if pid <= 0 || pid as u32 == launcher {
            return Err(format!("Invalid isolated {label} worker PID"));
        }
        let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0_u32) };
        if fd < 0 {
            return Err(format!(
                "Cannot secure isolated {label} worker: Linux pidfd_open is required ({})",
                io::Error::last_os_error()
            ));
        }
        let worker = Self(unsafe { OwnedFd::from_raw_fd(fd as RawFd) });
        // Bubblewrap is trusted and has not released the worker or been reaped.
        // If the reported PID exited and was reused, an unrelated task cannot
        // satisfy the direct-parent and sandbox PID 1 checks.
        let status = fs::read_to_string(format!("/proc/{pid}/status"))
            .map_err(|error| format!("Cannot verify isolated {label} worker identity: {error}"))?;
        let parent = status.lines().find_map(|line| line.strip_prefix("PPid:"));
        let namespace = status.lines().find_map(|line| line.strip_prefix("NSpid:"));
        if parent.and_then(|value| value.trim().parse::<u32>().ok()) != Some(launcher)
            || namespace.and_then(|value| value.split_whitespace().last()) != Some("1")
            || worker.exited()?
        {
            return Err(format!("Cannot verify isolated {label} worker identity"));
        }
        Ok(worker)
    }

    fn signal(&self, signal: libc::c_int) -> io::Result<()> {
        let rc = unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                self.0.as_raw_fd(),
                signal,
                std::ptr::null::<libc::siginfo_t>(),
                0_u32,
            )
        };
        if rc < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn exited(&self) -> Result<bool, String> {
        let mut poll = libc::pollfd {
            fd: self.0.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let count = unsafe { libc::poll(&mut poll, 1, 0) };
        if count < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                return Ok(false);
            }
            return Err(format!("Cannot confirm isolated worker exit: {error}"));
        }
        if poll.revents & (libc::POLLERR | libc::POLLNVAL) != 0 {
            return Err("Cannot confirm isolated worker exit: invalid pidfd readiness".into());
        }
        Ok(poll.revents & (libc::POLLIN | libc::POLLHUP) != 0)
    }
}

fn terminate(launcher: &mut Child, worker: Option<&Worker>, admitted: bool) -> String {
    let start = Instant::now();
    let expires = start + CLEANUP_GRACE;
    // Kill PID 1 through its pidfd and leave Bubblewrap alive to reap it.
    // Without a verified pidfd, only the owned launcher receives a signal.
    let mut worker_exited = worker.is_none();
    let mut launcher_exited = false;
    let signaled = admitted
        && worker.is_some_and(|worker| match worker.signal(libc::SIGKILL) {
            Ok(()) => true,
            Err(error) => error.raw_os_error() == Some(libc::ESRCH),
        });
    let mut killed_launcher = false;
    loop {
        launcher_exited |= launcher.try_wait().is_ok_and(|status| status.is_some());
        worker_exited |= worker.is_some_and(|worker| worker.exited().unwrap_or(false));
        if launcher_exited && worker_exited {
            return String::new();
        }
        let now = Instant::now();
        if !launcher_exited
            && !killed_launcher
            && (admitted && !signaled || now >= start + CLEANUP_GRACE / 2)
        {
            let _ = launcher.kill();
            killed_launcher = true;
        }
        let remaining = expires.saturating_duration_since(now);
        if remaining.is_zero() {
            break;
        }
        thread::sleep(remaining.min(CHECK_INTERVAL));
    }
    if worker_exited {
        "; could not confirm isolated launcher exit within 500 ms".into()
    } else {
        "; could not confirm isolated worker exit within 500 ms".into()
    }
}

pub(super) fn await_admission() -> Result<(), String> {
    let mut permission = [0];
    io::stdin()
        .lock()
        .read_exact(&mut permission)
        .map_err(|_| "The internal plug-in worker did not receive startup authorization")?;
    if permission[0] != ADMITTED {
        return Err("The internal plug-in worker did not receive startup authorization".into());
    }
    Ok(())
}
