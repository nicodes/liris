use std::io::Write;

use serde_json::{Value, json};

use super::{
    EpisodeResolution, GraphicBox, GraphicContent, GraphicKey, GraphicRange, GraphicSpec,
    GraphicStyle, inspect,
};
use crate::{
    Document, Layer,
    png_render::{PngPlan, encode_png},
    render_queue::episode::EpisodeRgbaOverlay,
};

#[derive(Clone, Copy)]
struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

const NODE_WIDTH: f64 = 0.23;
const NODE_HEIGHT: f64 = 0.15;

impl Rect {
    // Clip both ends to the cards before drawing the head. A centre-to-centre
    // path would put the tip underneath the destination's opaque background.
    fn connector(self, from: [f64; 2], to: [f64; 2]) -> Option<[[f64; 2]; 2]> {
        let dx = to[0] - from[0];
        let dy = to[1] - from[1];
        let span =
            (dx.abs() / (NODE_WIDTH * self.width)).max(dy.abs() / (NODE_HEIGHT * self.height));
        if span <= 1.0 {
            return None;
        }
        let t = 0.5 / span;
        Some([
            [from[0] + t * dx, from[1] + t * dy],
            [to[0] - t * dx, to[1] - t * dy],
        ])
    }

    fn placed(placement: GraphicBox, width: u32, height: u32) -> Self {
        let [width, height] = [f64::from(width) / 1000.0, f64::from(height) / 1000.0];
        Self {
            x: f64::from(placement.x) * width,
            y: f64::from(placement.y) * height,
            width: f64::from(placement.width) * width,
            height: f64::from(placement.height) * height,
        }
    }
    fn inset(self, x: f64, y: f64, w: f64, h: f64) -> Self {
        Self {
            x: self.x + x * self.width,
            y: self.y + y * self.height,
            width: w * self.width,
            height: h * self.height,
        }
    }
    fn center(self, x: u16, y: u16) -> [f64; 2] {
        [
            self.x + self.width * f64::from(x) / 1000.0,
            self.y + self.height * f64::from(y) / 1000.0,
        ]
    }
}

struct TimedGraphic {
    spec: GraphicSpec,
    range: GraphicRange,
    placement: GraphicBox,
}
struct PreparedGraphic {
    canvas: [u32; 2],
    layers: Vec<Vec<(Layer, u16)>>,
    assets: crate::raster::Assets,
}

/// Renders saved editable graphics as packed, straight RGBA. Each output frame is independent.
pub struct EpisodeGraphicsCompositor<'a> {
    document: &'a Document,
    frame_count: u32,
    items: Vec<TimedGraphic>,
    prepared: Option<PreparedGraphic>,
}

impl<'a> EpisodeGraphicsCompositor<'a> {
    pub fn new(document: &'a Document, program: &'a EpisodeResolution) -> Result<Self, String> {
        let approved = document
            .episode_program()
            .ok_or("Apply an approved episode before rendering graphics")?;
        if approved.clock != program.clock
            || !approved
                .clips
                .iter()
                .eq(program.clips.iter().map(|item| &item.clip))
        {
            return Err("Graphics require the pinned approved episode".into());
        }
        let mut items = Vec::new();
        for item in document.episode_graphics() {
            let status = inspect(document, program, item, &[]);
            if let Some(range) = status.range {
                let mut spec = status.item.spec;
                spec.style = status.resolved_style;
                items.push(TimedGraphic {
                    spec,
                    range,
                    placement: status.placement,
                });
            } else {
                return Err(format!(
                    "Graphic {:?} has no approved frame range",
                    item.spec.id
                ));
            }
        }
        Ok(Self {
            document,
            frame_count: program.frame_count,
            items,
            prepared: None,
        })
    }

    pub fn has_frames(&self, range: std::ops::Range<u32>) -> bool {
        self.items
            .iter()
            .any(|item| item.range.start_frame < range.end && item.range.end_frame > range.start)
    }

    pub fn active_ids(&self, frame: u32) -> impl Iterator<Item = &str> {
        self.items
            .iter()
            .filter(move |item| item.range.start_frame <= frame && frame < item.range.end_frame)
            .map(|item| item.spec.id.as_str())
    }

