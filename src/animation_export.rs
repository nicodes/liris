use serde::Serialize;

use super::{
    Document, MAX_FILE_BYTES, bounded_output::LimitedOutput, png_render::PngPlan,
    timeline::KeyProperty,
};

mod contact_sheet;
pub(crate) mod draw;
mod gif_export;
mod lottie;
mod mov_export;
mod webp;
pub use contact_sheet::{CONTACT_SHEET_MAX_FRAMES, ContactSheet, ContactSheetOptions};
pub use draw::{RENDER_MAX_JOBS, default_render_jobs};
pub use lottie::{LOTTIE_MAX_BYTES, LottieMode};
pub use webp::{WEBP_MAX_BYTES, WEBP_MAX_LOOPS, WebpDirection, WebpExport};
mod sprite_sheet;
pub(crate) use gif_export::indexed_gif_palette;
pub use gif_export::{GIF_MAX_BYTES, GIF_MAX_FPS, GIF_MAX_LOOPS};
pub(crate) use mov_export::frame_rate;
pub use mov_export::{MOV_MAX_BYTES, MovAudioTrack};
pub use sprite_sheet::{
    SPRITE_SHEET_MAX_PADDING, SPRITE_SHEET_MAX_ZIP_BYTES, SpriteSheet, SpriteSheetExport,
    SpriteSheetOptions,
};

/// Maximum number of frames in one animated export.
pub const ANIMATION_MAX_FRAMES: u32 = 600;
/// Maximum total output pixel count in one animated image. Movies and frame
/// sequences leave memory frame by frame and have no such limit.
pub const ANIMATION_MAX_PIXELS: u64 = 240_000_000;
/// Maximum compressed APNG byte size.
pub const APNG_MAX_BYTES: u64 = MAX_FILE_BYTES;
pub(super) const MAX_SVG_WORK_BYTES: usize = 256 * 1024 * 1024;

/// Artboard and inclusive zero-based frame range for a raster animation export.
#[derive(Clone, Copy, Debug)]
pub struct AnimationOptions<'a> {
    pub board: Option<&'a str>,
    pub scale: f64,
    pub background: Option<&'a str>,
    pub from: Option<u32>,
    pub to: Option<u32>,
    /// Draw only each `step`-th frame. A movie holds it, so the length stays.
    pub step: u32,
    /// Threads that draw frames. The default is half of the processor cores.
    pub jobs: Option<u32>,
    /// Called after each drawn frame with the number of drawn frames and of all
    /// frames to draw.
    pub progress: Option<fn(u32, u32)>,
}

impl Default for AnimationOptions<'_> {
    fn default() -> Self {
        Self {
            board: None,
            scale: 1.0,
            background: None,
            from: None,
            to: None,
            step: 1,
            jobs: None,
            progress: None,
        }
    }
}

/// Dimensions, range and encoded size of a completed export.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct AnimationExport {
    pub width: u32,
    pub height: u32,
    pub from: u32,
    pub to: u32,
    pub frames: u32,
    pub fps: f64,
    pub bytes: u64,
}

pub(super) struct AnimationPlan<'a> {
    png: PngPlan<'a>,
    pub(super) summary: AnimationExport,
    svg_budget: usize,
    streamed: bool,
}

impl<'a> AnimationPlan<'a> {
    pub(super) fn new(document: &Document, options: AnimationOptions<'a>) -> Result<Self, String> {
        if options.step != 1 {
            return Err("A step applies only to movies and frame sequences".into());
        }
        let plan = Self::for_movie(document, options)?;
        let summary = plan.summary;
        let pixels = plan.png.pixels.max(1);
        let most = u64::from(ANIMATION_MAX_FRAMES).min(ANIMATION_MAX_PIXELS / pixels);
        if u64::from(summary.frames) > most {
            return Err(format!(
                "This format holds all frames in memory. {} frames of {}x{} are too many. The limit is {most} frames at this size. Use --to {}, a smaller --scale, or .mp4, which has no limit",
                summary.frames,
                summary.width,
                summary.height,
                (u64::from(summary.from) + most).saturating_sub(1),
            ));
        }
        Ok(Self {
            streamed: false,
            ..plan
        })
    }

