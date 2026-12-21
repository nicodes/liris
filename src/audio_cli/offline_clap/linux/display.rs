//! A one-job X server in a sibling Linux sandbox. Shared data is limited to the
//! private pathname socket and its per-job authorization file.
use std::{
    fs::{self, DirBuilder, OpenOptions},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, FileTypeExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use super::{
    BWRAP, close_inherited,
    lifecycle::{Service, Startup},
};
use crate::Result;
use std::os::unix::process::CommandExt;

const XVFB: &str = "/usr/bin/Xvfb";
const XKBCOMP: &str = "/usr/bin/xkbcomp";
const X11: &str = "/tmp/.X11-unix";
const SOCKET: &str = "/tmp/.X11-unix/X91";
const AUTH: &str = "/session.xauth";
const STARTUP: Duration = Duration::from_secs(3);
pub(super) const ADDRESS: &std::ffi::CStr = c":91";
const CLIENT_LIBRARIES: &[&str] = &[
    "/usr/lib/x86_64-linux-gnu/libX11.so.6",
    "/usr/lib/x86_64-linux-gnu/libxcb.so.1",
    "/usr/lib/x86_64-linux-gnu/libXau.so.6",
    "/usr/lib/x86_64-linux-gnu/libXdmcp.so.6",
];

struct SessionDir(PathBuf);

impl SessionDir {
    fn clean(&self) -> Result<()> {
        match fs::remove_dir_all(&self.0) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!(
                "Could not remove the private editor directory: {error}"
            )),
        }
    }
}

impl Drop for SessionDir {
    fn drop(&mut self) {
        let _ = self.clean();
    }
}

pub(super) struct Display {
    service: Service,
    dir: SessionDir,
}

impl Display {
    pub(super) fn start(cancelled: &dyn Fn() -> bool) -> Result<Self> {
        for path in [XVFB, XKBCOMP]
            .into_iter()
            .chain(CLIENT_LIBRARIES.iter().copied())
        {
            if !Path::new(path).is_file() {
                return Err(format!(
                    "Native editor review requires the fixed system runtime file {path}"
                ));
            }
        }
        let mut entropy = [0_u8; 32];
        if unsafe {
            libc::getrandom(
                entropy.as_mut_ptr().cast(),
                entropy.len(),
                libc::GRND_NONBLOCK,
            )
        } != entropy.len() as isize
        {
            return Err("Could not establish isolated display authentication".into());
        }
        let name = entropy[..16]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let path = Path::new("/tmp").join(format!("liris-editor-{name}"));
        DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(|error| format!("Cannot create the private editor session: {error}"))?;
        let dir = SessionDir(path);
        let (service, expires) = match Self::launch(&dir, &entropy[16..], cancelled) {
            Ok(started) => started,
            Err(error) => return cleanup_error(error, dir.clean()),
        };
        let display = Self { service, dir };
        match display.ready(expires, cancelled) {
            Ok(()) => Ok(display),
            Err(error) => cleanup_error(error, display.close()),
        }
    }

