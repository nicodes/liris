//! Persisted onion-skin participation and bounded animation previews.

use std::{cmp::Reverse, collections::HashSet, ops::RangeInclusive};

use crate::{
    ANIMATION_MAX_FRAMES, ANIMATION_MAX_PIXELS, Document,
    png_render::{PngPlan, encode_png},
};

/// Maximum onion-skin distance in each direction.
pub const ONION_MAX_NEIGHBORS: u32 = 12;
const MAX_ONION_SVG_WORK: usize = 256 * 1024 * 1024;

/// Chooses which timeline frames may produce onion ghosts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OnionRange {
    /// The playhead-relative before and after counts in [`OnionOptions`].
    #[default]
    Relative,
    /// Zero-based, inclusive endpoints independent of the playhead.
    Fixed { from: u32, to: u32 },
    /// The complete timeline, subject to the animation frame limit.
    All,
}

#[derive(Clone, Copy, Debug)]
pub struct OnionOptions<'a> {
    pub frame: u32,
    pub board: Option<&'a str>,
    pub scale: u32,
    pub before: u32,
    pub after: u32,
    pub range: OnionRange,
    pub opacity: f64,
    pub tint: bool,
    pub fade: bool,
    pub outlines: bool,
    pub keys_only: bool,
    pub before_color: &'a str,
    pub after_color: &'a str,
    pub overlay_only: bool,
}

impl Default for OnionOptions<'_> {
    fn default() -> Self {
        Self {
            frame: 0,
            board: None,
            scale: 1,
            before: 2,
            after: 2,
            range: OnionRange::Relative,
            opacity: 0.35,
            tint: true,
            fade: true,
            outlines: false,
            keys_only: false,
            before_color: "#4285ff",
            after_color: "#16b877",
            overlay_only: false,
        }
    }
}

pub(super) fn enabled(value: &bool) -> bool {
    *value
}

impl Document {
    pub(super) fn set_onion(
        &mut self,
        id: &str,
        enabled: Option<bool>,
        solo: Option<bool>,
    ) -> Result<(), String> {
        if solo == Some(false) || enabled.is_some() && solo.is_some() {
            return Err("set_onion expects enabled or the solo:true flag".into());
        }
        let index = self.unlocked_index(id)?;
        if solo.is_some() {
            let already_solo = self.layers[index].onion
                && !self.layers.iter().enumerate().any(|(i, layer)| {
                    i != index && !layer.locked && !layer.track_locked && layer.onion
                });
            for (i, layer) in self
                .layers
                .iter_mut()
                .enumerate()
                .filter(|(_, layer)| !layer.locked && !layer.track_locked)
            {
                layer.onion = already_solo || i == index;
            }
        } else {
            let layer = &mut self.layers[index];
            layer.onion = enabled.unwrap_or(!layer.onion);
        }
        Ok(())
    }

    /// Renders onion-skin ghosts over the selected frame or a transparent overlay.
    pub fn render_onion(&self, options: OnionOptions<'_>) -> Result<Vec<u8>, String> {
        self.render_onion_with_cancel(options, || false)
    }

    /// Renders an onion preview with cancellation between frame renders and encoding.
    pub fn render_onion_with_cancel(
        &self,
        options: OnionOptions<'_>,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        check(&mut cancelled)?;
        let timeline = self.require_timeline()?;
        timeline.require_frame(options.frame)?;
        let range = options.frames(timeline.frames)?;
        if !(0.0..=1.0).contains(&options.opacity) {
            return Err("onion opacity must be from 0 to 1".into());
        }
        let before_color = parse_color(options.before_color)?;
        let after_color = parse_color(options.after_color)?;

        let mut ghosts = self.clone();
        for layer in &mut ghosts.layers {
            // A hidden clip still supplies geometry, while its paint cannot
            // leak into the overlay. Frame evaluation still handles its span.
            layer.visible &= layer.onion && !layer.locked;
        }
        let ghost_plan = PngPlan::new(&ghosts, options.board, options.scale, None)?;
        let current_plan = if options.overlay_only {
            None
        } else {
            Some(PngPlan::new(self, options.board, options.scale, None)?)
        };
        let neighbors = neighbors(&ghosts, options, range);
        let current = if current_plan.is_some() { 1 } else { 0 };
        let count = neighbors.len() as u64;
        if ghost_plan.pixels * (current + count) > ANIMATION_MAX_PIXELS
            || ghost_plan.source_pixels * count
                + current_plan.as_ref().map_or(0, |plan| plan.source_pixels)
                > ANIMATION_MAX_PIXELS
        {
            return Err("onion preview exceeds the total animation pixel work budget".into());
        }

        let mut work = MAX_ONION_SVG_WORK;
        let mut rgba = if let Some(plan) = current_plan {
            plan.render_pixels(&self.at_frame(options.frame)?, Some(&mut work))?
        } else {
            vec![0; ghost_plan.pixels as usize * 4]
        };
        for (frame, distance) in neighbors {
            check(&mut cancelled)?;
            let evaluated = ghosts.at_frame(frame)?;
            if options.keys_only
                && !has_key(&evaluated, frame, &evaluated.nonrendering_group_members())
            {
                continue;
            }
            let pixels = ghost_plan.render_pixels(&evaluated, Some(&mut work))?;
            check(&mut cancelled)?;
            let color = if frame < options.frame {
                before_color
            } else {
                after_color
            };
            let strength = options.opacity
                / if options.fade {
                    f64::from(distance)
                } else {
                    1.0
                };
            composite(
                &mut rgba,
                &pixels,
                ghost_plan.width as usize,
                options.tint.then_some(color),
                strength,
                options.outlines,
            );
        }
        check(&mut cancelled)?;
        let output = encode_png(ghost_plan.width, ghost_plan.height, rgba)?;
        check(&mut cancelled)?;
        Ok(output)
    }
}