    /// Plans an export that keeps only a few frames in memory. Only the size of
    /// one frame has a limit.
    pub(crate) fn for_movie(
        document: &Document,
        options: AnimationOptions<'a>,
    ) -> Result<Self, String> {
        let timeline = document.require_timeline()?;
        let from = options.from.unwrap_or(0);
        let to = options.to.unwrap_or(timeline.frames - 1);
        if from >= timeline.frames || to >= timeline.frames || from > to {
            return Err(format!(
                "expected an inclusive frame range within 0–{}",
                timeline.frames - 1
            ));
        }
        let frames = to - from + 1;
        if options.step == 0 || options.step > frames {
            return Err(format!(
                "The step must be from 1 to {frames} for this range"
            ));
        }
        if options
            .jobs
            .is_some_and(|jobs| !(1..=RENDER_MAX_JOBS).contains(&jobs))
        {
            return Err(format!(
                "The number of jobs must be from 1 to {RENDER_MAX_JOBS}"
            ));
        }
        let png = PngPlan::new(document, options.board, options.scale, options.background)?;
        Ok(Self {
            summary: AnimationExport {
                width: png.width,
                height: png.height,
                from,
                to,
                frames,
                fps: timeline.fps,
                bytes: 0,
            },
            png,
            svg_budget: MAX_SVG_WORK_BYTES,
            streamed: true,
        })
    }

    /// Plans a movie whose codec needs an even width and height. A draft scale
    /// can give an odd size. Then the last column or row is left out.
    pub(crate) fn for_video(
        document: &Document,
        options: AnimationOptions<'a>,
    ) -> Result<Self, String> {
        let mut plan = Self::for_movie(document, options)?;
        if options.scale.fract() != 0.0 {
            plan.png.crop_to_even();
            plan.summary.width = plan.png.width;
            plan.summary.height = plan.png.height;
        }
        Ok(plan)
    }

    fn frame_pixels(&mut self, document: &Document, frame: u32) -> Result<Vec<u8>, String> {
        self.frame_pixels_with_captions(document, frame, None)
    }

    pub(crate) fn frame_pixels_with_captions(
        &mut self,
        document: &Document,
        frame: u32,
        captions: Option<&mut crate::timeline::captions::CaptionOverlay<'_>>,
    ) -> Result<Vec<u8>, String> {
        if self.streamed {
            self.svg_budget = MAX_SVG_WORK_BYTES;
        }
        document
            .at_frame(frame)
            .and_then(|mut evaluated| {
                if let Some(captions) = captions {
                    captions.apply(&mut evaluated, frame)?;
                }
                self.png
                    .render_pixels(&evaluated, Some(&mut self.svg_budget))
            })
            .map_err(|error| format!("cannot render frame {frame}: {error}"))
    }
}

impl Document {
    /// Renders the requested timeline range to an APNG. Zero plays loops indefinitely.
    pub fn render_apng(
        &self,
        options: AnimationOptions<'_>,
        loops: u32,
    ) -> Result<Vec<u8>, String> {
        self.apng_export(options, loops).map(|(bytes, _)| bytes)
    }

    /// Renders an APNG while polling for cancellation before each render and encode.
    pub fn render_apng_cancellable(
        &self,
        options: AnimationOptions<'_>,
        loops: u32,
        is_cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        self.encode_apng(options, loops, is_cancelled)
            .map(|(bytes, _)| bytes)
    }

    pub(super) fn apng_export(
        &self,
        options: AnimationOptions<'_>,
        loops: u32,
    ) -> Result<(Vec<u8>, AnimationExport), String> {
        self.encode_apng(options, loops, || false)
    }