    fn launch(
        dir: &SessionDir,
        cookie: &[u8],
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(Service, Instant)> {
        fs::create_dir(dir.0.join("socket")).map_err(|error| error.to_string())?;
        let mut auth = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o400)
            .open(dir.0.join("auth"))
            .map_err(|error| error.to_string())?;
        write_authority(&mut auth, cookie).map_err(|error| error.to_string())?;
        drop(auth);

        let mut command = Command::new(BWRAP);
        command.env_clear().args([
            "--unshare-all",
            "--unshare-user",
            "--disable-userns",
            "--assert-userns-disabled",
            "--as-pid-1",
            "--die-with-parent",
            "--new-session",
            "--clearenv",
            "--cap-drop",
            "ALL",
            "--tmpfs",
            "/tmp",
            "--dev",
            "/dev",
            "--ro-bind",
            "/lib64/ld-linux-x86-64.so.2",
            "/lib64/ld-linux-x86-64.so.2",
            "--ro-bind",
            "/usr/lib/x86_64-linux-gnu",
            "/usr/lib/x86_64-linux-gnu",
            "--symlink",
            "usr/lib",
            "/lib",
            "--ro-bind",
            "/bin/sh",
            "/bin/sh",
            "--ro-bind",
            XVFB,
            XVFB,
            "--ro-bind",
            XKBCOMP,
            XKBCOMP,
        ]);
        let startup = Startup::new(&mut command)
            .map_err(|error| format!("Cannot supervise isolated Xvfb: {error}"))?;
        let startup_fd = startup.inherited();
        for path in [
            "/usr/share/X11",
            "/usr/share/xkeyboard-config-2",
            "/usr/share/fonts/X11",
        ] {
            if Path::new(path).is_dir() {
                command.args(["--ro-bind", path, path]);
            }
        }
        command
            .args(["--bind"])
            .arg(dir.0.join("socket"))
            .arg(X11)
            .args(["--ro-bind"])
            .arg(dir.0.join("auth"))
            .arg(AUTH)
            .args([
                "--remount-ro",
                "/",
                "--chdir",
                "/",
                "--",
                XVFB,
                ":91",
                "-screen",
                "0",
                "1024x768x24",
                "-cc",
                "4",
                "-nolisten",
                "tcp",
                "-noreset",
                "-extension",
                "GLX",
                "-extension",
                "MIT-SHM",
                "-auth",
                AUTH,
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // The trusted server must not inherit host descriptors either.
        unsafe {
            command.pre_exec(move || {
                close_inherited(libc::CLOSE_RANGE_CLOEXEC)?;
                if libc::fcntl(startup_fd, libc::F_SETFD, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
                let cap = libc::rlimit {
                    rlim_cur: 256 * 1024 * 1024,
                    rlim_max: 256 * 1024 * 1024,
                };
                if libc::setrlimit(libc::RLIMIT_AS, &cap) != 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = command
            .spawn()
            .map_err(|error| format!("Cannot start isolated Xvfb: {error}"))?;
        let expires = Instant::now() + STARTUP;
        let service = startup.service(
            child,
            expires,
            "Xvfb",
            "3-second startup deadline",
            cancelled,
        )?;
        Ok((service, expires))
    }

    fn ready(&self, expires: Instant, cancelled: &dyn Fn() -> bool) -> Result<()> {
        let socket = self.dir.0.join("socket/X91");
        loop {
            if cancelled() {
                return Err("Native editor review cancelled".into());
            }
            if self.service.exited()? {
                return Err("The isolated Xvfb could not start with the fixed system runtime, fonts and keyboard configuration".into());
            }
            if fs::symlink_metadata(&socket).is_ok_and(|metadata| metadata.file_type().is_socket())
            {
                return Ok(());
            }
            if Instant::now() >= expires {
                return Err("The isolated Xvfb reached its 3-second startup deadline".into());
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    pub(super) fn configure_worker(&self, command: &mut Command) {
        command
            .args(["--ro-bind"])
            .arg(self.dir.0.join("socket/X91"))
            .arg(SOCKET)
            .args(["--ro-bind"])
            .arg(self.dir.0.join("auth"))
            .arg(AUTH)
            .args(["--setenv", "XAUTHORITY", AUTH])
            .args(["--setenv", "DISPLAY", ":91"]);
        for library in CLIENT_LIBRARIES {
            command.args(["--ro-bind", library, library]);
        }
    }
}

impl Display {
    pub(super) fn close(mut self) -> Result<()> {
        let service = self.service.shutdown();
        let directory = self.dir.clean();
        match service {
            Ok(()) => directory,
            Err(error) => cleanup_error(error, directory),
        }
    }
}

fn cleanup_error<T>(error: String, cleanup: Result<()>) -> Result<T> {
    Err(match cleanup {
        Ok(()) => error,
        Err(cleanup) => format!("{error}; {cleanup}"),
    })
}

fn write_authority(mut out: impl Write, cookie: &[u8]) -> io::Result<()> {
    out.write_all(&u16::MAX.to_be_bytes())?; // Xauthority FamilyWild, private server only
    for field in [b"".as_slice(), b"91", b"MIT-MAGIC-COOKIE-1", cookie] {
        out.write_all(&(field.len() as u16).to_be_bytes())?;
        out.write_all(field)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authority_file_matches_single_private_display() {
        let mut auth = Vec::new();
        write_authority(&mut auth, &[0xa7; 16]).unwrap();
        let mut expected = b"\xff\xff\0\0\0\x0291\0\x12MIT-MAGIC-COOKIE-1\0\x10".to_vec();
        expected.extend([0xa7; 16]);
        assert_eq!(auth, expected);
    }
}
