mod blend;

use std::cell::RefCell;

use resvg::{
    tiny_skia::{Color, IntSize, Pixmap, Transform},
    usvg,
};

use crate::{
    Document, MAX_FILE_BYTES,
    raster::{NativeRasterAssets, RENDER_ASSET_PREFIX},
};

/// Highest integer supersampling scale supported by PNG export.
pub const PNG_MAX_SCALE: u32 = 8;
/// Maximum width or height of the scaled output.
pub const PNG_MAX_DIMENSION: u32 = 16_384;
/// Maximum scaled output area, including 4096 by 2160 at scale 1.
pub const PNG_MAX_PIXELS: u64 = 9_000_000;
/// Maximum estimated simultaneous bytes for raster and composition surfaces.
pub const PNG_MAX_SURFACE_BYTES: u64 = 128 * 1024 * 1024;

pub(super) struct PngPlan<'a> {
    board: Option<&'a str>,
    scale: u32,
    background: Option<Color>,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) pixels: u64,
    pub(super) source_pixels: u64,
    source_peak: u64,
    native_assets: RefCell<NativeRasterAssets>,
}

impl<'a> PngPlan<'a> {
    pub(super) fn new(
        document: &Document,
        board: Option<&'a str>,
        scale: u32,
        background: Option<&str>,
    ) -> Result<Self, String> {
        if !(1..=PNG_MAX_SCALE).contains(&scale) {
            return Err(format!(
                "PNG scale must be an integer from 1 to {PNG_MAX_SCALE}"
            ));
        }
        let background = background.map(parse_background).transpose()?;

        let boards = document.artboards();
        let viewport = match board {
            None => &boards[0],
            Some(id) => boards
                .iter()
                .find(|board| board.id == id)
                .ok_or_else(|| format!("unknown artboard {id:?}"))?,
        };
        let width = scaled_dimension(viewport.width, scale)?;
        let height = scaled_dimension(viewport.height, scale)?;
        let pixels = u64::from(width) * u64::from(height);
        if pixels > PNG_MAX_PIXELS {
            return Err(format!("PNG area exceeds {PNG_MAX_PIXELS} pixels"));
        }

        let mut source_pixels = 0;
        let mut source_peak = 0;
        let hidden = document.nonrendering_group_members();
        for raster in document
            .layers
            .iter()
            .filter(|layer| layer.visible && !hidden.contains(layer.id.as_str()))
            .filter_map(|layer| layer.raster.as_ref())
        {
            source_pixels += raster.pixels()
                * if raster.mask.as_ref().is_some_and(|mask| mask.active()) {
                    2
                } else {
                    1
                };
            source_peak = source_peak.max(raster.pixels());
            if source_pixels > 36_000_000 {
                return Err("PNG render exceeds the source image pixel budget".into());
            }
        }
        Ok(Self {
            board,
            scale,
            background,
            width,
            height,
            pixels,
            source_pixels,
            source_peak,
            native_assets: RefCell::default(),
        })
    }

