//! Draws large pictures from reduced copies.
//!
//! The native renderer decodes the full picture for each frame, also if it shows a few pixels of
//! it. A copy of a half, a quarter or an eighth is ready sooner and does not flicker. Pictures
//! outside the stage are not decoded.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
};

use resvg::{
    tiny_skia as sk,
    usvg::{self, ImageKind, ImageRendering},
};

/// Smaller pictures are quick enough as they are.
const SMALL: f32 = 65_536.0;
/// Encoded bytes of all copies.
const MAX_COPIES: usize = 128 * 1024 * 1024;

/// How a frame needs a picture.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Need {
    Original,
    /// One part of this many, along each axis.
    Reduced(u32),
    Hidden,
}

type Slot = Arc<OnceLock<Option<Arc<Vec<u8>>>>>;

/// The names of pictures come from their content, so all renders share the copies.
#[derive(Default)]
struct Copies {
    ready: HashMap<(String, u32), Slot>,
    bytes: usize,
}

static COPIES: OnceLock<Mutex<Copies>> = OnceLock::new();

/// The pictures that this frame does not need in full.
pub(super) fn needs<'a>(
    root: &usvg::Group,
    scale: f32,
    stage: (u32, u32),
    name: impl Fn(&ImageKind) -> Option<&'a str>,
) -> HashMap<String, Need> {
    let mut walk = Walk {
        scale,
        stage: (stage.0 as f32, stage.1 as f32),
        name,
        found: HashMap::new(),
    };
    walk.group(root, false, true);
    walk.found.retain(|_, need| *need != Need::Original);
    walk.found
}

/// The picture as this frame needs it.
pub(super) fn picture(name: &str, png: Arc<Vec<u8>>, need: Need) -> Arc<Vec<u8>> {
    match need {
        Need::Original => png,
        Need::Hidden => empty(),
        Need::Reduced(parts) => {
            let copy = {
                let mut copies = COPIES.get_or_init(Mutex::default).lock().unwrap();
                if copies.bytes > MAX_COPIES {
                    *copies = Copies::default();
                }
                Arc::clone(copies.ready.entry((name.into(), parts)).or_default())
            };
            // Other threads wait here for the same picture only.
            copy.get_or_init(|| {
                let reduced = Arc::new(reduce(&sk::Pixmap::decode_png(&png).ok()?, parts)?);
                let mut copies = COPIES.get_or_init(Mutex::default).lock().unwrap();
                copies.bytes += reduced.len();
                Some(reduced)
            })
            .clone()
            .unwrap_or(png)
        }
    }
}

/// One transparent pixel.
fn empty() -> Arc<Vec<u8>> {
    static EMPTY: OnceLock<Arc<Vec<u8>>> = OnceLock::new();
    Arc::clone(EMPTY.get_or_init(|| {
        let pixel = sk::Pixmap::new(1, 1).expect("one pixel");
        Arc::new(pixel.encode_png().expect("one pixel"))
    }))
}

struct Walk<F> {
    scale: f32,
    stage: (f32, f32),
    name: F,
    found: HashMap<String, Need>,
}

impl<'a, F: Fn(&ImageKind) -> Option<&'a str>> Walk<F> {
    /// `direct` is false below filters, masks and patterns, which can move or enlarge a picture.
    fn group(&mut self, group: &usvg::Group, hidden: bool, direct: bool) {
        let hidden = hidden || group.opacity().get() == 0.0;
        let direct = direct && group.filters().is_empty();
        for node in group.children() {
            node.subroots(|root| self.group(root, false, false));
            match node {
                usvg::Node::Group(child) => self.group(child, hidden, direct),
                usvg::Node::Image(image) => {
                    let need = if direct {
                        self.need(image, hidden)
                    } else {
                        Need::Original
                    };
                    if let Some(name) = (self.name)(image.kind()) {
                        self.found
                            .entry(name.into())
                            .and_modify(|found| *found = need.min(*found))
                            .or_insert(need);
                    }
                }
                usvg::Node::Path(_) | usvg::Node::Text(_) => {}
            }
        }
    }