    fn encode_apng(
        &self,
        options: AnimationOptions<'_>,
        loops: u32,
        mut is_cancelled: impl FnMut() -> bool,
    ) -> Result<(Vec<u8>, AnimationExport), String> {
        let mut plan = AnimationPlan::new(self, options)?;
        let mut summary = plan.summary;
        let frame_delay = delay_fraction(summary.fps);
        let holds = apng_holds(self, summary.from, summary.to, frame_delay);
        let stored_frames = holds.iter().map(|hold| hold.delays.len() as u32).sum();

        let mut data = LimitedOutput::new(APNG_MAX_BYTES, "APNG");
        let mut encoder = png::Encoder::new(&mut data, summary.width, summary.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        encoder
            .set_animated(stored_frames, loops)
            .map_err(encode_error)?;
        encoder
            .set_blend_op(png::BlendOp::Source)
            .map_err(encode_error)?;
        encoder
            .set_dispose_op(png::DisposeOp::None)
            .map_err(encode_error)?;
        let mut writer = encoder.write_header().map_err(encode_error)?;
        for hold in holds {
            if is_cancelled() {
                return Err("APNG export cancelled".into());
            }
            let rgba = plan.frame_pixels(self, hold.frame)?;
            for (numerator, denominator) in hold.delays {
                if is_cancelled() {
                    return Err("APNG export cancelled".into());
                }
                writer
                    .set_frame_delay(numerator, denominator)
                    .map_err(encode_error)?;
                writer.write_image_data(&rgba).map_err(encode_error)?;
            }
        }
        writer.finish().map_err(encode_error)?;
        summary.bytes = data.bytes.len() as u64;
        Ok((data.bytes, summary))
    }
}

struct ApngHold {
    frame: u32,
    delays: Vec<(u16, u16)>,
}

fn apng_holds(document: &Document, from: u32, to: u32, frame_delay: (u16, u16)) -> Vec<ApngHold> {
    let frames = (to - from + 1) as usize;
    let mut changes = vec![false; frames];
    // These evaluated controls can change even when ordinary layer keys hold.
    if !document.expressions.is_empty()
        || document.motion_scene.is_some()
        || document.has_animated_motion_controller_links()
        || document.multicam.is_some()
    {
        changes.fill(true);
    }

    // A channel may be sparse. Only pairs of keys on the same channel
    // determine its slope. Mark each frame reached along a changing pair.
    let hidden = document.nonrendering_group_members();
    for layer in document
        .layers
        .iter()
        .filter(|layer| !hidden.contains(layer.id.as_str()))
    {
        if layer.instance.is_some() {
            for frame in from + 1..=to {
                if document.symbol_changes_at(layer, frame) {
                    changes[(frame - from) as usize] = true;
                }
            }
        }
        // Entering or leaving an explicit span can change paint even without keys.
        if let Some(span) = layer.span {
            for boundary in [span.start, span.end] {
                if boundary > from && boundary <= to {
                    changes[(boundary - from) as usize] = true;
                }
            }
            if layer
                .raster
                .as_ref()
                .is_some_and(|raster| raster.footage.is_some())
            {
                for frame in (from + 1).max(span.start)..=to.min(span.end - 1) {
                    changes[(frame - from) as usize] = true;
                }
            }
            if let Some(sequence) = layer
                .raster
                .as_ref()
                .and_then(|raster| raster.sequence.as_ref())
            {
                let first = (from + 1).max(span.start + 1);
                let last = to.min(span.end - 1);
                for frame in first..=last {
                    if let Some(index) = sequence.index_at(frame)
                        && index > 0
                        && sequence.frames[index] != sequence.frames[index - 1]
                    {
                        changes[(frame - from) as usize] = true;
                    }
                }
            }
        }
        for key in &layer.keyframes {
            if let Some(path) = &key.motion_path {
                let start = key.frame;
                let exit = start + path.duration() + 1;
                mark_change(
                    &mut changes,
                    layer,
                    from,
                    to,
                    start.saturating_sub(1),
                    exit,
                    false,
                );
            }
        }
        let mut previous_shape = None;
        for key in layer.keyframes.iter().filter(|key| key.shape.is_some()) {
            if let Some(prior) = previous_shape {
                let prior: &crate::timeline::Keyframe = prior;
                let held = KeyProperty::Shape
                    .easing(prior)
                    .is_some_and(|curve| curve.is_hold());
                let hinted = !held && prior.hints.iter().any(|hint| hint.is_complete());
                if prior.shape != key.shape || (hinted && key.frame - prior.frame > 1) {
                    mark_change(&mut changes, layer, from, to, prior.frame, key.frame, held);
                }
            }
            if key.frame >= to {
                break;
            }
            previous_shape = Some(key);
        }
        for channel in KeyProperty::ALL {
            let mut previous: Option<(u32, f64, bool)> = None;
            for key in &layer.keyframes {
                let Some(value) = channel.get(key) else {
                    continue;
                };
                if let Some((start, prior, held)) = previous
                    && prior != value
                {
                    mark_change(&mut changes, layer, from, to, start, key.frame, held);
                }
                if key.frame >= to {
                    break;
                }
                previous = Some((
                    key.frame,
                    value,
                    channel.easing(key).is_some_and(|curve| curve.is_hold()),
                ));
            }
        }
    }

    for group in document
        .groups
        .iter()
        .filter(|group| !hidden.contains(group.id.as_str()))
    {
        // A group may hold between two of its keys. Draw those frames again instead of proving it.
        if let (Some(first), Some(last)) = (group.keyframes.first(), group.keyframes.last()) {
            for frame in (first.frame + 1).max(from + 1)..=last.frame.min(to) {
                changes[(frame - from) as usize] = true;
            }
        }
    }

    let mut holds = Vec::new();
    let mut start = from;
    for (index, changed) in changes.into_iter().chain([true]).enumerate() {
        if changed {
            let end = from + index as u32;
            holds.push(ApngHold {
                frame: start,
                delays: hold_delays(end - start, frame_delay),
            });
            start = end;
        }
    }
    holds
}

fn mark_change(
    changes: &mut [bool],
    layer: &crate::Layer,
    from: u32,
    to: u32,
    start: u32,
    stop: u32,
    held: bool,
) {
    let mut begin = (if held { stop } else { start + 1 }).max(from + 1);
    let mut end = stop.min(to);
    if let Some(span) = layer.span {
        begin = begin.max(span.start);
        end = end.min(span.end - 1);
    }
    if begin <= end {
        changes[(begin - from) as usize..=(end - from) as usize].fill(true);
    }
}

fn hold_delays(mut frames: u32, (numerator, denominator): (u16, u16)) -> Vec<(u16, u16)> {
    let mut delays = Vec::new();
    while frames != 0 {
        // Long holds can overflow the numerator field, even after reduction.
        // Split into the longest exact chunks and reuse the rendered pixels.
        let (chunk, delay) = (1..=frames)
            .rev()
            .find_map(|count| {
                reduced_delay(
                    u64::from(numerator) * u64::from(count),
                    u64::from(denominator),
                )
                .map(|delay| (count, delay))
            })
            .expect("one frame always fits APNG delay fields");
        delays.push(delay);
        frames -= chunk;
    }
    delays
}

fn reduced_delay(numerator: u64, denominator: u64) -> Option<(u16, u16)> {
    let (mut a, mut b) = (numerator, denominator);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    Some((
        u16::try_from(numerator / a).ok()?,
        u16::try_from(denominator / a).ok()?,
    ))
}

fn encode_error(error: png::EncodingError) -> String {
    format!("cannot encode APNG: {error}")
}

fn delay_fraction(fps: f64) -> (u16, u16) {
    // Prefer the actual decimal rate when its reciprocal fits APNG's fields.
    let text = fps.to_string();
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    if let Some(numerator) = 10_u64.checked_pow(fraction.len() as u32)
        && let Ok(whole) = whole.parse::<u64>()
        && let Some(base) = whole.checked_mul(numerator)
        && let Some(denominator) = base.checked_add(fraction.parse::<u64>().unwrap_or(0))
        && let Some(delay) = reduced_delay(numerator, denominator)
    {
        return delay;
    }

    // Other rates need a nearby fraction. Delays are at most one second,
    // so searching denominators also bounds the numerator.
    let target = fps.recip();
    let mut best = (1, 1);
    let mut smallest_error = f64::INFINITY;
    for denominator in 1..=u16::MAX {
        let numerator = (target * f64::from(denominator)).round().max(1.0) as u16;
        let error = (f64::from(numerator) / f64::from(denominator) - target).abs();
        if error < smallest_error {
            best = (numerator, denominator);
            smallest_error = error;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write};

    use serde_json::json;

    use super::*;

    fn scene(fps: f64) -> Document {
        let mut doc = Document::new(12, 4).unwrap();
        doc.edit(&[
            json!({"op":"create","id":"tile","kind":"rectangle","x":0,"y":1,"width":2,"height":2,"fill":"#ff6535"}),
            json!({"op":"set_timeline","fps":fps,"frames":7}),
            json!({"op":"set_key","id":"tile","frame":0,"x":0,"opacity":1}),
            json!({"op":"set_key","id":"tile","frame":6,"x":6,"opacity":0.5}),
            json!({"op":"add_board","id":"strip","name":"Strip","x":1,"y":0,"width":9,"height":4}),
        ]).unwrap();
        doc
    }

    #[test]
    fn animated_png_encodes_fractional_delay_loop_count_and_full_source_frames() {
        let doc = scene(29.97);
        let options = AnimationOptions {
            board: Some("strip"),
            scale: 2.0,
            from: Some(1),
            to: Some(4),
            ..Default::default()
        };
        let source = doc.inspect();
        let (bytes, summary) = doc.apng_export(options, 3).unwrap();
        assert_eq!((summary.width, summary.height), (18, 8));
        assert_eq!((summary.from, summary.to, summary.frames), (1, 4, 4));
        assert_eq!(summary.fps, 29.97);
        assert_eq!(summary.bytes, bytes.len() as u64);
        let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
        let animation = reader.info().animation_control.unwrap();
        assert_eq!((animation.num_frames, animation.num_plays), (4, 3));
        let mut rgba = vec![0; reader.output_buffer_size().unwrap()];
        for index in 1..=4 {
            let frame = reader.next_frame(&mut rgba).unwrap();
            let control = reader.info().frame_control.unwrap();
            assert_eq!((frame.width, frame.height), (18, 8));
            assert_eq!((control.x_offset, control.y_offset), (0, 0));
            assert_eq!((control.delay_num, control.delay_den), (100, 2997));
            assert_eq!(control.blend_op, png::BlendOp::Source);
            assert_eq!(control.dispose_op, png::DisposeOp::None);
            let static_png = doc
                .at_frame(index)
                .unwrap()
                .render_png(Some("strip"), 2, None)
                .unwrap();
            let mut comparison = png::Decoder::new(Cursor::new(static_png))
                .read_info()
                .unwrap();
            let mut expected = vec![0; comparison.output_buffer_size().unwrap()];
            comparison.next_frame(&mut expected).unwrap();
            assert_eq!(rgba, expected, "frame {index}");
        }
        assert!(reader.next_frame(&mut rgba).is_err());
        assert_eq!(doc.inspect(), source);
    }

    #[test]
    fn single_frame_range_still_encodes_animation_and_background() {
        let doc = scene(12.0);
        let bytes = doc
            .render_apng(
                AnimationOptions {
                    from: Some(6),
                    to: Some(6),
                    background: Some("#ffffff"),
                    ..Default::default()
                },
                0,
            )
            .unwrap();
        let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
        let mut rgba = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut rgba).unwrap();
        assert_eq!(&rgba[..4], &[255; 4]);
        let animation = reader.info().animation_control.unwrap();
        let frame = reader.info().frame_control.unwrap();
        assert_eq!((animation.num_frames, animation.num_plays), (1, 0));
        assert_eq!((frame.delay_num, frame.delay_den), (1, 12));
    }

    #[test]
    fn merges_baseline_holds_to_thirteen_images_without_changing_logical_duration() {
        let mut doc = Document::new(144, 96).unwrap();
        doc.edit(&[
            json!({"op":"create","kind":"rectangle","id":"badge","x":2,"y":4,
                "width":16,"height":12,"fill":"#ff6535"}),
            json!({"op":"set_timeline","fps":12,"frames":24}),
            json!({"op":"set_key","id":"badge","frame":3,"x":8,"y":12,"opacity":1}),
            json!({"op":"set_key","id":"badge","frame":15,"x":104,"y":60,"opacity":0.25}),
        ])
        .unwrap();
        let (bytes, summary) = doc.apng_export(AnimationOptions::default(), 0).unwrap();
        assert_eq!(summary.frames, 24);
        let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
        assert_eq!(reader.info().animation_control.unwrap().num_frames, 13);
        let mut rgba = vec![0; reader.output_buffer_size().unwrap()];
        let mut twelfths = 0;
        for index in 0..13 {
            reader.next_frame(&mut rgba).unwrap();
            let control = reader.info().frame_control.unwrap();
            let expected = match index {
                0 => (1, 3),
                12 => (3, 4),
                _ => (1, 12),
            };
            assert_eq!((control.delay_num, control.delay_den), expected);
            twelfths += 12 * u32::from(control.delay_num) / u32::from(control.delay_den);
        }
        assert_eq!(twelfths, 24);
    }

    #[test]
    fn motion_only_apng_holds_and_restores_after_zero_scale() {
        let mut doc = Document::new(24, 24).unwrap();
        doc.edit(&[
            json!({"op":"create","kind":"rectangle","id":"badge","x":2,"y":4,"width":16,"height":12,"fill":"#ff6535"}),
            json!({"op":"set_timeline","fps":12,"frames":24}),
            json!({"op":"set_key","id":"badge","frame":3,"scale_x":1}),
            json!({"op":"set_key","id":"badge","frame":15,"scale_x":-2}),
        ]).unwrap();
        let bytes = doc.render_apng(AnimationOptions::default(), 0).unwrap();
        let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
        assert_eq!(reader.info().animation_control.unwrap().num_frames, 13);
        let mut rgba = vec![0; reader.output_buffer_size().unwrap()];
        for frame in 3..=15 {
            reader.next_frame(&mut rgba).unwrap();
            assert_eq!(rgba.chunks_exact(4).any(|pixel| pixel[3] > 0), frame != 7);
        }
    }

    #[test]
    fn hold_easing_only_adds_an_apng_frame_at_the_next_key() {
        let mut doc = Document::new(24, 24).unwrap();
        doc.edit(&[
            json!({"op":"create","kind":"rectangle","id":"badge","x":2,"y":4,"width":16,"height":12,"fill":"#ff6535"}),
            json!({"op":"set_timeline","fps":12,"frames":24}),
            json!({"op":"set_key","id":"badge","frame":3,"opacity":1,"easing":{"opacity":"hold"}}),
            json!({"op":"set_key","id":"badge","frame":15,"opacity":0}),
        ]).unwrap();
        let bytes = doc.render_apng(AnimationOptions::default(), 0).unwrap();
        let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
        assert_eq!(reader.info().animation_control.unwrap().num_frames, 2);
        let mut rgba = vec![0; reader.output_buffer_size().unwrap()];
        for (numerator, denominator, visible) in [(5, 4, true), (3, 4, false)] {
            reader.next_frame(&mut rgba).unwrap();
            let control = reader.info().frame_control.unwrap();
            assert_eq!(
                (control.delay_num, control.delay_den),
                (numerator, denominator)
            );
            assert_eq!(rgba.chunks_exact(4).any(|pixel| pixel[3] > 0), visible);
        }
    }

    #[test]
    fn static_and_sparse_channels_compile_only_true_holds() {
        let mut doc = Document::new(16, 12).unwrap();
        doc.edit(&[
            json!({"op":"create","kind":"rectangle","id":"tile","x":0,"y":1,"width":2,"height":2}),
            json!({"op":"set_timeline","fps":12,"frames":16}),
        ])
        .unwrap();
        let bytes = doc.render_apng(AnimationOptions::default(), 0).unwrap();
        let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
        assert_eq!(reader.info().animation_control.unwrap().num_frames, 1);
        let mut rgba = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut rgba).unwrap();
        let control = reader.info().frame_control.unwrap();
        assert_eq!((control.delay_num, control.delay_den), (4, 3));

        doc.edit(&[
            json!({"op":"set_key","id":"tile","frame":0,"x":1}),
            json!({"op":"set_key","id":"tile","frame":3,"x":1,"opacity":0.25}),
            json!({"op":"set_key","id":"tile","frame":5,"x":4}),
            json!({"op":"set_key","id":"tile","frame":7,"opacity":0.25}),
            json!({"op":"set_key","id":"tile","frame":9,"opacity":1}),
        ])
        .unwrap();
        let holds = apng_holds(&doc, 1, 11, (1, 12));
        let delay_pairs: Vec<_> = holds
            .into_iter()
            .map(|hold| (hold.frame, hold.delays))
            .collect();
        assert_eq!(
            delay_pairs,
            [
                (1, vec![(1, 4)]),
                (4, vec![(1, 12)]),
                (5, vec![(1, 4)]),
                (8, vec![(1, 12)]),
                (9, vec![(1, 4)]),
            ]
        );
    }

