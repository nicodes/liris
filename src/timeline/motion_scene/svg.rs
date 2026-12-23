use std::{collections::BTreeSet, fmt::Write};

use crate::{
    Artboard, Document, Matrix,
    groups::{Hierarchy, Node, SvgRender},
};

use super::{LayerSample, MaskPose, Matte, MatteMode, MotionFrame, stack};

pub(crate) struct MotionSvg<'a> {
    frame: &'a MotionFrame,
    viewport: &'a Artboard,
    prefix: String,
    sources: BTreeSet<&'a str>,
}

/// Where the mask shapes of a picture sit: its corner, and the transform of its own art.
/// A layer measures masks from its corner. A group or a composition measures them from its origin.
#[derive(Clone, Copy)]
struct Place {
    x: f64,
    y: f64,
    transform: Matrix,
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
        Some(MotionSvg {
            frame,
            viewport,
            prefix: self.unused_svg_prefix("_liris_motion_"),
            sources,
        })
    }

    fn motion_place(&self, node: Node) -> Place {
        match node {
            Node::Layer(index) => {
                let layer = &self.layers[index];
                Place {
                    x: layer.x,
                    y: layer.y,
                    transform: layer.transform.unwrap_or(Matrix::IDENTITY),
                }
            }
            Node::Group(index) => Place {
                x: 0.0,
                y: 0.0,
                transform: self.groups[index].transform,
            },
        }
    }
}

