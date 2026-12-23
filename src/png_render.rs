mod blend;
mod footage;
mod frame_sample;
pub(crate) mod monitor;
mod pictures;
pub(crate) mod scopes;
pub(crate) mod snapshot;
mod thin_rect;
pub(crate) use footage::Frame as FootageFrame;

use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{Arc, Mutex},
};

use resvg::{
    tiny_skia::{Color, IntSize, Pixmap, Transform},
    usvg,
};

use crate::{
    Document, MAX_FILE_BYTES,
    raster::{NativeRasterAssets, RENDER_ASSET_PREFIX},
    timeline::busiest_frame,
};

pub(super) use thin_rect::RasterGrid;

pub(super) struct NativeSvg<'a> {
    pub(super) assets: &'a mut NativeRasterAssets,
    pub(super) scale: f64,
    pub(super) width: u32,
    pub(super) height: u32,
}

/// Highest supersampling scale of a raster export.
pub const PNG_MAX_SCALE: u32 = 8;
/// Lowest scale of a raster export, for drafts.
pub const PNG_MIN_SCALE: f64 = 0.1;
/// Maximum width or height of the scaled output.
pub const PNG_MAX_DIMENSION: u32 = 16_384;
/// Maximum scaled output area, including 4096 by 2160 at scale 1.
pub const PNG_MAX_PIXELS: u64 = 9_000_000;
/// Maximum estimated simultaneous bytes for raster and composition surfaces.
pub const PNG_MAX_SURFACE_BYTES: u64 = 1024 * 1024 * 1024;

/// Source image pixels that one frame can show. Each picture is decoded alone, so this
/// limits the time for the first frame and not the memory.
const MAX_SOURCE_PIXELS: u64 = 360_000_000;

pub(super) struct PngPlan<'a> {
    board: Option<&'a str>,
    scale: f64,
    background: Option<Color>,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) pixels: u64,
    pub(super) source_pixels: u64,
    source_peak: u64,
    appearance_peak: u64,
    native_assets: RefCell<NativeRasterAssets>,
}

impl<'a> PngPlan<'a> {
    pub(super) fn new(
        document: &Document,
        board: Option<&'a str>,
        scale: impl Into<f64>,
        background: Option<&str>,
    ) -> Result<Self, String> {
        let scale = scale.into();
        if !(PNG_MIN_SCALE..=f64::from(PNG_MAX_SCALE)).contains(&scale) {
            return Err(format!(
                "Render scale must be a number from {PNG_MIN_SCALE} to {PNG_MAX_SCALE}"
            ));
        }
        Self::with_scale(document, board, scale, background)
    }