    #[test]
    fn splits_overlong_holds_without_rounding_their_timing() {
        let delays = hold_delays(600, (1000, 1001));
        assert!(delays.len() > 1);
        let mut logical_frames = 0;
        for (n, d) in delays {
            let scaled = u64::from(n) * 1001;
            let denominator = u64::from(d) * 1000;
            assert_eq!(scaled % denominator, 0);
            logical_frames += scaled / denominator;
        }
        assert_eq!(logical_frames, 600);
        assert_eq!(hold_delays(24, (1, 12)), [(2, 1)]);
    }

    #[test]
    fn cancellation_stops_before_rendering_the_next_frame() {
        let doc = scene(12.0);
        let mut polls = 0;
        let error = doc
            .render_apng_cancellable(AnimationOptions::default(), 0, || {
                polls += 1;
                polls == 3
            })
            .unwrap_err();
        assert_eq!(error, "APNG export cancelled");
        assert_eq!(polls, 3);
        assert!(doc.render_apng(AnimationOptions::default(), 0).is_ok());
    }

    #[test]
    fn reciprocal_delay_preserves_exact_decimals_and_bounds_other_rates() {
        assert_eq!(delay_fraction(29.97), (100, 2997));
        assert_eq!(delay_fraction(1.001), (1000, 1001));
        assert_eq!(delay_fraction(0.5 + 1.0), (2, 3));
        assert_eq!(delay_fraction(24.0), (1, 24));
        let broadcast = 30_000.0 / 1001.0;
        assert_eq!(delay_fraction(broadcast), (1001, 30_000));
        let arbitrary = 1.2345678901234_f64;
        let (n, d) = delay_fraction(arbitrary);
        assert!((f64::from(n) / f64::from(d) - arbitrary.recip()).abs() < 1e-7);
    }

