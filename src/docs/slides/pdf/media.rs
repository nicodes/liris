use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Write},
};

use flate2::{Compression, write::ZlibEncoder};
use sha2::{Digest, Sha256};

use super::{File, Search, draw_path, draw_text, rgb, searchable_text};
use crate::docs::slides::media::{Content, Object, Picture, image_frame, object_art};

#[derive(Default)]
pub(super) struct Media {
    cached: BTreeMap<[u8; 32], usize>,
}

impl Media {
    pub(super) fn paint(
        &mut self,
        object: &Object,
        page: &mut Page<'_>,
        output: &mut impl Write,
    ) -> io::Result<()> {
        match &object.content {
            Content::Image { image, crop } => {
                let id = self.image_id(image, page.file)?;
                page.images.insert(id);
                let [x, y, w, h] = object.bounds;
                let [u, v, a, b] = image_frame(object.bounds, *crop);
                writeln!(
                    output,
                    "q {x:.5} {y:.5} {w:.5} {h:.5} re W n {a:.7} 0 0 {:.7} {u:.5} {:.5} cm /I{id} Do Q",
                    -b,
                    v + b
                )
            }
            Content::Rectangle { fill } => {
                rgb(
                    output,
                    super::super::media::rectangle_color(fill).map_err(io::Error::other)?,
                )?;
                let [x, y, w, h] = object.bounds;
                writeln!(output, "{x:.5} {y:.5} {w:.5} {h:.5} re f")
            }
            Content::Chart { .. } | Content::Table { .. } => {
                let art = object_art(object).map_err(io::Error::other)?;
                for (path, color) in art.shapes {
                    rgb(output, color)?;
                    draw_path(output, &path)?;
                    writeln!(output, "f")?;
                }
                for ink in art.text {
                    let position = [f64::from(ink.x), f64::from(ink.y)];
                    draw_text(output, &ink.text, position, ink.color)?;
                    if let Some(search) = page.search.as_deref_mut() {
                        searchable_text(
                            search, page.file, output, page.fonts, &ink.text, position,
                        )?;
                    }
                }
                Ok(())
            }
        }
    }

    fn image_id(&mut self, picture: &Picture, file: &mut File) -> io::Result<usize> {
        let bytes = picture.encoded().map_err(io::Error::other)?;
        let hash = Sha256::digest(&bytes).into();
        if let Some(id) = self.cached.get(&hash) {
            return Ok(*id);
        }
        let pixels = picture.decode(&bytes).map_err(io::Error::other)?;
        let [width, height] = picture.size();
        let mut rgb = vec![0; width as usize * 3];
        let needs_alpha = pixels.chunks_exact(4).any(|pixel| pixel[3] < 255);
        let mut alpha = vec![0; width as usize];
        let mut alpha_stream =
            needs_alpha.then(|| ZlibEncoder::new(Vec::new(), Compression::fast()));
        let mut rgb_stream = ZlibEncoder::new(Vec::new(), Compression::fast());
        for row in pixels.chunks_exact(width as usize * 4) {
            for (i, pixel) in row.chunks_exact(4).enumerate() {
                rgb[3 * i..3 * i + 3].copy_from_slice(&pixel[..3]);
                alpha[i] = pixel[3];
            }
            rgb_stream.write_all(&rgb)?;
            if let Some(stream) = &mut alpha_stream {
                stream.write_all(&alpha)?;
            }
        }
        let mask = if let Some(stream) = alpha_stream {
            let id = file.reserve();
            write_image(
                file,
                id,
                [width, height],
                "DeviceGray",
                "",
                stream.finish()?,
            )?;
            format!(" /SMask {id} 0 R")
        } else {
            String::new()
        };
        let id = file.reserve();
        write_image(
            file,
            id,
            [width, height],
            "DeviceRGB",
            &mask,
            rgb_stream.finish()?,
        )?;
        self.cached.insert(hash, id);
        Ok(id)
    }
}

pub(super) struct Page<'a> {
    pub(super) file: &'a mut File,
    pub(super) search: Option<&'a mut Search>,
    pub(super) images: &'a mut BTreeSet<usize>,
    pub(super) fonts: &'a mut BTreeSet<usize>,
}

fn write_image(
    file: &mut File,
    id: usize,
    [width, height]: [u32; 2],
    colorspace: &str,
    mask: &str,
    data: Vec<u8>,
) -> io::Result<()> {
    let mut body = Vec::new();
    writeln!(
        body,
        "<< /Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /{colorspace} /BitsPerComponent 8 /Filter /FlateDecode /Length {}{mask} >>\nstream",
        data.len()
    )?;
    body.extend(data);
    write!(body, "\nendstream")?;
    file.raw_object(id, &body)
}