impl MotionSvg<'_> {
    fn id(&self, purpose: &str, layer: &str) -> String {
        // The length keeps combinations of purpose and layer IDs unambiguous.
        format!("{}{}_{}{}", self.prefix, purpose.len(), purpose, layer)
    }

    /// A matte source paints only through the pictures that it masks.
    pub(crate) fn is_source(&self, id: &str) -> bool {
        self.sources.contains(id)
    }

    /// Writes what more than one picture uses: the light and the pictures of the matte sources.
    pub(crate) fn write_shared(
        &self,
        document: &Document,
        hierarchy: &Hierarchy<'_>,
        output: &mut String,
        clip_index: &mut usize,
        render: &SvgRender<'_>,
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
        for &id in &self.sources {
            if !render.visible.contains(id) {
                continue;
            }
            let parent = crate::bounds::parent_transform(document, hierarchy, id)?;
            write!(output, "<g id=\"{}\"", self.id("provider", id)).unwrap();
            if parent != Matrix::IDENTITY {
                output.push_str(" transform=\"");
                parent.write_svg(output);
                output.push('"');
            }
            output.push('>');
            document.write_svg_node(output, hierarchy, id, clip_index, render, parent, true)?;
            output.push_str("</g>\n");
        }
        output.push_str("  </defs>\n");
        Ok(())
    }

    /// Opens the groups that apply the effects of one picture. Returns how many to close, and
    /// the transform from the picture's parent to the artboard, with the camera in it.
    pub(crate) fn open(
        &self,
        document: &Document,
        node: Node,
        output: &mut String,
        visible: &std::collections::HashSet<&str>,
        mut parent: Matrix,
        as_source: bool,
    ) -> Result<(usize, Matrix), String> {
        let id = match node {
            Node::Layer(index) => &document.layers[index].id,
            Node::Group(index) => &document.groups[index].id,
        };
        let Some(LayerSample {
            mask,
            shape_masks,
            depth,
            matte,
        }) = self.frame.layers.get(id)
        else {
            return Ok((0, parent));
        };
        let place = document.motion_place(node);
        let mut opened = 0;
        if !as_source && let Some(matte) = matte {
            self.write_matte(output, id, matte, visible, parent)?;
            write!(output, "<g mask=\"url(#{})\">", self.id("matte", id)).unwrap();
            opened += 1;
        }
        if let Some(projection) = self.projection(*depth) {
            // The camera works on the artboard, so take the picture there and back.
            let projection = if parent == Matrix::IDENTITY {
                projection
            } else {
                parent.inverse()?.compose(projection)?.compose(parent)?
            };
            parent = parent.compose(projection)?;
            output.push_str("<g transform=\"");
            projection.write_svg(output);
            output.push_str("\">");
            opened += 1;
        }
        if let Some(mask) = mask {
            let mask_id = self.id("mask", id);
            write_mask(output, &mask_id, place, mask)?;
            write!(output, "<g mask=\"url(#{mask_id})\">").unwrap();
            opened += 1;
        }
        if !shape_masks.is_empty() {
            let mask_id = self.id("shape_masks", id);
            let visible = region(self.viewport, parent)?;
            write_stack(output, &mask_id, place, shape_masks, visible)?;
            write!(output, "<g mask=\"url(#{mask_id})\">").unwrap();
            opened += 1;
        }
        if depth.is_some() && self.frame.light.is_some() {
            write!(output, "<g filter=\"url(#{})\">", self.id("ambient", "")).unwrap();
            opened += 1;
        }
        Ok((opened, parent))
    }

    fn write_matte(
        &self,
        output: &mut String,
        id: &str,
        matte: &Matte,
        visible: &std::collections::HashSet<&str>,
        parent: Matrix,
    ) -> Result<(), String> {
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
        output.push_str("<defs>");
        if matte.mode.luma() || matte.mode.invert() {
            write!(output, "<filter id=\"{filter}\" filterUnits=\"userSpaceOnUse\" x=\"{x}\" y=\"{y}\" width=\"{width}\" height=\"{height}\" color-interpolation-filters=\"sRGB\">").unwrap();
            if matte.mode.luma() {
                output.push_str("<feColorMatrix in=\"SourceGraphic\" type=\"matrix\" values=\"0 0 0 0 1  0 0 0 0 1  0 0 0 0 1  .2126 .7152 .0722 0 0\" result=\"luma\"/><feComposite in=\"luma\" in2=\"SourceAlpha\" operator=\"in\" result=\"coverage\"/>");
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
        let [left, top, right, bottom] = region(self.viewport, parent)?;
        write!(output,"<mask id=\"{mask}\" mask-type=\"alpha\" maskUnits=\"userSpaceOnUse\" x=\"{left}\" y=\"{top}\" width=\"{}\" height=\"{}\">", right - left, bottom - top).unwrap();
        // The source is a picture of the artboard. Leave the coordinates of the parent first.
        let nested = parent != Matrix::IDENTITY;
        if nested {
            output.push_str("<g transform=\"");
            parent.inverse()?.write_svg(output);
            output.push_str("\">");
        }
        if visible.contains(matte.source.as_str()) {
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
            write!(
                output,
                "<rect x=\"{x}\" y=\"{y}\" width=\"{width}\" height=\"{height}\" fill=\"white\"/>"
            )
            .unwrap();
        }
        if nested {
            output.push_str("</g>");
        }
        output.push_str("</mask></defs>\n");
        Ok(())
    }

    fn projection(&self, depth: Option<f64>) -> Option<Matrix> {
        let (depth, camera) = (depth?, self.frame.camera?);
        let scale = camera.zoom / (camera.distance + depth);
        let center_x = self.viewport.x + self.viewport.width * 0.5;
        let center_y = self.viewport.y + self.viewport.height * 0.5;
        Some(Matrix([
            scale,
            0.0,
            0.0,
            scale,
            center_x - camera.x * scale,
            center_y - camera.y * scale,
        ]))
    }
}

/// The artboard as `[left, top, right, bottom]` in coordinates that `world` takes to the artboard.
pub(crate) fn region(viewport: &Artboard, world: Matrix) -> Result<[f64; 4], String> {
    let (right, bottom) = (viewport.x + viewport.width, viewport.y + viewport.height);
    if world == Matrix::IDENTITY {
        return Ok([viewport.x, viewport.y, right, bottom]);
    }
    let [a, b, c, d, e, f] = world.inverse()?.0;
    let corners = [
        (viewport.x, viewport.y),
        (right, viewport.y),
        (viewport.x, bottom),
        (right, bottom),
    ]
    .map(|(x, y)| (a * x + c * y + e, b * x + d * y + f));
    let area = corners.iter().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |[left, top, right, bottom], &(x, y)| {
            [left.min(x), top.min(y), right.max(x), bottom.max(y)]
        },
    );
    if area.iter().all(|value| value.is_finite()) {
        Ok(area)
    } else {
        Err("The artboard exceeds finite coordinates inside a transformed group".into())
    }
}

