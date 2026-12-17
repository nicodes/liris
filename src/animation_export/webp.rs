use std::{borrow::Cow, io::Write, str::FromStr};

use image_webp::{ColorType, WebPEncoder};
use serde::Serialize;

use super::{
    ANIMATION_MAX_FRAMES, ANIMATION_MAX_PIXELS, AnimationExport, AnimationOptions, AnimationPlan,
};
use crate::{Document, MAX_FILE_BYTES, bounded_output::LimitedOutput};

pub const WEBP_MAX_BYTES: u64 = MAX_FILE_BYTES;
pub const WEBP_MAX_LOOPS: u32 = u16::MAX as u32;

/// Order in which the chosen range plays in WebP.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum WebpDirection {
    #[default]
    Forward,
    Reverse,
    PingPong,
}

impl FromStr for WebpDirection {
    type Err = String;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        match input {
            "forward" => Ok(Self::Forward),
            "reverse" => Ok(Self::Reverse),
            "ping-pong" => Ok(Self::PingPong),
            _ => Err("WebP direction must be forward, reverse, or ping-pong".into()),
        }
    }
}

impl WebpDirection {
    fn order(self, from: u32, to: u32) -> Vec<u32> {
        match self {
            Self::Forward => (from..=to).collect(),
            Self::Reverse => (from..=to).rev().collect(),
            Self::PingPong => (from..=to).chain((from + 1..to).rev()).collect(),
        }
    }
}

/// Lossless WebP playback size, frame counts and actual encoded duration.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct WebpExport {
    #[serde(flatten)]
    pub summary: AnimationExport,
    pub stored_frames: u32,
    pub duration_ms: u32,
    pub direction: WebpDirection,
}

impl Document {
    /// Renders lossless timed WebP. Zero plays repeats indefinitely.
    pub fn render_webp(
        &self,
        options: AnimationOptions<'_>,
        loops: u32,
        direction: WebpDirection,
    ) -> Result<Vec<u8>, String> {
        self.render_webp_cancellable(options, loops, direction, || false)
    }

    /// Renders timed WebP, polling before each render and encode.
    pub fn render_webp_cancellable(
        &self,
        options: AnimationOptions<'_>,
        loops: u32,
        direction: WebpDirection,
        cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        self.webp_export(options, loops, direction, cancelled)
            .map(|(bytes, _)| bytes)
    }

