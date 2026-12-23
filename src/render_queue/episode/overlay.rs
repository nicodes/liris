use std::ops::Range;

use sha2::{Digest, Sha256};

use crate::{
    Document,
    codecs::episode::OverlayPictures,
    episode::{
        EpisodeResolution, PublicationCue,
        graphics::{EpisodeGraphicsCompositor, Painter, Pose},
    },
    recordings::RecordingRational,
    timeline::captions::episode_caption_rgba,
};

const GRAPHICS_VERSION: &str = "liris-episode-graphics-v1";
/// Different pictures of one part, if each of them filled the frame.
const MAX_PICTURE_BYTES: u64 = 256 * 1024 * 1024;
/// Clear pixels around the drawing. The color conversion reads them.
const MARGIN: u32 = 8;

/// The graphics and captions of a movie. Threads share it.
pub(super) struct Overlays<'a> {
    graphics: Option<EpisodeGraphicsCompositor<'a>>,
    captions: Option<Captions>,
    size: [u32; 2],
    key: String,
}

/// What a frame shows. Frames that show the same have the same picture.
#[derive(Clone, Default, PartialEq)]
struct Look {
    graphics: Vec<Pose>,
    caption: Option<usize>,
}

impl Look {
    fn is_empty(&self) -> bool {
        self.graphics.is_empty() && self.caption.is_none()
    }
}

/// The part of a picture that is not clear. `area` is left, top, right, bottom.
struct Drawing {
    area: [u32; 4],
    rgba: Vec<u8>,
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
    ) -> Result<Self, String> {
        let graphics = if doc.episode_graphics().is_empty() {
            None
        } else {
            let mut graphics = EpisodeGraphicsCompositor::new(doc, program)?;
            graphics.prepare(size[0], size[1])?;
            Some(graphics)
        };
        let version = graphics.as_ref().map_or("none", |_| GRAPHICS_VERSION);
        let key = format!("episode-overlay-v1:{captions}:{version}");
        let digest = format!("{:x}", Sha256::digest(key.as_bytes()));
        Ok(Self {
            graphics,
            captions: if captions {
                Some(Captions::new(approved_captions(doc)?, program.clock))
            } else {
                None
            },
            size,
            key: digest[..16].to_owned(),
        })
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    fn look(&self, frame: u32) -> Look {
        Look {
            graphics: self
                .graphics
                .as_ref()
                .map(|graphics| graphics.poses(frame))
                .unwrap_or_default(),
            caption: self
                .captions
                .as_ref()
                .and_then(|captions| captions.at(frame)),
        }
    }

    pub fn has_frames(&self, mut frames: Range<u32>) -> bool {
        frames.any(|frame| !self.look(frame).is_empty())
    }

    /// Shortens a part so that its different pictures fit in memory.
    pub fn end(&self, frames: Range<u32>) -> u32 {
        let bytes = u64::from(self.size[0]) * u64::from(self.size[1]) * 4;
        let most = (MAX_PICTURE_BYTES / bytes).max(1);
        let mut count = 0;
        let mut last = Look::default();
        for frame in frames.clone() {
            let look = self.look(frame);
            if look != last {
                count += u64::from(!look.is_empty());
                last = look;
            }
            if count > most {
                return frame;
            }
        }
        frames.end
    }

    /// Draws each different picture of a part one time. `None` if all are clear.
    pub fn render(
        &self,
        frames: Range<u32>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<OverlayPictures>, String> {
        let mut painter = Painter::default();
        let mut caption = None;
        let mut pictures: Vec<(u32, Option<Drawing>)> = Vec::new();
        let mut last = None;
        for frame in frames.clone() {
            let look = self.look(frame);
            if last.as_ref() == Some(&look) {
                continue;
            }
            if cancelled() {
                return Err("Episode overlay cancelled".into());
            }
            let drawing = self.draw(&mut painter, &mut caption, frame, &look)?;
            pictures.push((frame - frames.start, drawing));
            last = Some(look);
        }
        let Some([left, top, right, bottom]) = pictures
            .iter()
            .filter_map(|(_, drawing)| drawing.as_ref().map(|drawing| drawing.area))
            .reduce(|a, b| {
                [
                    a[0].min(b[0]),
                    a[1].min(b[1]),
                    a[2].max(b[2]),
                    a[3].max(b[3]),
                ]
            })
        else {
            return Ok(None);
        };
        // Two picture lines share one line of color, so all sides are even.
        let before = |side: u32| side.saturating_sub(MARGIN) / 2 * 2;
        let after = |side: u32, whole: u32| (side + MARGIN).next_multiple_of(2).min(whole);
        let at = [before(left), before(top)];
        let size = [
            after(right, self.size[0]) - at[0],
            after(bottom, self.size[1]) - at[1],
        ];
        let mut overlay = OverlayPictures::new(at, size)?;
        let row = size[0] as usize * 4;
        let mut canvas = vec![0; row * size[1] as usize];
        for (start, drawing) in pictures {
            canvas.fill(0);
            if let Some(Drawing { area, rgba }) = drawing {
                let line = (area[2] - area[0]) as usize * 4;
                let x = (area[0] - at[0]) as usize * 4;
                let y = (area[1] - at[1]) as usize;
                for (to, from) in canvas
                    .chunks_exact_mut(row)
                    .skip(y)
                    .zip(rgba.chunks_exact(line))
                {
                    to[x..x + line].copy_from_slice(from);
                }
            }
            overlay.push(start, &canvas)?;
        }
        Ok(Some(overlay))
    }

    fn draw<'b>(
        &'b self,
        painter: &mut Painter<'b>,
        cached: &mut Option<(usize, Vec<u8>)>,
        frame: u32,
        look: &Look,
    ) -> Result<Option<Drawing>, String> {
        let mut pixels = match &self.graphics {
            Some(graphics) if !look.graphics.is_empty() => Some(graphics.frame(painter, frame)?),
            _ => None,
        };
        if let (Some(captions), Some(index)) = (&self.captions, look.caption) {
            if cached.as_ref().is_none_or(|(shown, _)| *shown != index) {
                let text = captions.items[index].1.text();
                *cached = Some((
                    index,
                    episode_caption_rgba(self.size[0], self.size[1], text)?,
                ));
            }
            let caption = &cached.as_ref().expect("drawn caption").1;
            match &mut pixels {
                Some(pixels) => blend(pixels, caption),
                None => pixels = Some(caption.clone()),
            }
        }
        Ok(pixels.and_then(|pixels| crop(&pixels, self.size[0])))
    }
}