fn write_mask(
    output: &mut String,
    mask_id: &str,
    place: Place,
    mask: &MaskPose,
) -> Result<(), String> {
    let x = place.x + mask.x;
    let y = place.y + mask.y;
    let [a, b, c, d, e, f] = place.transform.0;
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
        "<defs><mask id=\"{mask_id}\" mask-type=\"alpha\" maskUnits=\"userSpaceOnUse\" x=\"{left}\" y=\"{top}\" width=\"{}\" height=\"{}\">",
        right-left,bottom-top,
    ).expect("write local mask to String");
    write!(
        output,
        "<rect x=\"{x}\" y=\"{y}\" width=\"{}\" height=\"{}\" fill=\"white\" opacity=\"{}\" transform=\"",
        mask.width,mask.height,mask.opacity,
    ).expect("write mask shape to String");
    place.transform.write_svg(output);
    output.push_str("\"/></mask></defs>\n");
    Ok(())
}

fn write_stack(
    output: &mut String,
    id: &str,
    place: Place,
    shapes: &[stack::Item],
    visible: [f64; 4],
) -> Result<(), String> {
    let transform = place.transform;
    let [a, b, c, d, e, f] = transform.0;
    let (mut left, mut top, mut right, mut bottom) = (
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
    for shape in shapes {
        let x = place.x + shape.x;
        let y = place.y + shape.y;
        for (x, y) in [
            (x, y),
            (x + shape.width, y),
            (x, y + shape.height),
            (x + shape.width, y + shape.height),
        ] {
            let tx = a * x + c * y + e;
            let ty = b * x + d * y + f;
            if !tx.is_finite() || !ty.is_finite() {
                return Err("Evaluated layer mask shape exceeds finite picture coordinates".into());
            }
            left = left.min(tx);
            top = top.min(ty);
            right = right.max(tx);
            bottom = bottom.max(ty);
        }
    }
    let starts_full = shapes
        .first()
        .is_some_and(|shape| shape.mode == stack::Mode::Subtract);
    if starts_full {
        // The picture itself supplies the source alpha. Cover the whole visible
        // viewport before projection, including strokes or content outside the layer box.
        left = left.min(visible[0]);
        top = top.min(visible[1]);
        right = right.max(visible[2]);
        bottom = bottom.max(visible[3]);
    }
    let width = right - left + 2.0;
    let height = bottom - top + 2.0;
    if !width.is_finite() || !height.is_finite() {
        return Err("Evaluated layer mask stack exceeds finite picture bounds".into());
    }
    let left = left - 1.0;
    let top = top - 1.0;
    write!(output,"<defs><mask id=\"{id}\" mask-type=\"luminance\" maskUnits=\"userSpaceOnUse\" x=\"{left}\" y=\"{top}\" width=\"{width}\" height=\"{height}\">").unwrap();
    if starts_full {
        write!(
            output,
            "<rect x=\"{left}\" y=\"{top}\" width=\"{width}\" height=\"{height}\" fill=\"white\"/>"
        )
        .unwrap();
    }
    output.push_str("<g transform=\"");
    transform.write_svg(output);
    output.push_str("\">");
    for shape in shapes {
        let x = place.x + shape.x;
        let y = place.y + shape.y;
        let fill = match shape.mode {
            stack::Mode::Add => "white",
            stack::Mode::Subtract => "black",
        };
        match shape.shape {
            stack::Shape::Rectangle => write!(
                output,
                "<rect x=\"{x}\" y=\"{y}\" width=\"{}\" height=\"{}\" fill=\"{fill}\"/>",
                shape.width, shape.height
            )
            .unwrap(),
            stack::Shape::Ellipse => {
                let rx = shape.width / 2.0;
                let ry = shape.height / 2.0;
                write!(
                    output,
                    "<ellipse cx=\"{}\" cy=\"{}\" rx=\"{rx}\" ry=\"{ry}\" fill=\"{fill}\"/>",
                    x + rx,
                    y + ry
                )
                .unwrap();
            }
        }
    }
    output.push_str("</g></mask></defs>\n");
    Ok(())
}