    fn need(&self, image: &usvg::Image, hidden: bool) -> Need {
        let area = image.abs_bounding_box();
        let outside = area.right() * self.scale <= -1.0
            || area.bottom() * self.scale <= -1.0
            || area.left() * self.scale >= self.stage.0 + 1.0
            || area.top() * self.scale >= self.stage.1 + 1.0;
        if hidden || outside {
            return Need::Hidden;
        }
        let smooth = matches!(
            image.rendering_mode(),
            ImageRendering::OptimizeQuality | ImageRendering::HighQuality | ImageRendering::Smooth
        );
        let size = image.size();
        if !smooth || size.width() * size.height() < SMALL {
            return Need::Original;
        }
        let at = image.abs_transform();
        let largest = at.sx.hypot(at.ky).max(at.kx.hypot(at.sy)) * self.scale;
        // The copy keeps at least the pixels that the frame shows.
        match largest {
            shown if shown <= 0.125 => Need::Reduced(8),
            shown if shown <= 0.25 => Need::Reduced(4),
            shown if shown <= 0.5 => Need::Reduced(2),
            _ => Need::Original,
        }
    }
}

/// The source pixels below each pixel of a smaller row, with their weights.
fn spans(source: u32, target: u32) -> Vec<(usize, Vec<f32>)> {
    let step = f64::from(source) / f64::from(target);
    (0..target)
        .map(|pixel| {
            let (from, to) = (f64::from(pixel) * step, f64::from(pixel + 1) * step);
            let end = (to.ceil() as usize).min(source as usize);
            let weights = (from as usize..end)
                .map(|at| {
                    let covered = (at as f64 + 1.0).min(to) - (at as f64).max(from);
                    (covered.max(0.0) / step) as f32
                })
                .collect();
            (from as usize, weights)
        })
        .collect()
}

/// Averages the area below each new pixel.
fn reduce(source: &sk::Pixmap, parts: u32) -> Option<Vec<u8>> {
    let part = |length: u32| ((length + parts / 2) / parts).max(1);
    let mut target = sk::Pixmap::new(part(source.width()), part(source.height()))?;
    let columns = spans(source.width(), target.width());
    let rows = spans(source.height(), target.height());
    let stride = source.width() as usize * 4;
    let width = columns.len() * 4;
    let mut line = vec![0.0_f32; width];
    let mut line_at = usize::MAX;
    let mut sum = vec![0.0_f32; width];
    for ((first, weights), output) in rows.iter().zip(target.data_mut().chunks_exact_mut(width)) {
        sum.fill(0.0);
        for (at, weight) in (*first..).zip(weights) {
            if line_at != at {
                let row = &source.data()[at * stride..][..stride];
                for ((first, weights), pixel) in columns.iter().zip(line.chunks_exact_mut(4)) {
                    let mut color = [0.0_f32; 4];
                    for (rgba, weight) in row[first * 4..].chunks_exact(4).zip(weights) {
                        for (sum, &value) in color.iter_mut().zip(rgba) {
                            *sum += f32::from(value) * weight;
                        }
                    }
                    pixel.copy_from_slice(&color);
                }
                line_at = at;
            }
            for (sum, value) in sum.iter_mut().zip(&line) {
                *sum += value * weight;
            }
        }
        for (pixel, color) in output.chunks_exact_mut(4).zip(sum.chunks_exact(4)) {
            let alpha = (color[3] + 0.5) as u8;
            for (value, &color) in pixel.iter_mut().zip(color) {
                // A premultiplied color is never more than its alpha.
                *value = ((color + 0.5) as u8).min(alpha);
            }
        }
    }
    encode(target).ok()
}

