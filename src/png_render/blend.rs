//! Corrects the four nonseparable CSS blend modes in PNG rendering, and draws linked footage.
//! Unaffected usvg branches continue through resvg unchanged.

use std::collections::HashMap;

use super::footage::{self, Frame};
use crate::{raster::NativeRasterAssets, video_adjustment::ActiveTint};
use resvg::{tiny_skia as sk, usvg};
use usvg::BlendMode;

const MAX_COMPOSITED_PIXELS: u64 = 36_000_000;

pub(super) struct Plan<'a>(Vec<Node<'a>>);

enum Node<'a> {
    Native(&'a usvg::Node),
    Corrected(&'a usvg::Group, Vec<Node<'a>>),
    Tint(ActiveTint),
    Footage(Frame<'a>),
}

impl Node<'_> {
    fn tint_count(&self) -> usize {
        match self {
            Self::Native(_) | Self::Footage(_) => 0,
            Self::Corrected(_, nodes) => nodes.iter().map(Self::tint_count).sum(),
            Self::Tint(_) => 1,
        }
    }
}

impl<'a> Plan<'a> {
    pub(super) fn with_adjustments(
        root: &'a usvg::Group,
        tints: &HashMap<&str, ActiveTint>,
        assets: &'a NativeRasterAssets,
    ) -> Result<Option<Self>, String> {
        let children = plan_children(root, tints, assets);
        if children.iter().map(Node::tint_count).sum::<usize>() != tints.len() {
            return Err("A Video adjustment could not be placed in native paint order".into());
        }
        Ok(children
            .iter()
            .any(|node| !matches!(node, Node::Native(_)))
            .then_some(Self(children)))
    }

    /// Whether footage lies below an effect that only the native renderer draws.
    pub(super) fn hides_footage(&self, assets: &NativeRasterAssets) -> bool {
        fn hidden(nodes: &[Node<'_>], assets: &NativeRasterAssets) -> bool {
            nodes.iter().any(|node| match node {
                Node::Native(node) => holds_footage(node, assets),
                Node::Corrected(_, children) => hidden(children, assets),
                Node::Tint(_) | Node::Footage(_) => false,
            })
        }
        hidden(&self.0, assets)
    }

    pub(super) fn render(
        self,
        transform: sk::Transform,
        target: &mut sk::Pixmap,
    ) -> Result<u64, String> {
        let mut work = 0;
        render_nodes(&self.0, transform, target, &mut work)?;
        Ok(work)
    }
}

fn holds_footage(node: &usvg::Node, assets: &NativeRasterAssets) -> bool {
    match node {
        usvg::Node::Image(image) => assets.footage_frame(image.kind()).is_some(),
        usvg::Node::Group(group) => {
            group
                .children()
                .iter()
                .any(|node| holds_footage(node, assets))
                || group.mask().is_some_and(|mask| {
                    mask.root()
                        .children()
                        .iter()
                        .any(|node| holds_footage(node, assets))
                })
        }
        _ => false,
    }
}

fn plan_children<'a>(
    group: &'a usvg::Group,
    tints: &HashMap<&str, ActiveTint>,
    assets: &'a NativeRasterAssets,
) -> Vec<Node<'a>> {
    group
        .children()
        .iter()
        .map(|node| plan_node(node, tints, assets))
        .collect()
}

fn plan_node<'a>(
    node: &'a usvg::Node,
    tints: &HashMap<&str, ActiveTint>,
    assets: &'a NativeRasterAssets,
) -> Node<'a> {
    if let Some(&tint) = tints.get(node.id()) {
        return Node::Tint(tint);
    }
    if let usvg::Node::Image(image) = node
        && let Some(frame) = assets.footage_frame(image.kind())
    {
        return Node::Footage(frame);
    }
    let usvg::Node::Group(group) = node else {
        return Node::Native(node);
    };
    // Liris emits ordinary geometry clip paths. Leave unsupported SVG effects
    // and compound clip effects on the native renderer instead of approximating them.
    if group.mask().is_some()
        || !group.filters().is_empty()
        || group
            .clip_path()
            .is_some_and(|clip| clip.clip_path().is_some() || !simple_clip(clip.root()))
    {
        return Node::Native(node);
    }
    let children = plan_children(group, tints, assets);
    if is_nonseparable(group.blend_mode())
        || children.iter().any(|node| !matches!(node, Node::Native(_)))
    {
        Node::Corrected(group, children)
    } else {
        Node::Native(node)
    }
}

