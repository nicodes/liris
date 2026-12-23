//! Ends the media tools and removes their folders when Liris itself ends, also
//! when the system stops it and no code of it can run any more.
//!
//! The guard is a second process of this program. It reads what Liris starts
//! from a pipe. The pipe closes when Liris ends for any reason. What is still
//! on the list then has no owner.
use std::{
    collections::BTreeSet,
    env, fs,
    io::{self, BufRead, BufReader, Read, Write},
    ops::{Deref, DerefMut},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

const ARGUMENT: &str = "media-guard-of-liris";
/// Entries end with a byte that no path contains.
const END: u8 = 0;

static ENABLED: AtomicBool = AtomicBool::new(false);
static GUARD: Mutex<Option<ChildStdin>> = Mutex::new(None);

/// Call this first in `main`. It returns true if this process is the guard and
/// has done its work. Programs that do not call it have no guard.
pub fn guard_media_tools() -> bool {
    if env::args_os().nth(1).is_some_and(|name| name == ARGUMENT) {
        watch(io::stdin().lock());
        return true;
    }
    ENABLED.store(true, Ordering::Relaxed);
    false
}

/// Tells the guard about a change. A media tool also works without a guard.
fn tell(entry: &str) {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let mut guard = GUARD.lock().unwrap_or_else(PoisonError::into_inner);
    if guard.is_none() {
        *guard = start();
    }
    let sent = guard.as_mut().is_some_and(|pipe| {
        let mut bytes = entry.as_bytes().to_vec();
        bytes.push(END);
        pipe.write_all(&bytes).is_ok()
    });
    if !sent {
        ENABLED.store(false, Ordering::Relaxed);
    }
}

fn start() -> Option<ChildStdin> {
    let mut command = Command::new(env::current_exe().ok()?);
    command
        .arg(ARGUMENT)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // A signal to the group of Liris, such as Ctrl-C, must not end the guard.
        command.process_group(0);
    }
    command.spawn().ok()?.stdin.take()
}

fn watch(input: impl Read) {
    let mut open = BTreeSet::new();
    for entry in BufReader::new(input).split(END) {
        let Ok(entry) = entry.map(|bytes| String::from_utf8_lossy(&bytes).into_owned()) else {
            break;
        };
        let mut letters = entry.chars();
        match letters.next() {
            Some('+') => open.insert(letters.as_str().to_owned()),
            Some('-') => open.remove(letters.as_str()),
            _ => false,
        };
    }
    for process in open.iter().filter_map(|entry| entry.strip_prefix("tool ")) {
        end(process);
    }
    for folder in open
        .iter()
        .filter_map(|entry| entry.strip_prefix("folder "))
    {
        // A tool can write for a moment after its end was ordered.
        for _ in 0..50 {
            match fs::remove_dir_all(folder) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => {
                    thread::sleep(Duration::from_millis(20));
                }
                _ => break,
            }
        }
    }
}

#[cfg(unix)]
fn end(process: &str) {
    if let Ok(process) = process.parse::<libc::pid_t>()
        && process > 1
    {
        // The tool was still running when Liris ended, so the number is its own.
        unsafe { libc::kill(process, libc::SIGKILL) };
    }
}

#[cfg(not(unix))]
fn end(process: &str) {
    let _ = Command::new("taskkill")
        .args(["/F", "/PID", process])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// A folder that the guard removes if Liris cannot.
pub(super) struct Folder(PathBuf);

impl Folder {
    pub(super) fn new(path: PathBuf) -> Self {
        tell(&format!("+folder {}", path.display()));
        Self(path)
    }
}

impl Deref for Folder {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
        tell(&format!("-folder {}", self.0.display()));
    }
}

/// A media tool that ends with its owner.
pub(super) struct Tool(Child);

impl Tool {
    pub(super) fn start(command: &mut Command) -> io::Result<Self> {
        let child = command.spawn()?;
        tell(&format!("+tool {}", child.id()));
        Ok(Self(child))
    }
}

impl Deref for Tool {
    type Target = Child;

    fn deref(&self) -> &Child {
        &self.0
    }
}

impl DerefMut for Tool {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

impl Drop for Tool {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
        tell(&format!("-tool {}", self.0.id()));
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn what_is_left_at_the_end_of_the_list_goes_away() {
        let folder = |name: &str| {
            let path = env::temp_dir().join(format!(
                "liris-guard-{name}-{}",
                uuid::Uuid::new_v4().simple()
            ));
            fs::create_dir(&path).unwrap();
            fs::write(path.join("part.mp4"), "x").unwrap();
            path
        };
        let sleep = || Command::new("sleep").arg("60").spawn().unwrap();
        let [left, closed] = [folder("left"), folder("closed")];
        let [mut running, mut finished] = [sleep(), sleep()];
        let list = [
            format!("+folder {}", left.display()),
            format!("+folder {}", closed.display()),
            format!("+tool {}", running.id()),
            format!("+tool {}", finished.id()),
            format!("-folder {}", closed.display()),
            format!("-tool {}", finished.id()),
        ];
        watch(list.join("\0").as_bytes());
        assert!(!running.wait().unwrap().success());
        assert!(finished.try_wait().unwrap().is_none());
        finished.kill().unwrap();
        finished.wait().unwrap();
        assert!(!left.exists());
        assert!(closed.join("part.mp4").exists());
        fs::remove_dir_all(closed).unwrap();
    }
}
