//! Derived recording proxies in an explicitly selected local cache directory.
//! Cached media always resolves through an open, verified descriptor.

use std::{
    env,
    fs::File,
    io::{self, Read, Write},
    path::Path,
    sync::OnceLock,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use super::{
    RecordingAudio, RecordingRational, RecordingRoot, RecordingSource, container,
    fingerprint_cancellable, local_error,
    root::{CacheDirectory, same_file},
};

const MAX_PROXY_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_CACHE_BYTES: u64 = 12 * 1024 * 1024 * 1024;
const MAX_SLOTS: usize = 64;
const MAX_ENTRY_BYTES: u64 = 16 * 1024;
const PROXY_VERSION: u8 = 1;

pub struct ProxyCache {
    root: RecordingRoot,
    directory: OnceLock<Result<CacheDirectory, String>>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProxyMetadata {
    pub source_sha256: String,
    pub source_video_stream_index: u32,
    pub source_time_base: RecordingRational,
    pub source_origin_us: i64,
    pub source_rotation: i16,
    pub sha256: String,
    pub byte_length: u64,
    pub duration_us: u64,
    /// The normalized presentation origin in the proxy's own container clock.
    pub origin_us: i64,
    pub width: u32,
    pub height: u32,
    pub rotation: i16,
    pub time_base: RecordingRational,
    pub fps: RecordingRational,
    pub video_stream_index: u32,
    pub audio: Option<RecordingAudio>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) audio_end_sample: Option<i64>,
}

/// Keep this handle for the lifetime of the seek or playback session.
/// Proxy verification reads its bytes once, independently of the original.
pub struct VerifiedProxy {
    file: File,
    stamp: std::fs::Metadata,
    metadata: ProxyMetadata,
    source: ProxySourceIdentity,
}

impl VerifiedProxy {
    pub fn metadata(&self) -> &ProxyMetadata {
        &self.metadata
    }

    /// Borrow the owned descriptor for sequential media operations.
    pub fn file(&mut self) -> &mut File {
        &mut self.file
    }

    pub(super) fn into_recording(
        self,
        source: &RecordingSource,
    ) -> Result<(File, std::fs::Metadata, ProxyMetadata), String> {
        if self.source != ProxySourceIdentity::from(source) {
            return Err("Verified proxy belongs to a different recording".into());
        }
        Ok((self.file, self.stamp, self.metadata))
    }

    pub fn check_unchanged(&self) -> Result<(), String> {
        if !same_file(&self.stamp, &self.file.metadata().map_err(local_error)?) {
            return Err("Recording proxy changed while open".into());
        }
        Ok(())
    }
}

pub enum ProxyResolution {
    Ready(Box<VerifiedProxy>),
    Missing,
    Stale,
    Invalid(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OriginalPresence {
    Present,
    Missing,
    ChangedSize,
    Unsafe,
    RootNotConfigured,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyStage {
    VerifyOriginal,
    Encode,
    VerifyProxy,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProxyProgress {
    job: String,
    pub stage: ProxyStage,
    pub position_us: u64,
    pub duration_us: u64,
    pub written_bytes: u64,
}

/// Only immutable media facts participate in cache identity. A link's project
/// ID, pathname and editable transcript are absent from the manifest.
#[derive(Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct ProxySourceIdentity {
    sha256: String,
    byte_length: u64,
    duration_us: u64,
    width: u32,
    height: u32,
    rotation: i16,
    time_base: RecordingRational,
    fps: RecordingRational,
    video_stream_index: u32,
    audio: Option<RecordingAudio>,
}

impl From<&RecordingSource> for ProxySourceIdentity {
    fn from(source: &RecordingSource) -> Self {
        Self {
            sha256: source.sha256.clone(),
            byte_length: source.byte_length,
            duration_us: source.duration_us,
            width: source.width,
            height: source.height,
            rotation: source.rotation,
            time_base: source.time_base,
            fps: source.fps,
            video_stream_index: source.video_stream_index,
            audio: source.audio.clone(),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    version: u8,
    generation: String,
    source: ProxySourceIdentity,
    proxy: ProxyMetadata,
}

impl ProxyCache {
    pub fn new(path: impl AsRef<Path>) -> Result<Self, String> {
        let root = RecordingRoot::new(path)?;
        Ok(Self {
            root,
            directory: OnceLock::new(),
        })
    }

    fn directory(&self) -> Result<&CacheDirectory, String> {
        self.directory
            .get_or_init(|| self.root.open_cache().map_err(local_error))
            .as_ref()
            .map_err(Clone::clone)
    }

    pub fn from_env() -> Result<Self, String> {
        let path = env::var_os("LIRIS_PROXY_CACHE")
            .filter(|path| !path.is_empty())
            .ok_or("Choose a proxy cache directory with LIRIS_PROXY_CACHE")?;
        Self::new(path)
    }

    /// Determines whether the original pathname exists without opening or hashing it.
    /// A present file still needs verification before use as an original.
    pub fn original_presence(
        root: Option<&RecordingRoot>,
        source: &RecordingSource,
    ) -> OriginalPresence {
        let Some(root) = root else {
            return OriginalPresence::RootNotConfigured;
        };
        match root.movie_size(&source.path) {
            Ok(size) if size == source.byte_length => OriginalPresence::Present,
            Ok(_) => OriginalPresence::ChangedSize,
            Err(error) if error.kind() == io::ErrorKind::NotFound => OriginalPresence::Missing,
            Err(_) => OriginalPresence::Unsafe,
        }
    }

    /// Verifies the cache entry without opening the original. Callers decide explicitly
    /// whether a missing, stale or invalid proxy should fall back to the original.
    pub fn open(&self, source: &RecordingSource) -> ProxyResolution {
        let key = match source_key(source) {
            Ok(key) => key,
            Err(error) => return ProxyResolution::Invalid(error),
        };
        let mut entry = match self.entry(&key) {
            Ok(Some(entry)) => entry,
            Ok(None) => return ProxyResolution::Missing,
            Err(error) => return ProxyResolution::Invalid(error),
        };
        if !entry.matches(source) {
            return ProxyResolution::Stale;
        }
        let generation = entry.generation.clone();
        let error = match self.verify_proxy(entry, &key) {
            Ok(proxy) => return ProxyResolution::Ready(Box::new(proxy)),
            Err(error) => error,
        };
        // A concurrent rebuild can retire a generation between opening the
        // manifest and its media. Resolve the current entry once in that case.
        entry = match self.entry(&key) {
            Ok(Some(current)) if current.generation != generation => current,
            Ok(None) => return ProxyResolution::Missing,
            _ => return ProxyResolution::Invalid(error),
        };
        if !entry.matches(source) {
            return ProxyResolution::Stale;
        }
        match self.verify_proxy(entry, &key) {
            Ok(proxy) => ProxyResolution::Ready(Box::new(proxy)),
            Err(error) => ProxyResolution::Invalid(error),
        }
    }

    pub fn progress(&self, source: &RecordingSource) -> Result<Option<ProxyProgress>, String> {
        let key = source_key(source)?;
        let lock = self.directory()?.lock_file().map_err(local_error)?;
        if lock.try_lock().is_ok() {
            return Ok(None);
        }
        self.read_json(&format!("{key}.progress"))
    }

    /// Requests cancellation of the current generation for this source.
    pub fn cancel(&self, source: &RecordingSource) -> Result<bool, String> {
        let Some(progress) = self.progress(source)? else {
            return Ok(false);
        };
        if !is_hex_id(&progress.job) {
            return Err("Invalid proxy job identity".into());
        }
        let flag = cancel_name(&progress.job);
        match self.directory()?.create(&flag) {
            Ok(_) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(true),
            Err(error) => Err(local_error(error)),
        }
    }

    /// Removes the current derived proxy, leaving the project and recording untouched.
    pub fn remove(&self, source: &RecordingSource) -> Result<bool, String> {
        let key = source_key(source)?;
        let _lock = self.lock()?;
        let entry = self.entry(&key).ok().flatten();
        let removed = match self.directory()?.remove(&format!("{key}.json")) {
            Ok(()) => true,
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => return Err(local_error(error)),
        };
        if let Some(entry) = entry
            && is_hex_id(&entry.generation)
        {
            let _ = self
                .directory()?
                .remove(&media_name(&key, &entry.generation));
        }
        Ok(removed)
    }

    pub fn available_bytes(&self) -> Result<u64, String> {
        Ok(MAX_CACHE_BYTES.saturating_sub(self.inventory()?.0))
    }

    /// Writes a new generation. An existing generation remains active until
    /// its verified replacement is installed atomically.
    pub fn build(
        &self,
        root: &RecordingRoot,
        source: &RecordingSource,
        rebuild: bool,
        mut cancelled: impl FnMut() -> bool,
        mut notify: impl FnMut(&ProxyProgress),
    ) -> Result<ProxyMetadata, String> {
        if self.root.selected().starts_with(root.selected())
            || root.selected().starts_with(self.root.selected())
        {
            return Err("Choose a proxy cache directory separate from the media root".into());
        }
        let key = source_key(source)?;
        let directory = self.directory()?;
        let _lock = self.lock()?;
        self.clean_unreferenced()?;
        let existing = self.entry(&key).ok().flatten();
        if !rebuild && directory.open(&format!("{key}.json")).is_ok() {
            return Err("A proxy already exists. Use rebuild to replace it.".into());
        }
        let (used, slots) = self.inventory()?;
        let budget = (MAX_CACHE_BYTES.saturating_sub(used)).min(MAX_PROXY_BYTES);
        if budget < 1024 * 1024 || (existing.is_none() && slots >= MAX_SLOTS) {
            return Err("The proxy cache is full. Remove an unused proxy to free space.".into());
        }
        let job = uuid::Uuid::new_v4().simple().to_string();
        let progress_name = format!("{key}.progress");
        let cleanup = JobCleanup {
            cache: self,
            progress_name: &progress_name,
            cancel_name: cancel_name(&job),
        };
        let mut progress = ProxyProgress {
            job: job.clone(),
            stage: ProxyStage::VerifyOriginal,
            position_us: 0,
            duration_us: source.duration_us,
            written_bytes: 0,
        };
        let mut checked_cancel = None::<Instant>;
        let mut poll = || {
            if cancelled() {
                return true;
            }
            if checked_cancel.is_none_or(|check| check.elapsed() >= Duration::from_millis(250)) {
                checked_cancel = Some(Instant::now());
                return directory.open(&cleanup.cancel_name).is_ok();
            }
            false
        };
        let mut report = |progress: &ProxyProgress| {
            self.write_json(&progress_name, progress)?;
            notify(progress);
            Ok::<_, String>(())
        };
        report(&progress)?;
        let (mut input, before) = root
            .open_verified_with_stamp(source, &mut poll)
            .map_err(|error| cancellation_error(error, &mut poll))?;
        let tools = crate::CodecTools::discover()?;
        let source_metadata = tools.probe_recording(&input)?;
        if source_metadata.time_base != source.time_base
            || source_metadata.video_stream_index != source.video_stream_index
            || source_metadata.rotation != source.rotation
        {
            return Err(
                "Saved recording stream metadata does not match the verified original".into(),
            );
        }
        let mut temp = TempFile::create(self)?;
        let output = temp.file.as_mut().expect("working proxy file");
        progress.stage = ProxyStage::Encode;
        report(&progress)?;
        let mut last = Instant::now();
        tools.encode_recording_proxy(
            source,
            &mut input,
            output,
            budget,
            |position_us, written_bytes| {
                if poll() {
                    return Err("Proxy generation cancelled".into());
                }
                if last.elapsed() >= Duration::from_secs(1) {
                    progress.position_us = position_us.min(source.duration_us);
                    progress.written_bytes = written_bytes;
                    report(&progress)?;
                    last = Instant::now();
                }
                Ok(())
            },
        )?;
        if !same_file(&before, &input.metadata().map_err(local_error)?) {
            return Err("Original recording changed during proxy generation".into());
        }
        progress.stage = ProxyStage::VerifyProxy;
        progress.position_us = source.duration_us;
        progress.written_bytes = output.metadata().map_err(local_error)?.len();
        report(&progress)?;
        let (sha256, byte_length) = fingerprint_cancellable(output, &mut poll)
            .map_err(|error| cancellation_error(error, &mut poll))?;
        container::check(output)?;
        let decoded = tools.probe_recording(output)?;
        let proxy = ProxyMetadata {
            source_sha256: source.sha256.clone(),
            source_video_stream_index: source.video_stream_index,
            source_time_base: source.time_base,
            source_origin_us: source_metadata.start_time_us,
            source_rotation: source.rotation,
            sha256,
            byte_length,
            duration_us: decoded.duration_us,
            origin_us: decoded.start_time_us,
            width: decoded.width,
            height: decoded.height,
            rotation: decoded.rotation,
            time_base: decoded.time_base,
            fps: decoded.fps,
            video_stream_index: decoded.video_stream_index,
            audio: decoded.audio,
            audio_end_sample: decoded.audio_end_sample,
        };
        let entry = Entry::new(job, source, proxy);
        if !proxy_matches(&entry.source, &entry.proxy) {
            return Err(
                "Generated proxy timing or stream metadata does not match the original".into(),
            );
        }
        if poll() {
            return Err("Proxy generation cancelled".into());
        }
        let media = media_name(&key, &entry.generation);
        temp.install(&media)?;
        if let Err(error) = self.write_json(&format!("{key}.json"), &entry) {
            let _ = directory.remove(&media);
            return Err(error);
        }
        if let Some(existing) = existing
            && is_hex_id(&existing.generation)
        {
            let _ = directory.remove(&media_name(&key, &existing.generation));
        }
        Ok(entry.proxy)
    }

    fn lock(&self) -> Result<File, String> {
        let lock = self.directory()?.lock_file().map_err(local_error)?;
        lock.try_lock()
            .map_err(|_| "The proxy cache is busy with another edit".to_owned())?;
        Ok(lock)
    }

    fn entry(&self, key: &str) -> Result<Option<Entry>, String> {
        self.read_json(&format!("{key}.json"))
    }

    fn read_json<T: serde::de::DeserializeOwned>(&self, name: &str) -> Result<Option<T>, String> {
        let file = match self.directory()?.open(name) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(local_error(error)),
        };
        let mut bytes = Vec::new();
        file.take(MAX_ENTRY_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(local_error)?;
        if bytes.len() as u64 > MAX_ENTRY_BYTES {
            return Err("Proxy cache metadata exceeds its size limit".into());
        }
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| "Invalid proxy cache metadata".into())
    }

    fn write_json(&self, name: &str, metadata: &impl Serialize) -> Result<(), String> {
        let mut temp = TempFile::create(self)?;
        let file = temp.file.as_mut().expect("working cache file");
        serde_json::to_writer(&mut *file, metadata).map_err(|_| "Cannot write proxy metadata")?;
        file.flush().map_err(local_error)?;
        temp.install(name)
    }

    fn verify_proxy(&self, entry: Entry, key: &str) -> Result<VerifiedProxy, String> {
        if !is_hex_id(&entry.generation) || !proxy_matches(&entry.source, &entry.proxy) {
            return Err("Invalid recording proxy metadata".into());
        }
        let mut file = self
            .directory()?
            .open(&media_name(key, &entry.generation))
            .map_err(local_error)?;
        let stamp = file.metadata().map_err(local_error)?;
        if entry.proxy.byte_length != stamp.len() {
            return Err("Proxy file length does not match its manifest".into());
        }
        let (hash, size) = super::fingerprint(&mut file)?;
        if hash != entry.proxy.sha256 || size != stamp.len() {
            return Err("Proxy file digest does not match its manifest".into());
        }
        container::check(&mut file)?;
        if !same_file(&stamp, &file.metadata().map_err(local_error)?) {
            return Err("Proxy changed during verification".into());
        }
        Ok(VerifiedProxy {
            file,
            stamp,
            metadata: entry.proxy,
            source: entry.source,
        })
    }

    fn inventory(&self) -> Result<(u64, usize), String> {
        let mut bytes = 0u64;
        let mut slots = 0;
        for (name, directory) in self.directory()?.entries().map_err(local_error)? {
            if directory {
                continue;
            }
            if let Some(key) = name.strip_suffix(".json")
                && valid_key(key)
            {
                slots += 1;
            } else if valid_media_name(&name) {
                match self.directory()?.open(&name) {
                    Ok(file) => {
                        bytes = bytes.saturating_add(file.metadata().map_err(local_error)?.len());
                    }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(local_error(error)),
                }
            }
        }
        Ok((bytes, slots))
    }

    fn clean_unreferenced(&self) -> Result<(), String> {
        for (name, directory) in self.directory()?.entries().map_err(local_error)? {
            if directory {
                continue;
            }
            let work = name
                .strip_prefix("work-")
                .and_then(|name| name.strip_suffix(".tmp"));
            let cancel = name
                .strip_prefix("cancel-")
                .and_then(|name| name.strip_suffix(".flag"));
            if work.or(cancel).is_some_and(is_hex_id)
                || name.strip_suffix(".progress").is_some_and(valid_key)
            {
                let _ = self.directory()?.remove(&name);
            } else if let Some((key, generation)) = media_parts(&name)
                && self
                    .entry(key)
                    .ok()
                    .flatten()
                    .is_none_or(|entry| entry.generation != generation)
            {
                let _ = self.directory()?.remove(&name);
            }
        }
        Ok(())
    }
}

impl Entry {
    fn new(generation: String, source: &RecordingSource, proxy: ProxyMetadata) -> Self {
        Self {
            version: PROXY_VERSION,
            generation,
            source: source.into(),
            proxy,
        }
    }

    fn matches(&self, source: &RecordingSource) -> bool {
        self.version == PROXY_VERSION && self.source == ProxySourceIdentity::from(source)
    }
}

fn proxy_matches(source: &ProxySourceIdentity, proxy: &ProxyMetadata) -> bool {
    proxy.source_sha256 == source.sha256
        && proxy.source_video_stream_index == source.video_stream_index
        && proxy.source_time_base == source.time_base
        && proxy.source_rotation == source.rotation
        && proxy.sha256.len() == 64
        && is_hex(&proxy.sha256)
        && (1..=MAX_PROXY_BYTES).contains(&proxy.byte_length)
        && (2..=960).contains(&proxy.width)
        && (2..=540).contains(&proxy.height)
        && proxy.rotation == 0
        && proxy.time_base.numerator > 0
        && proxy.time_base.denominator > 0
        && proxy.fps.numerator > 0
        && proxy.fps.denominator > 0
        && proxy.duration_us.abs_diff(source.duration_us) <= 150_000
        && proxy.audio.is_some() == source.audio.is_some()
        && proxy.audio.as_ref().is_none_or(|audio| {
            audio.stream_index != proxy.video_stream_index
                && audio.sample_rate == 48_000
                && audio.channels == 2
        })
}

fn source_key(source: &RecordingSource) -> Result<String, String> {
    source.validate_media()?;
    Ok(format!(
        "source-{}-{}",
        source.sha256, source.video_stream_index
    ))
}

fn valid_key(name: &str) -> bool {
    name.strip_prefix("source-")
        .and_then(|name| name.split_once('-'))
        .is_some_and(|(hash, index)| {
            hash.len() == 64 && is_hex(hash) && index.parse::<u32>().is_ok()
        })
}

fn media_name(key: &str, job: &str) -> String {
    format!("{key}-{job}.mp4")
}

fn media_parts(name: &str) -> Option<(&str, &str)> {
    let (key, job) = name.strip_suffix(".mp4")?.rsplit_once('-')?;
    (valid_key(key) && is_hex_id(job)).then_some((key, job))
}

fn valid_media_name(name: &str) -> bool {
    media_parts(name).is_some()
}

fn is_hex(text: &str) -> bool {
    text.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_hex_id(text: &str) -> bool {
    text.len() == 32 && is_hex(text)
}

fn cancel_name(job: &str) -> String {
    format!("cancel-{job}.flag")
}

fn cancellation_error(error: String, cancelled: &mut impl FnMut() -> bool) -> String {
    if cancelled() {
        "Proxy generation cancelled".into()
    } else {
        error
    }
}

struct TempFile<'a> {
    cache: &'a ProxyCache,
    name: String,
    file: Option<File>,
}

impl<'a> TempFile<'a> {
    fn create(cache: &'a ProxyCache) -> Result<Self, String> {
        let name = format!("work-{}.tmp", uuid::Uuid::new_v4().simple());
        let file = cache.directory()?.create(&name).map_err(local_error)?;
        Ok(Self {
            cache,
            name,
            file: Some(file),
        })
    }

    fn install(mut self, name: &str) -> Result<(), String> {
        let file = self.file.take().expect("working cache file");
        file.sync_all().map_err(local_error)?;
        drop(file);
        self.cache
            .directory()?
            .replace(&self.name, name)
            .map_err(local_error)
    }
}

impl Drop for TempFile<'_> {
    fn drop(&mut self) {
        let _ = self.file.take();
        if let Ok(directory) = self.cache.directory() {
            let _ = directory.remove(&self.name);
        }
    }
}

struct JobCleanup<'a> {
    cache: &'a ProxyCache,
    progress_name: &'a str,
    cancel_name: String,
}

impl Drop for JobCleanup<'_> {
    fn drop(&mut self) {
        if let Ok(directory) = self.cache.directory() {
            let _ = directory.remove(self.progress_name);
            let _ = directory.remove(&self.cancel_name);
        }
    }
}

#[cfg(test)]
mod tests;
