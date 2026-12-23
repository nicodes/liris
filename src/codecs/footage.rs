//! Pictures of linked footage, decoded as a stream while a document renders.
//!
//! One FFmpeg process serves one clip clock. It gives exactly one picture for each project
//! frame, so a render that asks for rising frames never seeks. Several threads can ask at
//! the same time. A picture that one thread skips stays in memory until another asks for it.
use std::{
    collections::VecDeque,
    fs::{File, Metadata},
    io::{Read, Seek},
    path::PathBuf,
    process::{Child, ChildStdout, Stdio},
    sync::{Arc, Mutex, MutexGuard},
};

use super::{
    CodecTools,
    process::{Scratch, io_error},
};
use crate::{
    animation_export::frame_rate,
    raster::Footage,
    recordings::{RecordingRoot, RecordingSource, same_recording_file},
};

/// Decoders that stay open. More clips than this at one frame still work, but seek each time.
const MAX_STREAMS: usize = 8;
/// Pictures that nobody asked for yet, in one stream.
const MAX_WAITING_BYTES: usize = 384 * 1024 * 1024;
/// Pictures that were already used and can be used again by a second layer or thread.
const KEPT_PICTURES: usize = 3;
/// A longer jump starts a new decoder at the wanted frame.
const MAX_SKIP_SECONDS: f64 = 2.0;
/// Pictures decoded ahead of the first request, because threads can ask in a mixed order.
const LEAD_IN: u32 = 12;
/// The same for footage that plays backward, where one decoder serves this many frames.
const BACKWARD_LEAD: u32 = 30;
const PREROLL_US: u64 = 500_000;
/// Tolerance for timestamps that were rounded to microseconds.
const ROUNDING_US: f64 = 200.0;

/// Pixels of one picture, without padding: RGB, or straight RGBA if the recording has alpha.
pub(crate) type Picture = Arc<Vec<u8>>;

/// Finds linked recordings and keeps their decoders open.
pub(crate) struct FootageMedia {
    roots: Vec<PathBuf>,
    /// The folder of the project. The media folders of scenes are relative to it.
    home: Option<PathBuf>,
    /// Pictures decoded ahead of the first request.
    lead: u32,
    sources: Arc<Mutex<Vec<Arc<Source>>>>,
    streams: Mutex<Vec<Arc<Slot>>>,
}

impl std::fmt::Debug for FootageMedia {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FootageMedia")
            .field("roots", &self.roots)
            .finish_non_exhaustive()
    }
}

/// One recording whose bytes were compared with the project.
struct Source {
    recording: RecordingSource,
    root: RecordingRoot,
    identity: Metadata,
    tools: CodecTools,
    untagged_hd: bool,
    alpha: bool,
}

#[derive(Clone, PartialEq)]
struct Clip {
    sha256: String,
    offset_us: u64,
    /// Bits of the source time between two project frames.
    step: u64,
    crop: Option<[u32; 4]>,
}

struct Slot {
    clip: Clip,
    stream: Mutex<Option<Stream>>,
}

struct Stream {
    child: Child,
    pipe: ChildStdout,
    scratch: Scratch,
    next: u32,
    end: u32,
    size: usize,
    waiting: VecDeque<(u32, Picture)>,
    used: VecDeque<(u32, Picture)>,
    /// The memory of a picture that nobody holds any more.
    spare: Option<Vec<u8>>,
}

