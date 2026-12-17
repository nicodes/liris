use std::{
    fs::{self, File, Metadata},
    io::{self, Read, Write},
    mem::MaybeUninit,
    os::{
        fd::AsRawFd,
        unix::{
            fs::{FileTypeExt, MetadataExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use super::{Code, Command, Error, Reply, model::State};
use crate::{
    MAX_FILE_BYTES, ProjectFile, inspect_shared_snapshot,
    project::store,
    raster::{digest, valid_digest},
};

const MAX_HEADER: usize = 256 * 1024;
const MAX_STATE: u64 = 4 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(8);
const STATE: &str = "organization.json";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    command: Command,
    credential: Option<String>,
    bytes: usize,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Response {
    value: Result<Value, Error>,
    bytes: usize,
}

/// Explicit per-user connection to a kernel-authenticated local service.
pub struct Client {
    socket: PathBuf,
    service_uid: u32,
}

impl Client {
    pub fn new(socket: impl AsRef<Path>, service_uid: u32) -> Result<Self, Error> {
        Ok(Self {
            socket: socket_path(socket.as_ref())?,
            service_uid,
        })
    }

    pub fn request(
        &self,
        command: Command,
        credential: Option<&str>,
        input: &[u8],
    ) -> Result<Reply, Error> {
        if input.len() as u64 > MAX_FILE_BYTES {
            return Err(Error::invalid("Project exceeds 32 MiB"));
        }
        let entry = self.socket.symlink_metadata().map_err(unavailable)?;
        if !entry.file_type().is_socket() || entry.uid() != self.service_uid {
            return Err(Error::new(
                Code::Unavailable,
                "The chosen socket does not belong to the selected service UID",
            ));
        }
        let mut stream = UnixStream::connect(&self.socket).map_err(unavailable)?;
        timeout(&stream)?;
        if peer_uid(&stream)? != self.service_uid {
            return Err(Error::new(
                Code::Denied,
                "The local service UID does not match",
            ));
        }
        let mut request = Request {
            command,
            credential: credential.map(str::to_owned),
            bytes: input.len(),
        };
        let encoded = encode(&request, MAX_HEADER as u64);
        let _credential = request.credential.take().map(Zeroizing::new);
        let header = Zeroizing::new(encoded?);
        write_frame(&mut stream, &header)?;
        let mut acknowledgement = [0u8];
        stream
            .read_exact(&mut acknowledgement)
            .map_err(unavailable)?;
        match acknowledgement[0] {
            1 => stream.write_all(input).map_err(unavailable)?,
            0 => {}
            _ => {
                return Err(Error::new(
                    Code::Corrupt,
                    "Invalid response from the local service",
                ));
            }
        }
        let response: Response = read_frame(&mut stream)?;
        if response.bytes as u64 > MAX_FILE_BYTES {
            return Err(Error::new(
                Code::Corrupt,
                "The response payload exceeds 32 MiB",
            ));
        }
        let value = response.value?;
        let mut bytes = vec![0; response.bytes];
        stream.read_exact(&mut bytes).map_err(unavailable)?;
        Ok(Reply { value, bytes })
    }
}

pub fn init(
    root: &Path,
    name: String,
    owner_uid: u32,
    demo_same_uid: bool,
) -> Result<Value, Error> {
    let (root, uid) = private_root(root)?;
    if fs::read_dir(&root).map_err(unavailable)?.next().is_some() {
        return Err(Error::invalid("Choose an empty private service directory"));
    }
    let loaded = State::bootstrap(name, owner_uid, uid, demo_same_uid)?;
    store_state(&root, &loaded.state, false)?;
    Ok(
        json!({"organization":loaded.organization,"service_uid":uid,"access_revision":0,
        "demo_same_uid":demo_same_uid}),
    )
}

pub fn serve(
    root: &Path,
    socket: &Path,
    ready: impl FnOnce(Value) -> Result<(), Error>,
) -> Result<(), Error> {
    let (root, uid) = private_root(root)?;
    let socket = socket_path(socket)?;
    if socket.starts_with(&root) {
        return Err(Error::invalid(
            "Place the service socket outside the private data directory",
        ));
    }
    let parent = socket
        .parent()
        .ok_or_else(|| Error::invalid("Choose a socket filename"))?;
    let directory = parent.symlink_metadata().map_err(unavailable)?;
    if !directory.is_dir() || directory.uid() != uid || directory.mode() & 0o022 != 0 {
        return Err(Error::invalid(
            "The socket directory must belong to the service UID and forbid writes by other users",
        ));
    }
    let _lock = ProjectFile::new(root.join(STATE))
        .lock()
        .map_err(storage_error)?;
    let mut state: State = serde_json::from_slice(&read_regular(&root.join(STATE), MAX_STATE)?)
        .map_err(|_| Error::new(Code::Corrupt, "The organization state is invalid"))?;
    state.validate(uid)?;
    let listener = UnixListener::bind(&socket).map_err(unavailable)?;
    let entry = socket.symlink_metadata().map_err(unavailable)?;
    let _socket = SocketEntry {
        path: socket.clone(),
        dev: entry.dev(),
        inode: entry.ino(),
    };
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o666)).map_err(unavailable)?;
    ready(json!({"ready":true,"service_uid":uid,"demo_same_uid":state.demo_same_uid}))?;
    for stream in listener.incoming() {
        let mut stream = stream.map_err(unavailable)?;
        let _ = handle(&root, &mut state, &mut stream);
    }
    Ok(())
}

fn handle(root: &Path, state: &mut State, stream: &mut UnixStream) -> Result<(), Error> {
    timeout(stream)?;
    let uid = peer_uid(stream)?;
    let mut request: Request = match read_frame(stream) {
        Ok(request) => request,
        Err(error) => return reject(stream, error),
    };
    let credential = request.credential.take().map(Zeroizing::new);
    let actor = match state.authenticate(uid, credential.as_deref().map(String::as_str)) {
        Ok(actor) => actor,
        Err(error) => return reject(stream, error),
    };
    let publish = matches!(request.command, Command::Publish { .. });
    if request.bytes as u64 > MAX_FILE_BYTES
        || (!publish && request.bytes != 0)
        || (publish && request.bytes == 0)
    {
        return reject(stream, Error::invalid("Invalid native snapshot length"));
    }
    let mut next = state.clone();
    if publish && let Err(error) = state.authorize_publish(&actor, &request.command) {
        let _ = next.execute(&actor, request.command, None);
        commit(root, state, next)?;
        return reject(stream, error);
    }
    stream.write_all(&[1]).map_err(unavailable)?;
    let mut input = vec![0; request.bytes];
    stream.read_exact(&mut input).map_err(unavailable)?;
    let meta = if publish {
        match inspect_shared_snapshot(&input) {
            Ok(info) => Some(info),
            Err(_) => {
                let _ = next.execute(&actor, request.command, None);
                commit(root, state, next)?;
                return respond(
                    stream,
                    Err(Error::invalid("Invalid shared native snapshot")),
                    &[],
                );
            }
        }
    } else {
        None
    };
    let result = next.execute(&actor, request.command, meta.clone());
    let outcome = match result {
        Ok(outcome) => outcome,
        Err(error) => {
            commit(root, state, next)?;
            return respond(stream, Err(error), &[]);
        }
    };
    if let Some(meta) = meta
        && let Err(error) = save_snapshot(root, &meta.digest, &input)
    {
        return respond(stream, Err(error), &[]);
    }
    let bytes = match outcome.fetch {
        Some(hash) => match read_snapshot(root, &hash) {
            Ok(bytes) => Zeroizing::new(bytes),
            Err(error) => return respond(stream, Err(error), &[]),
        },
        None => Zeroizing::new(outcome.secret.map_or_else(Vec::new, String::into_bytes)),
    };
    if let Err(error) = commit(root, state, next) {
        return respond(stream, Err(error), &[]);
    }
    respond(stream, Ok(outcome.value), &bytes)
}

fn commit(root: &Path, current: &mut State, revised: State) -> Result<(), Error> {
    if current.revision() != revised.revision() {
        store_state(root, &revised, true)?;
        *current = revised;
    }
    Ok(())
}

fn save_snapshot(root: &Path, hash: &str, bytes: &[u8]) -> Result<(), Error> {
    let path = snapshot_path(root, hash)?;
    match path.symlink_metadata() {
        Ok(_) => {
            if read_snapshot(root, hash)? != bytes {
                return Err(Error::new(
                    Code::Corrupt,
                    "An immutable snapshot differs from its digest",
                ));
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            store(&path, bytes, false).map_err(storage_error)?;
        }
        Err(error) => return Err(unavailable(error)),
    }
    Ok(())
}

fn read_snapshot(root: &Path, hash: &str) -> Result<Vec<u8>, Error> {
    let bytes = read_regular(&snapshot_path(root, hash)?, MAX_FILE_BYTES)?;
    if digest(&bytes) != hash {
        return Err(Error::new(
            Code::Corrupt,
            "The stored snapshot digest does not match",
        ));
    }
    Ok(bytes)
}

fn snapshot_path(root: &Path, hash: &str) -> Result<PathBuf, Error> {
    if !valid_digest(hash) {
        return Err(Error::new(Code::Corrupt, "Invalid snapshot identifier"));
    }
    Ok(root.join(format!("snapshot-{hash}.json")))
}

fn store_state(root: &Path, state: &State, overwrite: bool) -> Result<(), Error> {
    let data = encode(state, MAX_STATE)?;
    store(&root.join(STATE), &data, overwrite).map_err(storage_error)
}

fn private_root(root: &Path) -> Result<(PathBuf, u32), Error> {
    let root = checked_directory(root)?;
    let metadata = root.symlink_metadata().map_err(unavailable)?;
    // SAFETY: geteuid takes no arguments or pointers.
    let uid = unsafe { libc::geteuid() };
    if metadata.uid() != uid || metadata.mode() & 0o077 != 0 {
        return Err(Error::invalid(
            "The service data directory must be private and owned by its service UID",
        ));
    }
    Ok((root, uid))
}

fn checked_directory(path: &Path) -> Result<PathBuf, Error> {
    let input = path.to_string_lossy();
    if input.starts_with("//") || input.contains("://") {
        return Err(Error::invalid("Choose a local directory"));
    }
    let path = std::path::absolute(path).map_err(unavailable)?;
    for ancestor in path.ancestors() {
        if !ancestor.symlink_metadata().map_err(unavailable)?.is_dir() {
            return Err(Error::invalid(
                "Service and socket directories must be ordinary directories without links",
            ));
        }
    }
    fs::canonicalize(path).map_err(unavailable)
}

fn socket_path(path: &Path) -> Result<PathBuf, Error> {
    let name = path
        .file_name()
        .ok_or_else(|| Error::invalid("Choose a socket filename"))?;
    let parent = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    Ok(checked_directory(parent)?.join(name))
}

struct SocketEntry {
    path: PathBuf,
    dev: u64,
    inode: u64,
}

impl Drop for SocketEntry {
    fn drop(&mut self) {
        if self.path.symlink_metadata().is_ok_and(|entry| {
            entry.file_type().is_socket() && entry.dev() == self.dev && entry.ino() == self.inode
        }) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn read_regular(path: &Path, limit: u64) -> Result<Vec<u8>, Error> {
    let before = path.symlink_metadata().map_err(unavailable)?;
    if !before.is_file() || before.len() > limit {
        return Err(Error::new(
            Code::Corrupt,
            "An organization data file is not a bounded regular file",
        ));
    }
    let file = File::open(path).map_err(unavailable)?;
    let opened = file.metadata().map_err(unavailable)?;
    if !same_entry(&before, &opened) {
        return Err(Error::new(
            Code::Corrupt,
            "An organization data file changed while opening",
        ));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(unavailable)?;
    if bytes.len() as u64 > limit {
        return Err(Error::new(
            Code::Corrupt,
            "An organization data file exceeds its size limit",
        ));
    }
    Ok(bytes)
}

fn same_entry(first: &Metadata, second: &Metadata) -> bool {
    (first.dev(), first.ino()) == (second.dev(), second.ino())
}

fn peer_uid(stream: &UnixStream) -> Result<u32, Error> {
    let mut credentials = MaybeUninit::<libc::ucred>::uninit();
    let expected = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let mut length = expected;
    // SAFETY: both output pointers address correctly sized writable storage for SO_PEERCRED.
    let status = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            credentials.as_mut_ptr().cast(),
            &mut length,
        )
    };
    if status != 0 || length != expected {
        return Err(Error::new(
            Code::Unavailable,
            "The kernel could not identify the local peer",
        ));
    }
    // SAFETY: successful SO_PEERCRED with the expected length initialized the structure.
    let uid = unsafe { credentials.assume_init() }.uid;
    let overflow = fs::read_to_string("/proc/sys/kernel/overflowuid")
        .ok()
        .and_then(|value| value.trim().parse::<u32>().ok())
        .ok_or_else(|| {
            Error::new(
                Code::Unavailable,
                "Cannot check the kernel peer identity range",
            )
        })?;
    if uid == overflow || uid == u32::MAX {
        return Err(Error::denied());
    }
    Ok(uid)
}

fn timeout(stream: &UnixStream) -> Result<(), Error> {
    stream
        .set_read_timeout(Some(TIMEOUT))
        .map_err(unavailable)?;
    stream.set_write_timeout(Some(TIMEOUT)).map_err(unavailable)
}

fn write_frame(stream: &mut UnixStream, bytes: &[u8]) -> Result<(), Error> {
    let size =
        u32::try_from(bytes.len()).map_err(|_| Error::invalid("Oversized organization message"))?;
    stream.write_all(&size.to_be_bytes()).map_err(unavailable)?;
    stream.write_all(bytes).map_err(unavailable)
}

fn read_frame<T: DeserializeOwned>(stream: &mut UnixStream) -> Result<T, Error> {
    let mut size = [0u8; 4];
    stream.read_exact(&mut size).map_err(unavailable)?;
    let size = u32::from_be_bytes(size) as usize;
    if size == 0 || size > MAX_HEADER {
        return Err(Error::invalid("Invalid organization message length"));
    }
    let mut bytes = Zeroizing::new(vec![0; size]);
    stream.read_exact(&mut bytes).map_err(unavailable)?;
    serde_json::from_slice(&bytes).map_err(|_| Error::invalid("Invalid organization message"))
}

fn encode(data: &impl Serialize, limit: u64) -> Result<Vec<u8>, Error> {
    let bytes =
        serde_json::to_vec(data).map_err(|_| Error::invalid("Cannot encode organization data"))?;
    if bytes.len() as u64 > limit {
        return Err(Error::invalid("Organization data reached its size limit"));
    }
    Ok(bytes)
}

fn reject(stream: &mut UnixStream, error: Error) -> Result<(), Error> {
    stream.write_all(&[0]).map_err(unavailable)?;
    respond(stream, Err(error), &[])
}

fn respond(
    stream: &mut UnixStream,
    value: Result<Value, Error>,
    bytes: &[u8],
) -> Result<(), Error> {
    let header = encode(
        &Response {
            value,
            bytes: bytes.len(),
        },
        MAX_HEADER as u64,
    )?;
    write_frame(stream, &header)?;
    stream.write_all(bytes).map_err(unavailable)
}

fn unavailable(error: io::Error) -> Error {
    Error::new(
        Code::Unavailable,
        format!(
            "Local organization storage or transport is unavailable ({})",
            error.kind()
        ),
    )
}

fn storage_error(error: crate::ProjectError) -> Error {
    match error {
        crate::ProjectError::Storage { source, .. } => unavailable(source),
        _ => Error::new(
            Code::Unavailable,
            "The local organization store could not be written safely",
        ),
    }
}