    #[test]
    fn rejects_invalid_ranges_and_preflights_work_limits() {
        let doc = scene(12.0);
        for options in [
            AnimationOptions {
                from: Some(2),
                to: Some(1),
                ..Default::default()
            },
            AnimationOptions {
                to: Some(7),
                ..Default::default()
            },
            AnimationOptions {
                from: Some(7),
                ..Default::default()
            },
            AnimationOptions {
                scale: 9.0,
                ..Default::default()
            },
            AnimationOptions {
                board: Some("absent"),
                ..Default::default()
            },
            AnimationOptions {
                background: Some("#xyz"),
                ..Default::default()
            },
        ] {
            assert!(doc.render_apng(options, 0).is_err());
        }

        let mut doc = Document::new(1000, 1000).unwrap();
        assert!(
            doc.render_apng(AnimationOptions::default(), 0)
                .unwrap_err()
                .contains("no timeline")
        );
        doc.edit(&[json!({"op":"set_timeline","fps":24,"frames":601})])
            .unwrap();
        let result = doc.render_apng(AnimationOptions::default(), 0).unwrap_err();
        assert!(result.contains("The limit is 240 frames"));
        let result = doc
            .render_apng(
                AnimationOptions {
                    to: Some(240),
                    ..Default::default()
                },
                0,
            )
            .unwrap_err();
        assert!(result.contains("The limit is 240 frames"));

        let rgba = vec![0; 700 * 700 * 4];
        let image = crate::png_render::encode_png(700, 700, rgba).unwrap();
        let mut raster = Document::from_png(&image, "tile").unwrap();
        raster
            .edit(&[
                json!({"op":"set_timeline","fps":24,"frames":600}),
                json!({"op":"set_board","id":"main","width":1,"height":1}),
            ])
            .unwrap();
        let result = raster
            .render_apng(AnimationOptions::default(), 0)
            .unwrap_err();
        assert!(result.contains("The limit is 489 frames"));
        let mut plan = AnimationPlan::new(
            &doc,
            AnimationOptions {
                to: Some(0),
                ..Default::default()
            },
        )
        .unwrap();
        plan.svg_budget = 1;
        assert!(
            plan.frame_pixels(&doc, 0)
                .unwrap_err()
                .contains("SVG work limit")
        );
    }

