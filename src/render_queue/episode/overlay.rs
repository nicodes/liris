use std::{
    fs::File,
    io::{self, Read, Write},
    ops::Range,
    path::PathBuf,
};

use sha2::{Digest, Sha256};

use super::{EpisodeRgbaOverlay, EpisodeRgbaPipeline};
use crate::{
    Document,
    codecs::process::Scratch,
    episode::{EpisodeResolution, PublicationCue},
    recordings::RecordingRational,
    timeline::captions::episode_caption_rgba,
};

const MAX_RAW_BYTES: u64 = 128 * 1024 * 1024;

pub(super) struct Overlays<'a> {
    art: Option<Box<dyn EpisodeRgbaOverlay + 'a>>,
    captions: Option<Captions>,
    size: [u32; 2],
    key: String,
}

pub(super) struct OverlayArtifact {
    pub path: PathBuf,
    _scratch: Scratch,
}

impl<'a> Overlays<'a> {
    pub fn validate_captions(doc: &Document, enabled: bool) -> Result<(), String> {
        if enabled {
            approved_captions(doc)?;
        }
        Ok(())
    }

    pub fn new(
        doc: &'a Document,
        program: &'a EpisodeResolution,
        size: [u32; 2],
        captions: bool,
        art: Option<EpisodeRgbaPipeline>,
    ) -> Result<Self, String> {
        let compositor = art
            .map(|pipeline| (pipeline.prepare)(doc, program))
            .transpose()?
            .flatten();
        let graphics_version = if compositor.is_some() {
            art.map_or("none", |art| art.version)
        } else {
            "none"
        };
        let key = format!("episode-overlay-v1:{}:{}", captions, graphics_version);
        let digest = format!("{:x}", Sha256::digest(key.as_bytes()));
        let overlay = Self {
            art: compositor,
            captions: if captions {
                Some(Captions::new(approved_captions(doc)?, program.clock, size))
            } else {
                None
            },
            size,
            key: digest[..16].to_owned(),
        };
        if (overlay.art.is_some() || overlay.captions.is_some())
            && overlay.bytes_per_frame() > MAX_RAW_BYTES
        {
            return Err("An episode overlay frame is larger than the render scratch limit".into());
        }
        Ok(overlay)
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn chunk_limit(&self) -> u32 {
        (MAX_RAW_BYTES / self.bytes_per_frame()).max(1) as u32
    }

    fn bytes_per_frame(&self) -> u64 {
        u64::from(self.size[0]) * u64::from(self.size[1]) * 4
    }

    pub fn has_frames(&self, frames: Range<u32>) -> bool {
        self.art
            .as_ref()
            .is_some_and(|art| art.has_frames(frames.clone()))
            || self
                .captions
                .as_ref()
                .is_some_and(|captions| captions.has_frames(frames))
    }

    pub fn render(
        &mut self,
        frames: Range<u32>,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<OverlayArtifact, String> {
        let count = frames.end - frames.start;
        let frame_bytes = self.bytes_per_frame();
        let length = u64::from(count) * frame_bytes;
        if length > MAX_RAW_BYTES || count == 0 {
            return Err("Episode overlay chunk exceeds the render scratch limit".into());
        }
        let scratch = Scratch::new()?;
        let path = scratch.path("overlay.rgba");
        let file = File::options()
            .create_new(true)
            .write(true)
            .open(&path)
            .map_err(io_error)?;
        let mut output = LimitedWriter { file, left: length };
        let art = self
            .art
            .as_mut()
            .filter(|art| art.has_frames(frames.clone()));
        let captions = self
            .captions
            .as_mut()
            .filter(|captions| captions.has_frames(frames.clone()));
        match (art, captions) {
            (Some(art), Some(captions)) => {
                let capacity = frame_bytes as usize;
                let mut writer = CaptionWriter {
                    caption: captions,
                    inner: &mut output,
                    frame: frames.start,
                    pixels: Vec::with_capacity(capacity),
                    capacity,
                    cancelled,
                };
                art.write_frames(frames.start, count, self.size[0], self.size[1], &mut writer)?;
                if !writer.pixels.is_empty() {
                    return Err("Episode art produced a partial overlay frame".into());
                }
            }
            (Some(art), None) => {
                let mut writer = CancelWriter {
                    inner: &mut output,
                    cancelled,
                };
                art.write_frames(frames.start, count, self.size[0], self.size[1], &mut writer)?;
            }
            (None, Some(captions)) => {
                for frame in frames {
                    if cancelled() {
                        return Err("Episode overlay cancelled".into());
                    }
                    if let Some(rgba) = captions.pixels(frame)? {
                        output.write_all(rgba).map_err(io_error)?;
                    } else {
                        io::copy(&mut io::repeat(0).take(frame_bytes), &mut output)
                            .map_err(io_error)?;
                    }
                }
            }
            (None, None) => return Err("No episode overlays intersect the render chunk".into()),
        }
        if output.left != 0 {
            return Err("Episode overlays did not provide every requested RGBA frame".into());
        }
        output.flush().map_err(io_error)?;
        Ok(OverlayArtifact {
            path,
            _scratch: scratch,
        })
    }
}

fn approved_captions(doc: &Document) -> Result<Vec<PublicationCue>, String> {
    let publication = doc.preview_episode_publication()?;
    if !publication.removed_corrections.is_empty()
        || publication.cues.iter().any(|cue| {
            cue.correction
                .as_ref()
                .is_some_and(|correction| correction.stale)
        })
    {
        return Err("Review stale caption corrections before burning episode captions".into());
    }
    if publication.cues.is_empty() {
        return Err("No approved captions can be burned into this episode".into());
    }
    Ok(publication.cues)
}

struct Captions {
    items: Vec<(Range<u32>, PublicationCue)>,
    size: [u32; 2],
    cached: Option<(usize, Vec<u8>)>,
}

impl Captions {
    fn new(cues: Vec<PublicationCue>, clock: RecordingRational, size: [u32; 2]) -> Self {
        let frame_at_or_after = |us: u64| {
            (u128::from(us) * u128::from(clock.numerator))
                .div_ceil(1_000_000 * u128::from(clock.denominator)) as u32
        };
        let mut items: Vec<_> = cues
            .into_iter()
            .map(|cue| {
                (
                    frame_at_or_after(cue.cue.start_us)..frame_at_or_after(cue.cue.end_us),
                    cue,
                )
            })
            .collect();
        items.sort_by_key(|(range, _)| range.start);
        Self {
            items,
            size,
            cached: None,
        }
    }

    fn has_frames(&self, frames: Range<u32>) -> bool {
        self.items
            .iter()
            .take_while(|(cue, _)| cue.start < frames.end)
            .any(|(cue, _)| cue.end > frames.start && !cue.is_empty())
    }

    fn pixels(&mut self, frame: u32) -> Result<Option<&[u8]>, String> {
        let index = self
            .items
            .partition_point(|(range, _)| range.start <= frame);
        let Some(index) = (0..index).rfind(|&index| self.items[index].0.contains(&frame)) else {
            return Ok(None);
        };
        if self
            .cached
            .as_ref()
            .is_none_or(|(previous, _)| *previous != index)
        {
            let text = self.items[index].1.text();
            let pixels = episode_caption_rgba(self.size[0], self.size[1], text)?;
            self.cached = Some((index, pixels));
        }
        Ok(self.cached.as_ref().map(|(_, pixels)| pixels.as_slice()))
    }
}

struct LimitedWriter {
    file: File,
    left: u64,
}

impl Write for LimitedWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if buffer.len() as u64 > self.left {
            return Err(io::Error::other(
                "Episode overlay produced excess RGBA bytes",
            ));
        }
        let written = self.file.write(buffer)?;
        self.left -= written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

struct CancelWriter<'a> {
    inner: &'a mut LimitedWriter,
    cancelled: &'a mut dyn FnMut() -> bool,
}

impl Write for CancelWriter<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if (self.cancelled)() {
            return Err(io::Error::other("Episode overlay cancelled"));
        }
        self.inner.write(buffer)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

struct CaptionWriter<'a> {
    caption: &'a mut Captions,
    inner: &'a mut LimitedWriter,
    frame: u32,
    pixels: Vec<u8>,
    capacity: usize,
    cancelled: &'a mut dyn FnMut() -> bool,
}