fn guard<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic elsewhere leaves only a cache behind. Each entry is still complete.
    lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl FootageMedia {
    /// Recordings are looked up in each folder, in order.
    pub(crate) fn new(roots: Vec<PathBuf>, home: Option<PathBuf>) -> Self {
        Self {
            roots,
            home,
            lead: LEAD_IN,
            sources: Arc::default(),
            streams: Mutex::default(),
        }
    }

    /// The media of a scene inside this project. Its own folder comes first.
    pub(crate) fn of_scene(&self, folder: Option<&str>) -> Self {
        let mut roots = Vec::new();
        if let (Some(home), Some(folder)) = (&self.home, folder) {
            let path = home.join(folder);
            roots.push(std::fs::canonicalize(&path).unwrap_or(path));
        }
        for root in &self.roots {
            if !roots.contains(root) {
                roots.push(root.clone());
            }
        }
        Self::new(roots, None)
    }

    /// Own decoders for one thread that asks for rising frames. The recordings are
    /// checked one time for all threads.
    pub(crate) fn in_order(&self) -> Self {
        Self {
            roots: self.roots.clone(),
            home: self.home.clone(),
            lead: 0,
            sources: Arc::clone(&self.sources),
            streams: Mutex::default(),
        }
    }

    /// The picture that the recording shows at `index` frames after the clip clock starts.
    pub(crate) fn picture(
        &self,
        recording: &RecordingSource,
        footage: &Footage,
        index: u32,
        (width, height): (u32, u32),
    ) -> Result<Picture, String> {
        let source = self.source(recording)?;
        let clip = Clip {
            sha256: recording.sha256.clone(),
            offset_us: footage.offset_us,
            step: footage.step_us().to_bits(),
            crop: footage.crop,
        };
        let slot = {
            let mut slots = guard(&self.streams);
            let slot = match slots.iter().position(|slot| slot.clip == clip) {
                Some(at) => slots.remove(at),
                None => {
                    if slots.len() == MAX_STREAMS {
                        slots.remove(0);
                    }
                    Arc::new(Slot {
                        clip,
                        stream: Mutex::default(),
                    })
                }
            };
            slots.push(Arc::clone(&slot));
            slot
        };
        let mut current = guard(&slot.stream);
        let reach = (footage.fps * MAX_SKIP_SECONDS) as u32;
        let mut waiting = VecDeque::new();
        if let Some(stream) = current.as_mut() {
            if let Some(picture) = stream.held(index) {
                return Ok(picture);
            }
            if index < stream.next || index - stream.next > reach {
                if footage.reverse {
                    // Another thread can still ask for these.
                    waiting = std::mem::take(&mut stream.waiting);
                }
                *current = None;
            }
        }
        if current.is_none() {
            let lead = if footage.reverse {
                BACKWARD_LEAD
            } else {
                self.lead
            };
            let start = index.saturating_sub(lead);
            let mut stream = source.open(footage, start, (width, height))?;
            stream.waiting = waiting;
            *current = Some(stream);
        }
        let stream = current.as_mut().expect("open footage stream");
        let result = stream.read_to(index);
        if result.is_err() {
            *current = None;
        }
        result.map_err(|error| {
            format!(
                "Recording {:?} ({}) cannot be decoded at {:.3} seconds: {error}",
                recording.id,
                recording.path,
                footage.time_us(index) as f64 / 1_000_000.0
            )
        })
    }

    fn source(&self, recording: &RecordingSource) -> Result<Arc<Source>, String> {
        let mut sources = guard(&self.sources);
        if let Some(source) = sources
            .iter()
            .find(|source| source.recording.sha256 == recording.sha256)
        {
            return Ok(Arc::clone(source));
        }
        let mut searched = Vec::new();
        for path in &self.roots {
            let Ok(root) = RecordingRoot::new(path) else {
                continue;
            };
            if root.has_movie(&recording.path) {
                let source = Arc::new(Source::verify(root, recording)?);
                sources.push(Arc::clone(&source));
                return Ok(source);
            }
            searched.push(path.display().to_string());
        }
        Err(format!(
            "Recording {:?} is linked as {:?}, which is not in {}. Pass --media-root DIR, or set LIRIS_MEDIA_ROOT to the folder that holds it",
            recording.id,
            recording.path,
            if searched.is_empty() {
                "any media folder".to_owned()
            } else {
                searched.join(" or ")
            }
        ))
    }
}

impl Source {
    fn verify(root: RecordingRoot, recording: &RecordingSource) -> Result<Self, String> {
        let (file, identity) = root
            .open_verified_with_stamp(recording, || false)
            .map_err(|error| format!("Recording {:?}: {error}", recording.id))?;
        let tools = CodecTools::discover()?;
        let probe = tools.probe_recording(&file)?;
        let color = probe.color;
        if matches!(
            color.transfer.as_deref(),
            Some("smpte2084" | "arib-std-b67")
        ) {
            return Err(format!(
                "Recording {:?} is HDR. Convert it to SDR (BT.709) before you place it as footage",
                recording.id
            ));
        }
        Ok(Self {
            // FFmpeg reads untagged pictures as BT.601. Untagged HD video is BT.709.
            untagged_hd: matches!(color.matrix.as_deref(), None | Some("unknown"))
                && recording.width.max(recording.height) >= 1280,
            alpha: probe.alpha,
            recording: recording.clone(),
            root,
            identity,
            tools,
        })
    }

    /// Each decoder needs its own file position, so it opens the verified file again.
    fn file(&self) -> Result<File, String> {
        let mut file = self
            .root
            .open_movie(&self.recording.path)
            .map_err(io_error)?;
        if !same_recording_file(&self.identity, &file.metadata().map_err(io_error)?) {
            return Err(format!(
                "Recording {:?} changed while the project rendered",
                self.recording.id
            ));
        }
        file.rewind().map_err(io_error)?;
        Ok(file)
    }