impl OnionOptions<'_> {
    fn frames(&self, total: u32) -> Result<RangeInclusive<u32>, String> {
        let (from, to) = match self.range {
            OnionRange::Relative => {
                if self.before > ONION_MAX_NEIGHBORS
                    || self.after > ONION_MAX_NEIGHBORS
                    || self.before + self.after == 0
                {
                    return Err(format!(
                        "onion previews require 0–{ONION_MAX_NEIGHBORS} frames per direction and at least one neighbor"
                    ));
                }
                (
                    self.frame.saturating_sub(self.before),
                    self.frame.saturating_add(self.after).min(total - 1),
                )
            }
            OnionRange::Fixed { from, to } => {
                if from > to || to >= total {
                    return Err(format!(
                        "onion marker range must have ordered inclusive endpoints within frames 0–{}",
                        total - 1,
                    ));
                }
                (from, to)
            }
            OnionRange::All => (0, total - 1),
        };
        if to - from + 1 > ANIMATION_MAX_FRAMES {
            return Err(format!(
                "onion range exceeds {ANIMATION_MAX_FRAMES} frames; choose a shorter fixed range or relative neighbors"
            ));
        }
        Ok(from..=to)
    }
}

fn neighbors(
    doc: &Document,
    options: OnionOptions<'_>,
    range: RangeInclusive<u32>,
) -> Vec<(u32, u32)> {
    if options.opacity == 0.0 {
        return Vec::new();
    }
    let hidden = options.keys_only.then(|| doc.nonrendering_group_members());
    let mut neighbors: Vec<_> = range
        .filter(|&frame| frame != options.frame)
        .filter(|&frame| {
            hidden
                .as_ref()
                .is_none_or(|hidden| has_key(doc, frame, hidden))
        })
        .map(|frame| (frame, frame.abs_diff(options.frame)))
        .collect();
    neighbors.sort_unstable_by_key(|&(frame, distance)| (Reverse(distance), frame));
    neighbors
}

fn has_key(doc: &Document, frame: u32, hidden: &HashSet<&str>) -> bool {
    doc.layers.iter().any(|layer| {
        layer.visible
            && !hidden.contains(layer.id.as_str())
            && layer.span.is_none_or(|span| span.contains(frame))
            && (layer.span.is_some_and(|span| span.start == frame)
                || layer
                    .keyframes
                    .binary_search_by_key(&frame, |key| key.frame)
                    .is_ok())
    })
}

fn parse_color(value: &str) -> Result<[u8; 3], String> {
    let digits = value
        .strip_prefix('#')
        .filter(|digits| digits.len() == 6 && digits.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or("onion tint colors must be #RRGGBB")?;
    let rgb = u32::from_str_radix(digits, 16).map_err(|_| "invalid onion tint color")?;
    Ok([(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8])
}

fn composite(
    rgba: &mut [u8],
    ghosts: &[u8],
    width: usize,
    tint: Option<[u8; 3]>,
    strength: f64,
    outlines: bool,
) {
    let total = ghosts.len() / 4;
    let alpha_at = |index: usize| ghosts[index * 4 + 3];
    for (index, (target, source)) in rgba
        .chunks_exact_mut(4)
        .zip(ghosts.chunks_exact(4))
        .enumerate()
    {
        let alpha = source[3];
        if alpha == 0 {
            continue;
        }
        let alpha = if outlines {
            let x = index % width;
            let mut inside = alpha;
            for neighbor in [
                (x > 0).then(|| index - 1),
                (x + 1 < width).then_some(index + 1),
                index.checked_sub(width),
                (index + width < total).then_some(index + width),
            ]
            .into_iter()
            .flatten()
            {
                inside = inside.min(alpha_at(neighbor));
            }
            alpha - inside
        } else {
            alpha
        };
        let deposit = f64::from(alpha) * strength / 255.0;
        if deposit == 0.0 {
            continue;
        }
        let behind = f64::from(target[3]) / 255.0 * (1.0 - deposit);
        let output = behind + deposit;
        let opacity = (output * 255.0).round() as u8;
        if opacity == 0 {
            continue;
        }
        let rgb = tint.unwrap_or([source[0], source[1], source[2]]);
        for (channel, value) in target[..3].iter_mut().zip(rgb) {
            *channel = ((f64::from(*channel) * behind + f64::from(value) * deposit) / output)
                .round() as u8;
        }
        target[3] = opacity;
    }
}

fn check(cancelled: &mut impl FnMut() -> bool) -> Result<(), String> {
    if cancelled() {
        Err("onion preview cancelled".into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