    #[test]
    fn bounded_writer_refuses_a_chunk_that_crosses_the_encoded_limit() {
        let mut data = LimitedOutput::new(APNG_MAX_BYTES, "APNG");
        data.bytes.resize(APNG_MAX_BYTES as usize - 1, 0);
        assert!(
            data.write_all(&[1, 2])
                .unwrap_err()
                .to_string()
                .contains("32 MiB")
        );
        assert_eq!(data.bytes.len(), APNG_MAX_BYTES as usize - 1);
        data.write_all(&[3]).unwrap();
        assert_eq!(data.bytes.len(), APNG_MAX_BYTES as usize);
        assert!(data.write_all(&[4]).is_err());
    }

    #[test]
    fn apng_holds_stop_at_span_boundaries_even_without_keyframes() {
        let mut doc = Document::new(8, 4).unwrap();
        doc.edit(&[
            json!({"op":"create","id":"tile","kind":"rectangle","x":1,"y":1,"width":2,"height":2,"fill":"#ff6535"}),
            json!({"op":"set_timeline","fps":12,"frames":8}),
            json!({"op":"set_span","id":"tile","start":2,"end":6}),
        ]).unwrap();
        let (bytes, summary) = doc.apng_export(AnimationOptions::default(), 0).unwrap();
        assert_eq!(summary.frames, 8);
        let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
        assert_eq!(reader.info().animation_control.unwrap().num_frames, 3);
        let mut rgba = vec![0; reader.output_buffer_size().unwrap()];
        for (index, length, active) in [(0, 2.0, false), (2, 4.0, true), (6, 2.0, false)] {
            reader.next_frame(&mut rgba).unwrap();
            let control = reader.info().frame_control.unwrap();
            assert_eq!(
                f64::from(control.delay_num) * 12.0 / f64::from(control.delay_den),
                length
            );
            assert_eq!(rgba.chunks_exact(4).any(|pixel| pixel[3] != 0), active);
            let sample = doc
                .at_frame(index)
                .unwrap()
                .render_png(None, 1, None)
                .unwrap();
            let mut sample = png::Decoder::new(Cursor::new(sample)).read_info().unwrap();
            let mut expected = vec![0; sample.output_buffer_size().unwrap()];
            sample.next_frame(&mut expected).unwrap();
            assert_eq!(expected, rgba);
        }
    }