    fn with_scale(
        document: &Document,
        board: Option<&'a str>,
        scale: f64,
        background: Option<&str>,
    ) -> Result<Self, String> {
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

        let (mut source_pixels, mut source_peak) = document.nested_raster_work()?;
        let hidden = document.nonrendering_group_members();
        let appearance_peak =
            document.png_appearance_budget(scale.ceil() as u32, pixels, &hidden)?;
        let mut shown = Vec::new();
        let mut largest = Vec::new();
        for (id, raster, span) in document
            .layers
            .iter()
            .filter(|layer| layer.visible && !hidden.contains(layer.id.as_str()))
            .filter_map(|layer| Some((&layer.id, layer.raster.as_ref()?, layer.span)))
        {
            let pixels = raster.pixels()
                * if raster.mask.as_ref().is_some_and(|mask| mask.active()) {
                    2
                } else {
                    1
                };
            shown.push((span, pixels));
            largest.push((pixels, id, raster.width, raster.height));
            source_peak = source_peak.max(raster.pixels());
        }
        source_pixels += busiest_frame(shown);
        if source_pixels > MAX_SOURCE_PIXELS {
            largest.sort_by_key(|(pixels, ..)| std::cmp::Reverse(*pixels));
            let largest: Vec<_> = largest
                .iter()
                .take(3)
                .map(|(_, id, width, height)| format!("{id} ({width}x{height})"))
                .collect();
            return Err(format!(
                "One frame shows {source_pixels} source image pixels. The limit is {MAX_SOURCE_PIXELS}. Give the layers a shorter range, hide a layer, or place smaller pictures. The largest are {}",
                largest.join(", ")
            ));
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
            appearance_peak,
            native_assets: RefCell::default(),
        })
    }

    /// Leaves out the last column or row of an odd size.
    pub(super) fn crop_to_even(&mut self) {
        self.width = (self.width & !1).max(2);
        self.height = (self.height & !1).max(2);
        self.pixels = u64::from(self.width) * u64::from(self.height);
    }

    fn check_surfaces(&self, root: &usvg::Group, asset_bytes: u64) -> Result<(), String> {
        // resvg clips unfiltered composition surfaces to their target. Estimate
        // peak scratch as though all isolated groups on a branch fill the board.
        let estimate = self.pixels * (4 + scratch_bytes_per_pixel(root))
            + self.source_peak * 8
            + self.appearance_peak
            + asset_bytes;
        if estimate > PNG_MAX_SURFACE_BYTES {
            return Err(format!(
                "PNG composition exceeds {} MiB of raster surfaces",
                PNG_MAX_SURFACE_BYTES / (1024 * 1024)
            ));
        }
        Ok(())
    }

    pub(super) fn render_pixels(
        &self,
        document: &Document,
        mut svg_budget: Option<&mut usize>,
    ) -> Result<Vec<u8>, String> {
        let mut native_assets = self.native_assets.borrow_mut();
        native_assets.start_grade_frame();
        let svg = document.svg_viewport(
            self.board,
            Some(NativeSvg {
                assets: &mut native_assets,
                scale: self.scale,
                width: self.width,
                height: self.height,
            }),
        )?;
        let native_assets: &NativeRasterAssets = &native_assets;
        if let Some(budget) = svg_budget.as_deref_mut() {
            *budget = budget
                .checked_sub(svg.len())
                .ok_or("animated export exceeds the rendered SVG work limit")?;
        }
        let names = &Mutex::new(Vec::<(Arc<Vec<u8>>, String)>::new());
        let parse = |encode_footage: bool, needs: &HashMap<String, pictures::Need>| {
            // Only the private, digest-addressed references emitted by this
            // document resolve. General data, filesystem and network URLs do not.
            let resolvers = usvg::Resolvers {
                image_href: usvg::ImageHrefResolver {
                    resolve_data: Box::new(|_, _, _, _| None),
                    resolve_string: Box::new(move |href, _, _| {
                        let key = href.strip_prefix(RENDER_ASSET_PREFIX)?;
                        let mut png = native_assets
                            .png(key, encode_footage)
                            .or_else(|| document.raster_png(key))?;
                        if let Some(&need) = needs.get(key) {
                            png = pictures::picture(key, png, need);
                        }
                        names.lock().ok()?.push((Arc::clone(&png), key.into()));
                        Some(usvg::ImageKind::PNG(png))
                    }),
                },
            };
            usvg::Tree::from_str(&svg, &usvg::Options::default(), &resolvers)
                .map_err(|error| format!("Cannot render document as PNG: {error}"))
        };
        let tints = document.active_video_tints();
        let mut needs = HashMap::new();
        let mut tree = parse(false, &needs)?;
        let encode_footage = native_assets.has_footage()
            && blend::Plan::with_adjustments(tree.root(), &tints, native_assets)?
                .is_none_or(|plan| plan.hides_footage(native_assets));
        if encode_footage {
            // An SVG mask or filter needs pixels that the native renderer can read.
            tree = parse(true, &needs)?;
        }
        let known = names
            .lock()
            .map(|mut names| std::mem::take(&mut *names))
            .unwrap_or_default();
        needs = pictures::needs(
            tree.root(),
            self.scale as f32,
            (self.width, self.height),
            |kind| {
                let usvg::ImageKind::PNG(data) = kind else {
                    return None;
                };
                if native_assets.footage_frame(kind).is_some() {
                    return None;
                }
                known
                    .iter()
                    .find(|(png, _)| Arc::ptr_eq(png, data))
                    .map(|(_, name)| name.as_str())
            },
        );
        if !needs.is_empty() {
            tree = parse(encode_footage, &needs)?;
        }
        drop(known);
        drop(svg);

        self.check_surfaces(
            tree.root(),
            native_assets.encoded_bytes + native_assets.graded_bytes,
        )?;
        let mut rgba = Vec::new();
        let rgba_len = (self.pixels * 4) as usize;
        rgba.try_reserve_exact(rgba_len)
            .map_err(|error| format!("Cannot allocate PNG raster: {error}"))?;
        rgba.resize(rgba_len, 0);
        let size = IntSize::from_wh(self.width, self.height).ok_or("Invalid PNG dimensions")?;
        let mut pixmap = Pixmap::from_vec(rgba, size).ok_or("Cannot initialize PNG raster")?;
        // Render the isolated artwork when timed reductions operate on its
        // premultiplied pixels. The optional export matte stays below it.
        if let Some(color) = self.background.filter(|_| tints.is_empty()) {
            pixmap.fill(color);
        }
        let transform = Transform::from_scale(self.scale as f32, self.scale as f32);
        if let Some(plan) = blend::Plan::with_adjustments(tree.root(), &tints, native_assets)? {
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
        if let Some(color) = self.background.filter(|_| !tints.is_empty()) {
            let matte = [color.red(), color.green(), color.blue()]
                .map(|value| (value * 255.0).round() as u16);
            for pixel in pixmap.data_mut().chunks_exact_mut(4) {
                let uncovered = u16::from(255 - pixel[3]);
                for (value, bg) in pixel[..3].iter_mut().zip(matte) {
                    *value = (u16::from(*value) + (bg * uncovered + 127) / 255).min(255) as u8;
                }
                pixel[3] = 255;
            }
        }
        Ok(pixmap.take_demultiplied())
    }
}

