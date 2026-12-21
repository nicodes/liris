//! Shared bounded access to native Video frame pixels for diagnostics.
use super::PngPlan;
use crate::{Artboard, Document};

pub(super) const MAX_WIDTH: f64 = 1920.0;
pub(super) const MAX_HEIGHT: f64 = 1080.0;

pub(super) struct VideoFrameSample {
    pub board: Artboard,
    pub size: [u32; 2],
    pub scale: f64,
    pub pixels: Vec<u8>,
}

impl Document {
    pub(super) fn diagnostic_video_sample(
        &self,
        frame: u32,
        board: Option<&str>,
    ) -> Result<VideoFrameSample, String> {
        let evaluated = self.at_frame(frame)?;
        let boards = evaluated.artboards();
        let viewport = match board {
            Some(id) => boards
                .iter()
                .find(|board| board.id == id)
                .ok_or("Unknown diagnostic artboard")?,
            None => &boards[0],
        };
        let scale = 1.0_f64
            .min(MAX_WIDTH / viewport.width)
            .min(MAX_HEIGHT / viewport.height);
        let plan = PngPlan::with_scale(&evaluated, Some(&viewport.id), scale, None)?;
        Ok(VideoFrameSample {
            board: viewport.clone(),
            size: [plan.width, plan.height],
            scale,
            pixels: plan.render_pixels(&evaluated, None)?,
        })
    }
}