    fn prepare(&mut self, width: u32, height: u32) -> Result<(), String> {
        if !(16..=4096).contains(&width)
            || !(16..=4096).contains(&height)
            || u64::from(width) * u64::from(height) > 8_400_000
        {
            return Err(
                "Graphics canvas requires 16–4096 pixel dimensions within 8.4 million pixels"
                    .into(),
            );
        }
        if self
            .prepared
            .as_ref()
            .is_none_or(|item| item.canvas != [width, height])
        {
            let mut layers = Vec::new();
            let mut assets = crate::raster::Assets::default();
            for (index, item) in self.items.iter().enumerate() {
                let (drawing, images) = drawing(self.document, item, index, width, height)?;
                assets.merge(&images);
                layers.push(drawing);
            }
            self.prepared = Some(PreparedGraphic {
                canvas: [width, height],
                layers,
                assets,
            });
        }
        Ok(())
    }

    fn paint(
        &mut self,
        frame: u32,
        width: u32,
        height: u32,
        canvas: &mut Document,
    ) -> Result<(), String> {
        if frame >= self.frame_count {
            return Err("Graphic preview frame is outside the approved movie".into());
        }
        self.prepare(width, height)?;
        let prepared = self.prepared.as_ref().expect("prepared graphics canvas");
        canvas.assets.merge(&prepared.assets);
        for (item, layers) in self.items.iter().zip(&prepared.layers) {
            let span = item.range;
            if frame < span.start_frame || frame >= span.end_frame {
                continue;
            }
            let progress = if span.end_frame - span.start_frame == 1 {
                1000
            } else {
                ((u64::from(frame - span.start_frame) * 1000)
                    / u64::from(span.end_frame - span.start_frame - 1)) as u16
            };
            let [opacity, x, y] = pose(&item.spec.keys, progress);
            if opacity == 0.0 {
                continue;
            }
            canvas
                .layers
                .extend(layers.iter().filter(|(_, reveal)| *reveal <= progress).map(
                    |(layer, _)| {
                        let mut layer = layer.clone();
                        layer.x += x * f64::from(width) / 1000.0;
                        layer.y += y * f64::from(height) / 1000.0;
                        layer.opacity *= opacity;
                        layer
                    },
                ));
        }
        Ok(())
    }

    pub fn render_rgba(&mut self, frame: u32, width: u32, height: u32) -> Result<Vec<u8>, String> {
        let mut canvas = Document::new(width, height)?;
        self.paint(frame, width, height, &mut canvas)?;
        if canvas.layers.is_empty() {
            return Ok(vec![0; (u64::from(width) * u64::from(height) * 4) as usize]);
        }
        PngPlan::new(&canvas, None, 1, None)?.render_pixels(&canvas, None)
    }

    pub fn render_png(&mut self, frame: u32, width: u32, height: u32) -> Result<Vec<u8>, String> {
        encode_png(width, height, self.render_rgba(frame, width, height)?)
    }

    pub fn preview_on_picture(
        &mut self,
        frame: u32,
        width: u32,
        height: u32,
        png: &[u8],
    ) -> Result<Vec<u8>, String> {
        let mut canvas = Document::new(width, height)?;
        let picture = crate::raster::Placement::new(png, "episode-source-picture", 0.0, 0.0)?;
        canvas.apply_raster(picture)?;
        self.paint(frame, width, height, &mut canvas)?;
        canvas.render_png(None, 1, None)
    }
}