    fn open(
        &self,
        footage: &Footage,
        first: u32,
        (width, height): (u32, u32),
    ) -> Result<Stream, String> {
        let scratch = Scratch::new()?;
        let shown = footage.time_us(first);
        let seek = shown.saturating_sub(PREROLL_US);
        let end = footage.frames();
        let (rate, scale) = frame_rate(footage.fps);
        let speed = footage.rate / 100.0;
        // Move the wanted time to zero. Then `fps` holds the last picture at or before each
        // project frame, also for recordings with a variable frame rate.
        let origin = (shown - seek) as f64 + ROUNDING_US;
        let crop = footage.crop.map_or(String::new(), |[x, y, w, h]| {
            format!("crop=w={w}:h={h}:x={x}:y={y}:exact=1,")
        });
        let mut filter = format!(
            "settb=AVTB,setpts=(PTS-{origin})/{speed},fps=fps={rate}/{scale}:start_time=0:round=up,tpad=stop=-1:stop_mode=clone,{crop}scale=w={width}:h={height}"
        );
        if self.untagged_hd {
            filter.push_str(":in_color_matrix=bt709");
        }
        let (format, channels) = if self.alpha {
            ("rgba", 4)
        } else {
            ("rgb24", 3)
        };
        filter.push_str(",format=");
        filter.push_str(format);
        let mut command = self.tools.ffmpeg();
        if seek > 0 {
            command
                .args(["-noaccurate_seek", "-ss"])
                .arg(format!("{seek}us"));
        }
        command
            .args([
                "-protocol_whitelist",
                "fd",
                "-f",
                "mov",
                "-enable_drefs",
                "0",
                "-use_absolute_path",
                "0",
                "-threads",
                "2",
                "-max_pixels",
                "33554432",
                "-i",
                "fd:",
                "-map",
            ])
            .arg(format!("0:{}", self.recording.video_stream_index))
            .args(["-an", "-sn", "-dn", "-vf", &filter, "-frames:v"])
            .arg((end - first).to_string())
            .args(["-fps_mode", "passthrough", "-f", "rawvideo", "pipe:1"]);
        let mut child = command
            .current_dir(scratch.path(""))
            .stdin(Stdio::from(self.file()?))
            .stdout(Stdio::piped())
            .stderr(File::create(scratch.path("footage.log")).map_err(io_error)?)
            .spawn()
            .map_err(|error| format!("cannot start FFmpeg: {error}"))?;
        let pipe = child.stdout.take().expect("child stdout pipe");
        widen(&pipe);
        Ok(Stream {
            child,
            pipe,
            scratch,
            next: first,
            end,
            size: width as usize * height as usize * channels,
            waiting: VecDeque::new(),
            used: VecDeque::new(),
            spare: None,
        })
    }
}

/// Asks for a larger pipe, because one picture is about a hundred default pipes.
fn widen(pipe: &ChildStdout) {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        // The descriptor is open for the whole call. A refusal only keeps the default size.
        unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_SETPIPE_SZ, 1024 * 1024) };
    }
    #[cfg(not(target_os = "linux"))]
    let _ = pipe;
}

impl Stream {
    /// A picture that is still in memory.
    fn held(&mut self, index: u32) -> Option<Picture> {
        if let Some(at) = self.waiting.iter().position(|(held, _)| *held == index) {
            let (_, picture) = self.waiting.remove(at)?;
            self.keep(index, &picture);
            return Some(picture);
        }
        self.used
            .iter()
            .find(|(held, _)| *held == index)
            .map(|(_, picture)| Arc::clone(picture))
    }

    fn keep(&mut self, index: u32, picture: &Picture) {
        if self.used.len() == KEPT_PICTURES {
            let old = self.used.pop_front();
            self.recycle(old);
        }
        self.used.push_back((index, Arc::clone(picture)));
    }

    fn recycle(&mut self, old: Option<(u32, Picture)>) {
        self.spare = old
            .and_then(|(_, picture)| Arc::try_unwrap(picture).ok())
            .or(self.spare.take());
    }

    fn read_to(&mut self, index: u32) -> Result<Picture, String> {
        if index >= self.end {
            return Err("the frame is after the end of the recording".into());
        }
        loop {
            let mut pixels = self.spare.take().unwrap_or_else(|| vec![0; self.size]);
            if self.pipe.read_exact(&mut pixels).is_err() {
                return Err(self.failure());
            }
            let (at, picture) = (self.next, Arc::new(pixels));
            self.next += 1;
            if at == index {
                self.keep(at, &picture);
                return Ok(picture);
            }
            if (self.waiting.len() + 1) * self.size > MAX_WAITING_BYTES {
                let old = self.waiting.pop_front();
                self.recycle(old);
            }
            self.waiting.push_back((at, picture));
        }
    }

    fn failure(&mut self) -> String {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let mut log = String::new();
        if let Ok(file) = File::open(self.scratch.path("footage.log")) {
            let _ = file.take(2048).read_to_string(&mut log);
        }
        match log.trim() {
            "" => "FFmpeg gave no picture".into(),
            log => log.to_owned(),
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
