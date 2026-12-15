use std::io::{BufReader, Cursor};

use image::{ImageFormat, ImageReader, Limits};
use kurbo::BezPath;
use png::{ColorType, Transformations};

use crate::FillRule;

use super::{
    MAX_STENCIL_COMMANDS, MAX_STENCIL_CONTOURS, MAX_STENCIL_INPUT_BYTES, MAX_STENCIL_PIXELS,
    MM_PER_INCH, Stencil,
};

const MAX_SIDE: u32 = 4096;
const MAX_DECODE_BYTES: u64 = MAX_STENCIL_PIXELS * 8;

pub(super) fn trace(bytes: &[u8], threshold: u8, dpi: f64) -> Result<Stencil, String> {
    if bytes.len() > MAX_STENCIL_INPUT_BYTES {
        return Err(format!(
            "stencil image exceeds {MAX_STENCIL_INPUT_BYTES} bytes"
        ));
    }
    if !(12.0..=1200.0).contains(&dpi) {
        return Err("stencil raster DPI must be between 12 and 1200".into());
    }
    let format = image::guess_format(bytes)
        .map_err(|error| format!("cannot identify stencil image: {error}"))?;
    let threshold = u32::from(threshold) * 10_000 * 255;
    let (width, height, dark) = match format {
        ImageFormat::Png => decode_png(bytes, threshold)?,
        ImageFormat::Jpeg => decode_jpeg(bytes, threshold)?,
        _ => return Err("stencil raster input requires PNG or JPEG".into()),
    };
    let scale = MM_PER_INCH / dpi;
    let paths = Contours::new(&dark, width as usize, height as usize).paths(scale)?;
    Stencil::make(
        f64::from(width) * scale,
        f64::from(height) * scale,
        vec![(FillRule::Evenodd, paths)],
    )
}

fn validate_dimensions(width: u32, height: u32) -> Result<(), String> {
    if width == 0
        || height == 0
        || width > MAX_SIDE
        || height > MAX_SIDE
        || u64::from(width) * u64::from(height) > MAX_STENCIL_PIXELS
    {
        return Err(format!(
            "stencil image exceeds {MAX_STENCIL_PIXELS} pixels or {MAX_SIDE} pixels per side"
        ));
    }
    Ok(())
}

fn decode_png(bytes: &[u8], threshold: u32) -> Result<(u32, u32, Vec<bool>), String> {
    let decode_error = |error| format!("cannot decode stencil PNG: {error}");
    let mut decoder = png::Decoder::new_with_limits(
        BufReader::new(Cursor::new(bytes)),
        png::Limits {
            bytes: MAX_DECODE_BYTES as usize,
        },
    );
    decoder.set_ignore_text_chunk(true);
    decoder.set_transformations(Transformations::normalize_to_color8());
    let header = decoder.read_header_info().map_err(decode_error)?;
    let (width, height) = (header.width, header.height);
    validate_dimensions(width, height)?;
    let mut reader = decoder.read_info().map_err(decode_error)?;
    if reader.info().animation_control.is_some() {
        return Err("trace a still PNG or JPEG image".into());
    }
    let mut data = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or("stencil PNG buffer exceeds its limit")?
    ];
    let info = reader.next_frame(&mut data).map_err(decode_error)?;
    reader.finish().map_err(decode_error)?;
    let dark = data[..info.buffer_size()]
        .chunks_exact(info.color_type.samples())
        .map(|sample| {
            let rgba = match info.color_type {
                ColorType::Grayscale => [sample[0], sample[0], sample[0], 255],
                ColorType::GrayscaleAlpha => [sample[0], sample[0], sample[0], sample[1]],
                ColorType::Rgb => [sample[0], sample[1], sample[2], 255],
                ColorType::Rgba => [sample[0], sample[1], sample[2], sample[3]],
                ColorType::Indexed => unreachable!("PNG decoder expands indexed pixels"),
            };
            is_dark(rgba, threshold)
        })
        .collect();
    Ok((width, height, dark))
}