impl EpisodeRgbaOverlay for EpisodeGraphicsCompositor<'_> {
    fn has_frames(&self, frames: std::ops::Range<u32>) -> bool {
        EpisodeGraphicsCompositor::has_frames(self, frames)
    }

    fn write_frames(
        &mut self,
        first_frame: u32,
        frame_count: u32,
        width: u32,
        height: u32,
        output: &mut dyn Write,
    ) -> Result<(), String> {
        let end = first_frame
            .checked_add(frame_count)
            .filter(|end| *end <= self.frame_count)
            .ok_or("Overlay frame range exceeds the approved movie")?;
        for frame in first_frame..end {
            output
                .write_all(&self.render_rgba(frame, width, height)?)
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

fn pose(keys: &[GraphicKey], progress: u16) -> [f64; 3] {
    let key = |key: &GraphicKey| {
        [
            f64::from(key.opacity) / 1000.0,
            f64::from(key.x),
            f64::from(key.y),
        ]
    };
    if keys.is_empty() {
        return [1.0, 0.0, 0.0];
    }
    let next = keys.partition_point(|candidate| candidate.at < progress);
    if next == 0 {
        return key(&keys[0]);
    }
    if next == keys.len() {
        return key(&keys[next - 1]);
    }
    let a = &keys[next - 1];
    let b = &keys[next];
    let f = f64::from(progress - a.at) / f64::from(b.at - a.at);
    let left = key(a);
    let right = key(b);
    std::array::from_fn(|i| left[i] + (right[i] - left[i]) * f)
}

struct Drawing<'a> {
    doc: &'a Document,
    style: &'a GraphicStyle,
    prefix: String,
    canvas: Document,
    layers: Vec<(Layer, u16)>,
}

impl Drawing<'_> {
    fn id(&self) -> String {
        format!("{}-{}", self.prefix, self.layers.len())
    }

    fn layer(&mut self, change: Value, reveal: u16) -> Result<(), String> {
        self.canvas.edit(&[change])?;
        let layer = self
            .canvas
            .layers
            .pop()
            .ok_or("Missing native graphic layer")?;
        self.canvas.selection = None;
        self.layers.push((layer, reveal));
        Ok(())
    }

    fn rect(&mut self, rect: Rect, color: &str, reveal: u16) -> Result<(), String> {
        self.layer(json!({"op":"create","kind":"rectangle","id":self.id(),"x":rect.x,"y":rect.y,"width":rect.width,"height":rect.height,"fill":color}),reveal)
    }

    fn arrow(&mut self, from: [f64; 2], to: [f64; 2], reveal: u16) -> Result<(), String> {
        let dx = to[0] - from[0];
        let dy = to[1] - from[1];
        let length = dx.hypot(dy);
        if length < 1.0 {
            return Ok(());
        }
        let arrow = (self.canvas.height / 60.0).max(2.0).min(length);
        let ux = dx / length;
        let uy = dy / length;
        let base = [to[0] - arrow * ux, to[1] - arrow * uy];
        let head = arrow * 0.55;
        let d = format!(
            "M{} {} L{} {} M{} {} L{} {} L{} {}",
            from[0],
            from[1],
            to[0],
            to[1],
            base[0] + head * uy,
            base[1] - head * ux,
            to[0],
            to[1],
            base[0] - head * uy,
            base[1] + head * ux
        );
        self.layer(json!({"op":"create","kind":"path","id":self.id(),"x":0,"y":0,"width":self.canvas.width,"height":self.canvas.height,
            "d":d,"fill":"none","stroke":self.style.accent,"stroke_width":(self.canvas.height/220.0).max(1.0)}),reveal)
    }

    fn picture(&mut self, rect: Rect, insert: &super::ProductInsert) -> Result<(), String> {
        let png = self
            .doc
            .asset_png(&insert.asset)
            .ok_or("Missing product insert PNG")?;
        let placement = crate::raster::Placement::new(png, &self.id(), 0.0, 0.0)?;
        self.canvas.apply_raster(placement)?;
        let mut layer = self
            .canvas
            .layers
            .pop()
            .ok_or("Product rendering produced no raster")?;
        let factor = (rect.width / layer.width).min(rect.height / layer.height);
        layer.width *= factor;
        layer.height *= factor;
        layer.x = rect.x + (rect.width - layer.width) * 0.5;
        layer.y = rect.y + (rect.height - layer.height) * 0.5;
        self.canvas.selection = None;
        self.layers.push((layer, 0));
        Ok(())
    }

    fn text(&mut self, rect: Rect, text: &str, alignment: &str, reveal: u16) -> Result<(), String> {
        let mut layer = self.doc.caption_outline(
            text,
            rect.height.max(1.0),
            alignment,
            &self.style.foreground,
            self.id(),
            self.style.font.as_deref(),
        )?;
        let factor = (rect.width / layer.width)
            .min(rect.height / layer.height)
            .min(1.0);
        layer.width *= factor;
        layer.height *= factor;
        layer.x = if alignment == "center" {
            rect.x + (rect.width - layer.width) / 2.0
        } else {
            rect.x
        };
        layer.y = rect.y + (rect.height - layer.height) / 2.0;
        self.layers.push((layer, reveal));
        Ok(())
    }
}