    #[test]
    fn apng_identical_shape_keys_change_only_with_active_linear_hints() {
        let mut doc = Document::new(24, 24).unwrap();
        let shape = json!({"kind":"rectangle","width":16,"height":12,"fill":"#ff6535"});
        doc.edit(&[
            json!({"op":"create","kind":"rectangle","id":"badge","x":2,"y":4,"width":16,"height":12,"fill":"#ff6535"}),
            json!({"op":"set_timeline","fps":12,"frames":5}),
            json!({"op":"set_key","id":"badge","frame":0,"shape":shape}),
            json!({"op":"set_key","id":"badge","frame":4,"shape":shape}),
            json!({"op":"add_hint","id":"badge","frame":0,"start":[0,0]}),
        ]).unwrap();
        let render = |document: &Document| {
            let bytes = document
                .render_apng(AnimationOptions::default(), 0)
                .unwrap();
            png::Decoder::new(Cursor::new(bytes)).read_info().unwrap()
        };
        assert_eq!(render(&doc).info().animation_control.unwrap().num_frames, 1);

        doc.edit(&[
            json!({"op":"move_hint","id":"badge","frame":0,"hint":"a","side":"end","x":16,"y":12}),
        ])
        .unwrap();
        let mut reader = render(&doc);
        assert_eq!(reader.info().animation_control.unwrap().num_frames, 5);
        let mut rgba = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut rgba).unwrap();
        let endpoint = rgba.clone();
        reader.next_frame(&mut rgba).unwrap();
        assert_ne!(rgba, endpoint);

        doc.edit(&[json!({"op":"set_key","id":"badge","frame":0,"easing":{"shape":"hold"}})])
            .unwrap();
        assert_eq!(render(&doc).info().animation_control.unwrap().num_frames, 1);
    }
}