    pub(super) fn render_pixels(
        &self,
        document: &Document,
        mut svg_budget: Option<&mut usize>,
    ) -> Result<Vec<u8>, String> {
        let mut native_assets = self.native_assets.borrow_mut();
        let svg = document.svg_viewport(self.board, Some(&mut native_assets))?;
        let native_assets: &NativeRasterAssets = &native_assets;
        if let Some(budget) = svg_budget.as_deref_mut() {
            *budget = budget
                .checked_sub(svg.len())
                .ok_or("animated export exceeds the rendered SVG work limit")?;
        }
        // Only the private, digest-addressed references emitted by this
        // document resolve. General data, filesystem and network URLs do not.
        let resolvers = usvg::Resolvers {
            image_href: usvg::ImageHrefResolver {
                resolve_data: Box::new(|_, _, _, _| None),
                resolve_string: Box::new(|href, _, _| {
                    let key = href.strip_prefix(RENDER_ASSET_PREFIX)?;
                    native_assets
                        .png(key)
                        .or_else(|| document.raster_png(key))
                        .map(usvg::ImageKind::PNG)
                }),
            },
        };
        let tree = usvg::Tree::from_str(&svg, &usvg::Options::default(), &resolvers)
            .map_err(|error| format!("Cannot render document as PNG: {error}"))?;
        drop(svg);

        // resvg clips unfiltered composition surfaces to their target. Estimate
        // peak scratch as though all isolated groups on a branch fill the board.
        let estimate = self.pixels * (4 + scratch_bytes_per_pixel(tree.root()))
            + self.source_peak * 8
            + native_assets.encoded_bytes;
        if estimate > PNG_MAX_SURFACE_BYTES {
            return Err(format!(
                "PNG composition exceeds {} MiB of raster surfaces",
                PNG_MAX_SURFACE_BYTES / (1024 * 1024)
            ));
        }
        let mut rgba = Vec::new();
        let rgba_len = (self.pixels * 4) as usize;
        rgba.try_reserve_exact(rgba_len)
            .map_err(|error| format!("Cannot allocate PNG raster: {error}"))?;
        rgba.resize(rgba_len, 0);
        let size = IntSize::from_wh(self.width, self.height).ok_or("Invalid PNG dimensions")?;
        let mut pixmap = Pixmap::from_vec(rgba, size).ok_or("Cannot initialize PNG raster")?;
        if let Some(color) = self.background {
            pixmap.fill(color);
        }
        let transform = Transform::from_scale(self.scale as f32, self.scale as f32);
        if let Some(plan) = blend::Plan::new(tree.root()) {
            let work = plan.render(transform, &mut pixmap)?;
            if let Some(budget) = svg_budget {
                // Charge the additional custom composition passes to the
                // same animation budget as rendered SVG generation.
                *budget = budget
                    .checked_sub(work as usize)
                    .ok_or("animated export exceeds the PNG composition work limit")?;
            }
        } else {
            resvg::render(&tree, transform, &mut pixmap.as_mut());
        }
        drop(tree);
        Ok(pixmap.take_demultiplied())
    }
}

impl Document {
    /// Renders the named artboard, or the first artboard, as an RGBA8 PNG.
    /// Scale must be from 1 through 8. An opaque `#RRGGBB` background is optional.
    pub fn render_png(
        &self,
        board: Option<&str>,
        scale: u32,
        background: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        let plan = PngPlan::new(self, board, scale, background)?;
        encode_png(plan.width, plan.height, plan.render_pixels(self, None)?)
    }
}

fn scaled_dimension(value: f64, scale: u32) -> Result<u32, String> {
    let pixels = (value * f64::from(scale)).round();
    if (1.0..=f64::from(PNG_MAX_DIMENSION)).contains(&pixels) {
        Ok(pixels as u32)
    } else {
        Err(format!(
            "PNG dimensions must be from 1 to {PNG_MAX_DIMENSION} pixels"
        ))
    }
}