impl Document {
    pub(super) fn render_artwork_view_png(
        &self,
        board: &str,
        scale: f64,
    ) -> Result<Vec<u8>, String> {
        let plan = PngPlan::with_scale(self, Some(board), scale, None)?;
        encode_png(plan.width, plan.height, plan.render_pixels(self, None)?)
    }

    /// Renders the named artboard, or the first artboard, as an RGBA8 PNG.
    /// Scale must be from 0.1 through 8. An opaque `#RRGGBB` background is optional.
    pub fn render_png(
        &self,
        board: Option<&str>,
        scale: impl Into<f64>,
        background: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        let scale = scale.into();
        if let Some(document) = self.publication_projection(board)? {
            return document.render_png(board, scale, background);
        }
        let plan = PngPlan::new(self, board, scale, background)?;
        let density = self
            .print_density
            .map(|density| density.png(scale))
            .transpose()?;
        encode_png_with_density(
            plan.width,
            plan.height,
            plan.render_pixels(self, None)?,
            density,
        )
    }
}

fn scaled_dimension(value: f64, scale: f64) -> Result<u32, String> {
    let pixels = (value * scale).round().max(1.0);
    if (1.0..=f64::from(PNG_MAX_DIMENSION)).contains(&pixels) {
        Ok(pixels as u32)
    } else {
        Err(format!(
            "PNG dimensions must be from 1 to {PNG_MAX_DIMENSION} pixels"
        ))
    }
}

pub(crate) fn parse_background(value: &str) -> Result<Color, String> {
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
    encode_png_with_density(width, height, rgba, None)
}