fn decode_jpeg(bytes: &[u8], threshold: u32) -> Result<(u32, u32, Vec<bool>), String> {
    let decode_error = |error| format!("cannot decode stencil JPEG: {error}");
    let lookup = || ImageReader::with_format(Cursor::new(bytes), ImageFormat::Jpeg);
    let (width, height) = lookup().into_dimensions().map_err(decode_error)?;
    validate_dimensions(width, height)?;
    let mut reader = lookup();
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    let pixels = reader.decode().map_err(decode_error)?.into_rgba8();
    let dark = pixels
        .pixels()
        .map(|pixel| is_dark(pixel.0, threshold))
        .collect();
    Ok((width, height, dark))
}

fn is_dark(rgba: [u8; 4], threshold: u32) -> bool {
    let [r, g, b, a] = rgba.map(u32::from);
    let luma = 2126 * r + 7152 * g + 722 * b;
    luma * a + 2_550_000 * (255 - a) <= threshold
}

struct Contours {
    edges: Vec<u8>,
    stride: usize,
}

impl Contours {
    fn new(dark: &[bool], width: usize, height: usize) -> Self {
        let stride = width + 1;
        let mut result = Self {
            edges: vec![0; stride * (height + 1)],
            stride,
        };
        for y in 0..height {
            for x in 0..width {
                let sample = y * width + x;
                if !dark[sample] {
                    continue;
                }
                let vertex = y * stride + x;
                if y == 0 || !dark[sample - width] {
                    result.edges[vertex] |= 1;
                }
                if x + 1 == width || !dark[sample + 1] {
                    result.edges[vertex + 1] |= 2;
                }
                if y + 1 == height || !dark[sample + width] {
                    result.edges[vertex + stride + 1] |= 4;
                }
                if x == 0 || !dark[sample - 1] {
                    result.edges[vertex + stride] |= 8;
                }
            }
        }
        result
    }

    fn paths(mut self, scale: f64) -> Result<Vec<BezPath>, String> {
        let mut paths = Vec::new();
        let mut commands = 0;
        for i in 0..self.edges.len() {
            while self.edges[i] != 0 {
                if paths.len() == MAX_STENCIL_CONTOURS {
                    return Err(format!(
                        "raster trace exceeds {MAX_STENCIL_CONTOURS} contours"
                    ));
                }
                let vertices = self.follow(i, MAX_STENCIL_COMMANDS - commands)?;
                let mut path = BezPath::new();
                let to_point = |vertex: usize| {
                    (
                        (vertex % self.stride) as f64 * scale,
                        (vertex / self.stride) as f64 * scale,
                    )
                };
                path.move_to(to_point(vertices[0]));
                for vertex in &vertices[1..] {
                    path.line_to(to_point(*vertex));
                }
                path.close_path();
                commands += path.elements().len();
                if commands > MAX_STENCIL_COMMANDS {
                    return Err("raster trace exceeds the stencil geometry budget".into());
                }
                paths.push(path);
            }
        }
        Ok(paths)
    }

    fn follow(&mut self, start: usize, budget: usize) -> Result<Vec<usize>, String> {
        let first = self.edges[start].trailing_zeros() as usize;
        let mut vertex = start;
        let mut heading = first;
        let mut vertices = vec![start];
        loop {
            self.edges[vertex] &= !(1 << heading);
            let next = match heading {
                0 => vertex + 1,
                1 => vertex + self.stride,
                2 => vertex - 1,
                _ => vertex - self.stride,
            };
            let available = self.edges[next] | if next == start { 1 << first } else { 0 };
            // Keep dark area to the right. At diagonal contacts, the right
            // turn keeps the two 4-connected silhouettes separate.
            let next_heading = [
                (heading + 1) % 4,
                heading,
                (heading + 3) % 4,
                (heading + 2) % 4,
            ]
            .into_iter()
            .find(|direction| available & (1 << direction) != 0)
            .ok_or("raster stencil boundary did not close")?;
            if next == start && next_heading == first {
                if heading == first {
                    vertices.remove(0);
                }
                break;
            }
            if heading != next_heading {
                if vertices.len() >= budget {
                    return Err("raster trace exceeds the stencil geometry budget".into());
                }
                vertices.push(next);
            }
            vertex = next;
            heading = next_heading;
        }
        if vertices.len() < 3 {
            return Err("raster trace produced an empty contour".into());
        }
        Ok(vertices)
    }
}