type GraphicLayers = (Vec<(Layer, u16)>, crate::raster::Assets);

fn drawing(
    doc: &Document,
    item: &TimedGraphic,
    index: usize,
    width: u32,
    height: u32,
) -> Result<GraphicLayers, String> {
    let rect = Rect::placed(item.placement, width, height);
    let style = &item.spec.style;
    let mut draw = Drawing {
        doc,
        style,
        prefix: format!("episode-graphic-{index}"),
        canvas: Document::new(width, height)?,
        layers: Vec::new(),
    };
    match &item.spec.content {
        GraphicContent::Product { insert } => draw.picture(rect, insert)?,
        GraphicContent::Title { title, subtitle }
        | GraphicContent::LowerThird {
            name: title,
            role: subtitle,
        } => {
            draw.rect(rect, &style.background, 0)?;
            draw.rect(rect.inset(0.0, 0.0, 0.025, 1.0), &style.accent, 0)?;
            if let Some(subtitle) = subtitle {
                draw.text(rect.inset(0.07, 0.12, 0.86, 0.42), title, "left", 0)?;
                draw.text(rect.inset(0.07, 0.56, 0.86, 0.26), subtitle, "left", 0)?;
            } else {
                draw.text(rect.inset(0.07, 0.16, 0.86, 0.68), title, "left", 0)?;
            }
        }
        GraphicContent::Callout {
            label,
            target_x,
            target_y,
        } => {
            draw.arrow(
                rect.center(550, 750),
                [
                    f64::from(*target_x) * f64::from(width) / 1000.0,
                    f64::from(*target_y) * f64::from(height) / 1000.0,
                ],
                0,
            )?;
            draw.rect(rect, &style.background, 0)?;
            draw.text(rect.inset(0.07, 0.15, 0.86, 0.70), label, "center", 0)?;
        }
        GraphicContent::Diagram { nodes, links } => {
            for link in links {
                let from = nodes
                    .iter()
                    .find(|node| node.id == link.from)
                    .expect("validated diagram link source");
                let to = nodes
                    .iter()
                    .find(|node| node.id == link.to)
                    .expect("validated diagram link target");
                if let Some([start, end]) =
                    rect.connector(rect.center(from.x, from.y), rect.center(to.x, to.y))
                {
                    draw.arrow(start, end, from.reveal.max(to.reveal))?;
                }
            }
            for node in nodes {
                let card = rect.inset(
                    f64::from(node.x) / 1000.0 - NODE_WIDTH / 2.0,
                    f64::from(node.y) / 1000.0 - NODE_HEIGHT / 2.0,
                    NODE_WIDTH,
                    NODE_HEIGHT,
                );
                draw.rect(card, &style.background, node.reveal)?;
                draw.rect(card.inset(0.0, 0.96, 1.0, 0.04), &style.accent, node.reveal)?;
                draw.text(
                    card.inset(0.07, 0.12, 0.86, 0.72),
                    &node.label,
                    "center",
                    node.reveal,
                )?;
            }
        }
    }
    Ok((draw.layers, draw.canvas.assets))
}

#[cfg(test)]
mod tests {
    use super::Rect;

    #[test]
    fn diagram_arrows_stop_at_the_card_edges() {
        let r = Rect {
            x: 10.0,
            y: 20.0,
            width: 1000.0,
            height: 400.0,
        };
        let a = r.center(200, 250);
        for (b, start, end) in [
            (r.center(800, 250), [325.0, 120.0], [695.0, 120.0]),
            (r.center(200, 750), [210.0, 150.0], [210.0, 290.0]),
            (r.center(700, 750), [285.0, 150.0], [635.0, 290.0]),
        ] {
            assert_eq!(r.connector(a, b), Some([start, end]));
            assert_eq!(r.connector(b, a), Some([end, start]));
        }
        assert_eq!(r.connector(a, a), None);
        assert_eq!(r.connector(a, r.center(420, 395)), None);
    }
}