impl Write for CaptionWriter<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let mut rest = buffer;
        while !rest.is_empty() {
            if (self.cancelled)() {
                return Err(io::Error::other("Episode overlay cancelled"));
            }
            let count = rest.len().min(self.capacity - self.pixels.len());
            self.pixels.extend_from_slice(&rest[..count]);
            rest = &rest[count..];
            if self.pixels.len() == self.capacity {
                if let Some(caption) = self.caption.pixels(self.frame).map_err(io::Error::other)? {
                    blend(&mut self.pixels, caption);
                }
                self.inner.write_all(&self.pixels)?;
                self.pixels.clear();
                self.frame += 1;
            }
        }
        Ok(buffer.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

fn blend(destination: &mut [u8], source: &[u8]) {
    for (dst, src) in destination.chunks_exact_mut(4).zip(source.chunks_exact(4)) {
        if src[3] == 0 {
            continue;
        }
        let alpha = u32::from(src[3]);
        let behind = u32::from(dst[3]) * (255 - alpha);
        let combined = alpha * 255 + behind;
        for channel in 0..3 {
            dst[channel] = ((u32::from(src[channel]) * alpha * 255
                + u32::from(dst[channel]) * behind
                + combined / 2)
                / combined) as u8;
        }
        dst[3] = ((combined + 127) / 255) as u8;
    }
}

fn io_error(error: io::Error) -> String {
    format!("Episode overlay I/O: {error}")
}
