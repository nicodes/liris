use crate::{Artboard, Document, Layer, Shape};

use super::{Alignment, Anchor, Track};

pub(crate) fn burn_caption_on_picture(
    png: &[u8],
    width: u32,
    height: u32,
    text: &str,
) -> Result<Vec<u8>, String> {
    let mut doc = Document::new(width, height)?;
    let picture = crate::raster::Placement::new(png, "original-picture", 0.0, 0.0)?;
    doc.apply_raster(picture)?;
    append_episode_caption(&mut doc, text)?;
    doc.render_png(None, 1, None)
}

pub(crate) fn episode_caption_rgba(width: u32, height: u32, text: &str) -> Result<Vec<u8>, String> {
    let mut doc = Document::new(width, height)?;
    append_episode_caption(&mut doc, text)?;
    crate::png_render::PngPlan::new(&doc, None, 1, None)?.render_pixels(&doc, None)
}

fn append_episode_caption(doc: &mut Document, text: &str) -> Result<(), String> {
    let track = Track {
        id: "episode-caption".into(),
        name: "Episode caption".into(),
        language: "und".into(),
        enabled: true,
        locked: false,
        style: super::Style::default(),
        cues: Vec::new(),
    };
    let overlay = CaptionOverlay {
        track: &track,
        board: doc.artboards()[0].clone(),
        text_id: "episode-caption-text".into(),
        background_id: "episode-caption-backdrop".into(),
        latest: None,
    };
    let layers = overlay.render(doc, text)?;
    doc.layers.extend(layers);
    Ok(())
}

pub(crate) struct CaptionOverlay<'a> {
    track: &'a Track,
    board: Artboard,
    text_id: String,
    background_id: String,
    latest: Option<(usize, Vec<Layer>)>,
}

impl<'a> CaptionOverlay<'a> {
    pub(crate) fn new(doc: &'a Document, board: Option<&str>, track: &str) -> Result<Self, String> {
        let track = doc.caption_track(track)?;
        if !track.enabled {
            return Err(format!("caption track {:?} is disabled", track.id));
        }
        let boards = doc.artboards();
        let board = match board {
            None => &boards[0],
            Some(id) => boards
                .iter()
                .find(|board| board.id == id)
                .ok_or_else(|| format!("unknown artboard {id:?}"))?,
        };
        let unused = |prefix: &str| {
            (0..)
                .map(|n| format!("{prefix}-{n}"))
                .find(|id| {
                    doc.layers.iter().all(|layer| layer.id != *id)
                        && doc.groups.iter().all(|group| group.id != *id)
                })
                .expect("finite document has a free overlay ID")
        };
        Ok(Self {
            track,
            board: board.clone(),
            text_id: unused("caption-text-render"),
            background_id: unused("caption-background-render"),
            latest: None,
        })
    }

    pub(crate) fn apply(&mut self, doc: &mut Document, frame: u32) -> Result<(), String> {
        let layers = self.layers(doc, frame)?;
        doc.layers.extend(layers.iter().cloned());
        Ok(())
    }

    fn layers(&mut self, doc: &Document, frame: u32) -> Result<&[Layer], String> {
        let next = self.track.cues.partition_point(|cue| cue.start <= frame);
        let Some(index) = next.checked_sub(1) else {
            return Ok(&[]);
        };
        let cue = &self.track.cues[index];
        if frame >= cue.end {
            return Ok(&[]);
        }
        if self
            .latest
            .as_ref()
            .is_none_or(|(prior, _)| *prior != index)
        {
            let layers = self
                .render(doc, &cue.text)
                .map_err(|error| format!("cannot burn caption {:?}: {error}", cue.id))?;
            self.latest = Some((index, layers));
        }
        Ok(&self.latest.as_ref().expect("overlay was rendered").1)
    }

    fn render(&self, doc: &Document, text: &str) -> Result<Vec<Layer>, String> {
        let style = &self.track.style;
        let board = &self.board;
        let align = match style.align {
            Alignment::Left => "left",
            Alignment::Center => "center",
            Alignment::Right => "right",
        };
        let size = (board.height * style.size).max(1.0);
        let (fill, opacity) = paint(&style.fill);
        let mut layer = doc.caption_outline(
            text,
            size,
            align,
            fill,
            self.text_id.clone(),
            style.font.as_deref(),
        )?;
        layer.opacity = opacity;
        let margin_x = board.height.min(board.width) * style.margin;
        let margin_y = board.height * style.margin;
        let area_w = board.width - 2.0 * margin_x;
        let area_h = board.height - 2.0 * margin_y;
        let factor = (area_w / (layer.width + 0.55 * size))
            .min(area_h / (layer.height + 0.25 * size))
            .min(1.0);
        let pad_x = 0.275 * size * factor;
        let pad_y = 0.125 * size * factor;
        layer.width *= factor;
        layer.height *= factor;
        layer.x = board.x
            + match style.align {
                Alignment::Left => margin_x + pad_x,
                Alignment::Center => (board.width - layer.width) * 0.5,
                Alignment::Right => board.width - margin_x - layer.width - pad_x,
            };
        layer.y = board.y
            + match style.anchor {
                Anchor::Top => margin_y + pad_y,
                Anchor::Middle => (board.height - layer.height) * 0.5,
                Anchor::Bottom => board.height - margin_y - layer.height - pad_y,
            };
        let mut background = layer.clone();
        background.id.clone_from(&self.background_id);
        background.kind = Shape::Rectangle;
        let (fill, opacity) = paint(&style.background);
        background.fill = fill.into();
        background.opacity = opacity;
        background.d = None;
        background.view_width = None;
        background.view_height = None;
        background.x -= pad_x;
        background.y -= pad_y;
        background.width += pad_x * 2.0;
        background.height += pad_y * 2.0;
        Ok(vec![background, layer])
    }
}

fn paint(color: &str) -> (&str, f64) {
    let opacity = color
        .get(7..)
        .and_then(|alpha| u8::from_str_radix(alpha, 16).ok())
        .map_or(1.0, |alpha| f64::from(alpha) / 255.0);
    (&color[..7], opacity)
}

impl Document {
    /// Returns isolated caption geometry in the selected board coordinates for a preview.
    pub fn caption_overlay(
        &self,
        frame: u32,
        board: Option<&str>,
        track: &str,
    ) -> Result<serde_json::Value, String> {
        self.require_timeline()?.require_frame(frame)?;
        let mut overlay = CaptionOverlay::new(self, board, track)?;
        Ok(serde_json::json!(overlay.layers(self, frame)?))
    }

    /// Samples a frame and puts the selected caption track above its artwork in board coordinates.
    pub fn at_frame_with_captions(
        &self,
        frame: u32,
        board: Option<&str>,
        track: &str,
    ) -> Result<Self, String> {
        let mut frame_doc = self.at_frame(frame)?;
        CaptionOverlay::new(self, board, track)?.apply(&mut frame_doc, frame)?;
        Ok(frame_doc)
    }
}
