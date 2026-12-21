//! Color statistics over the same straight RGBA8 pixels used by frame export.
use serde::{Deserialize, Serialize};

use super::PngPlan;
use crate::Document;

const MAX_WIDTH: f64 = 1920.0;
const MAX_HEIGHT: f64 = 1080.0;
const LEVELS: usize = 256;
pub const VIDEO_SCOPE_MAX_COLUMNS: usize = 128;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ScopeAlpha {
    #[default]
    Visible,
    Opaque,
}

#[derive(Serialize)]
pub struct VideoScopes {
    frame: u32,
    board: String,
    board_size: [f64; 2],
    sample_size: [u32; 2],
    render_scale: f64,
    levels: [u8; 2],
    rgb_order: [&'static str; 3],
    encoding: &'static str,
    luma_weights: [f64; 3],
    alpha_policy: ScopeAlpha,
    alpha: AlphaCounts,
    included_pixels: u32,
    rgb_counts: [Vec<u32>; 3],
    luma_counts: Vec<u32>,
    waveform: Waveform,
    channels: [Distribution; 3],
    luma: Distribution,
    any_channel_zero: u32,
    any_channel_max: u32,
}

#[derive(Default, Serialize)]
struct AlphaCounts {
    transparent: u32,
    partial: u32,
    opaque: u32,
}

#[derive(Serialize)]
struct Waveform {
    columns: usize,
    levels: usize,
    // Outer array is left-to-right; inner index 0 is black and 255 is white.
    counts: Vec<Vec<u32>>,
}

#[derive(Serialize)]
struct Distribution {
    min: Option<u8>,
    max: Option<u8>,
    mean: Option<f64>,
    p01: Option<u8>,
    median: Option<u8>,
    p99: Option<u8>,
    zero: u32,
    max_level: u32,
    shadow_le_15: u32,
    highlight_ge_240: u32,
}

impl Distribution {
    fn read(counts: &[u32], total: u32) -> Self {
        let quantile = |numerator: u32| {
            if total == 0 {
                return None;
            }
            let at = (total * numerator).div_ceil(100);
            let mut seen = 0;
            counts
                .iter()
                .position(|count| {
                    seen += count;
                    seen >= at
                })
                .map(|index| index as u8)
        };
        Self {
            min: counts.iter().position(|&n| n != 0).map(|i| i as u8),
            max: counts.iter().rposition(|&n| n != 0).map(|i| i as u8),
            mean: (total != 0).then(|| {
                counts
                    .iter()
                    .enumerate()
                    .map(|(level, count)| level as u64 * u64::from(*count))
                    .sum::<u64>() as f64
                    / f64::from(total)
            }),
            p01: quantile(1),
            median: quantile(50),
            p99: quantile(99),
            zero: counts[0],
            max_level: counts[255],
            shadow_le_15: counts[..16].iter().sum(),
            highlight_ge_240: counts[240..].iter().sum(),
        }
    }
}

impl VideoScopes {
    fn analyze(
        frame: u32,
        board: &crate::Artboard,
        sample_size: [u32; 2],
        render_scale: f64,
        columns: usize,
        policy: ScopeAlpha,
        pixels: &[u8],
    ) -> Self {
        let width = sample_size[0] as usize;
        let columns = columns.min(width);
        let mut rgb_counts = std::array::from_fn(|_| vec![0; LEVELS]);
        let mut luma_counts = vec![0; LEVELS];
        let mut waveform = vec![vec![0; LEVELS]; columns];
        let mut alpha = AlphaCounts::default();
        let (mut included_pixels, mut any_channel_zero, mut any_channel_max) = (0, 0, 0);
        for (i, px) in pixels.chunks_exact(4).enumerate() {
            match px[3] {
                0 => {
                    alpha.transparent += 1;
                    continue;
                }
                255 => alpha.opaque += 1,
                _ => {
                    alpha.partial += 1;
                    if matches!(policy, ScopeAlpha::Opaque) {
                        continue;
                    }
                }
            }
            let [r, g, b] = [px[0], px[1], px[2]];
            let level =
                (2126 * u32::from(r) + 7152 * u32::from(g) + 722 * u32::from(b) + 5000) / 10000;
            let column = (i % width) * columns / width;
            for (channel, value) in rgb_counts.iter_mut().zip([r, g, b]) {
                channel[usize::from(value)] += 1;
            }
            luma_counts[level as usize] += 1;
            waveform[column][level as usize] += 1;
            included_pixels += 1;
            any_channel_zero += u32::from([r, g, b].contains(&0));
            any_channel_max += u32::from([r, g, b].contains(&255));
        }
        Self {
            frame,
            board: board.id.clone(),
            board_size: [board.width, board.height],
            sample_size,
            render_scale,
            levels: [0, 255],
            rgb_order: ["red", "green", "blue"],
            encoding: "sRGB full-range code values",
            luma_weights: [0.2126, 0.7152, 0.0722],
            alpha_policy: policy,
            alpha,
            included_pixels,
            channels: std::array::from_fn(|i| Distribution::read(&rgb_counts[i], included_pixels)),
            luma: Distribution::read(&luma_counts, included_pixels),
            rgb_counts,
            luma_counts,
            waveform: Waveform {
                columns,
                levels: LEVELS,
                counts: waveform,
            },
            any_channel_zero,
            any_channel_max,
        }
    }
}

impl Document {
    /// Measure the native rendered picture at a saved timeline frame.
    pub fn read_video_scopes(
        &self,
        frame: u32,
        board: Option<&str>,
        columns: usize,
        alpha: ScopeAlpha,
    ) -> Result<VideoScopes, String> {
        if !(1..=VIDEO_SCOPE_MAX_COLUMNS).contains(&columns) {
            return Err(format!(
                "Waveform needs 1 to {VIDEO_SCOPE_MAX_COLUMNS} columns"
            ));
        }
        let evaluated = self.at_frame(frame)?;
        let boards = evaluated.artboards();
        let viewport = match board {
            Some(id) => boards
                .iter()
                .find(|board| board.id == id)
                .ok_or("Unknown scope artboard")?,
            None => &boards[0],
        };
        let scale = 1.0_f64
            .min(MAX_WIDTH / viewport.width)
            .min(MAX_HEIGHT / viewport.height);
        let plan = PngPlan::with_scale(&evaluated, Some(&viewport.id), scale, None)?;
        let pixels = plan.render_pixels(&evaluated, None)?;
        Ok(VideoScopes::analyze(
            frame,
            viewport,
            [plan.width, plan.height],
            scale,
            columns,
            alpha,
            &pixels,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alpha_policy_and_luma_map_to_exact_integer_bins() {
        let board = crate::Artboard {
            id: "frame".into(),
            name: "Frame".into(),
            x: 0.0,
            y: 0.0,
            width: 4.0,
            height: 1.0,
            locked: false,
        };
        let pixels = [
            255, 0, 0, 255, 0, 255, 0, 128, 255, 255, 255, 255, 30, 20, 10, 0,
        ];
        let visible = VideoScopes::analyze(0, &board, [4, 1], 1.0, 2, ScopeAlpha::Visible, &pixels);
        assert_eq!(
            (
                visible.alpha.transparent,
                visible.alpha.partial,
                visible.alpha.opaque
            ),
            (1, 1, 2)
        );
        assert_eq!(
            (
                visible.included_pixels,
                visible.any_channel_zero,
                visible.any_channel_max
            ),
            (3, 2, 3)
        );
        assert_eq!(
            (
                visible.waveform.counts[0][54],
                visible.waveform.counts[0][182],
                visible.waveform.counts[1][255]
            ),
            (1, 1, 1)
        );
        assert_eq!(visible.luma.median, Some(182));
        let opaque = VideoScopes::analyze(0, &board, [4, 1], 1.0, 2, ScopeAlpha::Opaque, &pixels);
        assert_eq!(opaque.included_pixels, 2);
        assert_eq!(opaque.luma_counts[182], 0);
        let empty = VideoScopes::analyze(0, &board, [4, 1], 1.0, 2, ScopeAlpha::Opaque, &[0; 16]);
        assert!(empty.luma.min.is_none() && empty.luma.mean.is_none() && empty.luma.p99.is_none());
    }
}