/// Cuts the clear border off a picture.
fn crop(rgba: &[u8], width: u32) -> Option<Drawing> {
    let row = width as usize * 4;
    let [mut left, mut top, mut right, mut bottom] = [width, u32::MAX, 0, 0];
    for (y, line) in (0..).zip(rgba.chunks_exact(row)) {
        let visible = |pixel: &[u8]| pixel[3] != 0;
        let Some(first) = line.chunks_exact(4).position(visible) else {
            continue;
        };
        let last = line.chunks_exact(4).rposition(visible).unwrap_or(first);
        left = left.min(first as u32);
        right = right.max(last as u32 + 1);
        top = top.min(y);
        bottom = y + 1;
    }
    (bottom > 0).then(|| Drawing {
        area: [left, top, right, bottom],
        rgba: rgba
            .chunks_exact(row)
            .take(bottom as usize)
            .skip(top as usize)
            .flat_map(|line| &line[left as usize * 4..right as usize * 4])
            .copied()
            .collect(),
    })
}

fn approved_captions(doc: &Document) -> Result<Vec<PublicationCue>, String> {
    let publication = doc.preview_episode_publication()?;
    publication.validate_caption_delivery()?;
    let mut cues = publication.cues;
    cues.retain(|cue| !cue.repeats_a_graphic());
    if cues.is_empty() {
        return Err("No approved captions can be burned into this episode".into());
    }
    Ok(cues)
}

struct Captions {
    items: Vec<(Range<u32>, PublicationCue)>,
}

impl Captions {
    fn new(cues: Vec<PublicationCue>, clock: RecordingRational) -> Self {
        let frame_at_or_after = |us| crate::episode::frame_at_or_after(us, clock);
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
        Self { items }
    }

    fn at(&self, frame: u32) -> Option<usize> {
        let index = self
            .items
            .partition_point(|(range, _)| range.start <= frame);
        (0..index).rfind(|&index| self.items[index].0.contains(&frame))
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

#[cfg(test)]
mod tests {
    use super::crop;

    #[test]
    fn a_picture_loses_its_clear_border_only() {
        let mut rgba = vec![0; 6 * 5 * 4];
        assert!(crop(&rgba, 6).is_none());
        for (x, y) in [(2, 1), (4, 3)] {
            let at = (y * 6 + x) * 4;
            rgba[at..at + 4].copy_from_slice(&[x as u8, y as u8, 9, 200]);
        }
        let drawing = crop(&rgba, 6).unwrap();
        assert_eq!(drawing.area, [2, 1, 5, 4]);
        assert_eq!(drawing.rgba.len(), 3 * 3 * 4);
        assert_eq!(drawing.rgba[..4], [2, 1, 9, 200]);
        assert_eq!(drawing.rgba[8 * 4..], [4, 3, 9, 200]);
    }
}
