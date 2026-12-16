use std::{
    collections::{BTreeSet, HashSet},
    fmt::Write,
};

use crate::{Artboard, Document, Layer, Matrix, SvgPaintIds, png_render::RasterGrid};

use super::{LayerSample, MatteMode, MotionFrame};

pub(crate) struct MotionSvg<'a> {
    frame: &'a MotionFrame,
    viewport: &'a Artboard,
    prefix: String,
    sources: BTreeSet<&'a str>,
}

impl Document {
    pub(crate) fn motion_svg<'a>(&'a self, viewport: &'a Artboard) -> Option<MotionSvg<'a>> {
        let frame = self.motion_frame.as_ref()?;
        let sources = frame
            .layers
            .values()
            .filter_map(|layer| layer.matte.as_ref())
            .map(|matte| matte.source.as_str())
            .collect();
        let mut prefix = "_liris_motion_".to_owned();
        while self
            .layers
            .iter()
            .any(|layer| layer.id.starts_with(&prefix))
            || self
                .groups
                .iter()
                .any(|group| group.id.starts_with(&prefix))
        {
            prefix.push('_');
        }
        Some(MotionSvg {
            frame,
            viewport,
            prefix,
            sources,
        })
    }
}

impl MotionSvg<'_> {
    fn id(&self, purpose: &str, layer: &str) -> String {
        // The length keeps combinations of purpose and layer IDs unambiguous.
        format!("{}{}_{}{}", self.prefix, purpose.len(), purpose, layer)
    }

    pub(crate) fn write_defs(
        &self,
        document: &Document,
        output: &mut String,
        paints: &SvgPaintIds,
        visible: &HashSet<&str>,
        raster_grid: Option<RasterGrid>,
    ) -> Result<(), String> {
        output.push_str("  <defs>\n");
        if let Some(light) = self.frame.light {
            let id = self.id("ambient", "");
            let slope = |index: usize| light.color[index] * light.intensity;
            write!(
                output,
                "<filter id=\"{id}\" x=\"-100%\" y=\"-100%\" width=\"300%\" height=\"300%\" color-interpolation-filters=\"sRGB\">"
            ).expect("write filter to String");
            output.push_str("<feComponentTransfer>");
            for (index, channel) in ['R', 'G', 'B'].into_iter().enumerate() {
                write!(
                    output,
                    "<feFunc{channel} type=\"linear\" slope=\"{}\"/>",
                    slope(index)
                )
                .expect("write color transfer to String");
            }
            output.push_str("</feComponentTransfer></filter>\n");
        }
        for (id, effects) in &self.frame.layers {
            if let Some(mask) = effects.mask {
                let layer = &document.layers[document.layer_index(id)?];
                let mask_id = self.id("mask", id);
                let x = layer.x + mask.x;
                let y = layer.y + mask.y;
                let transform = layer.transform.unwrap_or(Matrix::IDENTITY);
                let [a, b, c, d, e, f] = transform.0;
                let corners = [
                    (x, y),
                    (x + mask.width, y),
                    (x, y + mask.height),
                    (x + mask.width, y + mask.height),
                ]
                .map(|(x, y)| (a * x + c * y + e, b * x + d * y + f));
                if corners
                    .iter()
                    .any(|&(x, y)| !x.is_finite() || !y.is_finite())
                {
                    return Err("evaluated motion mask exceeds finite picture coordinates".into());
                }
                let left = corners.iter().map(|p| p.0).fold(f64::INFINITY, f64::min) - 1.0;
                let top = corners.iter().map(|p| p.1).fold(f64::INFINITY, f64::min) - 1.0;
                let right = corners
                    .iter()
                    .map(|p| p.0)
                    .fold(f64::NEG_INFINITY, f64::max)
                    + 1.0;
                let bottom = corners
                    .iter()
                    .map(|p| p.1)
                    .fold(f64::NEG_INFINITY, f64::max)
                    + 1.0;
                if !(right - left).is_finite() || !(bottom - top).is_finite() {
                    return Err("evaluated motion mask exceeds finite picture bounds".into());
                }
                write!(
                    output,
                    "<mask id=\"{mask_id}\" mask-type=\"alpha\" maskUnits=\"userSpaceOnUse\" x=\"{left}\" y=\"{top}\" width=\"{}\" height=\"{}\">",
                    right-left,bottom-top,
                ).expect("write local mask to String");
                write!(
                    output,
                    "<rect x=\"{x}\" y=\"{y}\" width=\"{}\" height=\"{}\" fill=\"white\" opacity=\"{}\" transform=\"",
                    mask.width,mask.height,mask.opacity,
                ).expect("write mask shape to String");
                transform.write_svg(output);
                output.push_str("\"/></mask>\n");
            }
            if let Some(matte) = &effects.matte {
                let mask = self.id("matte", id);
                let provider = self.id("provider", &matte.source);
                let filter = self.id("mattefilter", id);
                let Artboard {
                    x,
                    y,
                    width,
                    height,
                    ..
                } = self.viewport;
                if matte.mode.luma() || matte.mode.invert() {
                    write!(output, "<filter id=\"{filter}\" filterUnits=\"userSpaceOnUse\" x=\"{x}\" y=\"{y}\" width=\"{width}\" height=\"{height}\" color-interpolation-filters=\"sRGB\">").unwrap();
                    if matte.mode.luma() {
                        output.push_str("<feColorMatrix in=\"SourceGraphic\" type=\"matrix\" values=\"0 0 0 0 1  0 0 0 0 1  0 0 0 0 1  .2126 .7152 .0722 0 0\" result=\"luma\"/>                            <feComposite in=\"luma\" in2=\"SourceAlpha\" operator=\"in\" result=\"coverage\"/>");
                    }
                    if matte.mode.invert() {
                        let coverage = if matte.mode.luma() {
                            "coverage"
                        } else {
                            "SourceAlpha"
                        };
                        write!(output,"<feFlood flood-color=\"white\" result=\"white\"/><feComposite in=\"white\" in2=\"{coverage}\" operator=\"out\"/>").unwrap();
                    }
                    output.push_str("</filter>\n");
                }
                write!(output,"<mask id=\"{mask}\" mask-type=\"alpha\" maskUnits=\"userSpaceOnUse\" x=\"{x}\" y=\"{y}\" width=\"{width}\" height=\"{height}\">").unwrap();
                let present = visible.contains(matte.source.as_str());
                if present {
                    if matches!(matte.mode, MatteMode::Alpha) {
                        write!(output, "<use href=\"#{provider}\"/>").unwrap();
                    } else {
                        write!(
                            output,
                            "<g filter=\"url(#{filter})\"><use href=\"#{provider}\"/></g>"
                        )
                        .unwrap();
                    }
                } else if matte.mode.invert() {
                    write!(output,"<rect x=\"{x}\" y=\"{y}\" width=\"{width}\" height=\"{height}\" fill=\"white\"/>").unwrap();
                }
                output.push_str("</mask>\n");
            }
        }
        for &id in &self.sources {
            if visible.contains(id) {
                let layer = &document.layers[document.layer_index(id)?];
                let provider = self.id("provider", id);
                write!(output, "<g id=\"{provider}\">").unwrap();
                self.write_picture(layer, output, paints, raster_grid, Matrix::IDENTITY, false)?;
                output.push_str("</g>\n");
            }
        }
        output.push_str("  </defs>\n");
        Ok(())
    }

    pub(crate) fn write_layer(
        &self,
        layer: &Layer,
        output: &mut String,
        paints: &SvgPaintIds,
        raster_grid: Option<RasterGrid>,
        parent: Matrix,
    ) -> Result<(), String> {
        if self.sources.contains(layer.id.as_str()) {
            return Ok(());
        }
        self.write_picture(layer, output, paints, raster_grid, parent, true)
    }

    fn write_picture(
        &self,
        layer: &Layer,
        output: &mut String,
        paints: &SvgPaintIds,
        raster_grid: Option<RasterGrid>,
        mut parent: Matrix,
        with_matte: bool,
    ) -> Result<(), String> {
        let Some(LayerSample { mask, depth, matte }) = self.frame.layers.get(&layer.id) else {
            return layer.write_svg_rendered(output, paints, raster_grid, parent);
        };
        let mut groups = 0;
        if with_matte && matte.is_some() {
            let id = self.id("matte", &layer.id);
            write!(output, "<g mask=\"url(#{id})\">").unwrap();
            groups += 1;
        }
        if let (Some(depth), Some(camera)) = (depth, self.frame.camera) {
            let scale = camera.zoom / (camera.distance + depth);
            let center_x = self.viewport.x + self.viewport.width * 0.5;
            let center_y = self.viewport.y + self.viewport.height * 0.5;
            let projection = Matrix([
                scale,
                0.0,
                0.0,
                scale,
                center_x - camera.x * scale,
                center_y - camera.y * scale,
            ]);
            parent = parent.compose(projection)?;
            output.push_str("<g transform=\"");
            projection.write_svg(output);
            output.push_str("\">");
            groups += 1;
        }
        if mask.is_some() {
            let id = self.id("mask", &layer.id);
            write!(output, "<g mask=\"url(#{id})\">").unwrap();
            groups += 1;
        }
        if depth.is_some() && self.frame.light.is_some() {
            let id = self.id("ambient", "");
            write!(output, "<g filter=\"url(#{id})\">").unwrap();
            groups += 1;
        }
        layer.write_svg_rendered(output, paints, raster_grid, parent)?;
        for _ in 0..groups {
            output.push_str("</g>\n");
        }
        Ok(())
    }
}
