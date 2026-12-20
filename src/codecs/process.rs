use std::{
    env,
    fs::{self, DirBuilder, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(super) const LOG_LIMIT: u64 = 128 * 1024;
const TIME_LIMIT: Duration = Duration::from_secs(90);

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

pub(crate) struct Scratch(PathBuf, Duration);

impl Scratch {
    pub(crate) fn new() -> Result<Self, String> {
        let path = fs::canonicalize(env::temp_dir())
            .map_err(io_error)?
            .join(format!("liris-codec-{}", uuid::Uuid::new_v4().simple()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            DirBuilder::new()
                .mode(0o700)
                .create(&path)
                .map_err(io_error)?;
        }
        #[cfg(not(unix))]
        DirBuilder::new().create(&path).map_err(io_error)?;
        Ok(Self(path, TIME_LIMIT))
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
        let mut child = command
            .current_dir(&self.0)
            .stdin(input)
            .stdout(stdout_pipe)
            .stderr(File::create(&diagnostics).map_err(io_error)?)
            .spawn()
            .map_err(|error| format!("cannot start the configured media tool: {error}"))?;
        let status = wait_for_child(
            &mut child,
            [stdout, output, Some((&diagnostics, LOG_LIMIT))],
            cancelled,
            self.1,
        )?;
        if !status.success() {
            let mut message = Vec::new();
            if let Ok(file) = File::open(&diagnostics) {
                let _ = file.take(4096).read_to_end(&mut message);
            }
            let message = String::from_utf8_lossy(&message);
            let detail = message
                .trim()
                .replace(&self.0.to_string_lossy().to_string(), "media");
            return Err(format!("media tool failed: {detail}"));
        }
        Ok(())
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
        let mut child = command
            .current_dir(&self.0)
            .stdin(input)
            .stdout(Stdio::piped())
            .stderr(File::create(&diagnostics).map_err(io_error)?)
            .spawn()
            .map_err(io_error)?;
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
        let mut child = command
            .current_dir(&self.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "Cannot start the configured local document tool")?;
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

fn wait_for_child<const N: usize>(
    child: &mut Child,
    paths: [Option<(&Path, u64)>; N],
    cancelled: &mut impl FnMut() -> bool,
    timeout: Duration,
) -> Result<ExitStatus, String> {
    let requested = Instant::now();
    loop {
        let status = child.try_wait();
        let limit = paths
            .iter()
            .flatten()
            .any(|(path, limit)| fs::metadata(path).is_ok_and(|file| file.len() > *limit));
        let failure = if cancelled() {
            Some("compressed media operation cancelled")
        } else if limit {
            Some("compressed media operation exceeded its byte limit")
        } else if requested.elapsed() > timeout {
            Some("compressed media operation timed out")
        } else {
            None
        };
        if let Some(failure) = failure {
            let _ = child.kill();
            let _ = child.wait();
            return Err(failure.into());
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

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn io_error(error: std::io::Error) -> String {
    format!("compressed media I/O error: {error}")
}