pub(crate) fn encode_png_with_density(
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    density: Option<png::PixelDimensions>,
) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    let mut encoder = png::Encoder::new(&mut data, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    encoder.set_pixel_dims(density);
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
    fn thin_animated_rectangle_retains_coverage_until_zero_scale() {
        let mut doc = Document::new(32, 16).unwrap();
        doc.edit(&[
            json!({"op":"create","id":"thin","kind":"rectangle","x":6.125,"y":2.25,"width":24,"height":8,"fill":"#ff6535"}),
            json!({"op":"set_timeline","fps":12,"frames":3}),
            json!({"op":"set_key","id":"thin","frame":0,"x":6.125,"scale_x":0.01,"anchor_x":0}),
            json!({"op":"set_key","id":"thin","frame":1,"scale_x":0,"anchor_x":0}),
            json!({"op":"set_key","id":"thin","frame":2,"x":7.11,"scale_x":-0.01,"anchor_x":0}),
        ]).unwrap();
        let plan = PngPlan::new(&doc, None, 1, None).unwrap();
        let frames = [0, 1, 2].map(|frame| {
            plan.render_pixels(&doc.at_frame(frame).unwrap(), None)
                .unwrap()
        });
        let alpha = |frame: usize, x: usize, y: usize| frames[frame][(y * 32 + x) * 4 + 3];
        assert_eq!(alpha(0, 6, 5), 61);
        assert_eq!(alpha(0, 6, 2), 46);
        assert_eq!(alpha(0, 7, 5), 0);
        assert_eq!(alpha(1, 6, 5), 0);
        assert_eq!(alpha(2, 6, 5), 33);
        assert_eq!(alpha(2, 7, 5), 28);
    }

    #[test]
    fn thin_rectangle_respects_fractional_board_rotation_clip_and_opacity() {
        let mut doc = Document::new(32, 16).unwrap();
        doc.edit(&[
            json!({"op":"add_board","id":"detail","name":"Detail","x":11.25,"y":1.5,"width":12,"height":8}),
            json!({"op":"create","id":"thin","kind":"rectangle","x":2,"y":3,"width":0.24,"height":7,"fill":"#ff0000","opacity":0.5}),
            json!({"op":"create","id":"mask","kind":"rectangle","x":0,"y":5,"width":6,"height":3,"fill":"none"}),
            json!({"op":"group","id":"quarter","members":["thin","mask"]}),
            json!({"op":"clip","id":"quarter","mask":"mask"}),
            json!({"op":"transform","id":"quarter","matrix":[0,1,-1,0,19.25,0.625]}),
        ]).unwrap();
        let pixels = PngPlan::new(&doc, Some("detail"), 2, None)
            .unwrap()
            .render_pixels(&doc, None)
            .unwrap();
        let pixel = |x: usize, y: usize| &pixels[(y * 24 + x) * 4..][..4];
        assert_eq!(pixel(0, 2), [255, 0, 0, 61]);
        assert_eq!(pixel(5, 2), [255, 0, 0, 61]);
        assert_eq!(pixel(6, 2), [0; 4]);
        assert_eq!(pixel(0, 1), [0; 4]);
        assert_eq!(pixel(0, 3), [0; 4]);
    }

    #[test]
    fn thin_rectangle_preserves_stroke_and_public_svg() {
        let mut doc = Document::new(32, 16).unwrap();
        doc.edit(&[json!({
            "op":"create","id":"thin","kind":"rectangle","x":6.01,"y":2.25,"width":0.24,"height":8,
            "fill":"#ff0000","stroke":"#0000ff","stroke_width":2,"opacity":0.5
        })])
        .unwrap();
        assert_eq!(
            doc.svg().unwrap(),
            concat!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"32\" height=\"16\" viewBox=\"0 0 32 16\">\n",
                "  <rect id=\"thin\" x=\"6.01\" y=\"2.25\" width=\"0.24\" height=\"8\" fill=\"#ff0000\" opacity=\"0.5\" stroke=\"#0000ff\" stroke-width=\"2\"/>\n",
                "</svg>\n",
            )
        );
        let pixels = PngPlan::new(&doc, None, 1, None)
            .unwrap()
            .render_pixels(&doc, None)
            .unwrap();
        let pixel = |x: usize, y: usize| &pixels[(y * 32 + x) * 4..][..4];
        // Opaque stroke over the fill is composited once at layer opacity.
        assert_eq!(pixel(6, 5), [0, 0, 255, 128]);
    }

    #[test]
    fn wide_rectangles_use_the_unmodified_native_svg_path() {
        let mut doc = Document::new_sized(22.5, 20.75).unwrap();
        doc.edit(&[
            json!({"op":"create","id":"wide","kind":"rectangle","x":1.125,"y":2.75,"width":1,"height":7,"fill":"#ff6535"}),
            json!({"op":"create","id":"gradient","kind":"rectangle","x":5.125,"y":2.75,"width":0.24,"height":7,
                "gradient":{"kind":"linear","x1":0,"y1":0,"x2":1,"y2":1,"stops":[{"offset":0,"color":"#ddaa33"},{"offset":1,"color":"#88bb55"}]}}),
        ]).unwrap();
        let mut assets = NativeRasterAssets::default();
        for scale in [1, 2] {
            let plan = PngPlan::new(&doc, None, scale, None).unwrap();
            let native = doc
                .svg_viewport(
                    None,
                    Some(NativeSvg {
                        assets: &mut assets,
                        scale: f64::from(scale),
                        width: plan.width,
                        height: plan.height,
                    }),
                )
                .unwrap();
            assert_eq!(native, doc.svg().unwrap());
        }
    }

    #[test]
    fn fractional_png_and_animation_share_half_up_raster_dimensions() {
        use crate::{AnimationOptions, animation_export::AnimationPlan};
        let mut doc = Document::new_sized(31.25, 20.25).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":12,"frames":2})])
            .unwrap();
        let png = doc.render_png(None, 2, None).unwrap();
        let options = AnimationOptions {
            scale: 2.0,
            ..Default::default()
        };
        let apng = doc.render_apng(options, 0).unwrap();
        let pixels = AnimationPlan::new(&doc, options)
            .unwrap()
            .frame_pixels_with_captions(&doc, 0, None)
            .unwrap();
        let sequence = encode_png(63, 41, pixels).unwrap();
        let expected = [0, 0, 0, 63, 0, 0, 0, 41];
        assert_eq!(png[16..24], expected);
        assert_eq!(apng[16..24], expected);
        assert_eq!(sequence, png);
        assert_eq!(scaled_dimension(16383.49, 1.0).unwrap(), 16383);
        assert_eq!(scaled_dimension(16384.49, 1.0).unwrap(), 16384);
        assert!(scaled_dimension(16384.5, 1.0).is_err());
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
        let rectangle = |id: &str| {
            json!({
                "op":"create", "id":id, "kind":"rectangle",
                "x":0, "y":0, "width":4096, "height":2160
            })
        };
        let nested = |depth: usize| {
            let mut changes = vec![rectangle("art")];
            let mut inner = "art".to_owned();
            for level in 0..depth {
                let (mask, group) = (format!("mask-{level}"), format!("group-{level}"));
                changes.push(rectangle(&mask));
                changes.push(json!({"op":"group","id":group,"members":[inner, mask]}));
                changes.push(json!({"op":"clip","id":group,"mask":mask}));
                inner = group;
            }
            let mut document = Document::new(4096, 2160).unwrap();
            document.edit(&changes).unwrap();
            PngPlan::new(&document, None, 1, None).and_then(|plan| {
                // The limit counts surfaces, so the test needs no pixels of this size.
                let svg = document.svg()?;
                let tree = usvg::Tree::from_str(
                    &svg,
                    &usvg::Options::default(),
                    &usvg::Resolvers::default(),
                )
                .map_err(|error| error.to_string())?;
                plan.check_surfaces(tree.root(), 0)
            })
        };
        assert!(nested(4).is_ok());
        assert_eq!(
            nested(40).unwrap_err(),
            "PNG composition exceeds 1024 MiB of raster surfaces"
        );
    }
}
