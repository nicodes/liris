use std::{
    env,
    fs::{self, DirBuilder, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Command, ExitStatus, Stdio},
    sync::{
        Arc,
        mpsc::{self, TrySendError},
    },
    thread,
    time::{Duration, Instant},
};

use super::guard::{Folder, Tool};

pub(super) const LOG_LIMIT: u64 = 128 * 1024;
/// A media tool that uses no processor time and writes nothing for this long hangs.
const STALL_LIMIT: Duration = Duration::from_secs(90);
/// A media tool that is still busy after this time is stopped too.
const TIME_LIMIT: Duration = Duration::from_secs(4 * 60 * 60);

pub(crate) fn executable(variable: &str, name: &str) -> Option<PathBuf> {
    fn absolute_file(path: &Path) -> Option<PathBuf> {
        if !path.is_absolute() || !path.is_file() {
            return None;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if path.metadata().ok()?.permissions().mode() & 0o111 == 0 {
                return None;
            }
        }
        fs::canonicalize(path).ok()
    }
    if let Some(path) = env::var_os(variable) {
        return absolute_file(Path::new(&path));
    }
    let name = format!("{name}{}", env::consts::EXE_SUFFIX);
    env::split_paths(&env::var_os("PATH")?)
        .find_map(|directory| absolute_file(&directory.join(&name)))
}

pub(crate) struct Scratch(Folder, Duration);

impl Scratch {
    pub(crate) fn new() -> Result<Self, String> {
        Self::create(&env::temp_dir())
    }