fn parse_background(value: &str) -> Result<Color, String> {
    let hex = value
        .strip_prefix('#')
        .filter(|hex| hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or("PNG background must be #RRGGBB")?;
    let rgb = u32::from_str_radix(hex, 16).map_err(|_| "PNG background must be #RRGGBB")?;
    Ok(Color::from_rgba8(
        (rgb >> 16) as u8,
        (rgb >> 8) as u8,
        rgb as u8,
        255,
    ))
}

fn scratch_bytes_per_pixel(group: &usvg::Group) -> u64 {
    let surface = if group.should_isolate() { 4 } else { 0 };
    let clip_scratch = if group.clip_path().is_some() { 5 } else { 0 };
    let child_scratch = group
        .children()
        .iter()
        .filter_map(|node| match node {
            usvg::Node::Group(child) => Some(scratch_bytes_per_pixel(child)),
            _ => None,
        })
        .max()
        .unwrap_or(0);
    let mask_scratch = group.mask().map_or(0, scratch_mask);
    surface + child_scratch.max(clip_scratch).max(mask_scratch)
}

fn scratch_mask(mask: &usvg::Mask) -> u64 {
    4 + (1 + scratch_bytes_per_pixel(mask.root())).max(mask.mask().map_or(0, scratch_mask))
}

pub(super) fn encode_png(width: u32, height: u32, rgba: Vec<u8>) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    let mut encoder = png::Encoder::new(&mut data, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let encode = || -> Result<(), png::EncodingError> {
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&rgba)?;
        writer.finish()
    };
    encode().map_err(|error| format!("Cannot encode PNG: {error}"))?;
    if data.len() as u64 > MAX_FILE_BYTES {
        return Err("Encoded PNG exceeds 32 MiB".into());
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn fractional_png_and_animation_share_half_up_raster_dimensions() {
        use crate::{AnimationOptions, animation_export::AnimationPlan};
        let mut doc = Document::new_sized(31.25, 20.25).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":12,"frames":2})])
            .unwrap();
        let png = doc.render_png(None, 2, None).unwrap();
        let options = AnimationOptions {
            scale: 2,
            ..Default::default()
        };
        let apng = doc.render_apng(options, 0).unwrap();
        let sequence = AnimationPlan::new(&doc, options)
            .unwrap()
            .frame_png(&doc, 0)
            .unwrap();
        let expected = [0, 0, 0, 63, 0, 0, 0, 41];
        assert_eq!(png[16..24], expected);
        assert_eq!(apng[16..24], expected);
        assert_eq!(sequence, png);
        assert_eq!(scaled_dimension(16383.49, 1).unwrap(), 16383);
        assert_eq!(scaled_dimension(16384.49, 1).unwrap(), 16384);
        assert!(scaled_dimension(16384.5, 1).is_err());
    }

    #[test]
    fn fractional_png_crops_to_bitmap_without_rescaling_or_adding_viewport_mask() {
        let render = |x, y, width, height| {
            let mut doc = Document::new_sized(22.5, 20.75).unwrap();
            doc.edit(&[json!({"op":"create","id":"edge","kind":"rectangle","x":x,"y":y,"width":width,"height":height})]).unwrap();
            PngPlan::new(&doc, None, 1, None)
                .unwrap()
                .render_pixels(&doc, None)
                .unwrap()
        };
        let samples = |pixels: Vec<u8>| {
            [(22, 4), (4, 20), (22, 20)].map(|(x, y)| pixels[(y * 23 + x) * 4 + 3])
        };
        assert_eq!(samples(render(0.0, 0.0, 24.0, 22.0)), [255, 255, 255]);
        let actual = samples(render(0.0, 0.0, 22.5, 20.75));
        for (sample, target) in actual.into_iter().zip([128, 191, 96]) {
            assert!(
                sample.abs_diff(target) <= 1,
                "actual alpha {sample}, expected {target}"
            );
        }
        let actual = samples(render(22.5, 0.0, 0.5, 22.0));
        assert!(actual[0].abs_diff(128) <= 1);
    }

    #[test]
    fn limits_large_nested_clipping_surfaces_before_rasterization() {
        let mut document = Document::new(4096, 2160).unwrap();
        let rectangle = |id| {
            json!({
                "op":"create", "id":id, "kind":"rectangle",
                "x":0, "y":0, "width":4096, "height":2160
            })
        };
        document
            .edit(&[
                rectangle("art"),
                rectangle("inner-mask"),
                rectangle("outer-mask"),
                json!({"op":"group","id":"inner","members":["art","inner-mask"]}),
                json!({"op":"clip","id":"inner","mask":"inner-mask"}),
                json!({"op":"group","id":"outer","members":["inner","outer-mask"]}),
                json!({"op":"clip","id":"outer","mask":"outer-mask"}),
            ])
            .unwrap();
        assert_eq!(
            document.render_png(None, 1, None).unwrap_err(),
            "PNG composition exceeds 128 MiB of raster surfaces"
        );
    }
}