    pub(crate) fn webp_export(
        &self,
        options: AnimationOptions<'_>,
        loops: u32,
        direction: WebpDirection,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<(Vec<u8>, WebpExport), String> {
        let loops = u16::try_from(loops)
            .map_err(|_| format!("WebP plays must be between 0 and {WEBP_MAX_LOOPS}"))?;
        let mut plan = AnimationPlan::new(self, options)?;
        let mut summary = plan.summary;
        let order = direction.order(summary.from, summary.to);
        let count = order.len() as u32;
        if count > ANIMATION_MAX_FRAMES {
            return Err(format!(
                "WebP playback exceeds {ANIMATION_MAX_FRAMES} frames"
            ));
        }
        if u64::from(count) * plan.png.pixels > ANIMATION_MAX_PIXELS
            || u64::from(count) * plan.png.source_pixels > ANIMATION_MAX_PIXELS
        {
            return Err(format!(
                "WebP playback exceeds {ANIMATION_MAX_PIXELS} pixels"
            ));
        }
        summary.frames = count;
        let mut mux = AnimationMux::new(summary.width, summary.height, loops)?;
        let millis = |index| (f64::from(index) * 1000.0 / summary.fps).round() as u32;
        let canvas = FrameArea {
            x: 0,
            y: 0,
            width: summary.width,
            height: summary.height,
        };
        let mut held: Option<(u32, FrameArea, Vec<u8>)> = None;
        for (i, frame) in order.into_iter().enumerate() {
            check_cancel(&mut cancelled)?;
            let pixels = plan.frame_pixels(self, frame)?;
            let area = match &held {
                Some((_, _, prior)) => {
                    let Some(area) = canvas.difference(prior, &pixels) else {
                        continue;
                    };
                    area
                }
                None => canvas,
            };
            let at = millis(i as u32);
            if let Some((start, prior_area, prior)) = held.replace((at, area, pixels)) {
                check_cancel(&mut cancelled)?;
                mux.frame(
                    prior_area,
                    &prior_area.crop(&prior, canvas.width),
                    at - start,
                )?;
            }
        }
        let duration_ms = millis(count);
        let (start, area, last) = held.expect("validated nonempty range");
        check_cancel(&mut cancelled)?;
        mux.frame(area, &area.crop(&last, canvas.width), duration_ms - start)?;
        let (bytes, stored_frames) = mux.finish();
        summary.bytes = bytes.len() as u64;
        Ok((
            bytes,
            WebpExport {
                summary,
                stored_frames,
                duration_ms,
                direction,
            },
        ))
    }
}

fn check_cancel(cancelled: &mut impl FnMut() -> bool) -> Result<(), String> {
    if cancelled() {
        return Err("WebP export cancelled".into());
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct FrameArea {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

impl FrameArea {
    fn difference(self, prior: &[u8], current: &[u8]) -> Option<Self> {
        let stride = self.width as usize * 4;
        let (mut left, mut top, mut right, mut bottom) = (self.width, self.height, 0, 0);
        for (y, (a, b)) in prior
            .chunks_exact(stride)
            .zip(current.chunks_exact(stride))
            .enumerate()
        {
            if a == b {
                continue;
            }
            let changed = || a.chunks_exact(4).zip(b.chunks_exact(4));
            let first = changed().position(|(a, b)| a != b).expect("different row");
            let last = changed().rposition(|(a, b)| a != b).expect("different row");
            left = left.min(first as u32);
            right = right.max(last as u32 + 1);
            top = top.min(y as u32);
            bottom = y as u32 + 1;
        }
        if bottom == 0 {
            return None;
        }
        // WebP offsets are stored in units of two pixels.
        let x = left & !1;
        let y = top & !1;
        Some(Self {
            x,
            y,
            width: right - x,
            height: bottom - y,
        })
    }

    fn crop(self, pixels: &[u8], canvas_width: u32) -> Cow<'_, [u8]> {
        let stride = canvas_width as usize * 4;
        let start = self.y as usize * stride;
        let rows = &pixels[start..start + self.height as usize * stride];
        if self.width == canvas_width {
            return Cow::Borrowed(rows);
        }
        let left = self.x as usize * 4;
        let right = left + self.width as usize * 4;
        let mut cropped = Vec::with_capacity((right - left) * self.height as usize);
        for row in rows.chunks_exact(stride) {
            cropped.extend_from_slice(&row[left..right]);
        }
        Cow::Owned(cropped)
    }
}

struct AnimationMux {
    output: LimitedOutput,
    alpha: bool,
    frame_count: u32,
}

impl AnimationMux {
    fn new(width: u32, height: u32, loops: u16) -> Result<Self, String> {
        let mut output = LimitedOutput::new(WEBP_MAX_BYTES, "WebP animation");
        push(&mut output, b"RIFF\0\0\0\0WEBP")?;
        let mut canvas = [0_u8; 10];
        canvas[0] = 0x02; // Animation flag. Alpha is recorded after encoding.
        canvas[4..7].copy_from_slice(&u24(width - 1)?);
        canvas[7..10].copy_from_slice(&u24(height - 1)?);
        chunk(&mut output, b"VP8X", &canvas)?;
        let mut animation = [0_u8; 6]; // Transparent background in BGRA byte order.
        animation[4..6].copy_from_slice(&loops.to_le_bytes());
        chunk(&mut output, b"ANIM", &animation)?;
        Ok(Self {
            output,
            alpha: false,
            frame_count: 0,
        })
    }

    fn frame(&mut self, area: FrameArea, pixels: &[u8], duration_ms: u32) -> Result<(), String> {
        if duration_ms == 0 {
            return Err("WebP requires a positive millisecond frame duration".into());
        }
        let frame_alpha = pixels.chunks_exact(4).any(|pixel| pixel[3] != 255);
        self.alpha |= frame_alpha;
        let mut encoded = LimitedOutput::new(WEBP_MAX_BYTES, "WebP frame");
        WebPEncoder::new(&mut encoded)
            .encode(pixels, area.width, area.height, ColorType::Rgba8)
            .map_err(|error| format!("cannot encode lossless WebP frame: {error}"))?;
        // The pinned lossless encoder emits a simple RIFF with one VP8L
        // image chunk. ANMF needs that entire padded chunk, minus RIFF.
        let frame_chunk = encoded
            .bytes
            .strip_prefix(b"RIFF")
            .and_then(|bytes| bytes.get(4..))
            .and_then(|bytes| bytes.strip_prefix(b"WEBP"))
            .filter(|bytes| bytes.starts_with(b"VP8L"))
            .ok_or("unexpected lossless WebP frame container")?;
        let mut header = [0_u8; 16];
        header[..3].copy_from_slice(&u24(area.x / 2)?);
        header[3..6].copy_from_slice(&u24(area.y / 2)?);
        header[6..9].copy_from_slice(&u24(area.width - 1)?);
        header[9..12].copy_from_slice(&u24(area.height - 1)?);
        header[12..15].copy_from_slice(&u24(duration_ms)?);
        // SOURCE replaces pixels with zero alpha as well. KEEP preserves
        // the unmodified part of the canvas for the next changed rectangle.
        header[15] = 0x02;
        push(&mut self.output, b"ANMF")?;
        push(
            &mut self.output,
            &((header.len() + frame_chunk.len()) as u32).to_le_bytes(),
        )?;
        push(&mut self.output, &header)?;
        push(&mut self.output, frame_chunk)?;
        self.frame_count += 1;
        Ok(())
    }

    fn finish(mut self) -> (Vec<u8>, u32) {
        let bytes = &mut self.output.bytes;
        let size = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&size.to_le_bytes());
        if self.alpha {
            bytes[20] |= 0x10;
        }
        (self.output.bytes, self.frame_count)
    }
}

fn chunk(output: &mut LimitedOutput, id: &[u8; 4], payload: &[u8]) -> Result<(), String> {
    push(output, id)?;
    push(output, &(payload.len() as u32).to_le_bytes())?;
    push(output, payload)?;
    if !payload.len().is_multiple_of(2) {
        push(output, &[0])?;
    }
    Ok(())
}

fn push(output: &mut LimitedOutput, bytes: &[u8]) -> Result<(), String> {
    output.write_all(bytes).map_err(|error| error.to_string())
}

fn u24(value: u32) -> Result<[u8; 3], String> {
    if value > 0x00ff_ffff {
        return Err("WebP dimension or frame duration exceeds its 24-bit range".into());
    }
    let [a, b, c, _] = value.to_le_bytes();
    Ok([a, b, c])
}