    fn create(parent: &Path) -> Result<Self, String> {
        let path = fs::canonicalize(parent)
            .map_err(io_error)?
            .join(format!(".liris-codec-{}", uuid::Uuid::new_v4().simple()));
        let path = Folder::new(path);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            DirBuilder::new()
                .mode(0o700)
                .create(&*path)
                .map_err(io_error)?;
        }
        #[cfg(not(unix))]
        DirBuilder::new().create(&*path).map_err(io_error)?;
        Ok(Self(path, TIME_LIMIT))
    }

    /// Creates the folder next to `target`, so that a large result can become the
    /// target without a copy.
    pub(crate) fn beside(target: &Path) -> Result<Self, String> {
        let parent = target
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        Self::create(parent)
    }

    pub(crate) fn with_timeout(timeout: Duration) -> Result<Self, String> {
        let mut scratch = Self::new()?;
        scratch.1 = timeout;
        Ok(scratch)
    }

    pub(crate) fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    pub(crate) fn write(&self, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
        let path = self.path(name);
        fs::write(&path, bytes).map_err(io_error)?;
        Ok(path)
    }

    /// Waits for a child while bounding elapsed time, diagnostics and output size.
    /// The child receives generated paths and fixed options, without a shell.
    pub(crate) fn run(
        &self,
        command: &mut Command,
        stdout: Option<(&Path, u64)>,
        output: Option<(&Path, u64)>,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<(), String> {
        self.run_with_input(command, stdout, output, Stdio::null(), cancelled)
    }

    pub(crate) fn run_with_input(
        &self,
        command: &mut Command,
        stdout: Option<(&Path, u64)>,
        output: Option<(&Path, u64)>,
        input: Stdio,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<(), String> {
        let diagnostics = self.path("stderr.log");
        let stdout_pipe = match stdout {
            Some((path, _)) => Stdio::from(File::create(path).map_err(io_error)?),
            None => Stdio::null(),
        };
        if command.get_current_dir().is_none() {
            command.current_dir(&*self.0);
        }
        command
            .stdin(input)
            .stdout(stdout_pipe)
            .stderr(File::create(&diagnostics).map_err(io_error)?);
        let mut child = Tool::start(command)
            .map_err(|error| format!("cannot start the configured media tool: {error}"))?;
        let status = wait_for_child(
            &mut child,
            [stdout, output, Some((&diagnostics, LOG_LIMIT))],
            cancelled,
            self.1,
        )?;
        if !status.success() {
            return Err(self.failure(&diagnostics));
        }
        Ok(())
    }

    /// Runs FFprobe, which puts its answer into the file `report`.
    pub(crate) fn probe(
        &self,
        command: &mut Command,
        report: (&Path, u64),
        input: Stdio,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<(), String> {
        if !cfg!(windows) {
            return self.run_with_input(command, Some(report), None, input, cancelled);
        }
        // FFprobe writes the end of its answer to standard output when it exits. On Windows this
        // end is sometimes missing, without an error. FFprobe closes its own file before it exits.
        command.arg("-o").arg(report.0);
        self.run_with_input(command, None, Some(report), input, cancelled)
    }

    fn failure(&self, diagnostics: &Path) -> String {
        let mut message = Vec::new();
        if let Ok(file) = File::open(diagnostics) {
            let _ = file.take(4096).read_to_end(&mut message);
        }
        let message = String::from_utf8_lossy(&message);
        let detail = message
            .trim()
            .replace(&self.0.to_string_lossy().to_string(), "media");
        format!("media tool failed: {detail}")
    }

    /// Runs a tool that reads its input while `produce` makes it. `produce`
    /// gives each block to the function that it receives. That function waits
    /// when the tool is slower, so only a few blocks are in memory.
    pub(crate) fn feed(
        &self,
        command: &mut Command,
        output: (&Path, u64),
        cancelled: &dyn Fn() -> bool,
        produce: impl FnOnce(&mut dyn FnMut(Arc<Vec<u8>>) -> Result<(), String>) -> Result<(), String>,
    ) -> Result<(), String> {
        let diagnostics = self.path("stderr.log");
        command
            .current_dir(&*self.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(File::create(&diagnostics).map_err(io_error)?);
        let mut child = Tool::start(command)
            .map_err(|error| format!("cannot start the configured media tool: {error}"))?;
        let mut pipe = child.stdin.take().expect("media tool input pipe");
        let mut stopped = false;
        let result = thread::scope(|scope| {
            let (send, receive) = mpsc::sync_channel::<Arc<Vec<u8>>>(1);
            scope.spawn(move || {
                // A tool that ends early closes the pipe. Its status tells why.
                let _ = receive
                    .into_iter()
                    .try_for_each(|block| pipe.write_all(&block));
            });
            let produced = produce(&mut |mut block| {
                let mut watch = Watch::new(&child, self.1);
                loop {
                    block = match send.try_send(block) {
                        Ok(()) => return Ok(()),
                        Err(TrySendError::Full(block)) => block,
                        Err(TrySendError::Disconnected(_)) => {
                            stopped = true;
                            return Err("the media tool stopped".into());
                        }
                    };
                    if cancelled() {
                        return Err("compressed media operation cancelled".into());
                    }
                    watch.check(0)?;
                    thread::sleep(Duration::from_millis(1));
                }
            });
            drop(send);
            if produced.is_err() && !stopped {
                let _ = child.kill();
                let _ = child.wait();
                return produced.map(|()| None);
            }
            wait_for_child(
                &mut child,
                [Some(output), Some((&diagnostics, LOG_LIMIT))],
                &mut || cancelled(),
                self.1,
            )
            .map(Some)
        });
        match result? {
            Some(status) if status.success() && !stopped => Ok(()),
            _ => Err(self.failure(&diagnostics)),
        }
    }

    /// Reads a child pipe concurrently with deadline, cancellation and diagnostic
    /// monitoring. The reader owns the limit for the streamed bytes.
    pub(crate) fn read_stdout<T: Send>(
        &self,
        command: &mut Command,
        input: Stdio,
        cancelled: &mut impl FnMut() -> bool,
        read: impl FnOnce(ChildStdout) -> Result<T, String> + Send,
    ) -> Result<T, String> {
        let diagnostics = self.path("stream-stderr.log");
        command
            .current_dir(&*self.0)
            .stdin(input)
            .stdout(Stdio::piped())
            .stderr(File::create(&diagnostics).map_err(io_error)?);
        let mut child = Tool::start(command).map_err(io_error)?;
        let pipe = child.stdout.take().expect("child stdout pipe");
        thread::scope(|scope| {
            let consumer = scope.spawn(move || read(pipe));
            let status = wait_for_child(
                &mut child,
                [Some((&diagnostics, LOG_LIMIT))],
                cancelled,
                self.1,
            );
            let result = consumer.join().map_err(|_| "Media output reader failed")?;
            if status?.success() && fs::metadata(diagnostics).map_err(io_error)?.len() == 0 {
                result
            } else {
                Err(result
                    .err()
                    .unwrap_or_else(|| "The media decoder reported errors".into()))
            }
        })
    }

    /// Sends bounded sensitive input through a pipe and discards tool diagnostics.
    pub(crate) fn run_private(
        &self,
        command: &mut Command,
        input: &[u8],
        output: Option<(&Path, u64)>,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<ExitStatus, String> {
        if input.len() > 2048 {
            return Err("Local document tool input exceeds its limit".into());
        }
        command
            .current_dir(&*self.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut child =
            Tool::start(command).map_err(|_| "Cannot start the configured local document tool")?;
        let mut pipe = child.stdin.take().expect("private input pipe");
        thread::scope(|scope| {
            let feed = scope.spawn(move || pipe.write_all(input));
            let status = wait_for_child(&mut child, [output], cancelled, self.1).map_err(
                |_| "Local document tool was cancelled or exceeded its time or output limit",
            )?;
            if feed.join().expect("private tool input writer").is_err() && status.success() {
                return Err("Cannot deliver input to the local document tool".into());
            }
            Ok(status)
        })
    }
}

/// Tells a slow tool on a busy machine from one that hangs.
struct Watch {
    process: u32,
    progress: (Option<u64>, u64),
    started: Instant,
    advanced: Instant,
    sampled: Instant,
    limit: Duration,
}

impl Watch {
    fn new(child: &Child, limit: Duration) -> Self {
        let now = Instant::now();
        Self {
            process: child.id(),
            progress: (None, 0),
            started: now,
            advanced: now,
            sampled: now,
            limit,
        }
    }

    fn check(&mut self, written: u64) -> Result<(), String> {
        let now = Instant::now();
        if now - self.started > self.limit {
            return Err(format!(
                "the media tool timed out after {} seconds",
                self.limit.as_secs_f64()
            ));
        }
        if now - self.sampled < Duration::from_secs(1) {
            return Ok(());
        }
        self.sampled = now;
        let progress = (processor_time(self.process), written);
        // Without processor times only the written bytes show progress.
        let stall = if progress.0.is_some() {
            STALL_LIMIT
        } else {
            STALL_LIMIT * 10
        };
        if progress != self.progress {
            self.progress = progress;
            self.advanced = now;
        } else if now - self.advanced > stall {
            return Err(format!(
                "the media tool made no progress for {} seconds. Run the same command again",
                stall.as_secs()
            ));
        }
        Ok(())
    }
}

/// Processor time of a process in clock ticks, where the system tells it.
fn processor_time(process: u32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{process}/stat")).ok()?;
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace().skip(11);
    let mut ticks = || fields.next()?.parse::<u64>().ok();
    Some(ticks()? + ticks()?)
}

fn wait_for_child<const N: usize>(
    child: &mut Child,
    paths: [Option<(&Path, u64)>; N],
    cancelled: &mut impl FnMut() -> bool,
    timeout: Duration,
) -> Result<ExitStatus, String> {
    let mut watch = Watch::new(child, timeout);
    loop {
        let status = child.try_wait();
        let mut written = 0;
        let mut limit = false;
        for (path, maximum) in paths.iter().flatten() {
            let bytes = fs::metadata(path).map_or(0, |file| file.len());
            written += bytes;
            limit |= bytes > *maximum;
        }
        let failure = if cancelled() {
            Some("compressed media operation cancelled".into())
        } else if limit {
            Some("compressed media operation exceeded its byte limit".into())
        } else {
            watch.check(written).err()
        };
        if let Some(failure) = failure {
            let _ = child.kill();
            let _ = child.wait();
            return Err(failure);
        }
        match status {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => thread::sleep(Duration::from_millis(12)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(io_error(error));
            }
        }
    }
}

pub(super) fn io_error(error: std::io::Error) -> String {
    format!("compressed media I/O error: {error}")
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn a_tool_may_be_slow_but_not_stand_still() {
        let start = |program: &str, args: &[&str]| {
            Command::new(program)
                .args(args)
                .stdout(Stdio::null())
                .spawn()
                .unwrap()
        };
        let long_ago = Instant::now()
            .checked_sub(STALL_LIMIT + Duration::from_secs(10))
            .unwrap();
        let after_a_stall = |child: &Child| {
            let mut watch = Watch::new(child, TIME_LIMIT);
            watch.progress = (processor_time(child.id()), 5);
            watch.advanced = long_ago;
            watch.sampled = long_ago;
            watch
        };

        let mut busy = start("sh", &["-c", "while :; do :; done"]);
        let mut watch = after_a_stall(&busy);
        thread::sleep(Duration::from_millis(200));
        assert!(watch.check(5).is_ok());
        busy.kill().unwrap();
        busy.wait().unwrap();

        let mut asleep = start("sleep", &["60"]);
        thread::sleep(Duration::from_millis(100));
        assert!(
            after_a_stall(&asleep).check(6).is_ok(),
            "new bytes are progress"
        );
        let error = after_a_stall(&asleep).check(5).unwrap_err();
        assert!(error.contains("no progress for 90 seconds"), "{error}");
        let error =
            wait_for_child::<0>(&mut asleep, [], &mut || false, Duration::ZERO).unwrap_err();
        assert!(error.contains("timed out"), "{error}");
    }
}