fn simple_clip(group: &usvg::Group) -> bool {
    group.children().iter().all(|node| match node {
        usvg::Node::Path(_) => true,
        usvg::Node::Group(group) => !group.should_isolate() && simple_clip(group),
        _ => false,
    })
}

fn render_nodes(
    nodes: &[Node<'_>],
    transform: sk::Transform,
    target: &mut sk::Pixmap,
    work: &mut u64,
) -> Result<(), String> {
    for node in nodes {
        match node {
            Node::Native(node) => render_native(node, transform, target),
            Node::Footage(frame) => footage::draw(*frame, transform, target),
            Node::Tint(tint) => {
                *work += u64::from(target.width()) * u64::from(target.height());
                if *work > MAX_COMPOSITED_PIXELS {
                    return Err(
                        "Video adjustment layers exceed the PNG composition work limit".into(),
                    );
                }
                tint.apply(target.data_mut());
            }
            Node::Corrected(group, children) => {
                let transform = transform.pre_concat(group.transform());
                if group.should_isolate() {
                    render_group(group, children, transform, target, work)?;
                } else {
                    render_nodes(children, transform, target, work)?;
                }
            }
        }
    }
    Ok(())
}

fn render_native(node: &usvg::Node, transform: sk::Transform, target: &mut sk::Pixmap) {
    if let Some(bounds) = node.abs_layer_bounding_box() {
        // The public node renderer subtracts this origin for standalone nodes.
        resvg::render_node(
            node,
            transform.pre_translate(bounds.x(), bounds.y()),
            &mut target.as_mut(),
        );
    } else if let usvg::Node::Path(path) = node
        && path.is_visible()
        && let Some(stroke) = path.stroke()
        && let usvg::Paint::Color(color) = stroke.paint()
    {
        // The standalone renderer skips horizontal and vertical paths with an
        // empty geometric box, even when their strokes cover visible pixels.
        let mut paint = sk::Paint {
            anti_alias: path.rendering_mode().use_shape_antialiasing(),
            ..Default::default()
        };
        paint.set_color_rgba8(color.red, color.green, color.blue, stroke.opacity().to_u8());
        target.stroke_path(path.data(), &paint, &stroke.to_tiny_skia(), transform, None);
    }
}

fn render_group(
    group: &usvg::Group,
    children: &[Node<'_>],
    transform: sk::Transform,
    target: &mut sk::Pixmap,
    work: &mut u64,
) -> Result<(), String> {
    let Some(bounds) = group
        .layer_bounding_box()
        .and_then(|bounds| bounds.transform(transform))
        .map(|bounds| bounds.to_rect())
    else {
        return Ok(());
    };
    // Expand for antialiasing, then crop to the part used by the parent.
    let start = |value: f32, limit| (value.floor() - 2.0).clamp(0.0, limit as f32) as u32;
    let end = |value: f32, limit| (value.ceil() + 2.0).clamp(0.0, limit as f32) as u32;
    let x = start(bounds.left(), target.width());
    let y = start(bounds.top(), target.height());
    let width = end(bounds.right(), target.width()).saturating_sub(x);
    let height = end(bounds.bottom(), target.height()).saturating_sub(y);
    if width == 0 || height == 0 {
        return Ok(());
    }
    let area = u64::from(width) * u64::from(height);
    let clip = group.clip_path();
    *work += area * (1 + u64::from(clip.is_some()));
    if *work > MAX_COMPOSITED_PIXELS {
        return Err("PNG nonseparable blends exceed the composition work limit".into());
    }
    let allocate = || sk::Pixmap::new(width, height).ok_or("Cannot allocate PNG blend surface");
    let mut source = allocate()?;
    let transform = transform.post_translate(-(x as f32), -(y as f32));
    render_nodes(children, transform, &mut source, work)?;
    if let Some(clip) = clip {
        let mut alpha = allocate()?;
        let transform = transform.pre_concat(clip.transform());
        for child in clip.root().children() {
            render_native(child, transform, &mut alpha);
        }
        source.apply_mask(&sk::Mask::from_pixmap(alpha.as_ref(), sk::MaskType::Alpha));
    }

    let mode = group.blend_mode();
    let opacity = group.opacity().get();
    if let Some(blend_mode) = separable_mode(mode) {
        let paint = sk::PixmapPaint {
            blend_mode,
            opacity,
            ..Default::default()
        };
        target.draw_pixmap(
            x as i32,
            y as i32,
            source.as_ref(),
            &paint,
            sk::Transform::identity(),
            None,
        );
    } else {
        compose(target, x, y, &source, mode, opacity);
    }
    Ok(())
}

fn is_nonseparable(mode: BlendMode) -> bool {
    matches!(
        mode,
        BlendMode::Hue | BlendMode::Saturation | BlendMode::Color | BlendMode::Luminosity
    )
}

fn separable_mode(mode: BlendMode) -> Option<sk::BlendMode> {
    Some(match mode {
        BlendMode::Normal => sk::BlendMode::SourceOver,
        BlendMode::Multiply => sk::BlendMode::Multiply,
        BlendMode::Screen => sk::BlendMode::Screen,
        BlendMode::Overlay => sk::BlendMode::Overlay,
        BlendMode::Darken => sk::BlendMode::Darken,
        BlendMode::Lighten => sk::BlendMode::Lighten,
        BlendMode::ColorDodge => sk::BlendMode::ColorDodge,
        BlendMode::ColorBurn => sk::BlendMode::ColorBurn,
        BlendMode::HardLight => sk::BlendMode::HardLight,
        BlendMode::SoftLight => sk::BlendMode::SoftLight,
        BlendMode::Difference => sk::BlendMode::Difference,
        BlendMode::Exclusion => sk::BlendMode::Exclusion,
        _ => return None,
    })
}

fn compose(
    target: &mut sk::Pixmap,
    x: u32,
    y: u32,
    source: &sk::Pixmap,
    mode: BlendMode,
    opacity: f32,
) {
    let stride = target.width() as usize * 4;
    let row_bytes = source.width() as usize * 4;
    let start = y as usize * stride + x as usize * 4;
    let target = &mut target.data_mut()[start..];
    for (row, source_row) in source.data().chunks_exact(row_bytes).enumerate() {
        let destination = &mut target[row * stride..row * stride + row_bytes];
        for (backdrop, source) in destination
            .chunks_exact_mut(4)
            .zip(source_row.chunks_exact(4))
        {
            if source[3] != 0 {
                blend_pixel(backdrop, source, mode, opacity);
            }
        }
    }
}

fn blend_pixel(backdrop: &mut [u8], source: &[u8], mode: BlendMode, opacity: f32) {
    let ab = f32::from(backdrop[3]) / 255.0;
    let asrc = f32::from(source[3]) / 255.0 * opacity;
    let alpha = ab + asrc * (1.0 - ab);
    let overlap = asrc * ab;
    let color = |pixel: &[u8]| {
        std::array::from_fn(|channel| f32::from(pixel[channel]) / f32::from(pixel[3]))
    };
    let blend = if ab > 0.0 {
        blend_color(mode, color(backdrop), color(source))
    } else {
        [0.0; 3]
    };
    let quantize = |value: f32| (value * 255.0).round() as u8;
    for (channel, blended) in blend.into_iter().enumerate() {
        let src = f32::from(source[channel]) / 255.0 * opacity;
        let dest = f32::from(backdrop[channel]) / 255.0;
        backdrop[channel] =
            quantize((src * (1.0 - ab) + dest * (1.0 - asrc) + blended * overlap).min(alpha));
    }
    backdrop[3] = quantize(alpha);
}

type Rgb = [f32; 3];

fn blend_color(mode: BlendMode, backdrop: Rgb, source: Rgb) -> Rgb {
    match mode {
        BlendMode::Hue => set_luminance(
            set_saturation(source, saturation(backdrop)),
            luminance(backdrop),
        ),
        BlendMode::Saturation => set_luminance(
            set_saturation(backdrop, saturation(source)),
            luminance(backdrop),
        ),
        BlendMode::Color => set_luminance(source, luminance(backdrop)),
        BlendMode::Luminosity => set_luminance(backdrop, luminance(source)),
        _ => unreachable!("only nonseparable modes use the custom compositor"),
    }
}

fn luminance([red, green, blue]: Rgb) -> f32 {
    0.30 * red + 0.59 * green + 0.11 * blue
}

fn range([red, green, blue]: Rgb) -> (f32, f32) {
    (red.min(green).min(blue), red.max(green).max(blue))
}

fn saturation(color: Rgb) -> f32 {
    let (min, max) = range(color);
    max - min
}

fn set_saturation(color: Rgb, target: f32) -> Rgb {
    let (min, max) = range(color);
    if max == min {
        [0.0; 3]
    } else {
        color.map(|component| (component - min) * target / (max - min))
    }
}

fn set_luminance(color: Rgb, target: f32) -> Rgb {
    let offset = target - luminance(color);
    let mut color = color.map(|component| component + offset);
    let light = luminance(color);
    let (min, max) = range(color);
    // CSS ClipColor reduces the entire color's chroma when either end of
    // its range crosses the gamut, preserving the requested luminance.
    if min < 0.0 {
        color = color.map(|component| light + (component - light) * light / (light - min));
    }
    if max > 1.0 {
        color = color.map(|component| light + (component - light) * (1.0 - light) / (max - light));
    }
    color.map(|component| component.clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use crate::{AnimationOptions, Document};
    use serde_json::json;

    use super::*;

    fn sample_png(bytes: &[u8], x: usize, y: usize) -> [u8; 4] {
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut pixels).unwrap();
        let offset = (y * frame.width as usize + x) * 4;
        pixels[offset..offset + 4].try_into().unwrap()
    }

    #[test]
    fn clips_negative_luminosity_channels_without_color_drift() {
        for (backdrop, expected) in [
            ("#28d683", [15, 171, 97, 255]),
            ("#f1e52a", [159, 151, 16, 255]),
        ] {
            let mut doc = Document::new(16, 16).unwrap();
            doc.edit(&[
                json!({"op":"create","id":"back","kind":"rectangle","x":0,"y":0,"width":16,"height":16,"fill":backdrop}),
                json!({"op":"create","id":"front","kind":"rectangle","x":0,"y":0,"width":16,"height":16,"fill":"#6f3de2","opacity":0.625}),
                json!({"op":"set","id":"front","blend":"luminosity"}),
            ]).unwrap();
            let image = doc.render_png(None, 1, None).unwrap();
            assert_eq!(sample_png(&image, 8, 8), expected);
        }
    }

    #[test]
    fn clipped_rotated_group_keeps_corrected_inner_blend_on_animation_frames() {
        let mut doc = Document::new(30, 24).unwrap();
        doc.edit(&[
            json!({"op":"create","id":"back","kind":"rectangle","x":0,"y":0,"width":12,"height":12,"fill":"#28d683"}),
            json!({"op":"create","id":"front","kind":"rectangle","x":0,"y":0,"width":12,"height":12,"fill":"#6f3de2","opacity":0.625}),
            json!({"op":"set","id":"front","blend":"luminosity"}),
            json!({"op":"group","id":"inside","members":["back","front"]}),
            json!({"op":"create","id":"mask","kind":"rectangle","x":2,"y":2,"width":8,"height":8}),
            json!({"op":"group","id":"rotated","members":["inside","mask"]}),
            json!({"op":"clip","id":"rotated","mask":"mask"}),
            json!({"op":"transform","id":"rotated","matrix":[0,1,-1,0,20,4]}),
            json!({"op":"set_timeline","fps":12,"frames":2}),
            json!({"op":"set_key","id":"front","frame":0,"opacity":0.625}),
            json!({"op":"set_key","id":"front","frame":1,"opacity":0}),
        ]).unwrap();
        let still = doc.render_png(None, 2, None).unwrap();
        assert_eq!(sample_png(&still, 28, 20), [15, 171, 97, 255]);
        assert_eq!(sample_png(&still, 38, 20), [0, 0, 0, 0]);
        let apng = doc
            .render_apng(
                AnimationOptions {
                    scale: 2.0,
                    ..Default::default()
                },
                0,
            )
            .unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(apng))
            .read_info()
            .unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        for expected in [[15, 171, 97, 255], [40, 214, 131, 255]] {
            let frame = reader.next_frame(&mut pixels).unwrap();
            let offset = (20 * frame.width as usize + 28) * 4;
            assert_eq!(&pixels[offset..offset + 4], &expected);
        }
    }

    #[test]
    fn rejects_excess_composition_work_before_allocating_another_surface() {
        let mut doc = Document::new(16, 16).unwrap();
        doc.edit(&[
            json!({"op":"create","id":"art","kind":"rectangle","x":0,"y":0,"width":16,"height":16}),
            json!({"op":"set","id":"art","blend":"hue"}),
        ])
        .unwrap();
        let tree = usvg::Tree::from_str(
            &doc.svg().unwrap(),
            &usvg::Options::default(),
            &usvg::Resolvers::default(),
        )
        .unwrap();
        let assets = NativeRasterAssets::default();
        let Plan(nodes) = Plan::with_adjustments(tree.root(), &HashMap::new(), &assets)
            .unwrap()
            .unwrap();
        let mut target = sk::Pixmap::new(16, 16).unwrap();
        let mut work = MAX_COMPOSITED_PIXELS;
        assert!(render_nodes(&nodes, sk::Transform::identity(), &mut target, &mut work).is_err());
        assert!(target.data().iter().all(|&value| value == 0));
    }
}