/// Only this program reads the copy. A small file needs ten times longer to write, which is
/// more than all other steps of the picture together.
fn encode(picture: sk::Pixmap) -> Result<Vec<u8>, png::EncodingError> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, picture.width(), picture.height());
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fastest);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&picture.take_demultiplied())?;
    writer.finish()?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(svg: &str, png: &Arc<Vec<u8>>) -> usvg::Tree {
        let png = Arc::clone(png);
        let resolvers = usvg::Resolvers {
            image_href: usvg::ImageHrefResolver {
                resolve_data: Box::new(|_, _, _, _| None),
                resolve_string: Box::new(move |_, _, _| Some(ImageKind::PNG(Arc::clone(&png)))),
            },
        };
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">{svg}</svg>"#
        );
        usvg::Tree::from_str(&svg, &usvg::Options::default(), &resolvers).unwrap()
    }

    #[test]
    fn each_frame_gets_the_smallest_copy_that_covers_its_pixels() {
        let png = Arc::new(sk::Pixmap::new(400, 400).unwrap().encode_png().unwrap());
        let need = |svg: &str, scale: f32| {
            let tree = tree(svg, &png);
            let stage = (100.0 * scale) as u32;
            needs(tree.root(), scale, (stage, stage), |_| Some("picture"))
                .remove("picture")
                .unwrap_or(Need::Original)
        };
        let image = |x: i32, size: u32| {
            format!(r#"<image href="a" x="{x}" width="{size}" height="{size}"/>"#)
        };
        assert_eq!(need(&image(0, 300), 1.0), Need::Original);
        assert_eq!(need(&image(0, 200), 1.0), Need::Reduced(2));
        assert_eq!(need(&image(0, 90), 1.0), Need::Reduced(4));
        assert_eq!(need(&image(0, 90), 2.0), Need::Reduced(2));
        assert_eq!(need(&image(0, 40), 1.0), Need::Reduced(8));
        assert_eq!(need(&image(120, 40), 1.0), Need::Hidden);
        // The largest use decides.
        assert_eq!(
            need(&(image(120, 40) + &image(0, 200)), 1.0),
            Need::Reduced(2)
        );
        let turned = format!(r#"<g transform="rotate(30) scale(2)">{}</g>"#, image(0, 90));
        assert_eq!(need(&turned, 1.0), Need::Reduced(2));
        let hidden = format!(r#"<g opacity="0">{}</g>"#, image(0, 90));
        assert!(matches!(need(&hidden, 1.0), Need::Hidden | Need::Original));
        // A blur brings color of a picture outside the stage into the frame.
        let blurred = format!(
            r#"<filter id="f"><feGaussianBlur stdDeviation="20"/></filter><g filter="url(#f)">{}</g>"#,
            image(105, 40)
        );
        assert_eq!(need(&blurred, 1.0), Need::Original);
    }

    #[test]
    fn a_quick_copy_has_the_pixels_of_a_small_one() {
        let mut source = sk::Pixmap::new(64, 48).unwrap();
        for (index, pixel) in (0_u32..).zip(source.pixels_mut()) {
            let part = |step: u32| (index * step % 256) as u8;
            *pixel = sk::ColorU8::from_rgba(part(7), part(31), part(101), part(13)).premultiply();
        }
        let small = sk::Pixmap::decode_png(&source.encode_png().unwrap()).unwrap();
        let quick = sk::Pixmap::decode_png(&encode(source).unwrap()).unwrap();
        assert_eq!(quick.data(), small.data());
    }

    #[test]
    fn a_reduced_copy_averages_color_and_alpha() {
        let mut source = sk::Pixmap::new(5, 2).unwrap();
        for (index, pixel) in source.pixels_mut().iter_mut().enumerate() {
            let alpha = if index % 2 == 0 { 255 } else { 0 };
            *pixel = sk::PremultipliedColorU8::from_rgba(alpha, 0, 0, alpha).unwrap();
        }
        let copy = sk::Pixmap::decode_png(&reduce(&source, 2).unwrap()).unwrap();
        assert_eq!((copy.width(), copy.height()), (3, 1));
        for pixel in copy.pixels() {
            assert!((120..=136).contains(&pixel.alpha()), "{pixel:?}");
            assert_eq!((pixel.red(), pixel.green()), (pixel.alpha(), 0));
        }
        let first = picture(
            "test-picture",
            Arc::new(source.encode_png().unwrap()),
            Need::Reduced(2),
        );
        let again = picture("test-picture", Arc::new(Vec::new()), Need::Reduced(2));
        assert!(Arc::ptr_eq(&first, &again));
    }
}
